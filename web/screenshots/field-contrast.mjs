// WCAG 2.x contrast for Field surface stacks (bead pico-link-co0f). Same method as
// .planning/design/2026-12-09-field-web-tokens.md sec 8.2: relative luminance, alpha composited in sRGB as the
// browser does, every dark stack at all four ground corners, worst / best reported. Run: node field-contrast.mjs
const hex = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
const over = (fg, a, bg) => fg.map((c, i) => c * a + bg[i] * (1 - a));
const lum = (c) => { const [r, g, b] = c.map((v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
const cr = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
const toHex = (c) => "#" + c.map((v) => Math.round(v).toString(16).padStart(2, "0")).join("");

const T = {
  dark: { corners: { TL: "#191630", TR: "#0b1629", BL: "#231323", BR: "#34231a" }, ink: "#f4f1ea", inkText: { "ink 100%": 1, "ink 82%": 0.82, "ink 60%": 0.6, "ink 40% (non-text)": 0.4 },
    panel: 0.065, hair: 0.09, activeIn: 0.048, dialog: 0.08, scrim: ["#080810", 0.6], accent: "#ac9fff", onAccent: "#0b0a14", warn: "#ffba40", err: "#ff6054", errText: "#ff8a80", ok: "#6ede96", dialogBase: "#1f1926",
    iris: { "Iris foreground #f7f7f7": "#f7f7f7", "Iris muted-foreground #a5a2bd": "#a5a2bd", "Iris text-3 #6e6b85": "#6e6b85", "Iris warning #ffb221": "#ffb221", "Iris destructive #ff595a": "#ff595a", "Iris accent #948aff": "#948aff", "Iris success #42db8c": "#42db8c" }, irisCard: "#191821", irisBg: "#080810", irisPrimary: "#5a49d6", irisBorder: "#313142" },
  light: { corners: { flat: "#f6f6f9" }, ink: "#15141c", inkText: { "ink 100%": 1, "ink 82%": 0.82, "ink 66%": 0.66, "ink 48% (non-text)": 0.48 },
    panel: 0.05, hair: 0.09, activeIn: 0.042, dialog: 0.05, scrim: ["#15141c", 0.4], accent: "#4a39c2", onAccent: "#ffffff", warn: "#8c5800", err: "#c0145e", errText: "#c0145e", ok: "#137a4b", dialogBase: "#f6f6f9",
    iris: { "Iris foreground #15141c": "#15141c", "Iris muted-foreground #5c5a6e": "#5c5a6e", "Iris text-3 #8f8ca0": "#8f8ca0", "Iris warning #8c5800": "#8c5800", "Iris destructive #c0145e": "#c0145e", "Iris accent #4a39c2": "#4a39c2", "Iris success #137a4b": "#137a4b" }, irisCard: "#ffffff", irisBg: "#f6f6f9", irisPrimary: "#5a49d6", irisBorder: "#d9d7e6" },
};
const wb = (vals) => `${Math.min(...vals).toFixed(2)} / ${Math.max(...vals).toFixed(2)}`;

for (const [name, t] of Object.entries(T)) {
  const ink = hex(t.ink);
  const grounds = Object.values(t.corners).map(hex);
  // Surface stacks: a function from a ground colour to the composited surface.
  const lift = (a) => (bg) => over(ink, a, bg);
  const chain = (...fs) => (bg) => fs.reduce((c, f) => f(c), bg);
  const stacks = {
    "bare ground": (g) => g,
    "panel": lift(t.panel),
    "panel + in-panel active (selected row, in-panel button)": chain(lift(t.panel), lift(t.activeIn)),
    "panel + active + active (in-panel button HOVER)": chain(lift(t.panel), lift(t.activeIn), lift(t.activeIn)),
    "panel + panel (card in card: FORBIDDEN)": chain(lift(t.panel), lift(t.panel)),
    "dialog (opaque base + dialog lift)": () => lift(t.dialog)(hex(t.dialogBase)),
    "scrim over ground (dimmed page)": (g) => over(hex(t.scrim[0]), t.scrim[1], g),
  };
  const fgs = { ...Object.fromEntries(Object.entries(t.inkText).map(([k, a]) => [k, (s) => over(ink, a, s)])),
    [`accent ${t.accent}`]: () => hex(t.accent), [`err-text ${t.errText}`]: () => hex(t.errText), [`ERR ${t.err} (UI)`]: () => hex(t.err), [`WARN ${t.warn}`]: () => hex(t.warn), [`OK ${t.ok} (glyph)`]: () => hex(t.ok) };
  console.log(`\n### ${name} (worst / best over ${Object.keys(t.corners).join(", ")})\n`);
  console.log("| Foreground | " + Object.keys(stacks).join(" | ") + " |");
  console.log("|---|" + Object.keys(stacks).map(() => "---|").join(""));
  for (const [fn, f] of Object.entries(fgs)) console.log(`| ${fn} | ` + Object.values(stacks).map((st) => wb(grounds.map((g) => { const s = st(g); return cr(f(s), s); }))).join(" | ") + " |");

  console.log(`\nMixed state, ${name}: Iris foregrounds on the Field ground (worst / best) vs on the Iris surfaces they sit on today\n`);
  console.log("| Iris token | on Field ground | on Iris background | on Iris card |\n|---|---|---|---|");
  for (const [k, v] of Object.entries(t.iris)) console.log(`| ${k} | ${wb(grounds.map((g) => cr(hex(v), g)))} | ${cr(hex(v), hex(t.irisBg)).toFixed(2)} | ${cr(hex(v), hex(t.irisCard)).toFixed(2)} |`);
  console.log(`- Iris card edge vs Field ground (is an opaque Iris card still a visible shape?): fill ${wb(grounds.map((g) => cr(hex(t.irisCard), g)))}, border ${wb(grounds.map((g) => cr(hex(t.irisBorder), g)))}`);
  console.log(`- Iris primary button fill vs Field ground: ${wb(grounds.map((g) => cr(hex(t.irisPrimary), g)))}`);

  const panel = grounds.map(lift(t.panel));
  const activeS = grounds.map(chain(lift(t.panel), lift(t.activeIn)));
  const a4 = Object.values(t.inkText)[3], a3 = Object.values(t.inkText)[2];
  console.log(`\nSingle pairs, ${name}:`);
  console.log(`- dialog surface colour: ${toHex(lift(t.dialog)(hex(t.dialogBase)))}; top bar surface = panel lift at the top corners only: ${Object.entries(t.corners).filter(([k]) => k !== "BL" && k !== "BR").map(([k, v]) => `${k} ${toHex(lift(t.panel)(hex(v)))}`).join(", ")}`);
  console.log(`- input boundary (ink-4, 1px) vs panel: ${wb(panel.map((s) => cr(over(ink, a4, s), s)))}; vs bare ground: ${wb(grounds.map((s) => cr(over(ink, a4, s), s)))}; vs selected row: ${wb(activeS.map((s) => cr(over(ink, a4, s), s)))}`);
  console.log(`- hairline (lift-hair) vs panel, decorative only: ${wb(panel.map((s) => cr(over(ink, t.hair, s), s)))}`);
  console.log(`- switch OFF: track ink-4 on panel vs panel ${wb(panel.map((s) => cr(over(ink, a4, s), s)))}; thumb (${name === "dark" ? "ink" : "white"}) vs track ${wb(panel.map((s) => cr(name === "dark" ? ink : [255, 255, 255], over(ink, a4, s))))}`);
  console.log(`- switch ON (mic live): ERR fill vs panel ${wb(panel.map((s) => cr(hex(t.err), s)))}; thumb vs ERR ${cr(name === "dark" ? hex("#0b0a14") : [255, 255, 255], hex(t.err)).toFixed(2)}`);
  console.log(`- segmented selected: on-accent on accent ${cr(hex(t.onAccent), hex(t.accent)).toFixed(2)}; accent fill vs panel ${wb(panel.map((s) => cr(hex(t.accent), s)))}; vs unselected in-panel button ${wb(activeS.map((s) => cr(hex(t.accent), s)))}`);
  for (const [k, c] of [["ERR", t.err], ["err-text", t.errText], ["WARN", t.warn]]) console.log(`- fault row "recent" tier, ${k} at 60% opacity on bare ground: ${wb(grounds.map((g) => cr(over(hex(c), 0.6, g), g)))}`);
  console.log(`- fault row recent tier as specified (name in secondary ink on bare ground): ${wb(grounds.map((g) => cr(over(ink, a3, g), g)))}`);
  console.log(`- meter: lit safe (ink) vs unlit (hair on ground) ${wb(grounds.map((g) => cr(ink, over(ink, t.hair, g))))}; WARN vs unlit ${wb(grounds.map((g) => cr(hex(t.warn), over(ink, t.hair, g))))}; ERR vs unlit ${wb(grounds.map((g) => cr(hex(t.err), over(ink, t.hair, g))))}; peak accent vs unlit ${wb(grounds.map((g) => cr(hex(t.accent), over(ink, t.hair, g))))}`);
  console.log(`- curve on panel: accent ${wb(panel.map((s) => cr(hex(t.accent), s)))}; zero line ink-4 ${wb(panel.map((s) => cr(over(ink, a4, s), s)))}; node fill ${t.onAccent} vs accent ring ${cr(hex(t.onAccent), hex(t.accent)).toFixed(2)}`);
  console.log(`- MIC pill: on-state on ERR ${cr(name === "dark" ? hex("#0b0a14") : [255, 255, 255], hex(t.err)).toFixed(2)}; hero NO LINK (large text) ERR on ground ${wb(grounds.map((g) => cr(hex(t.err), g)))}`);

  // R5 (backup / restore): tinted alert rows inside a panel, and the drag lift. Alpha 7% matches --field-lift-alert / .field-alert--warn.
  const tint = (c, a) => (bg) => over(hex(c), a, bg);
  const r5 = { "panel + ERR alert tint": chain(lift(t.panel), tint(t.err, 0.07)), "panel + WARN alert tint": chain(lift(t.panel), tint(t.warn, 0.07)), "panel + drag lift (= selected row)": chain(lift(t.panel), lift(t.activeIn)) };
  console.log(`\nR5 stacks, ${name} (worst / best):\n`);
  console.log("| Foreground | " + Object.keys(r5).join(" | ") + " |\n|---|---|---|---|");
  for (const [fn, f] of [["ink 100%", (s) => over(ink, 1, s)], ["ink 82%", (s) => over(ink, 0.82, s)], ["ink 60-66% (ink-3)", (s) => over(ink, Object.values(t.inkText)[2], s)], [`accent ${t.accent} (link)`, () => hex(t.accent)], [`err-text ${t.errText}`, () => hex(t.errText)], [`WARN ${t.warn}`, () => hex(t.warn)], [`OK ${t.ok} (glyph)`, () => hex(t.ok)]]) console.log(`| ${fn} | ` + Object.values(r5).map((st) => wb(grounds.map((g) => { const s = st(g); return cr(f(s), s); }))).join(" | ") + " |");
}
