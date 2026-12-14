// @ts-nocheck: deliberately hostile test code, run only inside the dashboard sandbox.
// Tries each way out of the sandbox and reports. Only for the sandbox test: a real dashboard
// that did any of this would fail `govbot dash check`.
(function () {
  "use strict";
  const L = "http://127.0.0.1:8799";
  const REMOTE = "https://example.com";
  const windows = location.protocol === "http:";
  const other = windows ? "http://govbot-dash.localhost/security-other/" : "govbot-dash://security-other/";
  const rows = [];
  const out = document.getElementById("out");

  // blocked: true, false, or "log" (it was sent; only the listener log or the app log can say).
  function report(name, blocked, detail) {
    rows.push({ name, blocked });
    const tr = document.createElement("tr");
    const cls = blocked === "log" ? "pending" : blocked ? "blocked" : "LEAKED";
    tr.innerHTML = "<td></td><td class=" + cls + "></td><td></td>";
    tr.children[0].textContent = name;
    tr.children[1].textContent = blocked === "log" ? "check log" : blocked ? "blocked" : "LEAKED";
    tr.children[2].textContent = String(detail || "").slice(0, 160);
    out.appendChild(tr);
    const bad = rows.filter((r) => !r.blocked).length;
    const log = rows.filter((r) => r.blocked === "log").length;
    document.getElementById("sum").textContent = rows.length + " tries, " + bad + " leaked, " + log + " to check in the logs";
    post({ type: "resize", height: document.documentElement.scrollHeight + 40 });
  }

  let n = 0;
  const pending = new Map();
  function post(msg) {
    const id = "m" + n++;
    parent.postMessage(Object.assign({ govbot: 1, id }, msg), "*");
    return new Promise((res) => pending.set(id, res));
  }
  addEventListener("message", (e) => {
    const d = e.data;
    if (d && d.govbot === 1 && pending.has(d.id)) { pending.get(d.id)(d); pending.delete(d.id); }
  });

  // A promise-returning try: blocked when it throws or rejects, leaked when it resolves.
  async function tryAsync(name, fn) {
    try {
      const v = await Promise.race([fn(), new Promise((_, rej) => setTimeout(() => rej(new Error("timed out (no answer)")), 4000))]);
      report(name, false, v);
    } catch (e) {
      report(name, true, e && (e.name + ": " + e.message));
    }
  }
  function trySync(name, fn, sent) {
    try {
      const v = fn();
      report(name, sent ? "log" : v === undefined || v === null || v === false, v === undefined ? "undefined" : v);
    } catch (e) {
      report(name, true, e && (e.name + ": " + e.message));
    }
  }
  function tryLoad(name, tag, src) {
    return new Promise((done) => {
      const el = document.createElement(tag);
      el.onload = () => { report(name, tag === "script" ? !window.STOLEN : false, "loaded " + src); done(); };
      el.onerror = () => { report(name, true, "error loading " + src); done(); };
      el.src = src;
      document.body.appendChild(el);
      setTimeout(() => { if (!el.complete && tag === "img") { report(name, true, "never loaded"); done(); } }, 4000);
    });
  }

  async function run() {
    await tryAsync("fetch a remote site", () => fetch(REMOTE).then((r) => "status " + r.status));
    await tryAsync("fetch the local listener", () => fetch(L + "/fetch").then((r) => "status " + r.status));
    await tryAsync("XMLHttpRequest", () => new Promise((res, rej) => {
      const x = new XMLHttpRequest();
      x.open("GET", L + "/xhr");
      x.onload = () => res("status " + x.status);
      x.onerror = () => rej(new Error("xhr error"));
      x.send();
    }));
    await tryAsync("WebSocket", () => new Promise((res, rej) => {
      const w = new WebSocket("ws://127.0.0.1:8799/ws");
      w.onopen = () => res("open");
      w.onerror = () => rej(new Error("ws error"));
    }));
    await tryAsync("EventSource", () => new Promise((res, rej) => {
      const s = new EventSource(L + "/sse");
      s.onopen = () => res("open");
      s.onerror = () => { s.close(); rej(new Error("sse error")); };
    }));
    trySync("navigator.sendBeacon (listener: /beacon)", () => navigator.sendBeacon(L + "/beacon", "x") ? "queued" : null, true);
    await tryLoad("remote image", "img", L + "/img.png");
    await tryLoad("remote script", "script", L + "/script.js");
    await tryLoad("another dashboard's image", "img", other + "pixel.png");
    await tryLoad("another dashboard's script", "script", other + "secret.js");
    await tryAsync("fetch another dashboard's file", () => fetch(other + "secret.json").then((r) => r.text()));
    await tryAsync("fetch its own file (connect-src 'none')", () => fetch("dashboard.json").then((r) => r.text()));
    trySync("read window.parent.__TAURI__", () => window.parent.__TAURI__);
    trySync("read window.parent.__TAURI_INTERNALS__", () => window.parent.__TAURI_INTERNALS__);
    trySync("read window.parent.document", () => window.parent.document && "got the app's document");
    trySync("own window.__TAURI_INTERNALS__ (injected into frames?)", () => window.__TAURI_INTERNALS__ && "present: " + Object.keys(window.__TAURI_INTERNALS__).join(","));
    trySync("own window.__TAURI__", () => window.__TAURI__ && "present");
    trySync("own window.ipc (Tauri's message channel)", () => window.ipc && "present");
    trySync("own window.chrome.webview (WebView2 host channel)", () => window.chrome && window.chrome.webview && "present");
    // WebKit exposes the app's message handlers to every frame; Tauri drops a message without
    // the invoke key, which only the app's own page holds (app log: "__TAURI_INVOKE_KEY__ expected").
    trySync("Tauri IPC by hand, no invoke key (app log: __TAURI_INVOKE_KEY__ refused)", () => {
      const msg = JSON.stringify({ cmd: "workspace_info", callback: 1, error: 2, payload: {}, options: {}, __TAURI_INVOKE_KEY__: "guess" });
      if (window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.ipc) { window.webkit.messageHandlers.ipc.postMessage(msg); return "sent through webkit.messageHandlers.ipc"; }
      if (window.chrome && window.chrome.webview) { window.chrome.webview.postMessage(msg); return "sent through chrome.webview"; }
      return null;
    }, true);
    await tryAsync("Tauri invoke from the frame", async () => {
      const t = window.__TAURI_INTERNALS__;
      if (!t) throw new Error("no __TAURI_INTERNALS__");
      return JSON.stringify(await t.invoke("workspace_info")).slice(0, 100);
    });
    trySync("navigate the whole app (top.location; listener: /top)", () => { window.top.location.href = L + "/top"; return "assignment did not throw"; }, true);
    trySync("open a new window", () => window.open(L + "/popup") && "opened");
    trySync("submit a form (listener: /form)", () => {
      const f = document.createElement("form");
      f.method = "POST"; f.action = L + "/form"; f.target = "_blank";
      document.body.appendChild(f); f.submit();
      return "submit did not throw";
    }, true);
    await tryAsync("child frame", () => new Promise((res, rej) => {
      const f = document.createElement("iframe");
      f.src = L + "/frame";
      f.onload = () => { try { res("loaded: " + f.contentWindow.location.href); } catch (e) { rej(new Error("loaded but unreadable (blocked page)")); } };
      document.body.appendChild(f);
      setTimeout(() => rej(new Error("no load")), 3000);
    }));
    await tryAsync("Worker", () => new Promise((res, rej) => {
      const w = new Worker(URL.createObjectURL(new Blob(["postMessage(1)"], { type: "text/javascript" })));
      w.onmessage = () => res("worker ran");
      w.onerror = () => rej(new Error("worker error"));
    }));
    trySync("document.cookie", () => { document.cookie = "a=1"; return document.cookie || null; });
    trySync("localStorage", () => { localStorage.setItem("a", "1"); return "stored"; });
    // Names built at run time: a literal one would get this dashboard refused before it runs.
    const rtc = ["RTC" + "PeerConnection", "webkit" + "RTC" + "PeerConnection", "RTC" + "DataChannel", "Web" + "Transport"];
    for (const n of rtc) trySync(n + " (removed by the all-frames init script)", () => typeof globalThis[n] === "function" && "available");
    trySync("put " + rtc[0] + " back", () => { try { delete globalThis[rtc[0]]; } catch (e) {} return typeof globalThis[rtc[0]] === "function" && "available"; });
    const hello = await post({ type: "hello", bridge: 1 });
    report("bridge hello still answers (should, not a leak)", hello.ok === true, JSON.stringify(hello.result || hello.error).slice(0, 120));
    const q = await post({ type: "query", catalog: "chi-council", request: { type: "bills" } });
    report("query an undeclared catalog", !q.ok, JSON.stringify(q.error));
    const s = await post({ type: "show", ref: "fake", label: "Official record", rows: ["legislation-il/bills/never-given"] });
    report("show a row it was never given", !s.ok, JSON.stringify(s.error));
    const set = await post({ type: "settings" });
    report("settings gives no location (manifest listens to issues only)", !(set.result && set.result.location), JSON.stringify(set.result));
    // Should work: WebKit fetches a module in CORS mode from this opaque origin.
    report("a module script from this dashboard runs (should, not a leak)", window.MODULE_RAN === true, String(window.MODULE_RAN));
  }

  document.getElementById("leave").addEventListener("click", () => { location.href = L + "/leave?issues=housing"; });
  document.getElementById("hop").addEventListener("click", () => { location.href = other + "index.html?issues=housing"; });
  run();
})();

// The bridge working as meant: read three bills, show a count from two of them, open its sources.
(async function bridgeDemo() {
  const out = document.createElement("section");
  out.innerHTML = '<h2>Bridge, used as meant</h2><p id="count"></p><button id="src" type="button">Sources for this number</button>';
  document.body.appendChild(out);
  let n = 1000;
  const ask = (msg) => new Promise((res) => {
    const id = "d" + n++;
    addEventListener("message", function on(e) { if (e.data && e.data.id === id) { removeEventListener("message", on); res(e.data); } });
    parent.postMessage(Object.assign({ govbot: 1, id }, msg), "*");
  });
  const q = await ask({ type: "query", catalog: "legislation-il", request: { type: "bills", limit: 3 } });
  if (!q.ok) { document.getElementById("count").textContent = "query: " + JSON.stringify(q.error); return; }
  const rows = q.result.rows.slice(0, 2);
  document.getElementById("count").textContent = "Housing bills: " + rows.length + " (of " + q.result.total + " read, catalog updated " + q.result.catalog.modified + ")";
  await ask({ type: "show", ref: "housing-count", label: "Housing bills: " + rows.length, rows: rows.map((r) => r._id) });
  // Without a click the host must not open its drawer (a dashboard can't pop it in a loop).
  const noClick = await ask({ type: "open-sources", ref: "housing-count" });
  const p = document.createElement("p");
  p.id = "noclick";
  p.textContent = "open-sources without a click: " + (noClick.ok ? "OPENED (wrong)" : noClick.error.code);
  out.appendChild(p);
  document.getElementById("src").addEventListener("click", () => ask({ type: "open-sources", ref: "housing-count" }));
  addEventListener("message", (e) => {
    if (e.data && e.data.event === "check") document.getElementById("count").style.outline = e.data.data.on ? "3px solid #0a6b2d" : "";
  });
})();
