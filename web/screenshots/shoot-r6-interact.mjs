// R6 Effects interaction proof (bead pico-link-e5td.9): real pointer, Tab, forced-colors and reduced-motion over CDP.
// Usage: CDP_PORT=9444 node shoot-r6-interact.mjs <outdir> [vitePort]
import { spawn } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
const [outdir, vitePort = "5316"] = process.argv.slice(2);
const port = Number(process.env.CDP_PORT ?? 9444);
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
  const ev = async (e) => (await send("Runtime.evaluate", { expression: e, returnByValue: true, awaitPromise: true })).result?.result?.value;
  const shot = async (name, clip) => { const s = await send("Page.captureScreenshot", { format: "png", clip: clip && { ...clip, scale: 2 } }); writeFileSync(`${outdir}/${name}.png`, Buffer.from(s.result.data, "base64")); };
  const mouse = (type, x, y, extra = {}) => send("Input.dispatchMouseEvent", { type, x, y, button: "left", buttons: type === "mouseReleased" ? 0 : 1, clickCount: 1, ...extra });
  const key = async (k, code, vk, mods = 0) => { await send("Input.dispatchKeyEvent", { type: "rawKeyDown", key: k, code, windowsVirtualKeyCode: vk, modifiers: mods }); await send("Input.dispatchKeyEvent", { type: "keyUp", key: k, code, windowsVirtualKeyCode: vk, modifiers: mods }); };
  await send("Page.enable");
  await send("Emulation.setDeviceMetricsOverride", { width: 1200, height: 800, deviceScaleFactor: 1, mobile: false });
  const out = {};
  for (const theme of ["dark", "light"]) {
    const { result: { identifier } } = await send("Page.addScriptToEvaluateOnNewDocument", { source: `localStorage.setItem("pico-link-web-theme", "${theme}");` });
    await send("Page.navigate", { url: `http://localhost:${vitePort}/?fake=1&tab=fx` });
    await sleep(3500);
    await ev("document.querySelector('[data-testid=effects-list] button')?.click()");
    await sleep(800);
    const r = JSON.parse(await ev("JSON.stringify(document.querySelector('[data-testid=curve-canvas]').getBoundingClientRect())"));
    const clip = { x: r.x - 20, y: r.y - 10, width: r.width + 40, height: r.height + 20 };
    const n1 = [r.x + 223 + 0, r.y + 112]; // placeholder, found by scan below
    // locate node 1 by scanning the canvas for the band-1 centre: use the page's own geometry (freq 100 Hz, +2 dB)
    const pos = JSON.parse(await ev(`(() => { const c = document.querySelector('[data-testid=curve-canvas]'); const g = c.getBoundingClientRect(); const padL = 48, padR = 16, padT = 16, padB = 28; const x = padL + (Math.log(100/20)/Math.log(1000)) * (g.width - padL - padR); const y = padT + (1 - (2 + 15) / 30) * (g.height - padT - padB); return JSON.stringify([g.x + x, g.y + y]); })()`));
    await shot(`curve-rest-${theme}`, clip);
    await mouse("mouseMoved", pos[0], pos[1], { buttons: 0 }); await sleep(200);
    out[`${theme}-hover-cursor`] = await ev("document.querySelector('[data-testid=curve-editor]').style.cursor");
    await shot(`curve-hover-${theme}`, clip);
    await mouse("mousePressed", pos[0], pos[1]); await sleep(100);
    for (let k = 1; k <= 8; k++) { await mouse("mouseMoved", pos[0] + k * 12, pos[1] - k * 8); await sleep(40); }
    out[`${theme}-drag-cursor`] = await ev("document.querySelector('[data-testid=curve-editor]').style.cursor");
    await shot(`curve-drag-${theme}`, clip);
    await mouse("mouseReleased", pos[0] + 96, pos[1] - 64);
    await sleep(200);
    // bypass (dashed muted line) + selected node 2 via click
    await ev("[...document.querySelectorAll('button')].find(b => b.textContent.trim() === 'Bypass')?.click()");
    await sleep(300);
    await shot(`curve-bypass-${theme}`, clip);
    await ev("[...document.querySelectorAll('button')].find(b => b.textContent.trim() === 'Bypassed')?.click()");
    // keyboard: focus the curve editor, arrow nudges, then Tab walk over the page
    await ev("document.querySelector('[data-testid=curve-editor]').focus()");
    await key("ArrowRight", "ArrowRight", 39); await sleep(200);
    await shot(`curve-focus-${theme}`, clip);
    // Tab walk from the top of the document (outside the curve, which traps Tab)
    await ev("document.activeElement.blur(); document.querySelector('[aria-label=\"Band 1 type\"]').focus()");
    const stops = [];
    for (let i = 0; i < 24; i++) {
      await key("Tab", "Tab", 9); await sleep(60);
      const s = await ev(`(() => { const e = document.activeElement; const cs = getComputedStyle(e); return JSON.stringify({ tag: e.tagName, label: e.getAttribute('aria-label') || e.textContent.trim().slice(0, 16), ow: cs.outlineWidth, oc: cs.outlineColor, oo: cs.outlineOffset, cur: !!e.closest('[data-testid=curve-editor]') }); })()`);
      stops.push(JSON.parse(s));
      if (i === 6 || i === 12 || i === 20) await shot(`focus-${theme}-${i}`, { x: 0, y: 0, width: 1200, height: 800 });
    }
    out[`${theme}-tab`] = stops.map((s) => `${s.tag}:${s.label}:${s.ow}/${s.oo}`).join(" | ");
    // theme change: redraw check, flip data-theme live and sample a canvas pixel on the zero line
    const sample = () => ev(`(() => { const c = document.querySelector('[data-testid=curve-canvas]'); const ctx = c.getContext('2d'); const y0 = Math.round(16 + 0.5 * (c.height - 44)); for (let dy = -2; dy <= 2; dy++) { const d = ctx.getImageData(Math.round(c.width*0.9), y0 + dy, 1, 1).data; if (d[3] > 0) return [...d].join(','); } return 'none'; })()`);
    out[`${theme}-pixel-before`] = await sample();
    await ev(`document.documentElement.setAttribute('data-theme', '${theme === "dark" ? "light" : "dark"}')`); await sleep(300);
    out[`${theme}-pixel-after-flip`] = await sample();
    await shot(`curve-flip-${theme}`, clip);
    await send("Page.removeScriptToEvaluateOnNewDocument", { identifier });
  }
  // forced colors + reduced motion on the dark page
  await send("Page.addScriptToEvaluateOnNewDocument", { source: `localStorage.setItem("pico-link-web-theme", "dark");` });
  await send("Page.navigate", { url: `http://localhost:${vitePort}/?fake=1&tab=fx` }); await sleep(3500);
  await ev("document.querySelector('[data-testid=effects-list] button')?.click()"); await sleep(600);
  await send("Emulation.setEmulatedMedia", { features: [{ name: "forced-colors", value: "active" }, { name: "prefers-reduced-motion", value: "reduce" }] });
  await sleep(500);
  await shot("forced-colors", { x: 0, y: 0, width: 1200, height: 900 });
  out.reduced = await ev(`JSON.stringify([...document.querySelectorAll('.field-fx .pl-btn, .field-fx-row, .field-fx-remove')].slice(0, 3).map(e => getComputedStyle(e).transitionDuration))`);
  out.forcedBorders = await ev(`JSON.stringify([['.field-card'], ['.field-input'], ['.field-fx-row[data-selected]'], ['.field-fx-band[data-selected]']].map(([s]) => { const e = document.querySelector(s); if (!e) return s + ' none'; const c = getComputedStyle(e); return s + ' border=' + c.borderTopWidth + ' ' + c.borderTopColor + ' outline=' + c.outlineWidth + ' ' + c.outlineColor; }))`);
  console.log(JSON.stringify(out, null, 1));
  ws.close();
} finally { ch.kill(); }
