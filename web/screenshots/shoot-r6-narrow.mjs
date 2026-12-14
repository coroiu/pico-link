// R6 narrow-width proof: Bands table must fit its card at 1200 / 390 / 320, with bypass and 10 bands. Usage: CDP_PORT=9444 node shoot-r6-narrow.mjs <outdir> [vitePort]
import { spawn } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
const [outdir, vitePort = "5316"] = process.argv.slice(2);
const port = Number(process.env.CDP_PORT ?? 9444);
const ch = spawn("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", ["--headless=new", "--disable-gpu", "--hide-scrollbars", `--remote-debugging-port=${port}`, `--user-data-dir=${mkdtempSync(tmpdir() + "/cdp-")}`, "about:blank"], { stdio: "ignore" });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
try {
  let target; for (let i = 0; i < 50 && !target; i++) { await sleep(200); try { target = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find((t) => t.type === "page"); } catch {} }
  const ws = new WebSocket(target.webSocketDebuggerUrl); await new Promise((r) => (ws.onopen = r));
  let id = 0; const pend = new Map(); ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id && pend.has(d.id)) { pend.get(d.id)(d); pend.delete(d.id); } };
  const send = (method, params = {}) => new Promise((r) => { const i = ++id; pend.set(i, r); ws.send(JSON.stringify({ id: i, method, params })); });
  const ev = async (e) => (await send("Runtime.evaluate", { expression: e, returnByValue: true })).result?.result?.value;
  await send("Page.enable");
  const measure = `JSON.stringify((() => { const t = document.querySelector('[data-testid=band-rows]').closest('table'); const c = t.closest('.field-card'); const tr = t.getBoundingClientRect(), cr = c.getBoundingClientRect(); const rows = [...t.querySelectorAll('tr')].map(r => Math.round(r.getBoundingClientRect().right)); const rm = [...t.querySelectorAll('.field-fx-remove')].map(b => { const r = b.getBoundingClientRect(); return [Math.round(r.width), Math.round(r.height), Math.round(r.right)]; }); return { sw: document.documentElement.scrollWidth, tableRight: Math.round(tr.right), cardRight: Math.round(cr.right), maxRowRight: Math.max(...rows), remove: rm[0], bands: rm.length }; })())`;
  for (const [w, dpr] of [[1200, 1], [390, 2], [320, 2]]) for (const theme of ["dark", "light"]) {
    await send("Emulation.setDeviceMetricsOverride", { width: w, height: 844, deviceScaleFactor: dpr, mobile: false });
    const { result: { identifier } } = await send("Page.addScriptToEvaluateOnNewDocument", { source: `localStorage.setItem("pico-link-web-theme", "${theme}");` });
    await send("Page.navigate", { url: `http://localhost:${vitePort}/?fake=1&tab=fx` }); await sleep(3500);
    await ev("document.querySelector('[data-testid=effects-list] button')?.click()"); await sleep(700);
    const shotBands = async (name) => {
      const r = JSON.parse(await ev("JSON.stringify(document.querySelector('[data-testid=band-rows]').closest('.field-card').getBoundingClientRect())"));
      const y = r.y + (await ev("window.scrollY"));
      const s = await send("Page.captureScreenshot", { format: "png", captureBeyondViewport: true, clip: { x: 0, y, width: w, height: r.height + 12, scale: 1 } });
      writeFileSync(`${outdir}/bands-${w}-${theme}-${name}.png`, Buffer.from(s.result.data, "base64"));
      console.log(w, theme, name, await ev(measure));
    };
    await shotBands("selected");
    await ev("[...document.querySelectorAll('button')].find(b => b.textContent.trim() === 'Bypass')?.click()"); await sleep(300);
    await shotBands("bypass");
    for (let i = 0; i < 8; i++) { await ev("[...document.querySelectorAll('button')].find(b => b.textContent.trim() === 'Add band')?.click()"); await sleep(80); }
    await ev("document.querySelector('[data-testid=band-row-5]')?.click()"); await sleep(300);
    await shotBands("ten");
    if (dpr === 2) { const s = await send("Page.captureScreenshot", { format: "png", captureBeyondViewport: true, clip: { x: 0, y: 0, width: w, height: await ev("document.documentElement.scrollHeight"), scale: 1 } }); writeFileSync(`${outdir}/page-${w}-${theme}-ten.png`, Buffer.from(s.result.data, "base64")); }
    await send("Page.removeScriptToEvaluateOnNewDocument", { identifier });
  }
  ws.close();
} finally { ch.kill(); }
