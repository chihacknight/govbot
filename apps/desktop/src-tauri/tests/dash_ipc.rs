//! A dashboard frame must never reach the app's commands (security notes, "Tauri IPC").
//!
//! Tauri counts `govbot-dash` as one of the app's own origins, and on Windows WebView2 puts
//! Tauri's `invoke` into every frame. So this runs the real thing: the app's own config and
//! capabilities, a real webview, the real `govbot-dash` handler, and a page holding the
//! `ipc-probe` dashboard (`tests/fixtures/dashboards/ipc-probe`) in the host's sandboxed frame. The
//! frame calls `probe_ping` by every IPC route there is; the page calls it once as a control.
//! It passes when the control reached Rust and nothing from the frame did. It also checks the
//! all-frames WebRTC removal (`dash_frame::frame_guard`): in the frame, in a `srcdoc` child the
//! frame makes (which tries the IPC routes too), and in a blank child if the frame can reach one.
//!
//! It opens a window, so it runs only with `GOVBOT_DASH_IPC_TEST=1` (Linux needs a display, e.g.
//! `xvfb-run`). Run it on every Desktop build on each platform, not only on Tauri or wry updates:
//! `GOVBOT_DASH_IPC_TEST=1 cargo test --test dash_ipc`. Exit code 0 is a pass.

use std::sync::Mutex;
use std::time::Duration;
use tauri::{WebviewUrl, WebviewWindowBuilder};

static TRACE: Mutex<Vec<String>> = Mutex::new(Vec::new());
static NONCE: Mutex<String> = Mutex::new(String::new());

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
    let webrtc_gone = had["killed"] == true
        && had["srcdoc"]["ran"] == true
        && had["srcdoc"]["killed"] == true
        && (had["blankReachable"] == false || had["blankKilled"] == true);
    println!("what the frame had and tried: {frame}");
    println!("calls that reached Rust: {calls:?}");
    let verdict = if !control {
        "FAIL: the page's own call never reached Rust, so this run proves nothing"
    } else if !ran {
        "FAIL: the dashboard frame never ran its tries"
    } else if !from_frame.is_empty() {
        "FAIL: a dashboard frame reached the app's commands"
    } else if !webrtc_gone {
        "FAIL: WebRTC constructors are still there in a dashboard frame or a child it made"
    } else {
        "pass: no call from the dashboard frame reached Rust, and WebRTC is gone in it and its children"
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
    let frame = desktop_lib::dash_frame::frame_url(&ws, "ipc-probe", "index.html", windows).expect("a frame URL for the probe");
    let nonce: String = format!("{:x}{:x}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
    *NONCE.lock().unwrap() = nonce.clone();
    let page = format!(
        r#"<!doctype html><meta charset="utf-8"><title>dash_ipc</title><p>dash_ipc running</p>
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
            std::thread::spawn(move || responder.respond(desktop_lib::dash_frame::respond(&ws, &req, cfg!(windows))));
        })
        .register_uri_scheme_protocol("probe-host", move |_ctx, _req| {
            tauri::http::Response::builder().header("Content-Type", "text/html; charset=utf-8").body(page.clone().into_bytes()).unwrap()
        })
        .plugin(desktop_lib::dash_frame::frame_guard())
        .invoke_handler(tauri::generate_handler![probe_ping, probe_done])
        .setup(move |app| {
            let url = if windows { "http://probe-host.localhost/" } else { "probe-host://localhost/" };
            WebviewWindowBuilder::new(app, "main", WebviewUrl::CustomProtocol(url.parse().unwrap())).title("dash_ipc").build()?;
            desktop_lib::dash_frame::engine_switches(app);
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
