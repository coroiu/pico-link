# Web Home vs the board Home (Uma audit, 2026-12-09)

Source: bd comments on pico-link-2o6n (Uma's audit and addendum, saved verbatim below, text wrapped as bd stores it).
Implemented by pico-link-d5fv (fixes 1-6 and the dev fake knobs); fix 7 (now-playing card) remains its own bead.
Side-by-side proof after the fixes: `web/screenshots/home-d5fv/pair-*-device-vs-web.jpg`.

Verified against the device source while implementing (core/src/render/hero.rs): labels at 109-115 and 318-333,
hero resolution 585-640, drawing 735-815, fault count `x` sign at 931-932; status_bar.rs:126 (VOL label, hidden when
muted and on narrow faces). Where the audit and the source differ, the source won: the device qualifier in voice mode is
VOICE, the idle hero is a dimmed dash, and the NO LINK help reads "Press A to pick a saved pair, or to put a new one in
pairing mode." (the web adds "on the Pico Link").

## Audit

```
  DESIGN DOC (Uma, 2026-12-09, full text; the Write hook refused the .md file,
  so this comment is the document. Image pairs: scratchpad uma-home/pair-1..5-
  *.jpg)

  1. WHAT IS WRITTEN

  • decisions/2026-09-26-web-companion-is-an-optional-power-tool.md:24-26
  "Amendment (same day, Andreas): the companion visually mirrors the device.
  Its home page reuses the device's home layout, including the live moving
  level bars. This is a mirror of the visual language, not functional parity."
  • same file :30-32 "Amendment 2: the whole companion is web-native. The home
  page reuses the device's layout (and live bars) at browser resolution; it is
  not a pixel clone."
  • roadmap.md:177 "F1 Home page that visually mirrors the device home (same
  layout, live moving level bars over a telemetry stream)".
  • design/2026-12-10-field-web-rollout.md:157 "Home stays bare on the ground,
  as the device Home does"; :590 not in scope: "Copy, layout structure,
  breakpoints, any new feature, the device UI".
  • web/src/home/HomeStack.tsx:24-26 "The device Home layout at browser
  resolution (design of record: UMA DESIGN on pico-link-jyhk.8)".
  So a soft rule is recorded (layout + visual language, not a pixel clone).
  Nothing says the web follows when the device changes.

  2. FINDING
  Web Home mirrors the SEPTEMBER device Home (codec word hero, vertical OUT
  meter, banner slot). Device Home went Field on 2026-12-08 (design-language.
  md:18 lists "the hero is the codec name, which never changes" as a defect).
  Web was not updated. R3 changed ink/tokens only, by its own scope. The drift
  is the device moving.
  3. EVIDENCE
  Device: committed field-screenshots/320x240/a_home*.png, a_ctrl_home.png and
  240x240/*_240.png (guarded by core/tests/field_fixtures.rs; no build run).
  Web: fresh shots via shoot-rollout.mjs (vite 5377, CDP 9555, stopped) of
  fake=1, fake=1&voice=on&battery=15, fake=1&pkg=repair at 1200 dark, 1200
  light, 390. NO LINK and faults: committed web/screenshots/rollout-r3 shots
  (no fake knob in tree; R4-R7 report Home pixel-identical). Not comparable:
  web mute/vol-0 (no fake; read from volume.ts), device voice-on (no fixture;
  read from core/src/render/hero.rs:116-118,624), web now-playing (not built).
  Chip-down web shot shows LDAC under the alert only because pkg=repair rides
  a streaming fake.
  4. ELEMENT TABLE  (a)=incidental drift (b)=deliberate web adaptation (c)=web
  better, board could learn

  • Ground: same four-corner field; device cover-tints with a track; web light
  theme (b).
  • Title bar: device = BT glyph + headphone name, battery glyph, "VOL 62"
  ("62" at 240). Web = brand, tabs, USB chip, "79%" (volume), BT glyph, dot.
  Nav is (b). (a): unlabelled 79% beside a battery glyph reads as battery
  level.
  • Device name: device in title bar; web first content line (b).
  • Hero: device = bitrate number 990 + small ink-3 kbps. Web = codec word
  LDAC up to 140px. (a), the big one.
  • Codec: device accent eyebrow above hero; web is the hero in ink-1 (a).
  • ADAPTIVE: same word and tone; device beside codec, web beside bitrate (a,
  position).
  • Idle: device keeps 990 with empty meter; web says "idle" (c).
  • OUT meter: device horizontal 2 thin rows, unlabelled, ink then amber. Web
  vertical L/R, OUT/L/R labels, ink/WARN/ERR, accent peak hold. (b), and (c)
  for labels + peak.
  • FX line: same; web preset is an accent link (b).
  • No link: device = title "No headphones", eyebrow NOT CONNECTED, headline
  "Pair headphones" in ink-1, 2-line hint, nothing red. Web = "NO LINK" in ERR
  red at hero size, empty page, no hint. (a) words, tone, help.
  • Muted: device eyebrow MUTED ON THE COMPUTER / MUTED ON THE HEADPHONES,
  number dimmed, hint "Unmute on the computer to hear audio.". Web banner
  "MUTED  Unmute on host" or "MUTED", no dim. (a).
  • Volume 0: device VOLUME AT 0 + "Turn up the headphones to hear audio.";
  web HEADPHONE VOLUME 0, no hint (a).
  • Fault strip: same glyphs (square/up/down), names, tones. Device = ERR-
  tinted panel, x-count with multiplication sign, max 3 then "+3 more", X why?.
  Web = bare rows under a rule, 4 rows, "50 s ago", live vs recent tier,
  letter x. (c) age + tier. (a) letter x; bare vs panel is mild and fine.
  • Voice on: same words (mSBC, Voice 16 kHz, MIC chip). Web switch card (b).
  Web hero = mSBC follows the codec-hero model (a).
  • Chip down: device replaces the hero with a centred WARN headline + "Update
  it from the web companion". Web = WARN alert above Home with Repair
  Bluetooth, same title. (b)+(c). (a): alert is max-w-640 centred, stack is
  920: left edges x275 vs x137 at 1200.
  • Now playing: device card (art, title, artist, progress); web none, lower
  half empty. Feature gap, not drift.
  • Button rail: device only (b).
  • Rhythm: web's empty reserved banner slot leaves a hole between bitrate and
  FX (a, mild).
  Vocabulary that matches: ADAPTIVE, MUTE, mSBC, Voice 16 kHz, fault names,
  Bluetooth chip not responding. That does not: NO LINK, MUTED Unmute on host,
  HEADPHONE VOLUME 0, 79%.

  5. RECOMMENDATION
  Keep mirroring as a soft principle, narrow scope: same state names, same
  hierarchy (what is biggest / eyebrow / hint), same glyphs and tones. Layout,
  density, controls, web-only extras diverge freely. Record as Amendment 3 on
  the 2026-09-26 ADR, plus: a device change to Home hierarchy or state names
  carries a web follow-up bead.

  Fixes in order:

  1. Swap the hero: codec = accent field-eyebrow with ADAPTIVE beside it;
  bitrate number = hero, kbps small ink-3 unit; voice = eyebrow mSBC + hero
  words Voice 16 kHz; keep "idle". HomeStack.tsx:48-62 + 2-3 rules in the R3
  Home CSS block + tests on home-hero/home-bitrate. S, ~25 lines.
  2. No-link: eyebrow NOT CONNECTED, headline Pair headphones in ink-1
  (smaller hero size), web hint "Press A on the Pico Link to pick a saved pair
  or start pairing."; drop ERR colour (.field-home-nolink). HomeStack.tsx:34-
  39. S, ~12 lines.
  3. Mute / vol-0 wording to the device strings + hint; dim hero number (ink-
  4) when silenced. volume.ts:36-42, volume.test.ts. S, ~10 lines.
  4. VOL eyebrow before the number in the top bar (drop under the tight
  breakpoint). TopBar.tsx:121. XS.
  5. Chip-down alert max-w-[920px] to align with the stack.
  ControllerDownBanner.tsx:4. XS.
  6. Multiplication sign for the fault count. FaultStrip.tsx:49. XS.
  7. Own bead, later: now-playing card on Home (needs Fern/Ada on telemetry
  fields). M-L.
  Also: a fake= knob for NO LINK, mute, vol 0, faults so these can be shot.

  Wrong to do: horizontal or smaller meter; headphone name into the top bar;
  A/B/X/Y hints; removing fault age or the live/recent tier, or capping at 3
  with +N more; making chip-down replace the hero; dropping the light theme;
  copying device pixel sizes; wrapping faults in the tinted panel just to
  match.

  Board could learn (later device pass): L/R cue on the two-row meter; an idle
  treatment instead of a confident 990 when nothing streams; dim recent-not-
  live fault rows.
```

## Addendum: judged against "it should FEEL like the web version of the board"

```
  DESIGN ADDENDUM (Uma, 2026-12-09): judged against Andreas's clarified
  principle, "it should FEEL like the web version of the board" (same
  vocabulary, hierarchy, ink/accent logic, iconography, rhythm; layout may
  adapt).
  BREAKS THE FEELING (fix): hierarchy inverted (codec word is the hero,
  board's hero is the bitrate number) = fix 1; accent logic (board puts accent
  on the codec eyebrow, web hero block has none) = fix 1; no-link vocabulary
  and ink (red NO LINK vs neutral NOT CONNECTED / Pair headphones + hint) =
  fix 2; mute and volume-0 words, missing dimmed number = fix 3; unlabelled
  79% vs VOL 62 = fix 4; rhythm (alert off the stack's left edge, hole from
  the empty banner slot) = fix 5 and fix 1; letter x count = fix 6. Missing
  now-playing card is the largest gap in feel but is a feature (fix 7, own
  bead).
  FINE ADAPTATIONS (keep): vertical labelled L/R meter with peak hold;
  headphone name in the content; tabs and USB chip in the bar; FX preset as a
  link; voice switch card; chip-down as an alert with Repair; fault age and
  live/recent tier; bare fault rows; light theme; no button rail.
  ALREADY IN STEP: ground, glyph shapes and fault tones, fault names,
  ADAPTIVE, MUTE, mSBC / Voice 16 kHz, MIC chip, chip-down title.
```
