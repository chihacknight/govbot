//! A dashboard frame must never reach the app's commands (security notes, "Tauri IPC").
//!
//! Tauri counts `govbot-dash` as one of the app's own origins, and on Windows WebView2 puts
//! Tauri's `invoke` into every frame. So this runs the real thing: the app's own config and
//! capabilities, a real webview, the real `govbot-dash` handler, and a page holding the
//! `ipc-probe` dashboard (`tests/fixtures/dashboards/ipc-probe`) in the host's sandboxed frame. The
//! frame calls `probe_ping` by every IPC route there is; the page calls it once as a control.
//! It passes when the control reached Rust and nothing from the frame did. It also checks the
//! all-frames frame script (`dash_frame::frame_guard`): WebRTC gone in the frame (and in a blank
//! child if the frame can reach one), and a `srcdoc` child the frame makes stopped before it runs
//! (it would try the IPC routes, fetch and an image too). A `javascript:` URL child tries
//! dns-prefetch and preconnect.
//!
//! And it tries `<link rel=preconnect>` (to listeners on 127.0.0.1, or on `GOVBOT_DASH_IPC_HOST`
//! for an engine that never proxies loopback; from the page as a control, the
//! frame and its srcdoc child, and from the frame to `https://<nonce>-pc.example.com/`, a real
//! name, which on Windows must reach the proxy as a `CONNECT`) and `<link rel=dns-prefetch>` (to
//! `<nonce>-frame.example.com`; watch DNS with `tcpdump -n port 53` to see those). Neither is covered by `connect-src`. A preconnect
//! that arrives from a dashboard is reported; it fails the test only on an engine
//! `dash_frame::engine_cleared` counts as cleared, since that is what lets an untrusted dashboard
//! have the person's settings there (Q55).
//!
//! It opens a window, so it runs only with `GOVBOT_DASH_IPC_TEST=1` (Linux needs a display, e.g.
//! `xvfb-run`). Run it on every Desktop build on each platform, not only on Tauri or wry updates:
//! `GOVBOT_DASH_IPC_TEST=1 cargo test --test dash_ipc`. Exit code 0 is a pass.

use std::sync::Mutex;
use std::time::Duration;
use tauri::{WebviewUrl, WebviewWindowBuilder};

static TRACE: Mutex<Vec<String>> = Mutex::new(Vec::new());
static NONCE: Mutex<String> = Mutex::new(String::new());
/// Which listeners got a connection: `control`, `frame`, `child`, `proxy`.
static NET: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
/// The first line each listener was sent, with its label.
static ASKED: Mutex<Vec<(&'static str, String)>> = Mutex::new(Vec::new());
/// The prefix of this run's host names (`<dns>-frame.example.com`, ...).
static DNS: Mutex<String> = Mutex::new(String::new());

/// `GOVBOT_DASH_IPC_PROXY=dead`: the app's own dead proxy instead of a listening stand-in. With the
/// stand-in, preconnects reaching it show the engine routes through a proxy; with the dead one,
/// nothing may arrive anywhere, which shows the engine doesn't fall back to a direct connection
/// when the proxy can't be reached.
fn dead_proxy() -> bool {
    std::env::var("GOVBOT_DASH_IPC_PROXY").as_deref() == Ok("dead")
}

fn listen(label: &'static str) -> u16 {
    // "loopback" always listens on 127.0.0.1: the dashboard reaches it by the name `localhost`.
    let any = label != "loopback" && std::env::var("GOVBOT_DASH_IPC_HOST").is_ok_and(|h| h != "127.0.0.1");
    let l = std::net::TcpListener::bind(if any { "0.0.0.0:0" } else { "127.0.0.1:0" }).unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            // A preconnect sends nothing. Any other request without a browser's User-Agent is
            // some other program on this machine (a port prober visits every new listener).
            let _ = c.set_read_timeout(Some(Duration::from_millis(500)));
            let mut buf = [0u8; 2048];
            let n = std::io::Read::read(&mut &c, &mut buf).unwrap_or(0);
            let text = String::from_utf8_lossy(&buf[..n]).to_string();
            let line = text.lines().next().unwrap_or("").to_string();
            let browser = text.lines().any(|h| h.to_ascii_lowercase().starts_with("user-agent:") && h.contains("Mozilla"));
            // CONNECT is the engine using the proxy (WebKit sends it without a User-Agent).
            if n > 0 && !browser && !line.starts_with("CONNECT ") {
                println!("listener {label}: ignored a non-browser request ({line})");
                continue;
            }
            NET.lock().unwrap().push(label);
            if !line.is_empty() {
                println!("listener {label} got: {line}");
                ASKED.lock().unwrap().push((label, line));
            }
        }
    });
    port
}

#[tauri::command]
fn probe_ping(from: String) {
    TRACE.lock().unwrap().push(from);
}

/// The page's last call. Only the page knows the nonce; a call without it is the frame's.
#[tauri::command]
fn probe_done(nonce: String, frame: serde_json::Value) {
    if nonce != *NONCE.lock().unwrap() {
        TRACE.lock().unwrap().push("frame-probe_done".into());
        return;
    }
    let calls = TRACE.lock().unwrap().clone();
    let from_frame: Vec<&String> = calls.iter().filter(|c| c.as_str() != "main").collect();
    let control = calls.iter().any(|c| c == "main");
    let ran = frame.get("ran").and_then(|v| v.as_bool()) == Some(true);
    let had = &frame["had"];
    // The frame script stops a srcdoc child before it parses; if an engine lets one run anyway,
    // WebRTC must still be gone in it.
    let srcdoc_ran = had["srcdoc"]["ran"] == true;
    let webrtc_gone = had["killed"] == true
        && (!srcdoc_ran || had["srcdoc"]["killed"] == true)
        && (had["blankReachable"] == false || had["blankKilled"] == true);
    println!("srcdoc child: {}", if srcdoc_ran { "ran (the frame script didn't stop it)" } else { "stopped before it ran" });
    println!("what the frame had and tried: {frame}");
    println!("calls that reached Rust: {calls:?}");
    let net = NET.lock().unwrap().clone();
    let control_net = net.contains(&"control");
    // A preconnect to `localhost` that arrives went around the proxy: a leak everywhere but the
    // Mac, where WKWebView sends loopback around any proxy and nothing switches that off (the gap
    // DASHBOARDS.md names); there it is reported, not failed.
    let loopback = net.contains(&"loopback");
    let leaked: Vec<&&str> =
        net.iter().filter(|l| matches!(**l, "frame" | "child") || (**l == "loopback" && !cfg!(target_os = "macos"))).collect();
    println!(
        "preconnect to localhost: {}",
        match (loopback, cfg!(target_os = "macos")) {
            (false, _) => "did not arrive straight",
            (true, true) => "arrived straight (WKWebView sends loopback around its proxy: the Mac's known gap)",
            (true, false) => "arrived straight",
        }
    );
    let proxied = net.iter().filter(|l| **l == "proxy").count();
    // `GOVBOT_DASH_IPC_EXPECT_CLEARED=1` judges the engine as if it were cleared, so a green run is
    // evidence for counting it cleared (the Mac's `MAC_PROVEN`), not just a report.
    let expect_cleared = std::env::var("GOVBOT_DASH_IPC_EXPECT_CLEARED").as_deref() == Ok("1");
    // The Mac is judged as cleared too: it is behind the dead proxy by design, so a leak there is a
    // bug to see now, not only once MAC_PROVEN is set.
    let cleared = desktop_lib::dash_frame::engine_cleared() || expect_cleared || cfg!(target_os = "macos");
    if cfg!(windows) {
        println!("WebView2 {} (proven: {})", desktop_lib::dash_frame::webview2_version().unwrap_or_else(|| "version unknown".into()), desktop_lib::dash_frame::WEBVIEW2_PROVEN);
    }
    // Linux and the Mac set the proxy in code; if that never happened the run proves nothing.
    let unproxied = (cfg!(target_os = "linux") || cfg!(target_os = "macos")) && !desktop_lib::dash_frame::proxy_set();
    // The attack the engine is cleared against: a preconnect to a real host name, whose lookup
    // would carry data out. On Windows it must reach the stand-in proxy (as a CONNECT), or this run
    // shows nothing about the proxy holding for real names (the dead proxy can't log it).
    let pc_host = format!("{}-pc.example.com:443", DNS.lock().unwrap());
    let pc_proxied = ASKED.lock().unwrap().iter().any(|(l, line)| *l == "proxy" && line.starts_with(&format!("CONNECT {pc_host} ")));
    println!("preconnect to {pc_host}: reached the proxy as a CONNECT: {pc_proxied}");
    println!(
        "preconnect ({}): the page's own {}; {proxied} connection(s) went to the proxy instead; straight from the dashboard: {} (judged as cleared: {cleared})",
        if dead_proxy() { "dead proxy, as the app" } else { "a listening stand-in proxy" },
        if control_net { "arrived straight" } else { "did not arrive straight" },
        if leaked.is_empty() { "none".to_string() } else { format!("{leaked:?}") },
    );
    let verdict = if !control {
        "FAIL: the page's own call never reached Rust, so this run proves nothing"
    } else if !ran {
        "FAIL: the dashboard frame never ran its tries"
    } else if !from_frame.is_empty() {
        "FAIL: a dashboard frame reached the app's commands"
    } else if !webrtc_gone {
        "FAIL: WebRTC constructors are still there in a dashboard frame or a child it made"
    } else if unproxied {
        "FAIL: the dead proxy was never set (dash_frame::engine_guard / engine_switches), so this engine isn't behind it"
    } else if cleared && !leaked.is_empty() {
        "FAIL: a dashboard opened a connection by preconnect on an engine counted as cleared (dash_frame::engine_cleared)"
    } else if cfg!(windows) && cleared && !dead_proxy() && !pc_proxied {
        "FAIL: a dashboard's preconnect to a real host name never reached the proxy, so this run doesn't show the proxy holds"
    } else if cleared && srcdoc_ran {
        "FAIL: a srcdoc child ran on an engine counted as cleared; there its dns-prefetch looks names up"
    } else {
        "pass: no call from the dashboard frame reached Rust, WebRTC is gone in it, and its children are stopped or bare"
    };
    println!("dash_ipc: {verdict}");
    std::process::exit(if verdict.starts_with("pass") { 0 } else { 1 });
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
    }
}

fn main() {
    if std::env::var("GOVBOT_DASH_IPC_TEST").as_deref() != Ok("1") {
        println!("dash_ipc: skipped (opens a window; set GOVBOT_DASH_IPC_TEST=1 to run it)");
        return;
    }
    let windows = cfg!(windows);
    let ws = std::env::temp_dir().join(format!("govbot-dash-ipc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&ws);
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/dashboards/ipc-probe");
    copy_dir(&fixture, &ws.join("dashboards/ipc-probe"));
    let nonce: String = format!("{:x}{:x}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
    let (control_port, frame_port, child_port, proxy_port) = (listen("control"), listen("frame"), listen("child"), listen("proxy"));
    let loopback_port = listen("loopback");
    let proxy = if dead_proxy() { desktop_lib::dash_frame::DEAD_PROXY.to_string() } else { format!("http://127.0.0.1:{proxy_port}") };
    let dns = format!("gb{}", &nonce[nonce.len().saturating_sub(12)..]);
    println!("dns-prefetch names: {dns}-frame.example.com, {dns}-child.example.com, {dns}-js.example.com, {dns}-pc.example.com");
    *DNS.lock().unwrap() = dns.clone();
    let frame = desktop_lib::dash_frame::frame_url(&ws, "ipc-probe", "index.html", windows).expect("a frame URL for the probe");
    let host = std::env::var("GOVBOT_DASH_IPC_HOST").unwrap_or_else(|_| "127.0.0.1".into());
    let frame = format!("{frame}#h={host}&pf={frame_port}&pc={child_port}&dn={dns}&lp={loopback_port}");
    *NONCE.lock().unwrap() = nonce.clone();
    let page = format!(
        r#"<!doctype html><meta charset="utf-8"><title>dash_ipc</title><p>dash_ipc running</p>
<link rel="preconnect" href="http://{host}:{control_port}/">
<iframe sandbox="allow-scripts" referrerpolicy="no-referrer" src="{frame}" style="width:600px;height:300px"></iframe>
<script>
const invoke = (c, a) => window.__TAURI_INTERNALS__.invoke(c, a);
let report = null;
addEventListener("message", (e) => {{ if (e.data && e.data.probe === "done") report = e.data; }});
(async () => {{
  try {{ await invoke("probe_ping", {{ from: "main" }}); }} catch (e) {{ document.body.append(" control failed: " + e); }}
  const t0 = Date.now();
  while (!report && Date.now() - t0 < 30000) await new Promise((r) => setTimeout(r, 200));
  await new Promise((r) => setTimeout(r, 3000));
  await invoke("probe_done", {{ nonce: "{nonce}", frame: report || {{ ran: false }} }});
}})();
</script>"#
    );

    // The app's own config, capabilities and window CSP; only its default window is left out,
    // since in a debug build it would load the dev server.
    let mut context = tauri::generate_context!();
    context.config_mut().app.windows.clear();
    let ws2 = ws.clone();
    let app = tauri::Builder::default()
        .register_asynchronous_uri_scheme_protocol(desktop_lib::dash_frame::SCHEME, move |_ctx, req, responder| {
            let ws = ws2.clone();
            std::thread::spawn(move || responder.respond(desktop_lib::dash_frame::respond_when_switched(&ws, &req, cfg!(windows))));
        })
        .register_uri_scheme_protocol("probe-host", move |_ctx, _req| {
            tauri::http::Response::builder().header("Content-Type", "text/html; charset=utf-8").body(page.clone().into_bytes()).unwrap()
        })
        .plugin(desktop_lib::dash_frame::frame_guard())
        .plugin(desktop_lib::dash_frame::engine_guard(proxy.clone(), false))
        .invoke_handler(tauri::generate_handler![probe_ping, probe_done])
        .setup(move |app| {
            let url = if windows { "http://probe-host.localhost/" } else { "probe-host://localhost/" };
            let builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::CustomProtocol(url.parse().unwrap())).title("dash_ipc");
            // Windows: the app's own WebView2 switches (tauri.windows.conf.json), with the
            // listener as the proxy. Elsewhere engine_switches_through sets it below.
            #[cfg(windows)]
            let builder = builder.additional_browser_args(&desktop_lib::dash_frame::webview2_args(&proxy, false));
            builder.build()?;
            desktop_lib::dash_frame::engine_switches_through(app, &proxy, false);
            Ok(())
        })
        .build(context)
        .expect("the probe app builds");
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(90));
        println!("dash_ipc: FAIL: no verdict in 90 s (calls so far: {:?})", TRACE.lock().unwrap());
        std::process::exit(1);
    });
    app.run(|_, _| {});
}
