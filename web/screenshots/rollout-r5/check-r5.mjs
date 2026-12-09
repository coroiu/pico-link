import { spawn } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
const out = process.argv[2];
const port = 9477;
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
  const key = async (k, code, vk) => { for (const t of ["rawKeyDown", "keyUp"]) await send("Input.dispatchKeyEvent", { type: t, key: k, code, windowsVirtualKeyCode: vk }); };
  const tab = () => key("Tab", "Tab", 9);
  await send("Page.enable");
  let sid = null;
  const load = async (theme, q, w = 1200, h = 900, dpr = 1) => {
    await send("Emulation.setDeviceMetricsOverride", { width: w, height: h, deviceScaleFactor: dpr, mobile: false });
    if (sid) await send("Page.removeScriptToEvaluateOnNewDocument", { identifier: sid });
    sid = (await send("Page.addScriptToEvaluateOnNewDocument", { source: `localStorage.setItem("pico-link-web-theme", ${JSON.stringify(theme)});` })).result.identifier;
    await send("Page.navigate", { url: `http://localhost:5477/?` + q });
    await sleep(5500);
  };
  const act = `(()=>{const a=document.activeElement;const c=getComputedStyle(a);return JSON.stringify({tag:a.tagName,id:a.dataset.testid||a.textContent.slice(0,22),ow:c.outlineWidth,os:c.outlineStyle,oo:c.outlineOffset,oc:c.outlineColor})})()`;
  const res = {};
  for (const theme of ["dark", "light"]) {
    await load(theme, "fakeBackup=reviewMixed");
    const heading = await ev(`(()=>{const a=document.activeElement;const c=getComputedStyle(a);return a.tagName+' '+a.textContent+' outline:'+c.outlineStyle})()`);
    const stops = [];
    for (let i = 0; i < 14; i++) { await tab(); await sleep(250); stops.push(JSON.parse(await ev(act))); if (i === 8) { const s = await send("Page.captureScreenshot", { format: "png" }); writeFileSync(`${out}/focus-review-${theme}.png`, Buffer.from(s.result.data, "base64")); } }
    res[`${theme}-review`] = { heading, stops: stops.map((s) => `${s.tag}:${s.id} ${s.os} ${s.ow} +${s.oo} ${s.oc}`) };
    // Escape dismisses the review and returns focus to Choose backup file
    await ev(`document.querySelector('[data-testid=restore-review]').focus?.()`);
    await ev(`document.querySelector('[data-testid=restore-review] h3').focus()`);
    await key("Escape", "Escape", 27); await sleep(500);
    res[`${theme}-escape-focus`] = await ev(`document.activeElement.dataset.testid`);
    // storeFull: heading + link ring
    await load(theme, "fakeBackup=storeFull");
    const st = [];
    for (let i = 0; i < 12; i++) { await tab(); await sleep(250); const a = JSON.parse(await ev(act)); st.push(`${a.tag}:${a.id} ${a.os} ${a.ow} +${a.oo}`); if (a.id === "restore-go-effects") { const s = await send("Page.captureScreenshot", { format: "png" }); writeFileSync(`${out}/focus-storefull-${theme}.png`, Buffer.from(s.result.data, "base64")); } }
    res[`${theme}-storefull-tab`] = st;
    // DOM checks
    await load(theme, "fakeBackup=idle");
    res[`${theme}-dom`] = await ev(`JSON.stringify({cardInCard:document.querySelectorAll('.field-card .field-card').length, text3: [...document.querySelectorAll('[data-testid=settings-tab] *, main *')].filter(e=>e.childNodes.length&&[...e.childNodes].some(n=>n.nodeType===3&&n.textContent.trim())).filter(e=>{const c=getComputedStyle(e).color;return c==='rgb(110, 107, 133)'||c==='rgb(143, 140, 160)'}).length})`);
  }
  // 390 touch sizes
  for (const q of ["idle", "reviewMixed", "storeFull", "partial", "deviceBusy"]) {
    await load("dark", `fakeBackup=${q}`, 390, 844, 2);
    res[`touch390-${q}`] = await ev(`JSON.stringify([...document.querySelectorAll('[data-testid=backup-card] button,[data-testid=restore-card] button,[data-testid=restore-card] label,.field-bk-link')].map(e=>{const r=e.getBoundingClientRect();return (e.dataset.testid||e.textContent.slice(0,14))+':'+Math.round(r.width)+'x'+Math.round(r.height)}))`);
  }
  // forced colors + reduced motion
  await load("dark", "fakeBackup=reviewMixed");
  await send("Emulation.setEmulatedMedia", { features: [{ name: "forced-colors", value: "active" }, { name: "prefers-reduced-motion", value: "reduce" }] });
  await sleep(500);
  res.forced = await ev(`JSON.stringify(Object.fromEntries([['card','[data-testid=restore-card]'],['alert','[data-testid=restore-pairing-note]'],['btn','[data-testid=restore-confirm]'],['row','.field-bk-row + .field-bk-row']].map(([k,s])=>{const c=getComputedStyle(document.querySelector(s));return [k,c.borderTopWidth+' '+c.borderTopStyle+' '+c.borderTopColor]})))`);
  res.reduced = await ev(`(()=>{const sp=document.createElement('span');sp.className='animate-spin';document.querySelector('[data-testid=restore-card]').appendChild(sp);const b=getComputedStyle(document.querySelector('[data-testid=restore-confirm]'));const r=JSON.stringify({spin:getComputedStyle(sp).animationName,btnTransition:b.transitionDuration+'/'+b.transitionProperty});sp.remove();return r})()`);
  const s = await send("Page.captureScreenshot", { format: "png" }); writeFileSync(`${out}/forced-colors-review.png`, Buffer.from(s.result.data, "base64"));
  await send("Emulation.setEmulatedMedia", { features: [] });
  console.log(JSON.stringify(res, null, 1));
  ws.close();
} finally { ch.kill(); }
