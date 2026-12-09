// usage: node shoot-styles.mjs outdir jobs.json vitePort
// Per job: PNG + <name>.mask.json (DOM rects of live regions) + <name>.styles.json (computed style of every element).
import { spawn } from "node:child_process";
import { mkdtempSync, writeFileSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
const [outdir, jobsFile, vitePort] = process.argv.slice(2);
const jobs = JSON.parse(readFileSync(jobsFile, "utf8"));
const port = Number(process.env.CDP_PORT ?? 9511);
const ch = spawn("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", ["--headless=new", "--disable-gpu", "--hide-scrollbars", `--remote-debugging-port=${port}`, `--user-data-dir=${mkdtempSync(tmpdir() + "/cdp-")}`, "about:blank"], { stdio: "ignore" });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const MASK = `JSON.stringify([...document.querySelectorAll('.field-mini,canvas,[data-testid=out-meter],[data-testid=home-bitrate],[data-testid=home-hero],[data-testid=chrome-volume],[data-testid=info-line],[data-testid=debug-readout]')].map(e=>{const r=e.getBoundingClientRect();return [r.left+scrollX,r.top+scrollY,r.width,r.height]}))`;
const STYLES = `JSON.stringify([...document.querySelectorAll('*')].filter(e=>!['SCRIPT','STYLE','LINK','META','HEAD','TITLE'].includes(e.tagName)).map((e,i)=>{const s=getComputedStyle(e);return [i,e.tagName+(e.dataset.testid?'#'+e.dataset.testid:''),s.color,s.backgroundColor,s.borderTopColor,s.borderRightColor,s.borderBottomColor,s.borderLeftColor,s.fontFamily,s.fontSize,s.boxShadow,s.opacity,s.outlineColor,s.outlineStyle,s.outlineWidth,s.fontWeight,s.textDecorationLine]}))`;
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
    const feats = [];
    if (j.reduced) feats.push({ name: "prefers-reduced-motion", value: "reduce" });
    if (j.forced) feats.push({ name: "forced-colors", value: "active" });
    await send("Emulation.setEmulatedMedia", { features: feats });
    if (scriptId) await send("Page.removeScriptToEvaluateOnNewDocument", { identifier: scriptId });
    scriptId = (await send("Page.addScriptToEvaluateOnNewDocument", { source: `localStorage.setItem("pico-link-web-theme", ${JSON.stringify(j.theme)});` })).result.identifier;
    await send("Page.navigate", { url: `http://localhost:${vitePort}/?` + j.q });
    await sleep(j.wait ?? 3000);
    if (j.js) { await ev(j.js); await sleep(j.jsWait ?? 800); }
    const tab = async (shift) => { for (const t of ["keyDown", "keyUp"]) await send("Input.dispatchKeyEvent", { type: t, key: "Tab", code: "Tab", windowsVirtualKeyCode: 9, modifiers: shift ? 8 : 0 }); await sleep(120); };
    for (let k = 0; k < (j.tabs ?? 0); k++) await tab(false);
    for (let k = 0; k < (j.shiftTabs ?? 0); k++) await tab(true);
    if (j.tabs || j.shiftTabs) await sleep(400);
    const hh = await ev("document.documentElement.scrollHeight");
    const full = Math.min(hh, j.maxH ?? 2600);
    const shot = await send("Page.captureScreenshot", { format: "png", captureBeyondViewport: true, clip: { x: 0, y: 0, width: w, height: Math.max(full, h), scale: 1 } });
    writeFileSync(`${outdir}/${j.name}.png`, Buffer.from(shot.result.data, "base64"));
    writeFileSync(`${outdir}/${j.name}.mask.json`, (await ev(MASK)) ?? "[]");
    writeFileSync(`${outdir}/${j.name}.styles.json`, (await ev(STYLES)) ?? "[]");
    console.log(j.name, hh);
  }
  ws.close();
} finally { ch.kill(); }
