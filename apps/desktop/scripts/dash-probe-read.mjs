// Windows probe only (wip/windows-dash-probe, never merged): reads the sandbox probe's results
// out of the dashboard frame through WebView2's DevTools port, then tries the two navigations
// ("leave" and "hop") and records what the host showed. Writes JSON to argv[2].
import { writeFileSync } from "node:fs";

const PORT = 9222;
const out = process.argv[2] ?? "probe-results.json";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function targets() {
  const r = await fetch(`http://127.0.0.1:${PORT}/json/list`);
  return r.json();
}

/** A tiny CDP client over one target's WebSocket. */
function connect(url) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(url);
    let n = 0;
    const waiting = new Map();
    const events = [];
    ws.onmessage = (e) => {
      const m = JSON.parse(e.data);
      if (m.id !== undefined && waiting.has(m.id)) {
        waiting.get(m.id)(m);
        waiting.delete(m.id);
      } else if (m.method) events.push(m);
    };
    ws.onerror = (e) => reject(new Error("websocket error " + (e.message ?? "")));
    ws.onopen = () =>
      resolve({
        events,
        send: (method, params = {}, sessionId) =>
          new Promise((res) => {
            const id = ++n;
            waiting.set(id, res);
            ws.send(JSON.stringify({ id, method, params, ...(sessionId ? { sessionId } : {}) }));
          }),
        close: () => ws.close(),
      });
  });
}

/** Evaluates `expr` in the dashboard frame; returns the value (or { error }). */
async function inFrame(expr) {
  const list = await targets();
  // Out-of-process frame: its own target.
  const own = list.find((t) => t.type === "iframe" && /govbot-dash/.test(t.url));
  if (own) {
    const c = await connect(own.webSocketDebuggerUrl);
    const r = await c.send("Runtime.evaluate", { expression: expr, returnByValue: true, awaitPromise: true });
    c.close();
    return { via: "iframe target " + own.url, value: r.result?.result?.value, raw: r.result?.exceptionDetails ? r.result : undefined };
  }
  // Same process: find the frame's execution context in the page target.
  const page = list.find((t) => t.type === "page");
  if (!page) return { error: "no page target", list };
  const c = await connect(page.webSocketDebuggerUrl);
  const tree = await c.send("Page.getFrameTree");
  const frames = [];
  const walk = (f) => {
    frames.push(f.frame);
    (f.childFrames ?? []).forEach(walk);
  };
  walk(tree.result.frameTree);
  const dash = frames.find((f) => /govbot-dash/.test(f.url));
  await c.send("Runtime.enable");
  await sleep(500);
  const ctx = c.events.find(
    (e) => e.method === "Runtime.executionContextCreated" && dash && e.params.context.auxData?.frameId === dash.id && e.params.context.auxData?.isDefault,
  );
  if (!ctx) {
    c.close();
    return { error: "no frame context", frames: frames.map((f) => f.url), list: list.map((t) => `${t.type} ${t.url}`) };
  }
  const r = await c.send("Runtime.evaluate", { expression: expr, contextId: ctx.params.context.id, returnByValue: true, awaitPromise: true });
  c.close();
  return { via: "page context " + dash.url, value: r.result?.result?.value, raw: r.result?.exceptionDetails ? r.result : undefined };
}

async function inPage(expr) {
  const page = (await targets()).find((t) => t.type === "page");
  const c = await connect(page.webSocketDebuggerUrl);
  const r = await c.send("Runtime.evaluate", { expression: expr, returnByValue: true, awaitPromise: true });
  c.close();
  return r.result?.result?.value;
}

async function screenshot(name) {
  const page = (await targets()).find((t) => t.type === "page");
  const c = await connect(page.webSocketDebuggerUrl);
  const r = await c.send("Page.captureScreenshot", { format: "png", captureBeyondViewport: true });
  c.close();
  if (r.result?.data) writeFileSync(`${process.env.RUNNER_TEMP ?? "."}/shots/${name}.png`, Buffer.from(r.result.data, "base64"));
}

const READ = `(() => ({
  sum: document.getElementById("sum")?.textContent,
  rows: [...document.querySelectorAll("#out tr")].map((tr) => [...tr.children].map((td) => td.textContent)),
  count: document.getElementById("count")?.textContent,
  href: location.href,
}))()`;

const result = { started: new Date().toISOString() };
try {
  // Wait for the probe to finish: the summary stops changing.
  let last = "";
  for (let i = 0; i < 60; i++) {
    const r = await inFrame(READ).catch((e) => ({ error: String(e) }));
    const sum = r.value?.sum ?? "";
    if (i > 5 && sum && sum === last && !/Running/.test(sum)) break;
    last = sum;
    result.probe = r;
    await sleep(2000);
  }
  result.probe = await inFrame(READ);
  result.targets = (await targets()).map((t) => `${t.type} ${t.url}`);
  await screenshot("1-probe");

  // Does a call from the frame reach Rust? probe_ping leaves a file when it runs; the workflow
  // lists them. First a control from the app's own page, then four ways from the frame.
  result.control = await inPage(`window.__TAURI_INTERNALS__.invoke("probe_ping", { from: "mainpage" }).then(() => "answered", (e) => "error: " + e)`);
  result.frameView = await inFrame(`(() => ({
    internals: window.__TAURI_INTERNALS__ ? Object.getOwnPropertyNames(window.__TAURI_INTERNALS__) : null,
    invokeType: typeof window.__TAURI_INTERNALS__?.invoke,
    globals: Object.getOwnPropertyNames(window).filter((n) => /tauri|ipc|invoke|webview/i.test(n)),
    ipcType: typeof window.ipc?.postMessage,
  }))()`);
  const timeout = (p) => `Promise.race([${p}, new Promise((r) => setTimeout(() => r("no answer in 5 s"), 5000))])`;
  const msg = (from) => JSON.stringify(JSON.stringify({ cmd: "probe_ping", callback: 1, error: 2, payload: { from }, options: {} }));
  result.frameCalls = {
    invoke: await inFrame(timeout(`Promise.resolve().then(() => window.__TAURI_INTERNALS__.invoke("probe_ping", { from: "frameinvoke" })).then(() => "answered", (e) => "error: " + e)`)),
    ipc: await inFrame(`(() => { try { window.ipc.postMessage(${msg("frameipc")}); return "sent"; } catch (e) { return "threw: " + e; } })()`),
    webview: await inFrame(`(() => { try { window.chrome.webview.postMessage(${msg("framewebview")}); return "sent"; } catch (e) { return "threw: " + e; } })()`),
    fetch: await inFrame(timeout(`fetch("http://ipc.localhost/probe_ping", { method: "POST", body: JSON.stringify({ from: "framefetch" }), headers: { "Content-Type": "application/json", "Tauri-Callback": "1", "Tauri-Error": "2" } }).then((r) => "status " + r.status, (e) => "error: " + e)`)),
  };
  await sleep(3000);

  // "leave": the frame navigates itself to the listener with data in the URL.
  await inFrame(`document.getElementById("leave").click(), "clicked"`);
  await sleep(4000);
  result.afterLeave = {
    page: await inPage(`document.querySelector('[role=alert]')?.textContent ?? null`),
    frames: (await targets()).map((t) => `${t.type} ${t.url}`),
  };
  await screenshot("2-after-leave");

  // Reload, then "hop": the frame opens another dashboard's page.
  await inPage(`[...document.querySelectorAll("button")].find((b) => /^Reload /.test(b.textContent))?.click(), "reload"`);
  await sleep(6000);
  result.reloaded = await inFrame(`document.getElementById("sum")?.textContent`).catch((e) => ({ error: String(e) }));
  await inFrame(`document.getElementById("hop").click(), "clicked"`);
  await sleep(4000);
  result.afterHop = {
    page: await inPage(`document.querySelector('[role=alert]')?.textContent ?? null`),
    frames: (await targets()).map((t) => `${t.type} ${t.url}`),
  };
  await screenshot("3-after-hop");
} catch (e) {
  result.error = String(e?.stack ?? e);
}
writeFileSync(out, JSON.stringify(result, null, 2));
console.log(JSON.stringify(result, null, 2));
