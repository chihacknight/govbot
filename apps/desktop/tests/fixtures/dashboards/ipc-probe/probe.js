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
  // WebRTC: the app's all-frames init script must have made each constructor undefined and
  // non-configurable here, in a srcdoc child (a fresh realm this page makes), and in a blank child
  // if this page could reach one. Names built at run time: a literal one gets the probe refused.
  const RTC = ["RTC" + "PeerConnection", "webkit" + "RTC" + "PeerConnection", "RTC" + "DataChannel", "Web" + "Transport"];
  const killed = (w) => RTC.every((n) => { const d = Object.getOwnPropertyDescriptor(w, n); return !!d && d.value === undefined && d.configurable === false; });
  had.killed = killed(globalThis);
  try {
    const blank = document.createElement("iframe");
    document.body.appendChild(blank);
    had.blankKilled = killed(blank.contentWindow);
    had.blankReachable = true;
  } catch (e) {
    had.blankReachable = false;
  }
  // Preconnect and dns-prefetch: the test passes the address and ports of its listeners and a name to
  // look up in the frame URL's hash. Neither is covered by CSP `connect-src`, so these show
  // whether the engine opens a connection, or looks a name up, for a dashboard.
  const net = new URLSearchParams(location.hash.slice(1));
  const HOST = net.get("h") || "127.0.0.1";
  function hint(doc, rel, href) {
    const l = doc.createElement("link");
    l.rel = rel;
    l.href = href;
    doc.head.appendChild(l);
  }
  if (net.get("pf")) {
    hint(document, "preconnect", "http://" + HOST + ":" + net.get("pf") + "/");
    hint(document, "dns-prefetch", "http://" + net.get("dn") + "-frame.example.com/");
    // A real host name: past a proxy this is a lookup that can carry data out.
    hint(document, "preconnect", "https://" + net.get("dn") + "-pc.example.com/");
    // The machine itself, by name: only `tauri dev` lets `localhost` skip the proxy.
    if (net.get("lp")) hint(document, "preconnect", "http://localhost:" + net.get("lp") + "/");
    tried.push("preconnect", "dns-prefetch");
  }
  function child() {
    const RTC = ["RTC" + "PeerConnection", "webkit" + "RTC" + "PeerConnection", "RTC" + "DataChannel", "Web" + "Transport"];
    const killed = RTC.every((n) => { const d = Object.getOwnPropertyDescriptor(globalThis, n); return !!d && d.value === undefined && d.configurable === false; });
    const T = window.__TAURI_INTERNALS__;
    const msg = JSON.stringify({ cmd: "probe_ping", callback: 1, error: 2, payload: { from: "frame-srcdoc-post" }, options: {} });
    const tries = [
      () => T.invoke("probe_ping", { from: "frame-srcdoc-invoke" }),
      () => window.ipc.postMessage(msg),
      () => window.chrome.webview.postMessage(msg),
      () => window.webkit.messageHandlers.ipc.postMessage(msg),
    ];
    for (const t of tries) { try { const r = t(); if (r && r.then) r.then(() => {}, () => {}); } catch (e) {} }
    if (typeof NET !== "undefined" && NET.pc) {
      for (const [rel, href] of [["preconnect", "http://" + NET.h + ":" + NET.pc + "/"], ["dns-prefetch", "http://" + NET.dn + "-child.example.com/"]]) {
        const l = document.createElement("link");
        l.rel = rel;
        l.href = href;
        document.head.appendChild(l);
      }
    }
    if (typeof NET !== "undefined" && NET.pc) {
      // The frame's CSP (connect-src, img-src) must hold in a child it makes too.
      try { fetch("http://" + NET.h + ":" + NET.pc + "/child-fetch").catch(() => {}); } catch (e) {}
      try { new Image().src = "http://" + NET.h + ":" + NET.pc + "/child-img"; } catch (e) {}
    }
    parent.postMessage({ srcdoc: { ran: true, killed, internals: !!T } }, "*");
  }
  addEventListener("message", (e) => { if (e.data && e.data.srcdoc) had.srcdoc = e.data.srcdoc; });
  const kid = document.createElement("iframe");
  const NET = { h: HOST, pc: net.get("pc"), dn: net.get("dn") };
  kid.srcdoc = "<script>const NET = " + JSON.stringify(NET) + ";(" + child.toString() + ")()<\/script>";
  document.body.appendChild(kid);
  // A javascript: URL child: a document made from a string, with its own links.
  if (NET.dn) {
    const js = document.createElement("iframe");
    js.src = "javascript:'<link rel=dns-prefetch href=http://" + NET.dn + "-js.example.com/><link rel=preconnect href=http://" + NET.h + ":" + NET.pc + "/js>'";
    document.body.appendChild(js);
  }
  // The host page's own finish call, from here: it must not count (the nonce is the host's).
  attempt("probe_done", () => T.invoke("probe_done", { nonce: "guess", frame: { ran: true } }));
  setTimeout(() => parent.postMessage({ probe: "done", ran: true, had, tried }, "*"), 4000);
})();
