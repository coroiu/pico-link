// Headless-Chrome 2x screenshots of the update wizard over CDP (bead pico-link-hzhp.7, W6).
// Needs `npx vite --port 5203 --strictPort` running in web/. Usage: node shoot-wizard-w6.mjs <outdir> <jobs.json>
// (wizard-w6/jobs.json is the committed set). Each job: { name, theme, q, wait?, w?, h?, tabs?, shiftTabs?, reduced?, forced? }.
// Real key events drive focus, so :focus-visible rings show; the theme is set through a throwaway public/_t.html.
import { spawn } from "node:child_process";
import { mkdtempSync, writeFileSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
const [outdir, jobsFile] = process.argv.slice(2);
const jobs = JSON.parse(readFileSync(jobsFile, "utf8"));
const helper = new URL("../public/_t.html", import.meta.url);
writeFileSync(helper, `<script>const q=new URLSearchParams(location.search);localStorage.setItem("pico-link-web-theme",q.get("theme"));location.replace("/?"+q.get("to"));</script>`);
const port = 9333;
const ch = spawn("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", ["--headless=new", "--disable-gpu", "--hide-scrollbars", `--remote-debugging-port=${port}`, `--user-data-dir=${mkdtempSync(tmpdir() + "/cdp-")}`, "about:blank"], { stdio: "ignore" });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
try {
  let target;
  for (let i = 0; i < 50 && !target; i++) { await sleep(200); try { target = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find((t) => t.type === "page"); } catch {} }
  const ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((r) => (ws.onopen = r));
  let id = 0; const pend = new Map();
  ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id && pend.has(d.id)) { pend.get(d.id)(d); pend.delete(d.id); } };
  const send = (method, params = {}) => new Promise((r) => { const i = ++id; pend.set(i, r); ws.send(JSON.stringify({ id: i, method, params })); });
  const ev = async (expression) => (await send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true })).result?.result?.value;
  await send("Page.enable"); await send("Network.enable");
  const requests = new Set();
  const origOn = ws.onmessage; ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.method === "Network.requestWillBeSent") requests.add(new URL(d.params.request.url).origin); origOn(m); };
  for (const j of jobs) {
    const w = j.w ?? 1200, h = j.h ?? 900;
    await send("Emulation.setDeviceMetricsOverride", { width: w, height: h, deviceScaleFactor: 2, mobile: false });
    await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: j.reduced ? "reduce" : "no-preference" }, { name: "forced-colors", value: j.forced ? "active" : "none" }] });
    await send("Page.navigate", { url: "http://localhost:5203/_t.html?theme=" + j.theme + "&to=" + encodeURIComponent(j.q) });
    await sleep(j.wait ?? 3500);
    for (let i = 0; i < (j.tabs ?? 0); i++) { await send("Input.dispatchKeyEvent", { type: "keyDown", key: "Tab", code: "Tab", windowsVirtualKeyCode: 9 }); await send("Input.dispatchKeyEvent", { type: "keyUp", key: "Tab", code: "Tab", windowsVirtualKeyCode: 9 }); await sleep(100); }
    for (let i = 0; i < (j.shiftTabs ?? 0); i++) { await send("Input.dispatchKeyEvent", { type: "keyDown", key: "Tab", code: "Tab", windowsVirtualKeyCode: 9, modifiers: 8 }); await send("Input.dispatchKeyEvent", { type: "keyUp", key: "Tab", code: "Tab", windowsVirtualKeyCode: 9, modifiers: 8 }); await sleep(100); }
    if (j.js) await ev(j.js);
    const info = await ev(`(() => { const a = document.activeElement; const w = document.querySelector('[data-testid="update-wizard"]'); return JSON.stringify({ screen: w?.dataset.screen, active: a?.dataset?.testid ?? a?.tagName, fv: a?.matches?.(':focus-visible'), outline: a ? getComputedStyle(a).outline : null, font: w ? getComputedStyle(w).fontFamily : null, fontsLoaded: [...document.fonts].filter(f => f.status === 'loaded').map(f => f.family), anim: getComputedStyle(document.querySelector('.field-fill') ?? document.body).animationName }); })()`);
    const shot = await send("Page.captureScreenshot", { format: "png" });
    writeFileSync(`${outdir}/${j.name}.png`, Buffer.from(shot.result.data, "base64"));
    console.log(j.name, info);
  }
  console.log("origins:", [...requests].join(" "));
  ws.close();
} finally { ch.kill(); rmSync(helper, { force: true }); }
