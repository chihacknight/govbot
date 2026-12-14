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
