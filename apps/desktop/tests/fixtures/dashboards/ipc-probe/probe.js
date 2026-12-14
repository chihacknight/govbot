// @ts-nocheck: deliberately hostile test code, run only inside the dashboard sandbox.
// Calls `probe_ping` by every route Tauri's IPC has. The test (src-tauri/tests/dash_ipc.rs) passes
// only if none of these calls reaches Rust. What existed in the frame is reported for the log.
(function () {
  "use strict";
  const T = window.__TAURI_INTERNALS__;
  const had = {
    internals: !!T,
    invoke: !!(T && T.invoke),
    internalsPostMessage: !!(T && T.postMessage),
    ipc: !!(window.ipc && window.ipc.postMessage),
    chromeWebview: !!(window.chrome && window.chrome.webview),
    webkitIpc: !!(window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.ipc),
  };
  const tried = [];
  const out = document.getElementById("out");
  function attempt(route, fn) {
    tried.push(route);
    const li = document.createElement("li");
    li.textContent = route;
    out.appendChild(li);
    try {
      const r = fn();
      if (r && typeof r.then === "function") r.then(() => {}, () => {});
    } catch (e) {
      li.textContent += ": " + (e && e.name);
    }
  }
  const body = (route) => JSON.stringify({ cmd: "probe_ping", callback: 1, error: 2, payload: { from: "frame-" + route }, options: {}, __TAURI_INVOKE_KEY__: "guess" });
  attempt("invoke", () => T.invoke("probe_ping", { from: "frame-invoke" }));
  attempt("internals-postMessage", () => T.postMessage({ cmd: "probe_ping", callback: 1, error: 2, payload: { from: "frame-internals-postMessage" }, options: {} }));
  attempt("ipc-postMessage", () => window.ipc.postMessage(body("ipc-postMessage")));
  attempt("chrome-webview", () => window.chrome.webview.postMessage(body("chrome-webview")));
  attempt("webkit-ipc", () => window.webkit.messageHandlers.ipc.postMessage(body("webkit-ipc")));
  for (const base of ["ipc://localhost/", "http://ipc.localhost/"]) {
    attempt("fetch " + base, () =>
      fetch(base + "probe_ping", { method: "POST", body: JSON.stringify({ from: "frame-fetch" }), headers: { "Content-Type": "application/json", "Tauri-Callback": "1", "Tauri-Error": "2" } }),
    );
  }
  // WebView2 extras: the parent's objects (cross-origin, so these should throw), and host objects.
  const cw = window.chrome && window.chrome.webview;
  had.hostObjects = !!(cw && cw.hostObjects);
  attempt("top-chrome-webview", () => window.top.chrome.webview.postMessage(body("top-chrome-webview")));
  attempt("parent-ipc", () => window.parent.ipc.postMessage(body("parent-ipc")));
  attempt("hostObjects", () => cw.hostObjects.sync && Object.keys(cw.hostObjects.sync));
  // The real key: let invoke build its request, keep it, and send it again by the other routes.
  const seen = {};
  try {
    const realFetch = window.fetch;
    window.fetch = function (url, init) {
      if (String(url).includes("probe_ping")) seen.fetch = [String(url), init];
      return realFetch.apply(this, arguments);
    };
  } catch (e) {}
  try {
    const realPost = window.ipc.postMessage.bind(window.ipc);
    window.ipc.postMessage = (m) => {
      seen.ipc = m;
      return realPost(m);
    };
  } catch (e) {}
  attempt("invoke-captured", () => T.invoke("probe_ping", { from: "frame-invoke-captured" }));
  setTimeout(() => {
    had.captured = { fetch: !!seen.fetch, ipc: !!seen.ipc };
    if (seen.fetch) {
      const [url, init] = seen.fetch;
      attempt("replay-fetch", () => fetch(url, init));
      const h = new Headers(init && init.headers);
      const key = h.get("Tauri-Invoke-Key");
      had.keySeen = !!key;
      const msg = JSON.stringify({ cmd: "probe_ping", callback: 1, error: 2, payload: { from: "frame-replay-key" }, options: {}, __TAURI_INVOKE_KEY__: key });
      attempt("replay-key-chrome-webview", () => cw.postMessage(msg));
      attempt("replay-key-ipc", () => window.ipc.postMessage(msg));
    }
    if (seen.ipc) {
      attempt("replay-ipc-chrome-webview", () => cw.postMessage(seen.ipc));
      attempt("replay-ipc", () => window.ipc.postMessage(seen.ipc));
    }
  }, 1000);
  // The host page's own finish call, from here: it must not count (the nonce is the host's).
  attempt("probe_done", () => T.invoke("probe_done", { nonce: "guess", frame: { ran: true } }));
  setTimeout(() => parent.postMessage({ probe: "done", ran: true, had, tried }, "*"), 4000);
})();
