//! `govbot-dash://`: serves an installed dashboard's own files to its sandboxed frame
//! (DASHBOARDS.md, section 3).
//!
//! A dashboard is `<workspace>/dashboards/<id>/`. Its frame loads `govbot-dash://<id>/<path>`
//! on Mac and Linux, and `http://govbot-dash.localhost/<id>/<path>` on Windows, where WebView2
//! serves a custom scheme as a `*.localhost` host (Tauri hands us that request as
//! `govbot-dash://localhost/<id>/<path>`). Either way this module:
//!
//! - serves files only from that one folder: no `..`, no `.` names, no hidden files, no
//!   backslashes, no `:` (a Windows drive or stream), no encoded `/`, and no symlink that
//!   resolves outside the folder (the folder itself included);
//! - puts the dashboard CSP on every response, errors too, naming only this dashboard as a
//!   source, so dashboard A can't load B's files as a script or image;
//! - refuses a subresource whose `Referer` is another dashboard (a tidy-up: the frame sends no
//!   Referer, so the CSP is what keeps dashboards apart);
//! - serves an HTML page only with a one-time `?load=` token that `frame_url` handed the host for
//!   that page, so a dashboard that navigates its frame (to another dashboard, or to its own page
//!   with data in the URL) gets nothing;
//! - answers only GET and HEAD, with the type from the file's extension and `nosniff`.
//!
//! `allow_navigation` is the window's navigation rule: only the app's own pages, `about:blank` and
//! dashboard pages. WebKit (Mac, Linux) asks it for a frame's navigations too; WebView2 asks only
//! for the window's, so there the window CSP's `frame-src` is the fence (DASHBOARDS.md section 3).
//!
//! Everything here is a pure function of the request and the workspace, so the tests need no
//! webview.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::http::{Method, Request, Response, StatusCode, Uri};

pub const SCHEME: &str = "govbot-dash";

/// How long a page token from `frame_url` stays good if the frame never asks for it.
const TOKEN_TTL: Duration = Duration::from_secs(60);

/// Page tokens handed out and not yet used: token -> (dashboard id, page path, when).
type Tokens = HashMap<String, (String, String, Instant)>;
static TOKENS: Mutex<Option<Tokens>> = Mutex::new(None);

/// The biggest file a dashboard can hold. A dashboard is a page and its assets, not data.
const MAX_FILE: u64 = 32 * 1024 * 1024;

/// `^[a-z0-9][a-z0-9-]{0,62}$`: the manifest's `id`, equal to its folder name. The same rule as a
/// catalog id, so one function holds it.
fn valid_id(id: &str) -> bool {
    crate::catalogs::id_ok(id)
}

/// Where a dashboard's files come from, as a CSP source: only this dashboard.
pub fn origin(id: &str, windows: bool) -> String {
    if windows { format!("http://{SCHEME}.localhost/{id}/") } else { format!("{SCHEME}://{id}") }
}

/// The CSP of DASHBOARDS.md section 3, with `govbot-dash:` narrowed to this dashboard: what a
/// dashboard's page gets. `webrtc 'block'` is ignored by engines that don't know it yet (see the
/// security notes).
pub fn csp(id: &str, windows: bool) -> String {
    let me = origin(id, windows);
    format!(
        "default-src {me}; script-src {me} 'unsafe-inline'; style-src {me} 'unsafe-inline'; \
         img-src {me} data:; connect-src 'none'; frame-src 'none'; child-src 'none'; \
         worker-src 'none'; object-src 'none'; form-action 'none'; base-uri 'none'; \
         webrtc 'block'"
    )
}

/// What every other response gets (scripts, styles, pictures, refusals): if one is ever opened as
/// a document (an `.svg` on its own), it can run nothing and load nothing.
const ASSET_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src data:";

/// Why a request was refused, and the status it gets.
#[derive(Debug, PartialEq)]
pub enum Refused {
    BadUrl,
    BadName,
    Method,
    NotFound,
    Outside,
    TooBig,
    OtherDashboard,
    NoToken,
}

impl Refused {
    fn status(&self) -> StatusCode {
        match self {
            Refused::BadUrl | Refused::BadName => StatusCode::BAD_REQUEST,
            Refused::Method => StatusCode::METHOD_NOT_ALLOWED,
            Refused::NotFound => StatusCode::NOT_FOUND,
            Refused::Outside | Refused::OtherDashboard | Refused::NoToken => StatusCode::FORBIDDEN,
            Refused::TooBig => StatusCode::PAYLOAD_TOO_LARGE,
        }
    }
}

/// `%XX` back to bytes; anything malformed or not UTF-8 is refused rather than guessed at.
fn decode(seg: &str) -> Option<String> {
    let b = seg.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = b.get(i + 1..i + 3)?;
            // Two hex digits; `from_str_radix` alone would also take `+5`.
            if !hex.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            out.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// One decoded path part that names a plain file or folder inside the dashboard.
fn plain(part: &str) -> bool {
    !part.is_empty()
        && !part.starts_with('.')
        && !part.contains(['/', '\\', ':', '\0'])
        && !part.chars().any(char::is_control)
        && matches!(
            (Path::new(part).components().next(), Path::new(part).components().nth(1)),
            (Some(Component::Normal(_)), None)
        )
}

/// The dashboard id and the file's path parts that a request names.
pub fn target(uri: &Uri, windows: bool) -> Result<(String, Vec<String>), Refused> {
    if uri.scheme_str() != Some(SCHEME) {
        return Err(Refused::BadUrl);
    }
    let host = uri.host().ok_or(Refused::BadUrl)?;
    if uri.port().is_some() {
        return Err(Refused::BadUrl);
    }
    let mut segs = uri.path().strip_prefix('/').ok_or(Refused::BadUrl)?.split('/');
    let id = if windows {
        if host != "localhost" {
            return Err(Refused::BadUrl);
        }
        segs.next().unwrap_or_default().to_string()
    } else {
        host.to_string()
    };
    if !valid_id(&id) {
        return Err(Refused::BadUrl);
    }
    let parts: Vec<String> = segs.map(|s| decode(s).ok_or(Refused::BadName)).collect::<Result<_, _>>()?;
    if parts.is_empty() || !parts.iter().all(|p| plain(p)) {
        return Err(Refused::BadName);
    }
    Ok((id, parts))
}

/// The dashboard a `Referer` names, if it is a dashboard URL at all.
fn referer_id(value: &str, windows: bool) -> Option<String> {
    let uri: Uri = if windows {
        let rest = value.strip_prefix(&format!("http://{SCHEME}.localhost/"))?;
        format!("{SCHEME}://localhost/{rest}").parse().ok()?
    } else {
        value.parse().ok()?
    };
    if uri.scheme_str() != Some(SCHEME) {
        return None;
    }
    let host = uri.host()?;
    let id = if windows { uri.path().trim_start_matches('/').split('/').next()?.to_string() } else { host.to_string() };
    valid_id(&id).then_some(id)
}

/// The file a request may read: inside `<workspace>/dashboards/<id>/` once every symlink is
/// resolved, and a regular file no bigger than `MAX_FILE`.
pub fn resolve(workspace: &Path, id: &str, parts: &[String]) -> Result<PathBuf, Refused> {
    let all = dunce::canonicalize(workspace.join("dashboards")).map_err(|_| Refused::NotFound)?;
    let root = dunce::canonicalize(all.join(id)).map_err(|_| Refused::NotFound)?;
    // The dashboard's own folder must be a real folder in `dashboards/`, not a link elsewhere.
    if root.parent() != Some(all.as_path()) || !root.is_dir() {
        return Err(Refused::Outside);
    }
    let mut path = root.clone();
    for p in parts {
        path.push(p);
    }
    let real = dunce::canonicalize(&path).map_err(|_| Refused::NotFound)?;
    if !real.starts_with(&root) || real == root {
        return Err(Refused::Outside);
    }
    let meta = std::fs::metadata(&real).map_err(|_| Refused::NotFound)?;
    if !meta.is_file() {
        return Err(Refused::NotFound);
    }
    if meta.len() > MAX_FILE {
        return Err(Refused::TooBig);
    }
    Ok(real)
}

/// The Content-Type for a file name. Anything unknown is bytes (and `nosniff` keeps it so).
pub fn mime(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "txt" | "md" => "text/plain; charset=utf-8",
        "csv" => "text/csv; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        _ => "application/octet-stream",
    }
}

fn is_page(name: &str) -> bool {
    mime(name).starts_with("text/html")
}

fn new_token() -> Result<String, String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| format!("No random numbers: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// The URL the host gives a dashboard's frame: its entry page with a fresh one-time token. The
/// entry must be a plain path inside the dashboard to an HTML file that exists.
pub fn frame_url(workspace: &Path, id: &str, entry: &str, windows: bool) -> Result<String, String> {
    if !valid_id(id) {
        return Err(format!("{id:?} isn't a dashboard id"));
    }
    let parts: Vec<String> = entry.split('/').map(String::from).collect();
    if !parts.iter().all(|p| plain(p)) || !is_page(entry) {
        return Err(format!("{entry:?} isn't a page inside the dashboard"));
    }
    resolve(workspace, id, &parts).map_err(|e| format!("{id}/{entry}: {e:?}"))?;
    // The API's name only: a file name is the dashboard's own text and could be made to read as
    // Govbot's.
    if let Some((_, name)) = webrtc_use(workspace, id)? {
        return Err(format!("This dashboard uses {name}, which could send data out past Govbot's other protections, so Govbot won't run it."));
    }
    let token = new_token()?;
    let mut t = TOKENS.lock().unwrap_or_else(|e| e.into_inner());
    let map = t.get_or_insert_with(HashMap::new);
    map.retain(|_, (_, _, at)| at.elapsed() < TOKEN_TTL);
    map.insert(token.clone(), (id.to_string(), parts.join("/"), Instant::now()));
    let path = parts.iter().map(|p| encode(p)).collect::<Vec<_>>().join("/");
    Ok(if windows { format!("http://{SCHEME}.localhost/{id}/{path}?load={token}") } else { format!("{SCHEME}://{id}/{path}?load={token}") })
}

/// Percent-encode one path part for a URL (everything but unreserved characters).
fn encode(part: &str) -> String {
    part.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// Use up a page token: good once, for that dashboard and page, within `TOKEN_TTL`.
fn take_token(query: Option<&str>, id: &str, path: &str) -> bool {
    let Some(token) = query.and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("load="))) else {
        return false;
    };
    let mut t = TOKENS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(map) = t.as_mut() else { return false };
    match map.remove(token) {
        Some((i, p, at)) => i == id && p == path && at.elapsed() < TOKEN_TTL,
        None => false,
    }
}

/// The window's navigation rule (a Tauri `on_navigation` hook): the app's own page, a blank
/// frame and dashboard pages; nothing else, in the window or in any frame WebKit asks about.
/// `http://tauri.localhost` and `http://govbot-dash.localhost` are the app and its dashboards only
/// on Windows, where WebView2 serves custom schemes there. Anywhere else they are a real web
/// address (loopback port 80, or whatever DNS says), so they are refused.
pub fn allow_navigation(url: &tauri::Url, windows: bool) -> bool {
    let host = url.host_str().unwrap_or_default();
    match url.scheme() {
        "tauri" => !windows && host == "localhost",
        "about" => url.path() == "blank",
        SCHEME => !windows,
        "http" => (windows && url.port().is_none() && (host == "tauri.localhost" || host == "govbot-dash.localhost")) || dev_server(url),
        _ => false,
    }
}

/// `npm run tauri dev`'s page, in a debug build only.
fn dev_server(url: &tauri::Url) -> bool {
    cfg!(debug_assertions) && url.host_str() == Some("localhost") && url.port() == Some(1420)
}

/// Names a dashboard may not use at all: WebRTC and WebTransport reach the network past
/// `connect-src` (no shipping engine enforces `webrtc 'block'`). The same names as the WebRTC entry
/// of `govbot dash check`'s `uses-webrtc` rule (actions/govbot/src/dash_check.rs `webrtc_pass`), which
/// reads every file the same way: a substring match, so `webkitRTCPeerConnection` counts too.
const WEBRTC: [&str; 3] = ["RTCPeerConnection", "RTCDataChannel", "WebTransport"];

/// Run first in every frame of the window, the app's own page, every dashboard frame and every
/// frame a dashboard makes, before any of the frame's own script:
/// - the WebRTC and WebTransport constructors become `undefined`, non-configurable, so a name
///   built at run time (`globalThis["RTC" + "PeerConnection"]`) finds nothing and `delete` can't
///   bring it back;
/// - an `about:srcdoc` document is stopped before it parses. A dashboard has no use for one, and
///   it is the one child CSP can't refuse: it runs its own script under the frame's
///   `'unsafe-inline'`, and on WebKitGTK its `<link rel=dns-prefetch>` looks up any name (it has
///   no `X-DNS-Prefetch-Control` header), past the proxy and the CSP. The app's page makes none.
///
/// A Tauri init script rather than a `<script>` in the page, which would reach only the page.
pub const FRAME_SCRIPT: &str = r#"(function(){for(const n of ["RTCPeerConnection","webkitRTCPeerConnection","RTCDataChannel","WebTransport"]){try{Object.defineProperty(globalThis,n,{value:undefined,writable:false,configurable:false,enumerable:false})}catch(e){}}if(location.href==="about:srcdoc"){try{window.stop()}catch(e){}}})();"#;

/// The Tauri plugin that runs `FRAME_SCRIPT` in every frame. Separate from the navigation guard so
/// `tests/dash_ipc.rs` can use it as the app does.
pub fn frame_guard() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri::plugin::Builder::new("dash-frames").js_init_script_on_all_frames(FRAME_SCRIPT).build()
}

/// A file's text as a browser could read it: UTF-16 by its BOM, else UTF-8 (lossy), then with
/// JavaScript and HTML character escapes decoded once and twice (`\u0052TC...`, `&#82;TC...`, and
/// the two layers an attribute can hold, `onclick="...['&#92;u0052TC...']"`, in either order).
/// `govbot dash check` decodes two rounds too (dash_check.rs `webrtc_pass`), so a dashboard the host
/// would refuse never passes the check.
fn texts_of(bytes: &[u8]) -> [String; 3] {
    let text = if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        let le = bytes[0] == 0xFF;
        let units: Vec<u16> = bytes[2..].as_chunks::<2>().0.iter().map(|&c| if le { u16::from_le_bytes(c) } else { u16::from_be_bytes(c) }).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    let once = unescape(&text);
    let twice = unescape(&once);
    [text, once, twice]
}

/// `\uXXXX`, `\u{X..}`, `\xXX`, octal `\122`, `&#NN`, `&#xNN` (with or without the `;`) decoded;
/// anything else left as it is. A number may have any number of leading zeros (`\u{00000052}`,
/// `&#0000000082;`, as a browser reads them). An escape reads only its own run of digits, so a file
/// full of `\u{` costs no more than any other. `govbot dash check` decodes the same set.
fn unescape(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    // Hex digits only: `from_str_radix` alone would also take a leading `+` (`\u+052`), which no
    // browser decodes and `govbot dash check` doesn't either.
    let hex = |from: usize, to: usize| -> Option<char> {
        let digits = c.get(from..to)?;
        if !digits.iter().all(char::is_ascii_hexdigit) {
            return None;
        }
        u32::from_str_radix(&digits.iter().collect::<String>(), 16).ok().and_then(char::from_u32)
    };
    // How many characters from `from` (at most `max`) pass `ok`.
    let run = |from: usize, max: usize, ok: fn(&char) -> bool| c.get(from..).map_or(0, |t| t.iter().take(max).take_while(|x| ok(x)).count());
    while i < c.len() {
        let got = match (c[i], c.get(i + 1)) {
            ('\\', Some('u')) if c.get(i + 2) == Some(&'{') => {
                let n = run(i + 3, usize::MAX, char::is_ascii_hexdigit);
                let zeros = run(i + 3, n, |x| *x == '0').min(n.saturating_sub(1));
                (n > 0 && n - zeros <= 6 && c.get(i + 3 + n) == Some(&'}')).then(|| hex(i + 3 + zeros, i + 3 + n)).flatten().map(|ch| (ch, n + 4))
            }
            ('\\', Some('u')) => hex(i + 2, i + 6).map(|ch| (ch, 6)),
            ('\\', Some('x')) => hex(i + 2, i + 4).map(|ch| (ch, 4)),
            // legacy octal: \0 to \377 (a first digit above 3 takes at most two digits)
            ('\\', Some(d @ '0'..='7')) => {
                let n = run(i + 1, if *d <= '3' { 3 } else { 2 }, |x| ('0'..='7').contains(x));
                let v = c[i + 1..i + 1 + n].iter().fold(0u32, |a, x| a * 8 + x.to_digit(8).unwrap_or(0));
                char::from_u32(v).map(|ch| (ch, n + 1))
            }
            ('&', Some('#')) => {
                let x = matches!(c.get(i + 2), Some('x' | 'X'));
                let from = i + 2 + usize::from(x);
                let n = if x { run(from, usize::MAX, char::is_ascii_hexdigit) } else { run(from, usize::MAX, char::is_ascii_digit) };
                let body: String = c.get(from..from + n).unwrap_or_default().iter().collect();
                let semi = usize::from(c.get(from + n) == Some(&';'));
                (n > 0).then(|| u32::from_str_radix(&body, if x { 16 } else { 10 }).ok().and_then(char::from_u32)).flatten().map(|ch| (ch, from + n + semi - i))
            }
            _ => None,
        };
        match got {
            Some((ch, len)) => {
                out.push(ch);
                i += len;
            }
            None => {
                out.push(c[i]);
                i += 1;
            }
        }
    }
    out
}

/// How much of a dashboard the app reads to check it, the same as `govbot dash check`: past
/// either, the dashboard doesn't run, so opening a tab can't keep the app reading for long.
const MAX_FILES: usize = 2000;
const MAX_TOTAL: u64 = 20 * 1024 * 1024;
const TOO_BIG: &str = "This dashboard is bigger than Govbot runs (more than 2000 files, 20 MB in all, or 32 folders deep).";

/// Every file a dashboard holds, as (path inside the folder with `/`, full path), sorted, hidden
/// ones included (an in-folder link can serve one). Links are skipped: the handler serves only
/// what they point to inside the folder, which is listed itself. `None` past `MAX_FILES` files,
/// `MAX_TOTAL` bytes or 32 levels.
fn files_of(root: &Path) -> Option<Vec<(String, PathBuf)>> {
    let mut out = Vec::new();
    let mut total = 0u64;
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                if depth >= 32 {
                    return None;
                }
                stack.push((e.path(), depth + 1));
            } else if kind.is_file() {
                let rel = e.path().strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/");
                total += e.metadata().ok()?.len();
                out.push((rel, e.path()));
                if out.len() > MAX_FILES || total > MAX_TOTAL {
                    return None;
                }
            }
        }
    }
    out.sort();
    Some(out)
}

/// The first WebRTC or WebTransport name in any file the dashboard could serve, as
/// (file, name). Every file is read, whatever its extension: a page can name any file as a script.
/// `Err` when the dashboard is too big to check (`TOO_BIG`).
pub fn webrtc_use(workspace: &Path, id: &str) -> Result<Option<(String, &'static str)>, String> {
    let files = files_of(&workspace.join("dashboards").join(id)).ok_or(TOO_BIG)?;
    for (rel, path) in files {
        let Ok(bytes) = std::fs::read(&path) else { continue };
        for text in texts_of(&bytes) {
            if let Some(n) = WEBRTC.iter().find(|n| text.contains(**n)) {
                return Ok(Some((rel, n)));
            }
        }
    }
    Ok(None)
}

/// Dashboards Govbot itself ships and reviews, by id and the SHA-256 of their files
/// (`folder_digest`). Matched by content, not by id: anyone can name a folder after a built-in.
/// None yet; For You and Explore are the app's own tabs, not dashboards.
const BUILT_IN: &[(&str, &str)] = &[];

/// Q55 (decision pending with Sartaj): on an engine where a preconnect could still reach the
/// network past the CSP, untrusted dashboards (registry or Claude-built) get no districts, issues
/// or other place-telling data (`settings_withheld`). On until he answers and the Mac is proven
/// (chief-of-staff, 2026-12-14); it changes nothing on a cleared engine.
pub const WITHHOLD_SETTINGS_FROM_UNTRUSTED: bool = true;

/// Whether WKWebView behind the dead proxy has passed the frame check on a real Mac
/// (`dash-frame-mac` in desktop-release.yml, or `tests/dash_ipc_dns.sh` on Sartaj's Mac). This one
/// line both counts the Mac as cleared and makes that CI job fail the build instead of warning:
/// the job reads it from this file. Proven by #561's run 49385329269 (macOS 26, 2026-12-14): on the
/// runner's address, with a listening proxy and with the dead one, nothing went direct and no
/// dashboard name was looked up. Loopback is the exception: WKWebView sends 127.0.0.1 around its
/// proxy, so a dashboard's preconnect can still open a connection to this machine (DASHBOARDS.md).
pub const MAC_PROVEN: bool = true;

/// Engines where nothing we know of gets past the CSP. Linux: WebKitGTK's WebRTC off, the dead
/// proxy for preconnect, srcdoc children stopped; `tests/dash_ipc.rs` fails there if a
/// dashboard's preconnect arrives or a srcdoc child runs, and on 2026-12-14 tcpdump saw no lookup
/// of its dns-prefetch names. Windows: WebRTC removed in every frame by `FRAME_SCRIPT` (WebView2
/// has no switch; dash_ipc checks the frame and a srcdoc child), the dead proxy through
/// `webview2_args`, srcdoc children stopped; dash_ipc fails there the same way, and also unless a
/// dashboard's preconnect to a real host name reached its proxy as a `CONNECT`, and windows.yml
/// wraps it in a DNS capture that fails on a lookup of any of the dashboard's names. That is
/// proved on each CI build against the runner's Evergreen WebView2 (it is not pinned; a person's
/// updates itself). Add an engine once the same holds on it (Mac needs a WKWebView proxy, macOS
/// 14 and up).
///
/// Linux and the Mac count only once the proxy has actually been set (`proxy_set`): a webview
/// without a data manager, macOS 13 or older (no WKWebView proxy), or any failure leaves the
/// engine uncleared rather than silently open. Windows counts only when nothing outside the app
/// can replace its WebView2 switches, runtime or channel ([`webview2_overrides`]) and the runtime
/// is at least the one CI proved ([`WEBVIEW2_PROVEN`]).
pub fn engine_cleared() -> bool {
    let proxied = proxy_set();
    (cfg!(target_os = "linux") && proxied) || (cfg!(windows) && webview2_overridden().is_empty()) || (cfg!(target_os = "macos") && MAC_PROVEN && proxied)
}

/// Whether the dead proxy is in place: Linux once `engine_switches` set it on the webview, the
/// Mac once `engine_guard` set it on the data store before any window existed.
pub fn proxy_set() -> bool {
    PROXY_SET.load(std::sync::atomic::Ordering::SeqCst)
}

/// The oldest WebView2 runtime the Windows frame check (`windows.yml`, `tests/dash_ipc_dns.ps1`)
/// has passed on: the runner's Evergreen runtime on 2026-12-14 (#561, run 49364784333). An older
/// one isn't counted as cleared. Raise it, never lower it, when a check passes on a newer one only.
pub const WEBVIEW2_PROVEN: &str = "158.0.4370.61";

/// Whether a WebView2 version (`158.0.4370.61`, as WebView2 reports it) is at least
/// [`WEBVIEW2_PROVEN`]. Unknown or unreadable is not, and neither is a preview channel's (WebView2
/// adds its name, `160.0.1.0 canary`): CI proves only the stable Evergreen runtime.
pub fn webview2_new_enough(version: Option<&str>) -> bool {
    let parts = |v: &str| -> Option<Vec<u32>> { v.split('.').map(|n| n.parse().ok()).collect() };
    match (version.and_then(parts), parts(WEBVIEW2_PROVEN)) {
        (Some(v), Some(min)) if v.len() == min.len() => v >= min,
        _ => false,
    }
}

/// The WebView2 runtime's version, as it reports it; None off Windows or when it can't be read.
pub fn webview2_version() -> Option<String> {
    #[cfg(windows)]
    {
        wry::webview_version().ok()
    }
    #[cfg(not(windows))]
    None
}

/// What, outside the app, replaces the WebView2 switches that hold the dead proxy, the runtime they
/// were tested on, or the channel it comes from: an environment variable that is set at all (an
/// empty value too: WebView2 reads it) or a WebView2 policy (HKLM or HKCU
/// `SOFTWARE\Policies\Microsoft\Edge\WebView2\<name>`, any value). The switches themselves
/// held against the browser-arguments variable and the per-user policy on the CI runner (#561,
/// runs 49398349666 and 49404664337); they are counted anyway until each is shown to hold.
pub fn webview2_overrides(env: &dyn Fn(&str) -> bool, policy: &dyn Fn(&str) -> bool) -> Vec<&'static str> {
    const ENV: [&str; 5] = [
        "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
        "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER",
        "WEBVIEW2_RELEASE_CHANNEL_PREFERENCE",
        "WEBVIEW2_CHANNEL_SEARCH_KIND",
        "WEBVIEW2_RELEASE_CHANNELS",
    ];
    const POLICY: [&str; 5] = ["AdditionalBrowserArguments", "BrowserExecutableFolder", "ReleaseChannelPreference", "ChannelSearchKind", "ReleaseChannels"];
    ENV.into_iter().filter(|v| env(v)).chain(POLICY.into_iter().filter(|p| policy(p))).collect()
}

/// This computer's [`webview2_overrides`], and a runtime older than [`WEBVIEW2_PROVEN`], read once
/// (WebView2 reads them once too, when the window's browser starts). Empty off Windows.
pub fn webview2_overridden() -> &'static [&'static str] {
    static FOUND: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    FOUND.get_or_init(|| {
        #[cfg(windows)]
        {
            let env = |v: &str| std::env::var_os(v).is_some();
            let policy = |name: &str| {
                [windows_registry::LOCAL_MACHINE, windows_registry::CURRENT_USER].iter().any(|root| {
                    root.open(format!("SOFTWARE\\Policies\\Microsoft\\Edge\\WebView2\\{name}"))
                        .is_ok_and(|key| key.values().is_ok_and(|mut values| values.next().is_some()))
                })
            };
            let mut found = webview2_overrides(&env, &policy);
            let version = webview2_version();
            if !webview2_new_enough(version.as_deref()) {
                eprintln!("govbot: WebView2 {} is older than {WEBVIEW2_PROVEN}, the one the dashboard check passed on", version.as_deref().unwrap_or("(version unknown)"));
                found.push("WebView2 older than the proven one");
            }
            if !found.is_empty() {
                eprintln!("govbot: WebView2 settings from outside the app ({}): dashboards' network is not counted as fenced", found.join(", "));
            }
            found
        }
        #[cfg(not(windows))]
        Vec::new()
    })
}

static PROXY_SET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether `engine_switches` has finished on every webview. The settings are applied on the main
/// thread after the windows already exist (and may already be loading), so until then the
/// dashboard scheme holds its answers ([`respond_when_switched`]): no dashboard reaches the
/// engine before its switches and proxy are in place, on every platform.
///
/// Set once, at startup, and never reset: it covers the windows that exist when `setup` runs
/// (today only the main window). A webview made later would get no switches and no proxy while
/// the scheme still answers it. Before adding one, run `engine_switches_through` on it and hold
/// the scheme for it too.
static SWITCHED: (std::sync::Mutex<bool>, std::sync::Condvar) = (std::sync::Mutex::new(false), std::sync::Condvar::new());

fn mark_switched() {
    *SWITCHED.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
    SWITCHED.1.notify_all();
}

fn wait_switched(limit: std::time::Duration) -> bool {
    let guard = SWITCHED.0.lock().unwrap_or_else(|e| e.into_inner());
    let (done, _) = SWITCHED.1.wait_timeout_while(guard, limit, |done| !*done).unwrap_or_else(|e| e.into_inner());
    *done
}

/// [`respond`] once the engine switches are in place; refused (503) if they never are, so a
/// webview whose settings failed to apply shows no dashboard rather than one past the proxy.
pub fn respond_when_switched(workspace: &Path, req: &Request<Vec<u8>>, windows: bool) -> Response<Vec<u8>> {
    if !wait_switched(std::time::Duration::from_secs(10)) {
        eprintln!("dashboard not served: the engine switches never finished");
        return reply(StatusCode::SERVICE_UNAVAILABLE, "default-src 'none'", "text/plain; charset=utf-8", Vec::new());
    }
    respond(workspace, req, windows)
}

/// The plugin that puts the Mac's webviews behind `proxy` before any page exists: Tauri sets up
/// plugins before it creates the config's windows, and wry gives every window the default
/// `WKWebsiteDataStore` (no incognito, no data store id in our config). Nothing on other systems:
/// Linux sets its proxy per webview (`engine_switches`), Windows in the window's browser args.
pub fn engine_guard(proxy: String, dev: bool) -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri::plugin::Builder::new("dash-engine")
        .setup(move |_app, _api| {
            #[cfg(target_os = "macos")]
            match mac::set_default_store_proxy(&proxy, net_direct(dev)) {
                Ok(()) => PROXY_SET.store(true, std::sync::atomic::Ordering::SeqCst),
                Err(e) => eprintln!("dashboard proxy not set: {e}"),
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (&proxy, dev);
            Ok(())
        })
        .build()
}

/// SHA-256 over every file's path and bytes, in path order.
pub fn folder_digest(root: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for (rel, path) in files_of(root)? {
        let bytes = std::fs::read(&path).ok()?;
        h.update((rel.len() as u64).to_le_bytes());
        h.update(rel.as_bytes());
        h.update((bytes.len() as u64).to_le_bytes());
        h.update(&bytes);
    }
    Some(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn is_built_in(workspace: &Path, id: &str, built_in: &[(&str, &str)]) -> bool {
    built_in.iter().any(|(b, digest)| *b == id && folder_digest(&workspace.join("dashboards").join(id)).as_deref() == Some(*digest))
}

/// Whether the host keeps districts and issues from this dashboard (Q55 option 1).
fn withhold_settings(built_in: bool, switch_on: bool, engine_cleared: bool) -> bool {
    switch_on && !built_in && !engine_cleared
}

/// Where the webview's own network traffic goes on Linux: nowhere (nothing listens on the discard
/// port, so a connection is refused at once). The app's page reaches only `NET_DIRECT` itself;
/// everything else the engine opens on its own, a dashboard's `<link rel=preconnect>` or
/// `dns-prefetch` above all, which no CSP covers, goes here, and the engine doesn't look the name
/// up itself.
pub const DEAD_PROXY: &str = "http://127.0.0.1:9";
/// The only hosts the app's page fetches directly (its window CSP's `connect-src`), and the dev
/// server.
const NET_DIRECT: [&str; 2] = ["api.github.com", "localhost"];

/// The hosts that skip the dead proxy: `api.github.com` always, `localhost` only when the app loads
/// from `tauri dev`'s server (`tauri::is_dev()`). A release build sends a dashboard's preconnect to
/// `localhost` to the proxy too (the Mac's WKWebView still sends loopback around it: DASHBOARDS.md).
pub fn net_direct(dev: bool) -> &'static [&'static str] {
    if dev { &NET_DIRECT } else { &NET_DIRECT[..1] }
}

/// WebView2's switches for a proxy (Windows), as `additionalBrowserArgs` (WebView2 reads them once,
/// when the window's browser starts, so they live in the window's config: the main window's in
/// `tauri.windows.conf.json`, tested to be `webview2_args(DEAD_PROXY, false)`). Only
/// `api.github.com` goes direct: the app's page and `govbot-dash.localhost` are answered inside the
/// webview before any proxy (Windows CI: the window and dashboard frames load). Chromium skips a
/// proxy for loopback addresses on its own; `<-loopback>` turns that off, so a dashboard's
/// preconnect to 127.0.0.1 or `localhost` goes to the proxy too. `dev` adds `localhost` for
/// `tauri dev`'s server (`tauri.windows-dev.conf.json`). The first switch is wry's default,
/// which setting any switches replaces.
pub fn webview2_args(proxy: &str, dev: bool) -> String {
    let direct = net_direct(dev).join(";");
    format!("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --proxy-server={proxy} --proxy-bypass-list={direct};<-loopback>")
}

/// The engine switches each platform offers, set on every webview: on Linux WebKitGTK's WebRTC and
/// media-capture settings off (set explicitly: WebKitGTK defaults to off and wry never sets it),
/// and the webview's network through `DEAD_PROXY` but for `NET_DIRECT`. On Windows the same proxy
/// is set in the window's config ([`webview2_args`], `localhost` only in `tauri dev`); on macOS 14
/// and up on WKWebView's data store (`mac::set_proxy`). WKWebView and WebView2
/// have no public WebRTC switch; there `FRAME_SCRIPT` and `webrtc_use` stand in (security notes).
pub fn engine_switches(app: &tauri::App) {
    engine_switches_through(app, DEAD_PROXY, tauri::is_dev());
}

/// `engine_switches` with another proxy: `tests/dash_ipc.rs` passes a listener, to see what the
/// engine sends there.
pub fn engine_switches_through(app: &tauri::App, proxy: &str, dev: bool) {
    // Each webview's settings run later, on the main thread; the last one to finish opens the
    // dashboard scheme. A webview whose closure never runs keeps it closed.
    let windows = tauri::Manager::webview_windows(app);
    let left = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(windows.len()));
    let finished = move |left: &std::sync::atomic::AtomicUsize| {
        if left.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) == 1 {
            mark_switched();
        }
    };
    if cfg!(not(any(target_os = "linux", target_os = "macos"))) || windows.is_empty() {
        // Windows: the switches are the window's launch arguments, in place before it loaded. Read
        // what could replace them, and the runtime's version, now, as WebView2 does at its start.
        let _ = webview2_overridden();
        mark_switched();
    }
    #[cfg(target_os = "linux")]
    for w in windows.values() {
        let proxy = proxy.to_string();
        let left = left.clone();
        let _ = w.with_webview(move |wv| {
            use webkit2gtk::{NetworkProxyMode, NetworkProxySettings, SettingsExt, WebViewExt, WebsiteDataManagerExt};
            let wv = wv.inner();
            if let Some(s) = wv.settings() {
                s.set_enable_webrtc(false);
                s.set_enable_media_stream(false);
                // `<a ping>` posts on a click; through the proxy anyway, but off.
                s.set_enable_hyperlink_auditing(false);
                // Does nothing on WebKitGTK 2.52 (measured: a srcdoc child's dns-prefetch still went
                // out until FRAME_SCRIPT stopped srcdoc documents); kept for older WebKitGTK.
                #[allow(deprecated)]
                s.set_enable_dns_prefetching(false);
            }
            if let Some(data) = wv.website_data_manager() {
                let mut p = NetworkProxySettings::new(Some(&proxy), net_direct(dev));
                data.set_network_proxy_settings(NetworkProxyMode::Custom, Some(&mut p));
                PROXY_SET.store(true, std::sync::atomic::Ordering::SeqCst);
            } else {
                eprintln!("dashboard proxy not set: the webview has no data manager");
            }
            finished(&left);
        });
    }
    // The Mac's proxy is set before the windows exist (`engine_guard`); here only a check that each
    // webview really uses that store.
    #[cfg(target_os = "macos")]
    for w in windows.values() {
        let left = left.clone();
        let _ = w.with_webview(move |wv| {
            if !mac::uses_default_store(wv.inner()) {
                PROXY_SET.store(false, std::sync::atomic::Ordering::SeqCst);
                eprintln!("dashboard proxy not in place: a webview has its own data store");
            }
            // WKWebView looks up a dashboard's `<link rel=dns-prefetch>` name itself, past the
            // proxy and despite `X-DNS-Prefetch-Control: off` (macOS CI, 2026-12-14). Its only
            // switch is WebKit's private DNS-prefetching preference.
            if !mac::dns_prefetch_off(wv.inner()) {
                // Without it a dashboard's dns-prefetch name is looked up past the proxy, so the
                // Mac isn't behind it after all.
                PROXY_SET.store(false, std::sync::atomic::Ordering::SeqCst);
                eprintln!("dashboard DNS prefetch not turned off: this WebKit has no switch for it");
            }
            finished(&left);
        });
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (proxy, dev);
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let _ = (left, finished);
}

/// "http://host:port" as (host, port).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn host_port(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("http://")?.trim_end_matches('/');
    let (host, port) = rest.rsplit_once(':')?;
    (!host.is_empty() && port.parse::<u16>().is_ok()).then_some((host, port))
}

/// WKWebView's proxy: `WKWebsiteDataStore.proxyConfigurations` (macOS 14 and up), an HTTP CONNECT
/// proxy from Network.framework with `NET_DIRECT` excluded. wry's own `mac-proxy` sets the same
/// property but can't exclude domains, so it isn't used. The Network.framework calls are looked
/// up at run time, not linked: they are macOS 14 symbols, and a strong link would stop the app
/// launching on macOS 13 and older, where this just reports no proxy (the Mac stays uncleared).
#[cfg(target_os = "macos")]
mod mac {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send, sel};
    use std::ffi::{CStr, CString, c_char, c_int, c_void};

    unsafe extern "C" {
        fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    const RTLD_LAZY: c_int = 0x1;

    type EndpointCreateHost = unsafe extern "C" fn(*const c_char, *const c_char) -> *mut c_void;
    type ProxyCreateHttpConnect = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
    type ProxyAddExcluded = unsafe extern "C" fn(*mut c_void, *const c_char);
    type ProxySetFailover = unsafe extern "C" fn(*mut c_void, bool);

    struct Network {
        endpoint: EndpointCreateHost,
        proxy: ProxyCreateHttpConnect,
        exclude: ProxyAddExcluded,
        failover: ProxySetFailover,
    }

    fn network() -> Option<Network> {
        // SAFETY: dlopen/dlsym from libSystem; each symbol is cast to its documented C signature.
        unsafe {
            let h = dlopen(c"/System/Library/Frameworks/Network.framework/Network".as_ptr(), RTLD_LAZY);
            if h.is_null() {
                return None;
            }
            let sym = |n: &CStr| Some(dlsym(h, n.as_ptr())).filter(|p| !p.is_null());
            Some(Network {
                endpoint: std::mem::transmute::<*mut c_void, EndpointCreateHost>(sym(c"nw_endpoint_create_host")?),
                proxy: std::mem::transmute::<*mut c_void, ProxyCreateHttpConnect>(sym(c"nw_proxy_config_create_http_connect")?),
                exclude: std::mem::transmute::<*mut c_void, ProxyAddExcluded>(sym(c"nw_proxy_config_add_excluded_domain")?),
                failover: std::mem::transmute::<*mut c_void, ProxySetFailover>(sym(c"nw_proxy_config_set_failover_allowed")?),
            })
        }
    }

    fn default_store() -> *mut AnyObject {
        // SAFETY: a class method on WebKit's WKWebsiteDataStore (linked by wry), main thread.
        unsafe { msg_send![class!(WKWebsiteDataStore), defaultDataStore] }
    }

    /// Turns off WebKit's DNS prefetching for this WKWebView (`-[WKPreferences
    /// _setDNSPrefetchingEnabled:]`, private: WKWebView has no public switch). False when this
    /// WebKit has no such preference.
    pub fn dns_prefetch_off(webview: *mut c_void) -> bool {
        // SAFETY: `webview` is the live WKWebView wry hands `with_webview`, on the main thread; the
        // private selector is called only if the preferences object answers to it.
        unsafe {
            let config: *mut AnyObject = msg_send![webview as *mut AnyObject, configuration];
            let prefs: *mut AnyObject = msg_send![config, preferences];
            if prefs.is_null() {
                return false;
            }
            let can: bool = msg_send![prefs, respondsToSelector: sel!(_setDNSPrefetchingEnabled:)];
            if can {
                let _: () = msg_send![prefs, _setDNSPrefetchingEnabled: false];
            }
            let features = dns_prefetch_features_off(prefs);
            eprintln!("dashboard DNS prefetch: preference {}; WebKit features turned off: {features:?}", if can { "off" } else { "missing" });
            // The preference covers `X-DNS-Prefetch-Control`; a `<link rel=dns-prefetch>` is its
            // own WebKit feature (still looked up with the preference off, macOS CI 2026-12-14).
            can && !features.is_empty()
        }
    }

    /// WebKit's internal features whose key mentions DNS prefetch (`LinkDNSPrefetchEnabled` and
    /// any like it), turned off on `prefs`; their keys. Private API like the preference above:
    /// `+[WKPreferences _features]` and `-_setEnabled:forFeature:`, each used only if present.
    unsafe fn dns_prefetch_features_off(prefs: *mut AnyObject) -> Vec<String> {
        let mut off = Vec::new();
        // SAFETY: Objective-C calls on WKPreferences and its `_WKFeature` objects, each selector
        // checked with respondsToSelector first; strings read with UTF8String while alive.
        unsafe {
            let cls = class!(WKPreferences);
            let has_list: bool = msg_send![cls, respondsToSelector: sel!(_features)];
            let can_set: bool = msg_send![prefs, respondsToSelector: sel!(_setEnabled:forFeature:)];
            if !has_list || !can_set {
                return off;
            }
            let list: *mut AnyObject = msg_send![cls, _features];
            if list.is_null() {
                return off;
            }
            let n: usize = msg_send![list, count];
            for i in 0..n {
                let f: *mut AnyObject = msg_send![list, objectAtIndex: i];
                let has_key: bool = msg_send![f, respondsToSelector: sel!(key)];
                if !has_key {
                    continue;
                }
                let key: *mut AnyObject = msg_send![f, key];
                if key.is_null() {
                    continue;
                }
                let utf8: *const c_char = msg_send![key, UTF8String];
                if utf8.is_null() {
                    continue;
                }
                let key = CStr::from_ptr(utf8).to_string_lossy().into_owned();
                if key.to_ascii_lowercase().contains("dnsprefetch") {
                    let _: () = msg_send![prefs, _setEnabled: false, forFeature: f];
                    off.push(key);
                }
            }
        }
        off
    }

    /// Whether this WKWebView uses the default data store (the one `engine_guard` set).
    pub fn uses_default_store(webview: *mut c_void) -> bool {
        // SAFETY: `webview` is the live WKWebView wry hands `with_webview`, on the main thread.
        unsafe {
            let config: *mut AnyObject = msg_send![webview as *mut AnyObject, configuration];
            let store: *mut AnyObject = msg_send![config, websiteDataStore];
            std::ptr::eq(store, default_store())
        }
    }

    pub fn set_default_store_proxy(proxy: &str, direct: &[&str]) -> Result<(), String> {
        let (host, port) = super::host_port(proxy).ok_or("not an http://host:port proxy")?;
        let (host, port) = (CString::new(host).map_err(|e| e.to_string())?, CString::new(port).map_err(|e| e.to_string())?);
        let direct: Vec<CString> = direct.iter().map(|d| CString::new(*d).unwrap_or_default()).collect();
        let nw = network().ok_or("this macOS has no Network.framework proxy (macOS 14 and up)")?;
        // SAFETY: main thread (Tauri sets up plugins there); every selector is checked or exists on
        // every macOS Tauri supports; the Network calls have their C signatures.
        unsafe {
            let store = default_store();
            if store.is_null() {
                return Err("no default data store".into());
            }
            let can: bool = msg_send![store, respondsToSelector: sel!(setProxyConfigurations:)];
            if !can {
                return Err("this macOS has no WKWebView proxy (macOS 14 and up)".into());
            }
            let endpoint = (nw.endpoint)(host.as_ptr(), port.as_ptr());
            let config = (nw.proxy)(endpoint, std::ptr::null_mut());
            if config.is_null() {
                return Err("Network.framework made no proxy".into());
            }
            for d in &direct {
                (nw.exclude)(config, d.as_ptr());
            }
            // Network.framework's default is to go direct when the proxy can't be reached, and
            // this proxy is never reachable: without this every connection would go straight out.
            (nw.failover)(config, false);
            let list: *mut AnyObject = msg_send![class!(NSArray), arrayWithObject: config as *mut AnyObject];
            let _: () = msg_send![store, setProxyConfigurations: list];
        }
        Ok(())
    }
}

/// The biggest `dashboard.json` the host reads. The folder is untrusted, whatever listed it.
pub(crate) const MAX_MANIFEST: u64 = 64 * 1024;
/// The name and id rules every reader holds a manifest to (this one, the tab bar's listing in
/// `dashboards.rs`, and `schemas/govbot.dashboard.schema.json` for `dash check`), so a dashboard
/// the tab bar refuses can't be opened here either.
pub(crate) const MAX_NAME: usize = 40;
pub(crate) const RESERVED: [&str; 2] = ["for-you", "explore"];
/// The built-in tabs' names; a dashboard's name may not look like one (`is_built_in_name`).
pub(crate) const BUILT_IN_NAMES: [&str; 4] = ["For You", "Explore", "Settings", "Add"];

/// The one fold table (apps/desktop/dashboards/name-fold.json, made by scripts/gen_name_fold.py;
/// the Add panel, the MCP server and the registry builder read the same table): look-alike letters
/// and digits, and the ranges that are dropped (spaces, punctuation, marks, invisible characters).
struct Fold {
    twins: std::collections::HashMap<char, String>,
    ignore: Vec<(u32, u32)>,
}

fn fold() -> &'static Fold {
    static FOLD: std::sync::OnceLock<Fold> = std::sync::OnceLock::new();
    FOLD.get_or_init(|| {
        let v: serde_json::Value = serde_json::from_str(include_str!("../../dashboards/name-fold.json")).unwrap_or_default();
        let twins = v["twins"].as_str().unwrap_or("").split(' ').filter_map(|p| { let mut c = p.chars(); Some((c.next()?, c.collect::<String>())) }).collect();
        let ignore = v["ignore"].as_array().map(|a| a.iter().filter_map(|r| Some((r[0].as_u64()? as u32, r[1].as_u64()? as u32))).collect()).unwrap_or_default();
        Fold { twins, ignore }
    })
}

/// What a name looks like at a glance: each character looked up in the twins table (look-alike
/// letters, accented, styled and letter-like forms, i/I/l/1/| as one), an ASCII capital lower-cased,
/// and the ignored ranges (default-ignorable and invisible characters, spaces, punctuation, symbols,
/// marks) dropped. Only the table and its
/// ranges decide, never this language's idea of a letter or a mark, so the + panel, the MCP server and
/// the registry builder, which read the same table, can't disagree. The built-in-tab rule compares
/// this. Not exhaustive; the tab bar marking dashboard tabs is the real answer to a name that passes
/// for Govbot's.
pub(crate) fn name_key(name: &str) -> String {
    let f = fold();
    let mut out = String::new();
    for c in name.chars() {
        // a twin is one or more ASCII letters, digits or `+` (a compatibility form such as U+2113 or a roman numeral)
        match f.twins.get(&c) {
            Some(t) => out.push_str(t),
            None if !f.ignore.iter().any(|(lo, hi)| (*lo..=*hi).contains(&(c as u32))) => out.push(c.to_ascii_lowercase()),
            None => {}
        }
    }
    out
}

/// True when `name` looks like a built-in tab's name (a name made only of `+` is the Add tab's).
pub(crate) fn is_built_in_name(name: &str) -> bool {
    let k = name_key(name);
    BUILT_IN_NAMES.iter().any(|b| name_key(b) == k) || (!k.is_empty() && k.chars().all(|c| c == '+'))
}

/// Why a cleaned name (see [`clean_text`]) can't be a tab's, or None. The one name rule: the tab
/// bar's listing, this host, Build with Claude Code and the registry use it; the MCP server's
/// `nameProblem` and the dashboard schema hold the same.
pub(crate) fn name_problem(name: &str) -> Option<String> {
    if name.is_empty() {
        Some("the name is missing".into())
    } else if name.chars().count() > MAX_NAME {
        Some(format!("the name is longer than {MAX_NAME} characters"))
    } else if is_built_in_name(name) {
        Some(format!("{name:?} is the name of a built-in tab"))
    } else {
        None
    }
}

/// What the host needs from `dashboard.json`, checked: the id is the folder's, the entry is a page
/// inside it, catalog ids follow the registry's rule, `listens` keeps only the two settings, and
/// the name is short. Read here rather than from the tab list, so the host trusts no other reader.
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub entry: String,
    pub catalogs: Vec<ManifestCatalog>,
    pub listens: Vec<String>,
    /// `built-in` (Govbot's own, by content) or `untrusted` (registry or Claude-built).
    pub trust: &'static str,
    /// The host sends this dashboard no settings (`withhold_settings`): `listens` is honoured as
    /// empty, and the host says so.
    pub settings_withheld: bool,
}

#[derive(Debug, PartialEq, serde::Serialize)]
pub struct ManifestCatalog {
    pub id: String,
    pub required: bool,
}

/// A text field, trimmed, without control or bidi-formatting characters.
pub(crate) fn clean(v: &serde_json::Value, key: &str) -> String {
    clean_text(v.get(key).and_then(|x| x.as_str()).unwrap_or_default())
}

/// Text, trimmed, without control or bidi-formatting characters.
pub(crate) fn clean_text(t: &str) -> String {
    // Control and format (Cf) characters: bidi marks, zero-width ones, invisible operators.
    let t: String = t
        .chars()
        .filter(|c| !c.is_control() && !matches!(*c as u32, 0xAD | 0x600..=0x605 | 0x61C | 0x6DD | 0x70F | 0x115F | 0x1160 | 0x180E | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0x3164 | 0xFEFF | 0xFFA0 | 0xFFF9..=0xFFFB | 0x110BD | 0x1D173..=0x1D17A | 0xE0001 | 0xE0020..=0xE007F))
        .collect();
    t.trim().to_string()
}

pub fn read_manifest(workspace: &Path, id: &str) -> Result<Manifest, String> {
    let v = manifest_json(workspace, id)?;
    read_manifest_from(workspace, id, &v)
}

/// A dashboard's `dashboard.json` as JSON, read the one safe way: neither the folder nor the
/// file a link, at most `MAX_MANIFEST` bytes, and naming exactly its folder's id. Every reader of
/// a manifest (the host, the catalog layer) goes through this.
pub fn manifest_json(workspace: &Path, id: &str) -> Result<serde_json::Value, String> {
    use std::io::Read;
    if !valid_id(id) {
        return Err(format!("{id:?} isn't a dashboard id"));
    }
    if RESERVED.contains(&id) {
        return Err(format!("{id:?} is a reserved name"));
    }
    // Neither the folder nor dashboard.json may be a link (as in the tab bar's listing); resolve()
    // then checks the folder sits in dashboards/.
    let dir = workspace.join("dashboards").join(id);
    let file = dir.join("dashboard.json");
    let plain_dir = std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir());
    let meta = std::fs::symlink_metadata(&file).map_err(|_| format!("{id} has no readable dashboard.json"))?;
    if !plain_dir || !meta.is_file() {
        return Err(format!("{id}/dashboard.json must be a plain file in a plain folder"));
    }
    let path = resolve(workspace, id, &["dashboard.json".to_string()]).map_err(|e| format!("{id}/dashboard.json: {e:?}"))?;
    let mut text = String::new();
    std::fs::File::open(&path)
        .and_then(|f| f.take(MAX_MANIFEST + 1).read_to_string(&mut text))
        .map_err(|_| format!("{id}/dashboard.json isn't readable text"))?;
    if text.len() as u64 > MAX_MANIFEST {
        return Err(format!("{id}/dashboard.json is bigger than {MAX_MANIFEST} bytes"));
    }
    let v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{FEFF}')).map_err(|e| format!("{id}/dashboard.json: {e}"))?;
    // Not trimmed or cleaned: the id must be exactly the folder name.
    if v.get("id").and_then(|x| x.as_str()) != Some(id) {
        return Err(format!("{id}/dashboard.json names another id"));
    }
    Ok(v)
}

/// Whether the host keeps the person's settings, and everything that tells where they live,
/// from this dashboard (Q55 option 1; see `withhold_settings`). The folder digest is taken only
/// when the switch is on and the engine isn't cleared.
pub fn settings_withheld(workspace: &Path, id: &str) -> bool {
    WITHHOLD_SETTINGS_FROM_UNTRUSTED && !engine_cleared() && !is_built_in(workspace, id, BUILT_IN)
}

fn read_manifest_from(workspace: &Path, id: &str, v: &serde_json::Value) -> Result<Manifest, String> {
    let v = v.clone();
    let name = clean(&v, "name");
    if let Some(why) = name_problem(&name) {
        return Err(format!("{id}/dashboard.json: {why}"));
    }
    let entry = match v.get("entry").and_then(|x| x.as_str()).unwrap_or_default() {
        "" => "index.html".to_string(),
        e => e.to_string(),
    };
    if !entry.split('/').all(plain) || !is_page(&entry) {
        return Err(format!("{id}/dashboard.json: entry {entry:?} isn't a page inside the folder"));
    }
    let mut catalogs = Vec::new();
    for c in v.get("catalogs").and_then(|x| x.as_array()).map(Vec::as_slice).unwrap_or_default().iter().take(50) {
        let cid = c.get("id").and_then(|x| x.as_str()).unwrap_or_default();
        if !valid_id(cid) {
            return Err(format!("{id}/dashboard.json: catalog {cid:?} isn't a catalog id"));
        }
        catalogs.push(ManifestCatalog { id: cid.to_string(), required: c.get("required").and_then(|x| x.as_bool()).unwrap_or(false) });
    }
    let listens = ["location", "issues"]
        .into_iter()
        .filter(|l| v.get("listens").and_then(|x| x.as_array()).is_some_and(|a| a.iter().any(|x| x.as_str() == Some(l))))
        .map(String::from)
        .collect();
    let built_in = is_built_in(workspace, id, BUILT_IN);
    let settings_withheld = withhold_settings(built_in, WITHHOLD_SETTINGS_FROM_UNTRUSTED, engine_cleared());
    Ok(Manifest { id: id.to_string(), name, entry, catalogs, listens, trust: if built_in { "built-in" } else { "untrusted" }, settings_withheld })
}

/// The host's own read of a dashboard's manifest (see `read_manifest`).
#[tauri::command]
pub fn dashboard_manifest(id: String) -> Result<Manifest, String> {
    read_manifest(&crate::workspace(), &id)
}

/// The host's frame URL for a dashboard's entry page (see `frame_url`). Async and on a blocking
/// thread: it reads the whole dashboard first, which must never hold up the window.
#[tauri::command]
pub async fn dashboard_frame_url(id: String, entry: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || frame_url(&crate::workspace(), &id, &entry, cfg!(windows))).await.map_err(|e| format!("checking the dashboard: {e}"))?
}

/// The Tauri plugin that holds every webview to `allow_navigation`. A refusal is logged by scheme
/// and host only: a dashboard could have put the person's settings in the rest of the URL.
pub fn navigation_guard() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri::plugin::Builder::new("dash-navigation")
        .on_navigation(|_webview, url| {
            let ok = allow_navigation(url, cfg!(windows));
            if !ok {
                eprintln!("navigation refused: {}://{}", url.scheme(), url.host_str().unwrap_or(""));
            }
            ok
        })
        .build()
}

/// One response. `Access-Control-Allow-Origin: *` because the frame's origin is opaque and
/// WebKit fetches `<script type="module">` in CORS mode: without it a module never runs. It lets
/// no one else read a dashboard: the scheme exists only inside this app's webview, and every
/// dashboard page's CSP has `connect-src 'none'` and names only its own dashboard.
fn reply(status: StatusCode, csp: &str, kind: &str, body: Vec<u8>) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header("Content-Type", kind)
        .header("Content-Security-Policy", csp)
        .header("X-Content-Type-Options", "nosniff")
        .header("X-DNS-Prefetch-Control", "off")
        .header("Access-Control-Allow-Origin", "*")
        .header("Cache-Control", "no-store")
        .body(body)
        .expect("static headers are valid")
}

/// Answer one `govbot-dash` request from `<workspace>/dashboards/`.
pub fn respond(workspace: &Path, req: &Request<Vec<u8>>, windows: bool) -> Response<Vec<u8>> {
    // A refusal still carries a CSP: this dashboard's if the URL named one, else one that
    // allows nothing.
    let (id, parts) = match target(req.uri(), windows) {
        Ok(t) => t,
        Err(e) => return reply(e.status(), "default-src 'none'", "text/plain; charset=utf-8", Vec::new()),
    };
    let refuse = |e: Refused| reply(e.status(), ASSET_CSP, "text/plain; charset=utf-8", Vec::new());
    let head = req.method() == Method::HEAD;
    if req.method() != Method::GET && !head {
        return refuse(Refused::Method);
    }
    if let Some(r) = req.headers().get("Referer").and_then(|v| v.to_str().ok())
        && let Some(from) = referer_id(r, windows)
        && from != id
    {
        return refuse(Refused::OtherDashboard);
    }
    let path = match resolve(workspace, &id, &parts) {
        Ok(p) => p,
        Err(e) => return refuse(e),
    };
    // A page loads only with the token the host asked for, once: no navigating the frame.
    if is_page(parts.last().map(String::as_str).unwrap_or_default()) && !take_token(req.uri().query(), &id, &parts.join("/")) {
        return refuse(Refused::NoToken);
    }
    let name = parts.last().map(String::as_str).unwrap_or_default();
    let csp = if is_page(name) { csp(&id, windows) } else { ASSET_CSP.to_string() };
    match std::fs::read(&path) {
        Ok(body) => {
            reply(StatusCode::OK, &csp, mime(name), if head { Vec::new() } else { body })
        }
        Err(_) => refuse(Refused::NotFound),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("govbot-dash-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("dashboards")).unwrap();
        d
    }

    fn put(ws: &Path, rel: &str, body: &str) {
        let p = ws.join("dashboards").join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    fn get(ws: &Path, url: &str, windows: bool) -> Response<Vec<u8>> {
        respond(ws, &Request::builder().uri(url).body(Vec::new()).unwrap(), windows)
    }

    /// The frame's first load, as the host does it: a URL with a fresh token, as Tauri hands it on.
    fn load(ws: &Path, id: &str, entry: &str, windows: bool) -> Response<Vec<u8>> {
        let url = frame_url(ws, id, entry, windows).unwrap();
        let url = if windows { url.replace("http://govbot-dash.localhost/", "govbot-dash://localhost/") } else { url };
        get(ws, &url, windows)
    }

    fn header<'a>(r: &'a Response<Vec<u8>>, name: &str) -> &'a str {
        r.headers().get(name).unwrap().to_str().unwrap()
    }

    #[test]
    fn serves_a_dashboards_own_files_with_its_csp_and_type() {
        let ws = tmp("serve");
        put(&ws, "housing/index.html", "<h1>hi</h1>");
        put(&ws, "housing/js/app.js", "1");
        let r = load(&ws, "housing", "index.html", false);
        assert_eq!(r.status(), 200);
        assert_eq!(r.body(), b"<h1>hi</h1>");
        assert_eq!(header(&r, "Content-Type"), "text/html; charset=utf-8");
        assert_eq!(header(&r, "X-Content-Type-Options"), "nosniff");
        let csp = header(&r, "Content-Security-Policy");
        assert!(csp.starts_with("default-src govbot-dash://housing;"), "{csp}");
        assert!(csp.contains("connect-src 'none'") && csp.contains("frame-src 'none'") && csp.contains("form-action 'none'"));
        assert!(!csp.contains("govbot-dash:;") && !csp.contains("govbot-dash: "), "never the whole scheme: {csp}");
        assert_eq!(header(&r, "X-DNS-Prefetch-Control"), "off");
        let r = get(&ws, "govbot-dash://housing/js/app.js", false);
        assert_eq!((r.status().as_u16(), header(&r, "Content-Type")), (200, "text/javascript; charset=utf-8"));
        // A module script is fetched in CORS mode from the frame's opaque origin.
        assert_eq!(header(&r, "Access-Control-Allow-Origin"), "*");
        // Anything but a page, opened on its own, can run and load nothing.
        assert_eq!(header(&r, "Content-Security-Policy"), ASSET_CSP);
        put(&ws, "housing/pic.svg", "<svg xmlns='http://www.w3.org/2000/svg'><script>1</script></svg>");
        assert_eq!(header(&get(&ws, "govbot-dash://housing/pic.svg", false), "Content-Security-Policy"), ASSET_CSP);
    }

    #[test]
    fn windows_form_puts_the_id_in_the_path() {
        let ws = tmp("win");
        put(&ws, "housing/index.html", "x");
        // What Tauri hands the handler for http://govbot-dash.localhost/housing/index.html.
        assert!(frame_url(&ws, "housing", "index.html", true).unwrap().starts_with("http://govbot-dash.localhost/housing/index.html?load="));
        let r = load(&ws, "housing", "index.html", true);
        assert_eq!(r.status(), 200);
        assert!(header(&r, "Content-Security-Policy").starts_with("default-src http://govbot-dash.localhost/housing/;"));
        // The Mac/Linux form is not served on Windows, nor the Windows form elsewhere.
        put(&ws, "housing/a.js", "x");
        assert_eq!(get(&ws, "govbot-dash://localhost/housing/a.js", true).status(), 200);
        assert_eq!(get(&ws, "govbot-dash://housing/a.js", true).status(), 400);
        assert_eq!(get(&ws, "govbot-dash://localhost/housing/a.js", false).status(), 404);
    }

    #[test]
    fn the_tab_name_rule_matches_the_shared_cases() {
        let cases: serde_json::Value = serde_json::from_str(include_str!("../../dashboards/name-rule-cases.json")).unwrap();
        for n in cases["refused"].as_array().unwrap() {
            let n = n.as_str().unwrap();
            assert!(is_built_in_name(n), "{n:?} should look like a built-in tab");
            assert!(name_problem(&clean_text(n)).is_some(), "{n:?} should be refused");
        }
        for n in cases["allowed"].as_array().unwrap() {
            let n = n.as_str().unwrap();
            assert!(!is_built_in_name(n), "{n:?} should be allowed");
            assert_eq!(name_problem(&clean_text(n)), None, "{n:?}");
        }
    }

    #[test]
    fn refuses_names_that_leave_or_hide() {
        let ws = tmp("names");
        put(&ws, "housing/index.html", "x");
        put(&ws, "housing/.secret", "x");
        put(&ws, "other/index.html", "x");
        std::fs::write(ws.join("outside.txt"), "x").unwrap();
        for url in [
            "govbot-dash://housing/../other/index.html",
            "govbot-dash://housing/%2e%2e/other/index.html",
            "govbot-dash://housing/..%2fother%2findex.html",
            "govbot-dash://housing/..%5c..%5coutside.txt",
            "govbot-dash://housing/sub%5cindex.html",
            "govbot-dash://housing/C:%2fWindows%2fwin.ini",
            "govbot-dash://housing/index.html:stream",
            "govbot-dash://housing/.secret",
            "govbot-dash://housing//index.html",
            "govbot-dash://housing/./index.html",
            "govbot-dash://housing/%00",
            "govbot-dash://housing/%zz",
            "govbot-dash://housing/%ff",
            "govbot-dash://housing/",
        ] {
            assert_eq!(get(&ws, url, false).status(), 400, "{url}");
        }
        for url in ["govbot-dash://Housing/index.html", "govbot-dash://-x/index.html", "govbot-dash://housing:80/index.html", "https://housing/index.html"] {
            assert_eq!(get(&ws, url, false).status(), 400, "{url}");
        }
        // A bad URL is answered with a CSP that allows nothing.
        assert_eq!(header(&get(&ws, "govbot-dash://housing/../x", false), "Content-Security-Policy"), "default-src 'none'");
        assert_eq!(get(&ws, "govbot-dash://housing/missing.html", false).status(), 404);
        assert_eq!(get(&ws, "govbot-dash://nobody/index.html", false).status(), 404);
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinks_out_of_the_folder() {
        use std::os::unix::fs::symlink;
        let ws = tmp("links");
        put(&ws, "housing/index.html", "x");
        put(&ws, "housing/inner/ok.js", "1");
        put(&ws, "other/secret.json", "{}");
        std::fs::write(ws.join("outside.txt"), "x").unwrap();
        let d = ws.join("dashboards");
        symlink(ws.join("outside.txt"), d.join("housing/out.txt")).unwrap();
        symlink(d.join("other"), d.join("housing/other")).unwrap();
        symlink(d.join("housing/inner/ok.js"), d.join("housing/alias.js")).unwrap();
        // The whole dashboard folder a link to somewhere else.
        std::fs::create_dir_all(ws.join("elsewhere")).unwrap();
        std::fs::write(ws.join("elsewhere/index.html"), "x").unwrap();
        symlink(ws.join("elsewhere"), d.join("linked")).unwrap();
        assert_eq!(get(&ws, "govbot-dash://housing/out.txt", false).status(), 403);
        assert_eq!(get(&ws, "govbot-dash://housing/other/secret.json", false).status(), 403);
        assert_eq!(get(&ws, "govbot-dash://linked/index.html", false).status(), 403);
        // (A page in a linked-away dashboard isn't even offered a token.)
        assert!(frame_url(&ws, "linked", "index.html", false).is_err());
        // A link that stays inside its own folder is just another name for the file.
        assert_eq!(get(&ws, "govbot-dash://housing/alias.js", false).status(), 200);
        // A folder is not a file.
        assert_eq!(get(&ws, "govbot-dash://housing/inner", false).status(), 404);
    }

    #[test]
    fn refuses_another_dashboards_page_as_referer_and_other_methods() {
        let ws = tmp("referer");
        put(&ws, "housing/data.js", "1");
        let req = |method: &str, referer: &str, url: &str, windows: bool| {
            let r = Request::builder().method(method).uri(url).header("Referer", referer).body(Vec::new()).unwrap();
            respond(&ws, &r, windows).status().as_u16()
        };
        assert_eq!(req("GET", "govbot-dash://other/index.html", "govbot-dash://housing/data.js", false), 403);
        assert_eq!(req("GET", "govbot-dash://housing/index.html", "govbot-dash://housing/data.js", false), 200);
        // The app's own page (which makes the frame) is not a dashboard.
        assert_eq!(req("GET", "tauri://localhost/", "govbot-dash://housing/data.js", false), 200);
        assert_eq!(req("GET", "http://govbot-dash.localhost/other/index.html", "govbot-dash://localhost/housing/data.js", true), 403);
        assert_eq!(req("GET", "http://tauri.localhost/", "govbot-dash://localhost/housing/data.js", true), 200);
        assert_eq!(req("POST", "", "govbot-dash://housing/data.js", false), 405);
        let r = respond(&ws, &Request::builder().method("HEAD").uri("govbot-dash://housing/data.js").body(Vec::new()).unwrap(), false);
        assert_eq!((r.status().as_u16(), r.body().len()), (200, 0));
    }

    #[test]
    fn a_page_loads_only_once_with_its_own_token() {
        let ws = tmp("tokens");
        put(&ws, "housing/index.html", "x");
        put(&ws, "housing/other.html", "x");
        put(&ws, "other/index.html", "x");
        let url = frame_url(&ws, "housing", "index.html", false).unwrap();
        let token = url.split("load=").nth(1).unwrap().to_string();
        // Without a token, with a made-up one, for another page or dashboard: refused.
        assert_eq!(get(&ws, "govbot-dash://housing/index.html", false).status(), 403);
        assert_eq!(get(&ws, "govbot-dash://housing/index.html?load=00ff", false).status(), 403);
        assert_eq!(get(&ws, &format!("govbot-dash://housing/other.html?load={token}"), false).status(), 403, "the token is for index.html");
        // That try used the token up: a token is good for one request, right or wrong.
        assert_eq!(get(&ws, &url, false).status(), 403);
        let url = frame_url(&ws, "housing", "index.html", false).unwrap();
        let token = url.split("load=").nth(1).unwrap().to_string();
        assert_eq!(get(&ws, &format!("govbot-dash://other/index.html?load={token}"), false).status(), 403, "not another dashboard's page");
        let url = frame_url(&ws, "housing", "index.html", false).unwrap();
        assert_eq!(get(&ws, &url, false).status(), 200);
        assert_eq!(get(&ws, &url, false).status(), 403, "a navigation back to the same URL gets nothing");
        // The host only gets tokens for real pages inside a dashboard.
        for (id, entry) in [("housing", "../other/index.html"), ("housing", "missing.html"), ("housing", "app.js"), ("Housing", "index.html"), ("housing", "/etc/x.html"), ("housing", "a\\b.html")] {
            assert!(frame_url(&ws, id, entry, false).is_err(), "{id} {entry}");
        }
        // Scripts, styles and images need no token.
        put(&ws, "housing/app.js", "1");
        assert_eq!(get(&ws, "govbot-dash://housing/app.js", false).status(), 200);
    }

    #[test]
    fn the_window_navigates_only_to_the_app_and_dashboards() {
        let mac = |u: &str| allow_navigation(&u.parse().unwrap(), false);
        let win = |u: &str| allow_navigation(&u.parse().unwrap(), true);
        for u in ["tauri://localhost/", "about:blank", "govbot-dash://housing/index.html?load=1"] {
            assert!(mac(u), "{u}");
        }
        for u in ["http://tauri.localhost/index.html", "about:blank", "http://govbot-dash.localhost/housing/index.html"] {
            assert!(win(u), "{u}");
        }
        // Off Windows the `.localhost` names are an outside web address, not the app.
        for u in ["http://govbot-dash.localhost/?d=il-12", "http://tauri.localhost/", "https://govbot-dash.localhost/x"] {
            assert!(!mac(u), "{u}");
        }
        // On Windows, no other port or https, and not the Mac/Linux forms.
        for u in ["http://govbot-dash.localhost:8080/housing/index.html", "https://govbot-dash.localhost/housing/", "govbot-dash://housing/index.html", "tauri://localhost/"] {
            assert!(!win(u), "{u}");
        }
        for u in ["https://example.com/?districts=il-12", "http://127.0.0.1:8799/leave", "about:srcdoc", "data:text/html,x", "file:///etc/passwd", "javascript:alert(1)", "http://govbot-dash.localhost.evil.com/", "tauri://evil/", "blob:govbot-dash://x/1"] {
            assert!(!mac(u) && !win(u), "{u}");
        }
    }

    /// The Windows window CSP is the main one with Windows' address for dashboard frames, and
    /// only there: elsewhere `http://govbot-dash.localhost` is not this app.
    #[test]
    fn the_window_csp_names_dashboards_by_platform() {
        let conf = |f: &str| -> serde_json::Value { serde_json::from_str(&std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(f)).unwrap()).unwrap() };
        let main = conf("tauri.conf.json")["app"]["security"]["csp"].as_str().unwrap().to_string();
        let win = conf("tauri.windows.conf.json")["app"]["security"]["csp"].as_str().unwrap().to_string();
        assert!(main.ends_with("; frame-src govbot-dash:"), "{main}");
        assert!(!main.contains("localhost/") && !main.contains("govbot-dash.localhost"), "{main}");
        assert_eq!(win, main.replace("frame-src govbot-dash:", "frame-src http://govbot-dash.localhost"));
    }

    /// On Windows the main window's network goes through the dead proxy: its WebView2 switches are
    /// exactly `webview2_args(DEAD_PROXY, false)` (`dev` in the `tauri dev` config), and the
    /// Windows windows are the main one otherwise (a config replaces the whole window list, so
    /// they are kept in step here).
    #[test]
    fn something_outside_the_app_that_replaces_webview2s_switches_is_found() {
        assert!(webview2_overrides(&|_| false, &|_| false).is_empty());
        assert_eq!(webview2_overrides(&|v| v == "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", &|_| false), ["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"]);
        assert_eq!(webview2_overrides(&|_| false, &|p| p == "AdditionalBrowserArguments"), ["AdditionalBrowserArguments"]);
        assert_eq!(webview2_overrides(&|v| v == "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER", &|p| p == "BrowserExecutableFolder").len(), 2);
        // The channel a runtime comes from, by variable or policy (#564).
        for v in ["WEBVIEW2_RELEASE_CHANNEL_PREFERENCE", "WEBVIEW2_CHANNEL_SEARCH_KIND", "WEBVIEW2_RELEASE_CHANNELS"] {
            assert_eq!(webview2_overrides(&|x| x == v, &|_| false), [v]);
        }
        for p in ["ReleaseChannelPreference", "ChannelSearchKind", "ReleaseChannels"] {
            assert_eq!(webview2_overrides(&|_| false, &|x| x == p), [p]);
        }
        // CI's runner has none and a runtime at least the proven one, so there Windows counts as
        // cleared: this fails the build if the runner's WebView2 is older than WEBVIEW2_PROVEN.
        // (A WebView2 older than WEBVIEW2_PROVEN, or any WEBVIEW2_* variable, fails it on a dev machine too.)
        if cfg!(windows) {
            assert!(engine_cleared(), "WebView2 {:?}, proven {WEBVIEW2_PROVEN}; outside the app: {:?}", webview2_version(), webview2_overridden());
        }
    }

    #[test]
    fn only_a_webview2_at_least_the_proven_one_counts() {
        assert!(webview2_new_enough(Some(WEBVIEW2_PROVEN)));
        for newer in ["158.0.4370.62", "158.1.0.0", "159.0.0.0"] {
            assert!(webview2_new_enough(Some(newer)), "{newer}");
        }
        for older in ["158.0.4370.60", "157.9.9999.99", "99.0.1150.38"] {
            assert!(!webview2_new_enough(Some(older)), "{older}");
        }
        for unreadable in [None, Some(""), Some("158.0.4370"), Some("158.x.0.0"), Some("canary"), Some("200.0.1.2 beta"), Some("160.0.1.0 canary")] {
            assert!(!webview2_new_enough(unreadable), "{unreadable:?}");
        }
    }

    #[test]
    fn the_windows_window_sends_its_network_to_the_dead_proxy() {
        let conf = |f: &str| -> serde_json::Value { serde_json::from_str(&std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(f)).unwrap()).unwrap() };
        let main = conf("tauri.conf.json")["app"]["windows"].clone();
        let mac_only = ["titleBarStyle", "hiddenTitle", "trafficLightPosition"];
        for (file, dev) in [("tauri.windows.conf.json", false), ("tauri.windows-dev.conf.json", true)] {
            let win = conf(file)["app"]["windows"].clone();
            assert_eq!(win.as_array().map(Vec::len), Some(1), "{file}: one window: {win}");
            assert_eq!(win[0]["additionalBrowserArgs"], webview2_args(DEAD_PROXY, dev), "{file}");
            for (key, value) in main[0].as_object().unwrap() {
                if !mac_only.contains(&key.as_str()) {
                    assert_eq!(&win[0][key], value, "{key} differs between tauri.conf.json and {file}");
                }
            }
        }
        assert!(webview2_args("http://127.0.0.1:9", false).ends_with("--proxy-bypass-list=api.github.com;<-loopback>"));
        assert!(webview2_args("http://127.0.0.1:9", true).ends_with("--proxy-bypass-list=api.github.com;localhost;<-loopback>"));
    }

    /// Not the fence, a tidy-up (security notes, "Tauri IPC"). Tauri counts `govbot-dash` as the
    /// app's own origin and skips the ACL for it, so capabilities don't decide whether a
    /// dashboard frame can call a command; the engine and wry do, and `tests/dash_ipc.rs` checks
    /// that on every build. A `remote` URL matching a dashboard would still be a door left open
    /// for a later Tauri, so this fails if one is added.
    #[test]
    fn no_capability_lets_a_dashboard_frame_call_the_app() {
        fn remotes(v: &serde_json::Value, out: &mut Vec<String>) {
            match v {
                serde_json::Value::Object(m) => {
                    if let Some(urls) = m.get("remote").and_then(|r| r.get("urls")).and_then(|u| u.as_array()) {
                        out.extend(urls.iter().map(|u| u.as_str().unwrap_or("<not text>").to_string()));
                    }
                    m.values().for_each(|x| remotes(x, out));
                }
                serde_json::Value::Array(a) => a.iter().for_each(|x| remotes(x, out)),
                _ => {}
            }
        }
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir.join("capabilities")).unwrap().flatten().map(|e| e.path()).collect();
        files.extend(std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("tauri") && n.ends_with(".conf.json"))));
        assert!(files.len() >= 3, "{files:?}");
        for f in files {
            assert_eq!(f.extension().and_then(|e| e.to_str()), Some("json"), "{f:?}: only JSON capability files are checked here; teach this test to read it");
            let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
            let mut urls = Vec::new();
            remotes(&v, &mut urls);
            for u in urls {
                let host = u.split("://").nth(1).unwrap_or(&u).split(['/', ':']).next().unwrap_or_default().to_ascii_lowercase();
                assert!(
                    !host.contains('*') && !host.contains("localhost") && !host.contains(SCHEME) && !host.is_empty(),
                    "{f:?} grants remote IPC to {u:?}, which could reach dashboard frames"
                );
            }
        }
    }

    #[test]
    fn the_manifest_is_read_bounded_and_checked() {
        let ws = tmp("manifest");
        put(&ws, "housing/dashboard.json", r#"{"id":"housing","name":" Housing votes ","entry":"app/main.html","catalogs":[{"id":"legislation-il","required":true},{"id":"fec-donors"}],"listens":["issues","contacts","location","issues"]}"#);
        put(&ws, "housing/app/main.html", "x");
        let m = read_manifest(&ws, "housing").unwrap();
        assert_eq!(m.name, "Housing votes");
        assert_eq!(m.entry, "app/main.html");
        assert_eq!(m.catalogs, vec![ManifestCatalog { id: "legislation-il".into(), required: true }, ManifestCatalog { id: "fec-donors".into(), required: false }]);
        assert_eq!(m.listens, vec!["location", "issues"]);
        let bad = |json: &str| {
            put(&ws, "bad/dashboard.json", json);
            read_manifest(&ws, "bad").unwrap_err()
        };
        assert!(bad(r#"{"id":"other","name":"x"}"#).contains("another id"));
        assert!(bad(r#"{"id":"bad","name":""}"#).contains("name"));
        assert!(bad(r#"{"id":"bad","name":"x","entry":"../housing/index.html"}"#).contains("entry"));
        assert!(bad(r#"{"id":"bad","name":"x","entry":"app.js"}"#).contains("entry"));
        assert!(bad(r#"{"id":"bad","name":"x","catalogs":[{"id":"../x"}]}"#).contains("catalog"));
        assert!(bad(&format!(r#"{{"id":"bad","name":"x","pad":"{}"}}"#, "x".repeat(70_000))).contains("bigger"));
        assert!(bad(r#"{"id":" bad","name":"x"}"#).contains("another id"));
        assert!(bad(&format!(r#"{{"id":"bad","name":"{}"}}"#, "x".repeat(41))).contains("name"));
        assert!(bad(r#"{"id":"bad","name":"Settings"}"#).contains("built-in"));
        put(&ws, "bad/dashboard.json", r#"{"id":"bad","name":"\u202eVotes\u0007"}"#);
        assert_eq!(read_manifest(&ws, "bad").unwrap().name, "Votes", "control and bidi characters are dropped");
        put(&ws, "explore/dashboard.json", r#"{"id":"explore","name":"x"}"#);
        assert!(read_manifest(&ws, "explore").unwrap_err().contains("reserved"));
        assert!(read_manifest(&ws, "nobody").is_err());
        assert!(read_manifest(&ws, "../x").is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let d = ws.join("dashboards");
            put(&ws, "real/dashboard.json", r#"{"id":"linkedjson","name":"x"}"#);
            std::fs::create_dir_all(d.join("linkedjson")).unwrap();
            symlink(d.join("real/dashboard.json"), d.join("linkedjson/dashboard.json")).unwrap();
            assert!(read_manifest(&ws, "linkedjson").unwrap_err().contains("plain file"));
            put(&ws, "twin/dashboard.json", r#"{"id":"alias","name":"x"}"#);
            symlink(d.join("twin"), d.join("alias")).unwrap();
            assert!(read_manifest(&ws, "alias").unwrap_err().contains("plain folder"));
        }
    }

    #[test]
    fn pages_are_served_as_they_are() {
        // The WebRTC removal is an init script on every frame (`frame_guard`), not in the page.
        let ws = tmp("asis");
        put(&ws, "housing/index.html", "<!doctype html><script>1</script>");
        assert_eq!(load(&ws, "housing", "index.html", false).body(), b"<!doctype html><script>1</script>");
        assert!(FRAME_SCRIPT.contains("\"webkitRTCPeerConnection\"") && FRAME_SCRIPT.contains("configurable:false"));
        assert!(FRAME_SCRIPT.contains(r#"location.href==="about:srcdoc""#) && FRAME_SCRIPT.contains("window.stop()"));
    }

    /// The frame IPC fences are engine and wry behaviour (security notes, "Tauri IPC"): on Windows,
    /// wry listens only to the top-level WebView2 message event, never a frame's. `tests/dash_ipc.rs`
    /// checks that on each Desktop build; this pin makes a tauri or wry bump stop and say so.
    #[test]
    fn tauri_and_wry_are_the_versions_the_frame_probe_passed_on() {
        let lock = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.lock")).unwrap();
        let version = |name: &str| {
            let at = lock.find(&format!("\nname = \"{name}\"\n")).unwrap_or_else(|| panic!("{name} not in Cargo.lock"));
            lock[at..].lines().nth(2).unwrap().trim().trim_start_matches("version = ").trim_matches('"').to_string()
        };
        for (name, passed) in [("tauri", "2.13.0"), ("tauri-runtime-wry", "2.13.0"), ("wry", "0.58.2")] {
            assert_eq!(
                version(name),
                passed,
                "{name} changed: re-run the dashboard frame IPC probe (GOVBOT_DASH_IPC_TEST=1 cargo test --test dash_ipc) on Windows, Mac and Linux, then update this pin"
            );
        }
    }

    #[test]
    fn only_a_built_in_dashboard_by_content_is_trusted_and_the_switch_withholds_the_rest() {
        let ws = tmp("trust");
        put(&ws, "ours/index.html", "<p>ours</p>");
        put(&ws, "ours/dashboard.json", r#"{"id":"ours","name":"Ours"}"#);
        let digest = folder_digest(&ws.join("dashboards/ours")).unwrap();
        let list = [("ours", digest.as_str())];
        assert!(is_built_in(&ws, "ours", &list));
        assert!(!is_built_in(&ws, "ours", &[]));
        put(&ws, "ours/extra.js", "1");
        assert!(!is_built_in(&ws, "ours", &list), "a changed folder is no longer the built-in one");
        // Off until Q55 is answered; on, only untrusted dashboards on an engine not yet cleared.
        assert!(!withhold_settings(false, false, false));
        assert!(withhold_settings(false, true, false));
        assert!(!withhold_settings(true, true, false));
        assert!(!withhold_settings(false, true, true));
        let m = read_manifest(&ws, "ours").unwrap();
        // On until Q55 is answered: withheld exactly where the engine isn't cleared (in a unit test
        // no proxy has been set, so not even Linux is).
        const { assert!(WITHHOLD_SETTINGS_FROM_UNTRUSTED) };
        assert_eq!((m.trust, m.settings_withheld), ("untrusted", !engine_cleared()));
    }

    #[test]
    fn a_dashboard_that_names_webrtc_does_not_run() {
        let ws = tmp("webrtc");
        put(&ws, "clean/index.html", "<p>Bills: 3</p>");
        assert_eq!(webrtc_use(&ws, "clean"), Ok(None));
        for (file, body) in [
            ("js/app.js", "new RTCPeerConnection({})"),
            ("notes.txt", "webkitRTCPeerConnection"),
            ("a.js", "const c = pc.createDataChannel(); /* RTCDataChannel */"),
            ("b.js", "new WebTransport(u)"),
            ("c.js", "globalThis['\\u0052TCPeerConnection']"),
            ("d.js", "window['\\u{52}TCDataChannel']"),
            ("e.html", "<p>&#82;TCPeerConnection</p>"),
            ("f.html", "<p>&#x52;TCPeerConnection</p>"),
            ("g.html", "<p>&#82TCPeerConnection</p>"),
            // two layers: an attribute's entity decoded, then the script's escape (and the other way round)
            ("h.html", "<p onclick=\"x['&#92;u0052TCPeerConnection']\">x</p>"),
            ("i.js", "x['\\u0026#82;TCPeerConnection']"),
            (".hidden.js", "new RTCPeerConnection()"),
        ] {
            let _ = std::fs::remove_dir_all(ws.join("dashboards/bad"));
            put(&ws, "bad/index.html", "<p>x</p>");
            put(&ws, &format!("bad/{file}"), body);
            assert_eq!(webrtc_use(&ws, "bad").unwrap().map(|(f, _)| f), Some(file.to_string()), "{body}");
            let err = frame_url(&ws, "bad", "index.html", false).unwrap_err();
            assert!(err.contains("won't run it") && !err.contains(file), "{err}");
        }
        // UTF-16 text is read as a browser would.
        let _ = std::fs::remove_dir_all(ws.join("dashboards/bad"));
        put(&ws, "bad/index.html", "<p>x</p>");
        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend("x = RTCPeerConnection".encode_utf16().flat_map(u16::to_le_bytes));
        std::fs::write(ws.join("dashboards/bad/u.js"), utf16).unwrap();
        assert_eq!(webrtc_use(&ws, "bad").unwrap().map(|(_, n)| n), Some("RTCPeerConnection"));
    }

    /// desktop-release.yml's Mac job gates on this exact line; renaming it would quietly stop that.
    #[test]
    fn the_mac_ci_job_reads_mac_proven() {
        let wf = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.github/workflows/desktop-release.yml")).unwrap();
        // `-x`: the whole line, so this test's own copy of the text doesn't count.
        assert!(wf.contains("grep -qx 'pub const MAC_PROVEN: bool = true;' src/dash_frame.rs"));
        // Each Mac check pipes into `tee`: only `bash -o pipefail` (`shell: bash`) lets a failing
        // check fail its step. The release build has it as the build job's default.
        let job = wf.split("\n  dash-frame-mac:\n").nth(1).and_then(|j| j.split("\n  release:\n").next()).unwrap();
        assert!(job.contains("    defaults:\n      run:\n        shell: bash\n"), "dash-frame-mac needs shell: bash");
        assert_eq!(wf.matches("| tee \"$RUNNER_TEMP/frame-check.log\"; then exit 0; fi").count(), 2);
        // The whole line, as the gate's `grep -x` reads it: `contains` would also match this test's
        // own copy of the text.
        let line = format!("pub const MAC_PROVEN: bool = {MAC_PROVEN};");
        assert!(include_str!("dash_frame.rs").lines().any(|l| l == line), "MAC_PROVEN must be one line of its own");
    }

    #[test]
    fn proxy_urls_split_into_host_and_port() {
        assert_eq!(host_port(DEAD_PROXY), Some(("127.0.0.1", "9")));
        assert_eq!(host_port("http://127.0.0.1:5123/"), Some(("127.0.0.1", "5123")));
        assert_eq!(host_port("socks5://h:1"), None);
        assert_eq!(host_port("http://h:port"), None);
    }

    #[test]
    fn the_scan_is_linear_and_capped() {
        // 4 MB of `\u{` (each with no `}`) once took minutes; now it is one pass.
        let ws = tmp("scanbig");
        put(&ws, "slow/index.html", "<p>x</p>");
        put(&ws, "slow/data.txt", &"\\u{".repeat(1_000_000));
        let t = std::time::Instant::now();
        assert_eq!(webrtc_use(&ws, "slow"), Ok(None));
        assert!(t.elapsed() < std::time::Duration::from_secs(10), "{:?}", t.elapsed());
        assert_eq!(unescape("\\u{52}\\u{}\\u{123456789}&#82;&#x52&#;"), "R\\u{}\\u{123456789}RR&#;");
        // leading zeros, octal and runs far longer than any real number
        assert_eq!(unescape("\\u{00000052}&#0000000082;&#x00000052;\\122\\x52"), "RRRRR");
        // A `+` is not a hex digit, whatever `from_str_radix` accepts.
        assert_eq!(unescape("\\u+052\\x+5"), "\\u+052\\x+5");
        assert_eq!(decode("a%+5b"), None);
        assert_eq!(decode("a%52b").as_deref(), Some("aRb"));
        assert_eq!(unescape("\\u{0}\\u{000000}\\u{0000000}"), "\0\0\0");
        assert_eq!(unescape("\\u{1234567}\\u{110000}"), "\\u{1234567}\\u{110000}");
        let long = format!("&#{};", "9".repeat(100_000));
        assert_eq!(unescape(&long), long, "a number that cannot be a character is left alone");
        // Past the caps the dashboard doesn't run, and the reason says so.
        put(&ws, "huge/index.html", "<p>x</p>");
        std::fs::write(ws.join("dashboards/huge/big.bin"), vec![b'a'; (MAX_TOTAL + 1) as usize]).unwrap();
        assert_eq!(webrtc_use(&ws, "huge"), Err(TOO_BIG.to_string()));
        assert_eq!(frame_url(&ws, "huge", "index.html", false).unwrap_err(), TOO_BIG);
        put(&ws, "many/index.html", "<p>x</p>");
        for n in 0..MAX_FILES {
            put(&ws, &format!("many/f{n}.js"), "1");
        }
        assert_eq!(webrtc_use(&ws, "many"), Err(TOO_BIG.to_string()));
    }

    #[test]
    fn types_by_extension() {
        assert_eq!(mime("a.SVG"), "image/svg+xml");
        assert_eq!(mime("a.woff2"), "font/woff2");
        assert_eq!(mime("a.json"), "application/json");
        assert_eq!(mime("Makefile"), "application/octet-stream");
        assert_eq!(mime("a.exe"), "application/octet-stream");
    }
}
