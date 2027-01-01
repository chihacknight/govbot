//! The web view: the app's whole UI in any browser, backed by the same Rust commands.
//!
//! Off by default. It serves only when the person turns on Settings > Web view (saved as
//! `web_view` in desktop-settings.json, so it stays on across restarts) or launches the app with
//! `--serve`. `--serve --headless` runs it with no window and no GTK main loop, the shape a
//! container needs (see the README's "Next: Docker").
//!
//! What it serves:
//! - `GET /...`: the frontend the window loads, from the same embedded assets (nothing is read
//!   from disk, so a path can't reach outside them).
//! - `POST /api/invoke/<command>`: a JSON object of arguments in, the command's answer out,
//!   through `crate::dispatch`, made from the same list as Tauri's invoke handler (lib.rs
//!   `commands!`). A failed command answers 500 with its error, as `invoke` would reject.
//! - `GET /api/events`: Server-Sent Events, every event the window gets (`Host::emit`).
//!
//! Security:
//! - Binds 127.0.0.1 unless `--host`/`GOVBOT_WEB_HOST` says otherwise.
//! - No token by default (the owner's choice: on localhost or a home network, the address is
//!   enough). `GOVBOT_WEB_TOKEN` turns one on, for a container: then the page's URL carries it
//!   once (`/?token=...`) and every API call must send it in `X-Govbot-Token`, else 401.
//! - The Host header must name this server (blocks DNS rebinding), and an API call's Origin, when
//!   there is one, must be this server, and Sec-Fetch-Site must not be cross-site (blocks other
//!   sites, which also never get CORS headers). A command call must be `application/json`, which
//!   a plain HTML form on another site can't send.
//! - Everything sent has the saved FEC key taken out (`donors::redact_saved_key`), and the
//!   commands never return it in the first place.

use std::borrow::Cow;
use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Context, Poll};

use http_body_util::{combinators::BoxBody, BodyExt, Full, Limited};
use hyper::body::{Bytes, Frame, Incoming};
use hyper::header::{HeaderMap, HeaderValue};
use hyper::{Method, Request, Response, StatusCode};
use serde::Serialize;
use serde_json::{json, Value};
use tauri::utils::assets::{AssetKey, AssetsIter, CspHash};
use tauri::{AppHandle, Assets, Wry};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

use crate::host::Host;
use crate::{connect, folder};

pub const DEFAULT_PORT: u16 = 4317;
/// The biggest request body accepted (a command's arguments).
const MAX_BODY: usize = 4 * 1024 * 1024;
const TOKEN_HEADER: &str = "x-govbot-token";

type Body = BoxBody<Bytes, Infallible>;

/// The last part of a command's path, `jobs::jobs_list` -> `jobs_list` (lib.rs `commands!`).
pub const fn last_segment(path: &str) -> &str {
    let b = path.as_bytes();
    let mut i = b.len();
    while i > 0 && b[i - 1] != b':' && b[i - 1] != b' ' {
        i -= 1;
    }
    match std::str::from_utf8(b.split_at(i).1) {
        Ok(s) => s,
        Err(_) => panic!("command names are ASCII"),
    }
}

// ---------------------------------------------------------------------------------------------
// Answers

/// A command's answer as JSON for the browser: `Ok` is the value, `Err` the error `invoke` would
/// reject with.
pub trait Reply {
    fn reply(self) -> Result<Value, Value>;
}

impl<T: Serialize, E: Serialize> Reply for Result<T, E> {
    fn reply(self) -> Result<Value, Value> {
        match self {
            Ok(v) => serde_json::to_value(v).map_err(|e| Value::String(e.to_string())),
            Err(e) => Err(serde_json::to_value(e).unwrap_or(Value::Null)),
        }
    }
}

macro_rules! plain_reply {
    ($($t:ty),*) => {$(
        impl Reply for $t {
            fn reply(self) -> Result<Value, Value> {
                serde_json::to_value(self).map_err(|e| Value::String(e.to_string()))
            }
        }
    )*};
}
plain_reply!((), bool, Vec<crate::jobs::Job>, Vec<crate::improve_run::Run>, crate::Folder, crate::Status, crate::Versions, crate::index_job::IndexStatus, crate::dashboards::Listing);

// ---------------------------------------------------------------------------------------------
// Configuration: flags, then environment, then defaults.

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub ip: IpAddr,
    pub port: u16,
    /// `GOVBOT_WEB_TOKEN`: API calls must carry it. `None` (the default): no token.
    pub token: Option<String>,
    /// Host names the server also answers to (`--allow-host`, `GOVBOT_WEB_ALLOWED_HOSTS`), e.g.
    /// a name in local DNS that points at this computer. Lowercase, without a port.
    pub allowed_hosts: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config { ip: IpAddr::V4(Ipv4Addr::LOCALHOST), port: DEFAULT_PORT, token: None, allowed_hosts: Vec::new() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Launch {
    /// `--serve` (or `--headless`) was passed.
    pub serve: bool,
    pub headless: bool,
    pub config: Result<Config, String>,
}

impl Launch {
    pub fn from_process() -> Launch {
        let args: Vec<String> = std::env::args().skip(1).collect();
        Launch::parse(&args, |k| std::env::var(k).ok())
    }

    /// `--serve`, `--headless`, `--port N`, `--host IP` (also `--port=N`); then
    /// `GOVBOT_WEB_PORT`, `GOVBOT_WEB_HOST`, `GOVBOT_WEB_TOKEN`. Other arguments are left alone
    /// (a govbot:// link arrives as one).
    pub fn parse(args: &[String], env: impl Fn(&str) -> Option<String>) -> Launch {
        let mut serve = false;
        let mut headless = false;
        let mut port: Option<String> = None;
        let mut host: Option<String> = None;
        let mut allow: Vec<String> = Vec::new();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            let (flag, inline) = match a.split_once('=') {
                Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
                _ => (a.as_str(), None),
            };
            match flag {
                "--serve" => serve = true,
                "--headless" => headless = true,
                "--port" => port = inline.or_else(|| it.next().cloned()),
                "--host" => host = inline.or_else(|| it.next().cloned()),
                "--allow-host" => allow.extend(inline.or_else(|| it.next().cloned())),
                _ => {}
            }
        }
        let port = port.or_else(|| env("GOVBOT_WEB_PORT"));
        let host = host.or_else(|| env("GOVBOT_WEB_HOST"));
        if allow.is_empty() {
            allow.extend(env("GOVBOT_WEB_ALLOWED_HOSTS"));
        }
        let allowed_hosts: Vec<String> = allow
            .iter()
            .flat_map(|a| a.split(','))
            .map(|h| h.trim().trim_end_matches('.').to_ascii_lowercase())
            .filter(|h| !h.is_empty())
            .collect();
        let token = env("GOVBOT_WEB_TOKEN").filter(|t| !t.is_empty());
        let config = (|| {
            let mut c = Config::default();
            if let Some(bad) = allowed_hosts.iter().find(|h| !h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')) {
                return Err(format!("--allow-host / GOVBOT_WEB_ALLOWED_HOSTS: \"{bad}\" isn't a host name"));
            }
            c.allowed_hosts = allowed_hosts;
            if let Some(p) = port {
                c.port = p.trim().parse().map_err(|_| format!("--port / GOVBOT_WEB_PORT: \"{p}\" isn't a port number"))?;
            }
            if let Some(h) = host {
                let h = if h.trim() == "localhost" { "127.0.0.1".to_string() } else { h.trim().trim_start_matches('[').trim_end_matches(']').to_string() };
                c.ip = h.parse().map_err(|_| format!("--host / GOVBOT_WEB_HOST: \"{h}\" isn't an IP address (use 127.0.0.1, a LAN address, 0.0.0.0 for every IPv4 interface or :: for IPv6 and IPv4)"))?;
            }
            if let Some(t) = token {
                if t.len() < 16 || !t.bytes().all(|b| b.is_ascii_graphic()) {
                    return Err("GOVBOT_WEB_TOKEN must be at least 16 visible characters, no spaces".into());
                }
                c.token = Some(t);
            }
            Ok(c)
        })();
        Launch { serve: serve || headless, headless, config }
    }
}

// ---------------------------------------------------------------------------------------------
// Request checks (pure, so they are unit-tested)

/// Equal in time that doesn't depend on where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A Host header split into its name and port (80 when it has none, as for plain http).
/// `[v6]:port` and bare `[v6]` work; the brackets are dropped.
fn split_host(host: &str) -> Option<(&str, u16)> {
    let (name, port) = if let Some(rest) = host.strip_prefix('[') {
        let (name, after) = rest.split_once(']')?;
        match after {
            "" => (name, None),
            p => (name, Some(p.strip_prefix(':')?)),
        }
    } else {
        match host.split_once(':') {
            Some((n, p)) => (n, Some(p)),
            None => (host, None),
        }
    };
    let port = match port {
        Some(p) => p.parse().ok()?,
        None => 80,
    };
    (!name.is_empty()).then_some((name, port))
}

/// The Host header names this server, with our port: `localhost`, a host name the person
/// allowed (`--allow-host`), or an IP: on a loopback bind only a loopback IP, on a wider bind
/// (asked for explicitly) any IP. A DNS rebinding attack's Host is the attacker's own name, so
/// it is refused.
fn host_ok(host: Option<&str>, port: u16, loopback: bool, allowed: &[String]) -> bool {
    let Some((name, p)) = host.and_then(split_host) else { return false };
    if p != port {
        return false;
    }
    let name = name.trim_end_matches('.');
    if name.eq_ignore_ascii_case("localhost") || allowed.iter().any(|a| a.eq_ignore_ascii_case(name)) {
        return true;
    }
    match name.parse::<IpAddr>() {
        Ok(ip) => !loopback || ip.is_loopback(),
        Err(_) => false,
    }
}

/// An API call comes from our own page (or from no page at all, like curl), and has the token
/// when one is set.
fn api_ok(headers: &HeaderMap, token: Option<&str>) -> Result<(), (StatusCode, &'static str)> {
    let get = |k: &str| headers.get(k).and_then(|v| v.to_str().ok());
    if let Some(origin) = get("origin") {
        let ours = get("host").map(|h| format!("http://{h}"));
        if ours.as_deref() != Some(origin) {
            return Err((StatusCode::FORBIDDEN, "requests from other sites are refused"));
        }
    }
    if let Some(site) = get("sec-fetch-site")
        && site != "same-origin"
        && site != "none"
    {
        return Err((StatusCode::FORBIDDEN, "requests from other sites are refused"));
    }
    let Some(token) = token else { return Ok(()) };
    match get(TOKEN_HEADER) {
        Some(t) if same(t, token) => Ok(()),
        _ => Err((StatusCode::UNAUTHORIZED, "missing or wrong token: open the address Govbot shows, with its ?token=")),
    }
}

/// The asset a URL path names, or `None` for anything that tries to leave the asset root
/// (`..`, backslashes, encoded slashes, NUL). Assets are looked up by name in what the app
/// embeds, so nothing is read from disk anyway; this keeps the names plain.
fn asset_path(raw: &str) -> Option<String> {
    let decoded = percent_decode(raw)?;
    if !decoded.starts_with('/') || decoded.contains('\\') || decoded.contains('\0') {
        return None;
    }
    if decoded.split('/').any(|seg| seg == ".." || seg == ".") {
        return None;
    }
    // An encoded slash would have split differently before decoding: refuse it.
    if raw.to_ascii_lowercase().contains("%2f") || raw.to_ascii_lowercase().contains("%5c") {
        return None;
    }
    Some(if decoded.ends_with('/') { format!("{decoded}index.html") } else { decoded })
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// `Content-Type: application/json` (a cross-site form can't send it; a cross-site fetch that
/// does needs CORS permission first, which this server never gives).
fn is_json(headers: &HeaderMap) -> bool {
    headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("application/json"))
}

fn mime(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

// ---------------------------------------------------------------------------------------------
// Assets: the window's embedded frontend, shared with the web view.

pub type SharedAssets = Arc<dyn Assets<Wry>>;

/// Puts the context's assets behind an `Arc`, so the window and the web view read the same ones.
pub fn share_assets(context: &mut tauri::Context<Wry>) -> SharedAssets {
    let original: Box<dyn Assets<Wry>> = context.set_assets(Box::new(Empty));
    let shared: SharedAssets = Arc::from(original);
    context.set_assets(Box::new(Forward(shared.clone())));
    shared
}

struct Empty;
impl Assets<Wry> for Empty {
    fn get(&self, _: &AssetKey) -> Option<Cow<'_, [u8]>> {
        None
    }
    fn iter(&self) -> Box<AssetsIter<'_>> {
        Box::new(std::iter::empty())
    }
    fn csp_hashes(&self, _: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> {
        Box::new(std::iter::empty())
    }
}

struct Forward(SharedAssets);
impl Assets<Wry> for Forward {
    fn setup(&self, app: &tauri::App<Wry>) {
        self.0.setup(app)
    }
    fn get(&self, key: &AssetKey) -> Option<Cow<'_, [u8]>> {
        self.0.get(key)
    }
    fn iter(&self) -> Box<AssetsIter<'_>> {
        self.0.iter()
    }
    fn csp_hashes(&self, html_path: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> {
        self.0.csp_hashes(html_path)
    }
}

/// The browser's CSP: the window's (tauri.conf.json), with the API on this server in place of
/// Tauri's IPC, the page's inline scripts allowed by hash (as Tauri does), and no framing.
fn csp(assets: &dyn Assets<Wry>, key: &AssetKey) -> String {
    let hashes: Vec<String> = assets
        .csp_hashes(key)
        .filter(|h| h.directive() == "script-src")
        .map(|h| h.hash().to_string())
        .collect();
    format!(
        "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; script-src 'self' {}; \
         connect-src 'self' https://api.github.com; frame-ancestors 'none'; base-uri 'self'; form-action 'self'",
        hashes.join(" ")
    )
}

// ---------------------------------------------------------------------------------------------
// Events: Server-Sent Events to every open page.

static LISTENERS: Mutex<Vec<UnboundedSender<Bytes>>> = Mutex::new(Vec::new());

fn listeners() -> std::sync::MutexGuard<'static, Vec<UnboundedSender<Bytes>>> {
    LISTENERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Send an event to every browser listening (called by `Host::emit` for every event).
pub fn broadcast<S: Serialize>(event: &str, payload: &S) {
    let mut l = listeners();
    if l.is_empty() {
        return;
    }
    let Ok(data) = serde_json::to_string(payload) else { return };
    let frame = Bytes::from(format!("event: {event}\ndata: {}\n\n", crate::catalogs::donors::redact_saved_key(&data)));
    l.retain(|tx| tx.send(frame.clone()).is_ok());
}

struct EventStream(tokio::sync::mpsc::UnboundedReceiver<Bytes>);

impl hyper::body::Body for EventStream {
    type Data = Bytes;
    type Error = Infallible;
    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        self.0.poll_recv(cx).map(|o| o.map(|b| Ok(Frame::data(b))))
    }
}

// ---------------------------------------------------------------------------------------------
// The server

struct Server {
    host: Host,
    assets: SharedAssets,
    token: Option<String>,
    port: u16,
    loopback: bool,
    allowed_hosts: Vec<String>,
}

struct Running {
    url: String,
    bind: SocketAddr,
    task: tauri::async_runtime::JoinHandle<()>,
}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);

fn running() -> std::sync::MutexGuard<'static, Option<Running>> {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner())
}

fn plain(status: StatusCode, msg: &str) -> Response<Body> {
    let mut r = Response::new(Full::new(Bytes::from(msg.to_string())).boxed());
    *r.status_mut() = status;
    r.headers_mut().insert("content-type", HeaderValue::from_static("text/plain; charset=utf-8"));
    r
}

fn json_answer(status: StatusCode, v: &Value) -> Response<Body> {
    let text = crate::catalogs::donors::redact_saved_key(&v.to_string());
    let mut r = Response::new(Full::new(Bytes::from(text)).boxed());
    *r.status_mut() = status;
    r.headers_mut().insert("content-type", HeaderValue::from_static("application/json"));
    r.headers_mut().insert("cache-control", HeaderValue::from_static("no-store"));
    r
}

fn secure(mut r: Response<Body>) -> Response<Body> {
    let h = r.headers_mut();
    h.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    // With a token, the page's own URL has it: never send it to another site as a Referer.
    h.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    h.insert("x-frame-options", HeaderValue::from_static("DENY"));
    r
}

async fn handle(s: Arc<Server>, req: Request<Incoming>) -> Result<Response<Body>, Infallible> {
    Ok(secure(route(s, req).await))
}

async fn route(s: Arc<Server>, req: Request<Incoming>) -> Response<Body> {
    let host = req.headers().get("host").and_then(|v| v.to_str().ok());
    if !host_ok(host, s.port, s.loopback, &s.allowed_hosts) {
        return plain(StatusCode::FORBIDDEN, "this server answers only to its own address");
    }
    let path = req.uri().path().to_string();
    if let Some(api) = path.strip_prefix("/api/") {
        if let Err((code, msg)) = api_ok(req.headers(), s.token.as_deref()) {
            return json_answer(code, &json!(msg));
        }
        if api == "events" && req.method() == Method::GET {
            return events();
        }
        if let Some(cmd) = api.strip_prefix("invoke/")
            && req.method() == Method::POST
        {
            let cmd = cmd.to_string();
            let json_body = is_json(req.headers());
            return invoke(&s, &cmd, json_body, req.into_body()).await;
        }
        return json_answer(StatusCode::NOT_FOUND, &json!("no such API"));
    }
    if req.method() != Method::GET && req.method() != Method::HEAD {
        return plain(StatusCode::METHOD_NOT_ALLOWED, "method not allowed");
    }
    static_file(&*s.assets, &path)
}

fn events() -> Response<Body> {
    let (tx, rx) = unbounded_channel();
    // Something first, so the browser knows the stream is open.
    let _ = tx.send(Bytes::from_static(b": connected\n\n"));
    listeners().push(tx);
    let mut r = Response::new(EventStream(rx).boxed());
    let h = r.headers_mut();
    h.insert("content-type", HeaderValue::from_static("text/event-stream"));
    h.insert("cache-control", HeaderValue::from_static("no-store"));
    r
}

async fn invoke(s: &Server, cmd: &str, json_body: bool, body: Incoming) -> Response<Body> {
    if crate::DESKTOP_ONLY.contains(&cmd) {
        return json_answer(StatusCode::FORBIDDEN, &json!(format!("{cmd} works only in the desktop window")));
    }
    if cmd.is_empty() || !cmd.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
        return json_answer(StatusCode::NOT_FOUND, &json!(format!("no command {cmd}")));
    }
    if !json_body {
        return json_answer(StatusCode::UNSUPPORTED_MEDIA_TYPE, &json!("send the arguments as application/json"));
    }
    let bytes = match Limited::new(body, MAX_BODY).collect().await {
        Ok(b) => b.to_bytes(),
        Err(_) => return json_answer(StatusCode::PAYLOAD_TOO_LARGE, &json!("request too large")),
    };
    let args: Value = if bytes.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice(&bytes) {
            Ok(Value::Null) => json!({}),
            Ok(v @ Value::Object(_)) => v,
            _ => return json_answer(StatusCode::BAD_REQUEST, &json!("arguments must be a JSON object")),
        }
    };
    match crate::dispatch(s.host.clone(), cmd, args).await {
        None => json_answer(StatusCode::NOT_FOUND, &json!(format!("no command {cmd}"))),
        Some(Ok(v)) => json_answer(StatusCode::OK, &v),
        Some(Err(e)) => json_answer(StatusCode::INTERNAL_SERVER_ERROR, &e),
    }
}

fn static_file(assets: &dyn Assets<Wry>, raw: &str) -> Response<Body> {
    let Some(path) = asset_path(raw) else {
        return plain(StatusCode::BAD_REQUEST, "bad path");
    };
    let key = AssetKey::from(path.as_str());
    let (key, bytes) = match assets.get(&key) {
        Some(b) => (key, b.into_owned()),
        None => {
            // A page route (no file extension): the app is one page (adapter-static fallback).
            let last = path.rsplit('/').next().unwrap_or("");
            let index = AssetKey::from("/index.html");
            match (last.contains('.'), assets.get(&index)) {
                (false, Some(b)) => (index, b.into_owned()),
                _ => return plain(StatusCode::NOT_FOUND, "not found"),
            }
        }
    };
    let name = key.as_ref().to_string();
    let is_html = name.ends_with(".html");
    let mut r = Response::new(Full::new(Bytes::from(bytes)).boxed());
    let h = r.headers_mut();
    h.insert("content-type", HeaderValue::from_static(mime(&name)));
    h.insert(
        "cache-control",
        HeaderValue::from_static(if name.starts_with("/_app/immutable/") { "public, max-age=31536000, immutable" } else { "no-store" }),
    );
    if is_html && let Ok(v) = HeaderValue::from_str(&csp(assets, &key)) {
        h.insert("content-security-policy", v);
    }
    r
}

/// The address to open: the first allowed host name if there is one (e.g. `govbot.internal`);
/// else, bound to every interface, this computer's own network address, so the URL works from a
/// phone on the same network (127.0.0.1 if there is none); else the bound address.
fn url_for(bind: SocketAddr, token: Option<&str>, allowed: &[String]) -> String {
    let port = if bind.port() == 80 { String::new() } else { format!(":{}", bind.port()) };
    let host = match allowed.first() {
        Some(name) => name.clone(),
        None => {
            let ip = if bind.ip().is_unspecified() { lan_address().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST)) } else { bind.ip() };
            match ip {
                IpAddr::V6(v6) => format!("[{v6}]"),
                v4 => v4.to_string(),
            }
        }
    };
    let base = format!("http://{host}{port}/");
    match token {
        Some(t) => format!("{base}?token={t}"),
        None => base,
    }
}

/// The address this computer uses on its network: the source address the system would pick
/// to reach an outside address. Connecting a UDP socket sends nothing.
fn lan_address() -> Option<IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback()).then_some(ip)
}

/// Start serving (no-op if already serving). Answers the URL to open.
pub fn start(config: &Config, host: Host, assets: SharedAssets) -> Result<String, String> {
    let mut slot = running();
    if let Some(r) = slot.as_ref() {
        return Ok(r.url.clone());
    }
    let std_listener = std::net::TcpListener::bind((config.ip, config.port)).map_err(|e| {
        let why = format!("couldn't listen on {}:{}: {e}", config.ip, config.port);
        *LAST_ERROR.lock().unwrap_or_else(|e| e.into_inner()) = Some(why.clone());
        why
    })?;
    std_listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let bind = std_listener.local_addr().map_err(|e| e.to_string())?;
    let token = config.token.clone();
    let server = Arc::new(Server { host, assets, token: token.clone(), port: bind.port(), loopback: bind.ip().is_loopback(), allowed_hosts: config.allowed_hosts.clone() });
    let task = tauri::async_runtime::spawn(async move {
        let listener = match tokio::net::TcpListener::from_std(std_listener) {
            Ok(l) => l,
            Err(e) => {
                connect::log("app", "web_view_failed", json!(e.to_string()));
                return;
            }
        };
        // Dropping the set (when this task is aborted by `stop`) closes every connection.
        let mut conns = tokio::task::JoinSet::new();
        loop {
            let Ok((stream, _)) = listener.accept().await else { continue };
            let s = server.clone();
            conns.spawn(async move {
                let svc = hyper::service::service_fn(move |req| handle(s.clone(), req));
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                    .await;
            });
            while conns.try_join_next().is_some() {}
        }
    });
    let url = url_for(bind, token.as_deref(), &config.allowed_hosts);
    *LAST_ERROR.lock().unwrap_or_else(|e| e.into_inner()) = None;
    connect::log("app", "web_view_started", json!({ "listening": bind.to_string() }));
    *slot = Some(Running { url: url.clone(), bind, task });
    Ok(url)
}

/// Stop serving: the port closes and open pages lose their connection.
pub fn stop() {
    if let Some(r) = running().take() {
        r.task.abort();
        listeners().clear();
        connect::log("app", "web_view_stopped", json!({}));
    }
}

// ---------------------------------------------------------------------------------------------
// Launch paths

static APP_ASSETS: OnceLock<SharedAssets> = OnceLock::new();
static APP_CONFIG: OnceLock<Result<Config, String>> = OnceLock::new();

fn saved_on() -> bool {
    folder::setting("web_view").and_then(|v| v.as_bool()).unwrap_or(false)
}

/// Desktop launch: serve if `--serve` was passed or the person left Settings > Web view on.
pub fn at_launch(app: &AppHandle, assets: SharedAssets, launch: &Launch) {
    let _ = APP_ASSETS.set(assets.clone());
    let _ = APP_CONFIG.set(launch.config.clone());
    if !(launch.serve || saved_on()) {
        return;
    }
    match &launch.config {
        Ok(c) => match start(c, Host::App(app.clone()), assets) {
            Ok(url) => println!("Govbot web view: {url}"),
            Err(e) => eprintln!("Govbot web view: {e}"),
        },
        Err(e) => {
            *LAST_ERROR.lock().unwrap_or_else(|e| e.into_inner()) = Some(e.clone());
            eprintln!("Govbot web view: {e}");
        }
    }
}

/// `govbot-desktop --serve` run while the app is already open (single-instance hands its
/// arguments here): serve from the open app.
pub fn second_launch(app: &AppHandle, args: &[String]) {
    let launch = Launch::parse(args.get(1..).unwrap_or(&[]), |k| std::env::var(k).ok());
    if !launch.serve {
        return;
    }
    if let (Ok(c), Some(assets)) = (&launch.config, APP_ASSETS.get()) {
        let _ = start(c, Host::App(app.clone()), assets.clone());
    }
}

/// `--serve --headless`: no window. Serves until the process is stopped. The data folder is
/// `GOVBOT_WORKSPACE` when set (a container's volume), else the saved one.
pub fn run_headless(launch: Launch, version: String, assets: SharedAssets) {
    crate::host::set_headless_version(version);
    if let Some(ws) = std::env::var_os("GOVBOT_WORKSPACE").filter(|v| !v.is_empty()) {
        folder::fix_for_this_run(std::path::PathBuf::from(ws));
    }
    let config = match launch.config {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Govbot web view: {e}");
            std::process::exit(2);
        }
    };
    if assets.get(&AssetKey::from("/index.html")).is_none() {
        eprintln!("Govbot web view: this build has no embedded frontend (build it with `npx tauri build`)");
    }
    // Starting the server needs the async runtime's context.
    let started = tauri::async_runtime::block_on(async { start(&config, Host::Headless, assets) });
    match started {
        Ok(url) => {
            println!("Govbot web view (headless): {url}");
            // Dashboard tabs reload when their folder changes, as in the window.
            crate::dashboards::watch(Host::Headless);
        }
        Err(e) => {
            eprintln!("Govbot web view: {e}");
            std::process::exit(1);
        }
    }
    // Runs until Ctrl-C or SIGTERM (a container's stop), then stops what it started that would
    // outlive it: Improve runs lead process groups of their own (improve_run.rs).
    stopped();
    crate::improve_run::stop_all();
    crate::index_job::kill();
    std::process::exit(0);
}

/// Waits for Ctrl-C, or on Mac and Linux also SIGTERM: whichever comes first. If neither can be
/// listened for, waits for ever (as before).
fn stopped() {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let ctrl_c = tx.clone();
    tauri::async_runtime::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            let _ = ctrl_c.send(());
        }
    });
    #[cfg(unix)]
    {
        let term = tx.clone();
        tauri::async_runtime::spawn(async move {
            use tokio::signal::unix::{signal, SignalKind};
            if let Ok(mut s) = signal(SignalKind::terminate()) {
                s.recv().await;
                let _ = term.send(());
            }
        });
    }
    // `tx` stays alive here, so a listener that couldn't start never ends the wait.
    let _ = rx.recv();
    drop(tx);
}

// ---------------------------------------------------------------------------------------------
// Settings > Web view (desktop only)

#[derive(Serialize)]
pub struct WebStatus {
    on: bool,
    url: Option<String>,
    /// Where it listens, e.g. `127.0.0.1:4317`.
    listening: Option<String>,
    /// Reachable from other computers (bound to a LAN address or every interface, only when asked for with --host / GOVBOT_WEB_HOST).
    on_network: bool,
    error: Option<String>,
}

fn status_now() -> WebStatus {
    let r = running();
    WebStatus {
        on: r.is_some(),
        url: r.as_ref().map(|r| r.url.clone()),
        listening: r.as_ref().map(|r| r.bind.to_string()),
        on_network: r.as_ref().is_some_and(|r| !r.bind.ip().is_loopback()),
        error: LAST_ERROR.lock().unwrap_or_else(|e| e.into_inner()).clone(),
    }
}

#[tauri::command]
pub fn web_view_status() -> WebStatus {
    status_now()
}

/// Turn the web view on or off, and remember it for the next launch.
#[tauri::command]
pub fn web_view_set(app: AppHandle, on: bool) -> Result<WebStatus, String> {
    folder::set_setting("web_view", on.then_some(Value::Bool(true)))?;
    if on {
        let config = APP_CONFIG.get().cloned().unwrap_or_else(|| Ok(Config::default()))?;
        let assets = APP_ASSETS.get().cloned().ok_or("the app isn't ready yet")?;
        start(&config, Host::App(app), assets)?;
    } else {
        stop();
    }
    Ok(status_now())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(*k, HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn no_token_by_default() {
        assert!(api_ok(&headers(&[("host", "127.0.0.1:4317")]), None).is_ok());
        assert!(api_ok(&headers(&[("host", "192.168.251.79:4317"), ("origin", "http://192.168.251.79:4317"), ("sec-fetch-site", "same-origin")]), None).is_ok());
        // Other sites are still refused.
        assert_eq!(api_ok(&headers(&[("host", "127.0.0.1:4317"), ("origin", "https://evil.example")]), None).unwrap_err().0, StatusCode::FORBIDDEN);
        assert_eq!(api_ok(&headers(&[("host", "127.0.0.1:4317"), ("sec-fetch-site", "cross-site")]), None).unwrap_err().0, StatusCode::FORBIDDEN);
    }

    #[test]
    fn a_set_token_is_required() {
        let t = Some("0123456789abcdef0123");
        assert_eq!(api_ok(&headers(&[("host", "127.0.0.1:4317")]), t).unwrap_err().0, StatusCode::UNAUTHORIZED);
        assert_eq!(api_ok(&headers(&[("host", "127.0.0.1:4317"), (TOKEN_HEADER, "wrong")]), t).unwrap_err().0, StatusCode::UNAUTHORIZED);
        assert_eq!(api_ok(&headers(&[("host", "127.0.0.1:4317"), (TOKEN_HEADER, "0123456789abcdef0124")]), t).unwrap_err().0, StatusCode::UNAUTHORIZED);
        assert!(api_ok(&headers(&[("host", "127.0.0.1:4317"), (TOKEN_HEADER, t.unwrap())]), t).is_ok());
        // Our own page: same Origin, same-origin fetch.
        assert!(api_ok(&headers(&[("host", "127.0.0.1:4317"), ("origin", "http://127.0.0.1:4317"), ("sec-fetch-site", "same-origin"), (TOKEN_HEADER, t.unwrap())]), t).is_ok());
    }

    #[test]
    fn other_sites_are_refused_even_with_the_token() {
        let t = Some("0123456789abcdef0123");
        let bad_origin = headers(&[("host", "127.0.0.1:4317"), ("origin", "https://evil.example"), (TOKEN_HEADER, t.unwrap())]);
        assert_eq!(api_ok(&bad_origin, t).unwrap_err().0, StatusCode::FORBIDDEN);
        let other_port = headers(&[("host", "127.0.0.1:4317"), ("origin", "http://127.0.0.1:1420"), (TOKEN_HEADER, t.unwrap())]);
        assert_eq!(api_ok(&other_port, t).unwrap_err().0, StatusCode::FORBIDDEN);
        let cross = headers(&[("host", "127.0.0.1:4317"), ("sec-fetch-site", "cross-site"), (TOKEN_HEADER, t.unwrap())]);
        assert_eq!(api_ok(&cross, t).unwrap_err().0, StatusCode::FORBIDDEN);
        let same_site = headers(&[("host", "127.0.0.1:4317"), ("sec-fetch-site", "same-site"), (TOKEN_HEADER, t.unwrap())]);
        assert_eq!(api_ok(&same_site, t).unwrap_err().0, StatusCode::FORBIDDEN);
    }

    #[test]
    fn the_host_header_must_be_this_server() {
        assert!(host_ok(Some("127.0.0.1:4317"), 4317, true, &[]));
        assert!(host_ok(Some("localhost:4317"), 4317, true, &[]));
        assert!(host_ok(Some("[::1]:4317"), 4317, true, &[]));
        // DNS rebinding: an attacker's name pointed at 127.0.0.1.
        assert!(!host_ok(Some("evil.example:4317"), 4317, true, &[]));
        assert!(!host_ok(Some("127.0.0.1:80"), 4317, true, &[]));
        assert!(!host_ok(Some("127.0.0.1"), 4317, true, &[]));
        assert!(!host_ok(None, 4317, true, &[]));
        // A LAN address only when bound wider.
        assert!(!host_ok(Some("192.168.1.5:4317"), 4317, true, &[]));
        assert!(host_ok(Some("192.168.1.5:4317"), 4317, false, &[]));
        assert!(!host_ok(Some("evil.example:4317"), 4317, false, &[]));
        // Names the person allowed, port 80 written or not, and IPv6 in brackets.
        let allowed = vec!["govbot.internal".to_string()];
        assert!(host_ok(Some("govbot.internal"), 80, false, &allowed));
        assert!(host_ok(Some("GOVBOT.internal:80"), 80, false, &allowed));
        assert!(!host_ok(Some("govbot.internal"), 4317, false, &allowed));
        assert!(!host_ok(Some("evil.internal"), 80, false, &allowed));
        assert!(host_ok(Some("[2601:249:9200:98a0:308e:55ff:fe26:3063]"), 80, false, &[]));
        assert!(host_ok(Some("[2601:249:9200:98a0:308e:55ff:fe26:3063]:4317"), 4317, false, &[]));
        assert!(host_ok(Some("[::1]"), 80, true, &[]));
        assert!(!host_ok(Some("[::1"), 80, true, &[]));
        assert!(!host_ok(Some("[::1]x"), 80, true, &[]));
    }

    #[test]
    fn paths_cannot_leave_the_assets() {
        assert_eq!(asset_path("/").as_deref(), Some("/index.html"));
        assert_eq!(asset_path("/_app/immutable/x.js").as_deref(), Some("/_app/immutable/x.js"));
        assert_eq!(asset_path("/a%20b.png").as_deref(), Some("/a b.png"));
        for bad in ["/../etc/passwd", "/_app/../../secret", "/%2e%2e/etc/passwd", "/%2E%2E%2Fetc", "/..%2f..%2fetc", "/a\\..\\b", "/a%5c..%5cb", "/./x", "/x%00", "/%zz", "relative"] {
            assert_eq!(asset_path(bad), None, "{bad}");
        }
    }

    struct Fake;
    impl Assets<Wry> for Fake {
        fn get(&self, key: &AssetKey) -> Option<Cow<'_, [u8]>> {
            match key.as_ref() {
                "/index.html" => Some(Cow::Borrowed(b"<html>app</html>")),
                "/_app/immutable/a.js" => Some(Cow::Borrowed(b"js")),
                _ => None,
            }
        }
        fn iter(&self) -> Box<AssetsIter<'_>> {
            Box::new(std::iter::empty())
        }
        fn csp_hashes(&self, _: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> {
            Box::new([CspHash::Script("'sha256-abc'"), CspHash::Style("'sha256-def'")].into_iter())
        }
    }

    #[test]
    fn static_files_come_only_from_the_embedded_assets() {
        assert_eq!(static_file(&Fake, "/../../etc/passwd").status(), StatusCode::BAD_REQUEST);
        assert_eq!(static_file(&Fake, "/%2e%2e/%2e%2e/etc/passwd").status(), StatusCode::BAD_REQUEST);
        assert_eq!(static_file(&Fake, "/missing.js").status(), StatusCode::NOT_FOUND);
        let page = static_file(&Fake, "/");
        assert_eq!(page.status(), StatusCode::OK);
        let csp = page.headers()["content-security-policy"].to_str().unwrap().to_string();
        assert!(csp.contains("script-src 'self' 'sha256-abc'") && !csp.contains("sha256-def") && csp.contains("connect-src 'self'"), "{csp}");
        // A page route falls back to the one page.
        assert_eq!(static_file(&Fake, "/settings").status(), StatusCode::OK);
        let js = static_file(&Fake, "/_app/immutable/a.js");
        assert_eq!(js.headers()["content-type"], "text/javascript; charset=utf-8");
    }

    #[test]
    fn unknown_and_desktop_only_commands_are_not_dispatched() {
        let rt = tauri::async_runtime::block_on(async {
            (
                crate::dispatch(Host::Headless, "no_such_command", json!({})).await.is_none(),
                crate::dispatch(Host::Headless, "export_csv", json!({})).await.is_none(),
                crate::dispatch(Host::Headless, "web_view_set", json!({ "on": true })).await.is_none(),
                crate::dispatch(Host::Headless, "plugin:dialog|open", json!({})).await.is_none(),
            )
        });
        assert_eq!(rt, (true, true, true, true));
    }

    /// Every command in lib.rs's list is reachable from the browser (or listed desktop-only),
    /// and none is in both lists. Bad arguments come back as an error without running anything.
    #[test]
    fn every_command_is_reachable_or_desktop_only() {
        assert!(crate::WEB_COMMANDS.len() > 40);
        for name in crate::DESKTOP_ONLY {
            assert!(!crate::WEB_COMMANDS.contains(name), "{name} is in both lists");
        }
        for name in crate::WEB_COMMANDS {
            let r = tauri::async_runtime::block_on(crate::dispatch(Host::Headless, name, json!(42)));
            match r {
                Some(Err(Value::String(e))) => assert!(e.starts_with("bad arguments"), "{name}: {e}"),
                _ => panic!("{name} isn't dispatched"),
            }
        }
        // There is one invoke handler, the one `commands!` makes.
        let src = include_str!("lib.rs");
        assert_eq!(src.matches(concat!("generate_", "handler!")).count(), 1);
    }

    #[test]
    fn flags_then_environment_then_defaults() {
        let none = |_: &str| None;
        let l = Launch::parse(&[], none);
        assert!(!l.serve && !l.headless);
        assert_eq!(l.config, Ok(Config::default()));
        let args: Vec<String> = ["--serve", "--port", "5000", "--host=0.0.0.0"].iter().map(|s| s.to_string()).collect();
        let l = Launch::parse(&args, none);
        assert!(l.serve);
        assert_eq!(l.config.as_ref().unwrap().port, 5000);
        assert!(l.config.as_ref().unwrap().ip.is_unspecified());
        let env = |k: &str| match k {
            "GOVBOT_WEB_PORT" => Some("6000".into()),
            "GOVBOT_WEB_HOST" => Some("localhost".into()),
            "GOVBOT_WEB_TOKEN" => Some("a-fixed-token-for-a-container".into()),
            _ => None,
        };
        let l = Launch::parse(&["--headless".to_string()], env);
        assert!(l.serve && l.headless);
        let c = l.config.unwrap();
        assert_eq!((c.port, c.ip.is_loopback(), c.token.as_deref()), (6000, true, Some("a-fixed-token-for-a-container")));
        assert!(Launch::parse(&["--port".into(), "x".into()], none).config.is_err());
        assert!(Launch::parse(&[], |k: &str| (k == "GOVBOT_WEB_TOKEN").then(|| "short".to_string())).config.is_err());
        // A govbot:// link argument is left alone.
        assert!(!Launch::parse(&["govbot://bill/il/x".into()], none).serve);
        let args: Vec<String> = ["--serve", "--host", "::", "--allow-host", "Govbot.Internal", "--allow-host=a.lan,b.lan"].iter().map(|s| s.to_string()).collect();
        let c = Launch::parse(&args, none).config.unwrap();
        assert!(c.ip.is_unspecified() && c.ip.is_ipv6());
        assert_eq!(c.allowed_hosts, vec!["govbot.internal", "a.lan", "b.lan"]);
        let c = Launch::parse(&[], |k: &str| (k == "GOVBOT_WEB_ALLOWED_HOSTS").then(|| "x.lan, y.lan".to_string())).config.unwrap();
        assert_eq!(c.allowed_hosts, vec!["x.lan", "y.lan"]);
        assert!(Launch::parse(&["--allow-host".into(), "bad host/".into()], none).config.is_err());
    }

    #[test]
    fn the_url_names_the_bound_address() {
        let lan: SocketAddr = "192.168.251.79:4317".parse().unwrap();
        assert_eq!(url_for(lan, None, &[]), "http://192.168.251.79:4317/");
        assert_eq!(url_for(lan, Some("t"), &[]), "http://192.168.251.79:4317/?token=t");
        // A phone on the LAN sends that address as its Host: accepted on a LAN bind.
        assert!(host_ok(Some("192.168.251.79:4317"), 4317, false, &[]));
        let local: SocketAddr = "127.0.0.1:4317".parse().unwrap();
        assert_eq!(url_for(local, None, &[]), "http://127.0.0.1:4317/");
        let all: SocketAddr = "0.0.0.0:4317".parse().unwrap();
        assert!(!url_for(all, None, &[]).contains("0.0.0.0"));
        let v6_80: SocketAddr = "[::]:80".parse().unwrap();
        assert_eq!(url_for(v6_80, None, &["govbot.internal".to_string()]), "http://govbot.internal/");
        let v6: SocketAddr = "[2601:249:9200:98a0:308e:55ff:fe26:3063]:4317".parse().unwrap();
        assert_eq!(url_for(v6, None, &[]), "http://[2601:249:9200:98a0:308e:55ff:fe26:3063]:4317/");
    }

    #[test]
    fn command_calls_must_be_json() {
        assert!(is_json(&headers(&[("content-type", "application/json")])));
        assert!(is_json(&headers(&[("content-type", "application/json; charset=utf-8")])));
        assert!(!is_json(&headers(&[("content-type", "text/plain")])));
        assert!(!is_json(&headers(&[("content-type", "application/x-www-form-urlencoded")])));
        assert!(!is_json(&headers(&[])));
    }

    #[test]
    fn last_segment_of_a_command_path() {
        assert_eq!(last_segment("jobs::jobs_list"), "jobs_list");
        assert_eq!(last_segment("jobs :: jobs_list"), "jobs_list");
        assert_eq!(last_segment("setup"), "setup");
    }
}
