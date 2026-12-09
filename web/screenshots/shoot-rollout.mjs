// Before-rollout inventory shots (bead pico-link-co0f). Same CDP recipe as web/screenshots/shoot-wizard-w6.mjs, but the
// theme is set with Page.addScriptToEvaluateOnNewDocument (no helper file in public/), the capture is full-page at the
// job's scale, JPEG for dark and PNG for light. Needs `npx vite --port 5210 --strictPort` in web/.
// Usage: node shoot-rollout.mjs <outdir> <jobs.json> [vitePort]
import { spawn } from "node:child_process";
import { mkdtempSync, writeFileSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
const [outdir, jobsFile, vitePort = "5210"] = process.argv.slice(2);
const jobs = JSON.parse(readFileSync(jobsFile, "utf8"));
const port = Number(process.env.CDP_PORT ?? 9341);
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
  await send("Page.enable");
  let scriptId = null;
  for (const j of jobs) {
    const w = j.w ?? 1200, h = j.h ?? 800, dpr = j.dpr ?? 1;
    await send("Emulation.setDeviceMetricsOverride", { width: w, height: h, deviceScaleFactor: dpr, mobile: false });
    if (scriptId) await send("Page.removeScriptToEvaluateOnNewDocument", { identifier: scriptId });
    scriptId = (await send("Page.addScriptToEvaluateOnNewDocument", { source: `localStorage.setItem("pico-link-web-theme", ${JSON.stringify(j.theme)});` })).result.identifier;
    await send("Page.navigate", { url: `http://localhost:${vitePort}/?` + j.q });
    await sleep(j.wait ?? 3500);
    if (j.js) { await ev(j.js); await sleep(j.jsWait ?? 800); }
    const info = await ev(`JSON.stringify({ theme: document.documentElement.dataset.theme, h: document.documentElement.scrollHeight, ids: [...document.querySelectorAll('[data-testid]')].map(e => e.dataset.testid).filter(t => /^(state-|home-stack|effects-|settings-tab|update-wizard|unplugged|controller-down|backup-firmware|restore-|voice-row|paste-)/.test(t)).slice(0, 8) })`);
    const full = Math.min(JSON.parse(info).h, j.maxH ?? 2600);
    const fmt = j.theme === "light" ? "png" : "jpeg";
    const shot = await send("Page.captureScreenshot", { format: fmt, quality: Number(process.env.JPEG_QUALITY ?? 82), captureBeyondViewport: true, clip: { x: 0, y: 0, width: w, height: Math.max(full, h), scale: 1 } });
    writeFileSync(`${outdir}/${j.name}.${fmt === "png" ? "png" : "jpg"}`, Buffer.from(shot.result.data, "base64"));
    console.log(j.name, info);
  }
  ws.close();
} finally { ch.kill(); }
