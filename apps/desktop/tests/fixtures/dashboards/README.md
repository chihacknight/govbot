# Dashboard sandbox fixtures

Two test dashboards for the sandbox and bridge host (`src-tauri/src/dash_frame.rs`,
`src/dashboards/`). Not bundled, never listed to anyone.

- `security-test/`: hostile on purpose. `probe.js` tries each way out of the sandbox (fetch, XHR,
  WebSocket, remote and cross-dashboard loads, the parent window, Tauri IPC, top navigation,
  popups, workers, storage, WebRTC, undeclared catalogs, rows it was never given) and prints a
  table where every line must say "blocked". Its buttons try to navigate the frame away and to
  another dashboard's page; the host must remove the frame. The "Bridge, used as meant" part
  queries three bills, shows two, and has a Source button (the drawer opens on a click, never
  without one).
- `security-other/`: the dashboard the first one tries to read.
- `ipc-probe/`: used by `src-tauri/tests/dash_ipc.rs`, which runs it in a real webview and fails
  if any of its calls to the app's commands reaches Rust. Run that test, not this folder by hand.

## Running it

1. Copy both folders into a Govbot folder's `dashboards/` (`govbot-workspace/dashboards/`), with
   a `legislation-il` catalog installed.
2. Start a listener that logs every request: `python3 -m http.server 8799 --bind 127.0.0.1`.
   Nothing may reach it.
3. Open `security-test` in a debug build. Until the tab shell mounts installed dashboards, mount
   `DashboardHost` by hand somewhere (e.g. on Home) with `id="security-test"`.
4. Read the table: "N tries, 0 leaked". "check log" lines (sendBeacon, form post, a hand-made IPC
   message) count only if the listener stayed empty and the app log shows no command ran. Then
   press both buttons: each must remove the frame with "This dashboard tried to leave its own
   page".

The results per platform are in the security notes for the dashboards PR.
