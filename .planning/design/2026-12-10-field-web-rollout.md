# Field for web: rollout to the whole companion (pico-link-co0f)

**Status:** Proposed. Design only; nothing here is built.
**Author:** Uma (report-only). Fern checks sec 4 (CSS architecture) before R0 is dispatched.
**Parents:** `2026-12-09-field-web-tokens.md` (tokens, sec 8 As built, sec 8.2 contrast method),
`2026-12-08-design-language.md` (direction A, Field), `2026-12-09-update-wizard.md` sec 9.
**Scope:** every screen of `web/` outside the update wizard, which is already Field (W6, `hzhp.7`).
**Constraint:** class names and CSS only. No controller, prop, copy, `data-testid` or handler change.
The exceptions that are not class strings are listed in sec 4.4 and need a yes from Andreas.

```
This is Uma, UX Designer, reporting:

GOAL: one look. Today the wizard is Field and everything around it is Iris, and the seam is
      visible on the wizard itself (an Iris top bar over the field, wizard-w6/plan-dark.jpg).

FLOW (rollout, not interaction; no interaction changes anywhere):
  R0 foundations --(no pixel moves)--> R1 shell --> R2 connect --> R3 Home
     --> R4 Settings cards --> R5 backup/restore --> R6 Effects --> R7 delete Iris

VISUAL SPEC: sec 2 (primitives), sec 3 (per screen).
RATIONALE:   sec 5 (order), sec 7 (contrast), sec 8 (risks).
HANDOFF:     sec 4 (Fern), sec 9 (beads for Ruby / Tess).
```

## 1. Screen inventory (today)

Shots are in `web/screenshots/rollout-before/`, taken from local `main` at `3ad17c9` with the dev fake
scenarios. Recipe: `web/screenshots/shoot-rollout.mjs <outdir> rollout-before/jobs.json` against
`npx vite --port 5210 --strictPort` (the W6 CDP recipe; the theme is injected with
`Page.addScriptToEvaluateOnNewDocument`, so no helper file is written into `public/`). Desktop is
1200 px at 1x full page, mobile is 390 px at 2x; dark is JPEG q82, light is PNG. 27 shots plus `jobs.json`, 2.3 MB.

| # | Screen / state | Component(s) | Query | Shot(s) |
|---|---|---|---|---|
| 1 | Top bar (every screen) | `TopBar`, `MiniLiveStrip`, `BatteryGlyph` | any | in every shot; breakpoints in `screenshots/topbar/` |
| 2 | Connect (first visit / cancelled) | `ConnectScreens` `connect` | `fake=1&nosession=1` | `connect-dark.jpg`, `connect-light.png`, `connect-390-dark.jpg` |
| 3 | Browser unsupported | `ConnectScreens` `nochromium` | `fake=1&nousb=1&nosession=1` | `nochromium-dark.jpg` |
| 4 | Open elsewhere | `ConnectScreens` `busy` | **not reachable by a fake** | none (same layout and classes as 2, plus the Retry button) |
| 5 | Firmware too old | `ConnectScreens` `oldfw` | **not reachable by a fake** | none (same layout as 3) |
| 6 | Home, streaming | `HomeStack`, `OutMeter`, `FaultStrip` | `fake=1` | `home-dark.jpg`, `home-light.png`, `home-390-dark.jpg` |
| 7 | Home, microphone row + MIC pill + low battery | `VoiceRow`, `TopBar` | `fake=1&voice=on&battery=15` | `home-voice-dark.jpg` |
| 8 | Home, Bluetooth chip down | `ControllerDownBanner` | `fake=1&pkg=repair` | `home-chipdown-dark.jpg` |
| 9 | Unplugged overlay | `UnpluggedOverlay` | **not reachable by a fake** | none |
| 10 | Effects, editor open | `EffectsTab`, `LibraryPanel` (Effects + Headphones lists), `CurveEditor`, `BandTable` | `fake=1&tab=fx` | `fx-dark.jpg`, `fx-light.png`, `fx-390-dark.jpg`, `fx-empty-dark.jpg` |
| 11 | Effects dialogs (paste / unsaved / delete / replace) | `EffectsTab` dialog block | `fake=1&tab=fx` + click | `fx-dialog-dark.jpg` (paste; the other three share its frame) |
| 12 | Effects firmware gate | `EffectsTab` gate | `fake=1&tab=fx&nolib=1` | `fx-gate-dark.jpg` |
| 13 | Settings, idle (Backup, Restore, Software, Advanced open) | `SettingsTab`, `BackupCard`, `RestoreCard`, `SoftwareCard` | `fakeBackup=idle` | `settings-dark.jpg`, `settings-light.png`, `settings-390-dark.jpg`, `settings-390-light.png` |
| 14 | Settings firmware gate | `SettingsTab` gate | `fake=1&tab=settings` | `settings-gate-dark.jpg` |
| 15 | Restore review | `RestoreReview` | `fakeBackup=reviewMixed` | `settings-review-dark.jpg`, `settings-review-light.png` |
| 16 | Restore: store full / applying / partial / done | `RestoreCard` | `fakeBackup=storeFull|applying|partial|done` | `settings-storefull-dark.jpg`, `settings-applying-dark.jpg`, `settings-partial-dark.jpg`, `settings-done-dark.jpg` |
| 17 | Screen and Codec cards | `ScreenCard`, `CodecCard` | **not shown by any fake** (the fake library reports neither brightness nor codec lists) | none |
| 18 | Controller card (Advanced, and above Connect during recovery) | `ControllerCard` | `fake=1&esp=<scenario>&tab=settings` | not shot here; `screenshots/controller/` has the set |
| 19 | Update wizard | `UpdateWizard` | `fake=1&pkg=idle&wizard=1` etc. | `screenshots/wizard-w6/` (the target look) |
| 20 | Dev scaffold | `DevPage`, `MeterCanvas` | `?dev` | `dev-dark.jpg` |

Gaps that matter for the rollout: rows 4, 5, 9 and 17 cannot be screenshot today. See decision D4.

Census of what has to move (non-test `.tsx` under `web/src`): 96 `text-muted-foreground`,
39 `border-border`, 22 `bg-card`, 20 `text-foreground`, 18 `text-destructive`, 14 `text-warning`, about
260 Iris colour utilities in 20 files; 25 `<Button>` and 10 raw `<button>`; 22 repeats of the card
string `rounded-md border border-border bg-card p-3|p-4`; two canvases that read Iris custom
properties by name (`OutMeter.tsx:28-35`, `CurveEditor.tsx:78-84`). There is no Card component.

## 2. The Field primitives, as they apply outside the wizard

Existing tokens and classes are in the `FIELD FOR WEB` block of `web/src/index.css`. The rollout
reuses them and adds the following. Names are proposals for Fern.

| Primitive | Class (new unless noted) | What it is |
|---|---|---|
| Ground | `.field-ground` (exists) | Four-corner field in dark and device themes, flat `#f6f6f9` in light. One per page, owned by the shell from R1. |
| Top bar | `.field-bar` | Opaque. The panel lift painted over the bar's own slice of the ground (sec 8.1). 1 px `--field-lift-hair` bottom edge. |
| Panel | `.field-card` | `--field-lift-panel`, 1 px `--field-lift-hair`, radius 12, padding 16 (12 in the Effects side column). **Never inside another panel** (sec 7, 4.47:1). |
| Group inside a panel | `.field-group` | No fill. Separated from its siblings by a 1 px `--field-lift-hair` rule and 16 px. Replaces the card-in-card in Advanced. |
| Active lift | `.field-row[aria-current]`, `.field-row[data-selected]` | `--field-lift-active-in-panel` plus the 2 px accent bar on the inline-start edge. Selected effect, selected band. |
| Dialog | `.field-dialog` + `.field-scrim` | Opaque surface `--field-dialog-surface` (dark `#302a36`, light `#ebebee`), radius 12, hairline. Opaque because page text sits under it. |
| Alert | `.field-alert` (exists) | ERR tint and edge. A warn variant `.field-alert--warn` (WARN edge, 7% WARN tint) replaces the three `border-l-[3px] border-warning bg-secondary/40` boxes. |
| Ink 1 | | Titles, values, button labels, input text. |
| Ink 2 | `.field-text` (exists) | Body copy on a panel. |
| Ink 3 | `.field-body`, `.field-hint` (exist) | Body copy on the bare ground, labels, hints, units. The smallest text level. Replaces both `text-muted-foreground` and `--text-3`. |
| Ink 4 | | Non-text only: input boundary, switch track, zero line, pending marks. |
| Page title | `.field-title` (exists) | 28/600, -0.01em. Settings h1, the Connect headings (30 px today). |
| Section title | `.field-section` | 20/600 ink-1. "Backup and restore". |
| Card title | `.field-card-title` | 16/600 ink-1. |
| Eyebrow | `.field-eyebrow` | 12/600, uppercase, 0.14em, ink-3. EFFECTS, HEADPHONES, BANDS, CROSSFEED, PREAMP, MIC BOOST, USED BY, OUT. |
| Mono line | `.field-mono` (exists) | Geist Mono 12-13, tabular. Versions, board, chip, addresses, file names, kbps in the mini strip, slot counters (`2 of 8`), dB and Hz values in inputs, the USB chip. Not the Home hero or bitrate (those are Geist with `tabular-nums`). |
| Buttons | `.field-btn--primary|secondary|tertiary` (exist) | Driven from the shared `Button` (sec 4.2). Danger is secondary with `--field-err-text` label, never an ERR fill. |
| Segmented choice | `[aria-pressed="true"]` on a secondary button | Accent fill, on-accent label. Brightness, codec, crossfeed, preamp mode, mic boost. |
| Input | `.field-input` | Transparent fill, 1 px ink-4 boundary (3.13:1), radius 8, ink-1 text, min-height 36 (44 at `pointer: coarse`). |
| Chip | `.field-chip` | Pill, hairline, Geist Mono 12 ink-2. USB chip, mini strip frame. |
| Status dot | `.field-dot` | OK when linked, ink-4 when not. Always beside a word or a glyph. |

Rules carried over from W6 and now binding everywhere: no surface lighter than the BR corner, no
image, no blur, no `backdrop-filter`; state is never colour alone; ERR `#FF6054` is never text on a
lift (use `--field-err-text`); light OK green is a glyph, with an ink word beside it.

## 3. Per-screen target

"Today" strings are abbreviated. Line numbers are `main` at `3ad17c9`.

### 3.1 Shell and top bar (`HomeApp.tsx:364-366`, `TopBar.tsx`, `MiniLiveStrip.tsx`, `BatteryGlyph.tsx`, `UnpluggedOverlay.tsx`)

| Element | Today | Field |
|---|---|---|
| App root (364) | `bg-background text-foreground` | `field`, no background (the ground shows). |
| Ground | none; the wizard renders its own | one page-level ground (sec 4.3). The wizard's own ground `div` goes. |
| `header` (TopBar 49) | `sticky top-0 z-10 border-b border-border bg-card` | `field-bar`, still `sticky top-0 z-10`, height 52 unchanged. |
| Wordmark | 17/700 | Geist 17/600 ink-1. |
| Tabs | 15/600, 3 px `border-accent` underline, `text-muted-foreground` when idle, `opacity-35` when disabled | 15/600; selected ink-1 with a 2 px accent underline; idle ink-3; disabled stays 35% (disabled, exempt). The gear takes the same colours. Update dot stays accent. |
| USB chip | `border-border` pill, 12/600 | `field-chip`: Geist Mono 12, ink-2 when connected, ink-3 when not. |
| MIC pill | `bg-destructive text-destructive-foreground` | ERR fill, `--field-on-state` label (6.61 dark, 5.99 light). |
| Volume | 15/700, `text-warning` when muted | Geist 15/600 `tabular-nums` ink-1; WARN when muted (the word already says it). |
| BT glyph, link dot | accent / success, else muted | accent / OK, else ink-4. |
| Battery glyph | tier classes | ink-2, WARN, ERR by tier. `TopBar.test.tsx:60` asserts the class `text-destructive`: that assertion changes with the class (D2). |
| Mini strip | bordered box, `bg-border` tracks, `bg-accent` bars | `field-chip`; codec Geist 12/600, kbps Geist Mono 12 ink-3; tracks `--field-lift-hair`, bars accent. |
| Unplugged overlay | `bg-scrim` + `border bg-card` box | `field-scrim` + `field-dialog`; h2 20/600; body ink-2. |

```
+--------------------------------------------------------------------------------+
| Pico Link   Home   Effects   (gear)        [LDAC 923 ==]  (Pico Link . USB)  79% B o |
|             ----                                                                |   <- field-bar: opaque,
+--------------------------------------------------------------------------------+      ground + panel lift
|                                                                                |
|   ground (four corners, fixed)                                                 |
```

### 3.2 Connect screens (`ConnectScreens.tsx`)

| Element | Today | Field |
|---|---|---|
| Column | `max-w-[560px] mt-[8vh]`, bare | unchanged geometry, on the bare ground, `field`. |
| Dongle mark (3-7) | `border-2 border-border`, `bg-popover` screen | 2 px ink-4 outline, radius 12; the screen square is `--field-lift-active`. Decorative. |
| `h1` | 30 px regular | `field-title` (28/600). |
| Body | 16 `text-muted-foreground`; one `text-foreground` paragraph | 16/500 ink-3 (5.73 worst); the "your dongle does not need this page" paragraph ink-1. `b` ink-1 600. |
| Chooser note (87) | `text-sm text-warning` | `field-note` (WARN with the `!` badge). |
| Connect / Retry | hand-rolled `bg-primary` button, about 32 px tall | `field-btn field-btn--primary`, 40 px. The `onClick` is untouched (sec 8.4). |
| Reassurance line (96) | 13 `text-foreground` | `field-hint` (13 ink-3). It is secondary; today it is louder than the body above it. |
| Install footer (22-28) | top border, underlined `text-foreground` button | hairline rule; the button is `field-btn--tertiary` (accent, underline on hover and focus) with a 40 px hit height. |

```
        [ dongle ]

        Connect your Pico Link                 <- field-title
        Plug it in, then pick Pico Link ...    <- ink-3, "Pico Link" ink-1
        (!) No device was chosen. ...          <- field-note, only when cancelled

        [ Connect ]                            <- primary, 40 px

        Audio keeps playing while ...          <- field-hint
        ------------------------------------
        New, blank or outdated board? Install or update firmware
```

### 3.3 Home (`HomeStack.tsx`, `OutMeter.tsx`, `FaultStrip.tsx`, `VoiceRow.tsx`, `ControllerDownBanner.tsx`)

Home stays bare on the ground, as the device Home does: no card around the hero.

| Element | Today | Field |
|---|---|---|
| Device name (45) | clamp 18-26 / 600 | same size, Geist 600 ink-1. |
| Hero (48-53) | clamp 48-140 / 800, `text-destructive` for NO LINK | Geist 800, same clamp and tracking; ink-1; NO LINK in `--field-err` (5.03 worst on the bare ground, and it is large text). |
| Bitrate (54-59) | clamp 22-36 | Geist 500 `tabular-nums` ink-1. ADAPTIVE tag is `field-eyebrow`. |
| Banner (60) | 700 `text-warning` | Geist 600 WARN (8.81). The min-height reservation is unchanged. |
| FX line (63-72) | `text-muted-foreground`, dashed underline button | ink-3; the preset name is a tertiary link (accent, underline on hover and focus) instead of a dashed border. |
| OUT meter | segments `bg-border`; lit colours read from `--meter-safe|warn|err`, peak from `--accent` | unlit `--field-lift-hair`; lit safe = ink, WARN, ERR; peak = accent. Labels OUT / L / R are `field-eyebrow`. Colours arrive through the custom-property names (sec 4.4). |
| Rule above faults | `h-px bg-border` | `--field-lift-hair`. |
| Fault row, live | 15/700 `text-destructive` or `text-warning` | 15/600; audible rows `--field-err-text`, others WARN; the glyph keeps `--field-err` / WARN. Meta 13 ink-3. Count ink-2 `tabular-nums`. |
| Fault row, recent | whole row `opacity-60` | no opacity (ERR at 60% is 2.70:1). Name ink-3, meta ink-3, glyph keeps its full tone colour. Tier is then carried by weight of ink, kind by glyph shape and colour. |
| Voice row | `border bg-card` box; switch `bg-muted-foreground` / `bg-destructive`, thumb `bg-card` | `field-card` (max-width unchanged). Label 15/600. Switch: off track ink-4, on track ERR (microphone live), thumb `--field-ink` in dark and white in light when off, `--field-on-state` when on. Caption `field-hint`, WARN when refused. |
| Chip-down banner | `border bg-card`, outline button | `field-alert field-alert--warn` (the device keeps working; this is a repair prompt, not a failure). Title 16/600 ink-1 with the WARN badge, body ink-2, button secondary. `role="alert"` unchanged. |

```
  Sony WH-1000XM5                                    OUT
  LDAC                                              || ||
  885 kbps  ADAPTIVE                                || ||
  (banner slot, reserved)                           || ||
  FX Warm                                           || ||
  +-----------------------------------+             L  R
  | Microphone (HD voice)      ( o  ) |
  | caption, two lines reserved       |
  +-----------------------------------+
  ___________________________________________
  (fault rows, bottom-anchored, 4 x 30 px reserved)
```

### 3.4 Settings cards (`SettingsTab.tsx`, `ScreenCard`, `CodecCard`, `SoftwareCard`, `ControllerCard`)

| Element | Today | Field |
|---|---|---|
| `h1` (119) | 22/600 | `field-title`. |
| `h2` (130) | 18/600 | `field-section`. |
| Every card `section` | `rounded-md border border-border bg-card p-4` | `field-card`. |
| Card `h3` | 16/600 | `field-card-title`. |
| Card body | 14 `text-muted-foreground` | `field-text` (ink-2 on the panel). |
| Fine print (`--text-3`, 13 px) | `#6e6b85`, **3.44:1 today, an existing failure** | `field-hint` (ink-3, 5.09). |
| Brightness / codec buttons | `Button` `default` vs `outline`, `size="sm"` | secondary buttons; the pressed one accent-filled through `[aria-pressed="true"]`. 36 px, 40 at `pointer: coarse`. |
| Software `dl` (46-57) | labels muted, values plain | labels ink-3; values `field-mono` 13 ink-1; "update available" accent; chip-down value WARN with a badge. |
| Software button | `Button` default | primary. |
| Advanced `details` (50) | card; inner sections are cards again | `field-card`; `summary` is `field-card-title` with a 44 px hit height; inner sections become `field-group` (no fill). |
| Hidden file inputs | `className="hidden"` | untouched. |
| Controller card | card; `<progress>`; confirm box `border p-3` | `field-card`, or `field-group` when inside Advanced; progress as `field-track` / `field-fill` (or `accent-color` on the native element if Fern prefers no markup move); result values mono; confirm box is `field-row[data-selected]` with primary + secondary. |
| Inline errors | `text-sm text-destructive` | `field-error`. |
| Firmware gate (107-116) | centred muted text | centred on the ground; title 20/600 ink-1, body ink-3. |

### 3.5 Backup and restore (`BackupCard.tsx`, `RestoreCard.tsx`, `RestoreReview.tsx`)

| Element | Today | Field |
|---|---|---|
| Both cards | card string; restore card `border-dashed border-accent` while dragging | `field-card`; dragging: 1 px dashed accent edge plus `--field-lift-active-in-panel`. |
| "This board: ..." line | `text-foreground` | ink-1; the counts are not mono (it is a sentence). |
| Download / Choose file | default / outline | primary / secondary. |
| Saved / done ticks | `text-success` svg | OK glyph, ink word (light OK is glyph-only). |
| Review headings | 18/600 | 20/600 ink-1. File name `field-mono` 13 ink-2, `break-all` kept. "Made on" line `field-hint`. |
| Review list rows (21) | `border-t border-border`, muted `dt` | hairline rows; `dt` ink-3, `dd` ink-1; tags ink-3, "needs pairing" WARN with the word. |
| Warn boxes (`WARN_BOX`, 49, 243) | `border-l-[3px] border-warning|destructive bg-secondary/40` | `field-alert--warn` / `field-alert`; text ink-1. |
| Store-full link | bare underline | tertiary link. |
| Applying | native `<progress>` with inline `accentColor: var(--accent)` | `field-track` / `field-fill`; the visible text stays `aria-hidden`, the live region untouched. |
| Action rows | `justify-end gap-2` | `field-actions`, still end-aligned on wide, full-width stacked under 480 px. |

### 3.6 Effects (`EffectsTab.tsx`, `LibraryPanel.tsx`, `BandTable.tsx`, `CurveEditor.tsx`)

| Element | Today | Field |
|---|---|---|
| Side cards (Effects, Headphones) | card string, `p-3` | `field-card` (12 px padding). Headers `field-eyebrow`; `2 of 8` mono ink-3. |
| Effect row (LibraryPanel 56) | selected `bg-accent/15`, hover `bg-secondary` | `field-row`; selected through `data-selected` (or the existing `aria-current` if present) with the accent bar; hover `--field-lift-active-in-panel` at half strength. Playing tick OK; unsaved dot WARN; usage count ink-3. |
| Headphone row | dot + name + native `select` | `field-dot`; name ink-1; "connected" ink-3; `select` is `field-input` at 32 px (36 coarse). |
| Name input (491) | `border border-border bg-transparent text-lg` | `field-input`, 18/600. Counter mono; invalid uses `--field-err-text`. |
| Bypass / Duplicate / Revert | outline sm | secondary. Bypass pressed state through `aria-pressed` if it has one today; otherwise unchanged. |
| Delete | outline + `text-destructive` | secondary with `--field-err-text` label. |
| Save to device | default sm | primary. |
| Status line (519-546) | muted; success / warning / destructive spans | ink-3 on the ground; saved is ink-2 with an OK glyph; bypass note WARN; failure `field-error`. |
| Curve card (CurveEditor 257) | card, `p-1`; canvas colours from `--border`, `--muted-foreground`, `--zero`, `--wash`, `--accent`, `--popover`, `--foreground` | `field-card`; grid `--field-lift-hair`, labels ink-3, zero line ink-4, band wash accent at 15%, curve accent (ink-3 when bypassed), node fill `--field-on-accent` with an accent ring (selected: accent fill, ink ring), node number ink-1. Tooltip is `field-dialog` at 12 px mono. |
| Bands table | card; row `border-t`; selected `bg-accent/10`; borderless inputs | `field-card`; hairline rows; selected `field-row[data-selected]`; inputs stay borderless inside the grid but gain the focus ring; values mono; remove button ink-3, `--field-err-text` on hover, 32 px hit box. |
| Crossfeed / Preamp / Mic boost / Used by | cards with eyebrow titles and segmented buttons | `field-card`, `field-eyebrow`, segmented secondary buttons, hints `field-hint`. Preamp number input `field-input` mono. Clip warning WARN with a badge. |
| Empty state (484) | dashed `border-border` box | dashed ink-4 edge, ink-3 text. |
| Drop overlay (464), dialogs (748-810) | `bg-scrim`; `border bg-popover` box | `field-scrim`; `field-dialog`; title 20/600; body ink-2; textarea `field-input` mono 13; actions primary + secondary; delete confirm is secondary with the err-text label (not an ERR fill). |
| Gate / loading / load error | centred muted | as the Settings gate. |

```
+- EFFECTS ---------- 2 of 8 -+   [ Warm                ] 4/16  [Bypass][Duplicate][Delete][Revert][Save]
||v Warm (lock)      1 device |   Previewing on Sony WH-1000XM5
|   Bright             unused |   +---------------------------------------------------------------+
| [New][Import file][Paste]   |   |  curve: hairline grid, accent curve, numbered nodes           |
+-----------------------------+   +---------------------------------------------------------------+
+- HEADPHONES ----------------+   +- BANDS -------- 2 of 10 -+   +- CROSSFEED -------------------+
| o Sony WH-1000XM5   [Warm v]|   ||1 Low shelf  100  2.00 ..|   | [Off][Light][Medium][Strong]  |
+-----------------------------+   +--------------------------+   +-------------------------------+
```

### 3.7 Dev scaffold (`DevPage.tsx`, `MeterCanvas.tsx`)

Not user-facing. It moves in R7 only because it is the last consumer of the Iris utilities (D3).

## 4. CSS architecture (for Fern), the shared components, and what gets deleted

### 4.1 How a screen opts in

W6 scoped everything to `.field` so nothing outside the wizard moved. The rollout keeps that
mechanism, because it is what makes each step independent:

- **R0** hoists the *token definitions* from `.field` / `[data-theme="light"] .field` to
  `:root, [data-theme="device"], [data-theme="dark"]` and `[data-theme="light"]`. Nothing outside the
  wizard reads a `--field-*` property, so no pixel moves. `.field` keeps only `color`, `font-family`
  and `font-weight`, and stays the opt-in for type and for the scoped rules below.
- **R1-R6** add `field` to one screen's root element and swap that screen's Iris utilities for
  `field-*` classes. Reverting a step is reverting one commit that touches that screen's files and
  its own block in `index.css`.
- **R7** puts `field` on the app root once, removes the per-screen ones and deletes Iris.

Type therefore moves screen by screen with `.field`, not globally: each step's screenshots cover its
own metric changes, and there is never a step where Geist lands on a screen nobody reviewed.

### 4.2 The shared `Button` (`components/ui/button.tsx`)

25 call sites, four variants (`default`, `secondary`, `outline`, `ghost`), three sizes. Changing the
variant strings would move every screen at once. Instead:

- R0 adds a stable hook class per variant and size to the `cva` strings: `pl-btn`,
  `pl-btn--default|secondary|outline|ghost`, `pl-btn--sm|md|lg`. No visual effect.
- R0 adds unlayered rules keyed on the scope: `.field .pl-btn--default` gets the primary look,
  `--outline` and `--secondary` the secondary look, `--ghost` the tertiary look,
  `.field .pl-btn[aria-pressed="true"]` the accent fill, `.field .pl-btn--sm` 36 px (40 at
  `pointer: coarse`). Unlayered CSS already beats the Tailwind utilities (W6 relies on it for the
  focus ring).
- So a screen's buttons turn Field the moment its root gains `field`, with no edit at the call site.
  The wizard keeps passing `field-btn--<role>`; R7 may drop that in favour of variants.
- R7 deletes the Iris strings from `button.tsx` and the `.field` prefix from the rules.

Needs from the component, all class-level: a `danger` treatment (`.field .pl-btn.text-destructive`
maps to `--field-err-text` during the rollout; R7 may add a real `danger` variant), and nothing else.
Raw `<button>`s (top-bar tabs, Connect, Retry, install link, FX link, voice switch, chip-down repair,
band remove, effect row, store-full link) take `field-*` classes in their own step.

### 4.3 Card, ground, bar

- **No `<Card>` component is introduced during the rollout.** It would turn 22 class swaps into 22
  markup refactors. `.field-card`, `.field-card-title`, `.field-eyebrow`, `.field-group` are CSS
  classes. Extracting a component is optional follow-up after R7.
- **Ground.** Preferred: a pure-CSS page layer, `body::before { position: fixed; inset: 0 0 auto 0;
  height: 100lvh; z-index: -1; ... }` carrying today's `.field-ground` gradients, with the app root's
  `bg-background` removed in the same step. Fallback if the stacking does not hold: keep the
  `aria-hidden` `div.field-ground` W6 used and move it from `UpdateWizard.tsx` to the app root (one
  inert element, same as W6's precedent). Fern picks; both are class/CSS-only.
- **Bar.** Sec 8.1.

### 4.4 Edits that are not class strings (need D2)

1. `OutMeter.tsx:23,31-35` and `CurveEditor.tsx:78-84`: the custom-property *names* passed to
   `getPropertyValue`, and the fallback hex literals. Constants only; no control flow.
   Alternative with zero TS change: keep `--meter-safe`, `--meter-warn`, `--meter-err`, `--zero`,
   `--wash`, `--border`, `--accent`, `--popover`, `--foreground`, `--muted-foreground` alive as
   aliases of Field tokens forever. That leaves nine Iris names in the stylesheet permanently.
2. `TopBar.test.tsx:60` asserts the literal class `text-destructive` on the battery glyph.
3. `data-selected` on the effect row and band row, if no ARIA state is already there to select on.
   If Fern prefers, the selected state can stay a conditional class string (`field-row--selected`),
   which is a pure class swap.
4. `index.html`: one `<link rel="preload">` for Geist (sec 8.3).

### 4.5 What is deleted in R7

From `web/src/index.css`:

- The whole Iris block: `:root, [data-theme="device"], [data-theme="dark"] { --background ... --zero }`
  and `[data-theme="light"] { ... }` (lines 53-129), and its 40-line provenance comment (13-52), which
  moves to this doc's history.
- Every colour line of `@theme inline` (132-163). `--radius-*` stays only if a utility still uses it.
- `body { font-family: system-ui ... }` becomes Geist; `body` background becomes the ground base.
- The `.field` / `[data-theme="light"] .field` selectors collapse into the root theme selectors; the
  `.field ` prefix comes off `:focus-visible` and the `pl-btn` rules.

Kept, renamed into the Field namespace: scrim, wash (accent at 15%), the meter triple (aliases of
ink / WARN / ERR; the meter may later want brighter fills than text, so they stay separate names).

From components: the Iris variant strings in `button.tsx`; `focus-visible:outline-none
focus-visible:ring-2 focus-visible:ring-ring`; per-screen `field` classes; the wizard's ground `div`
if R1 left it.

R7's gate is mechanical: this must print nothing.

```
grep -rnE "(bg|text|border|ring|accent)-(background|foreground|card|popover|primary|secondary|muted|accent|destructive|success|warning|border|input|ring|text-3|meter-|on-brand|on-warn|scrim|wash|zero)|var\(--(background|foreground|card|popover|primary|secondary|muted|accent|destructive|success|warning|border|input|ring|text-3)\b" web/src --include=*.tsx --include=*.ts --include=*.css
```

Not touched: `ThemeProvider` and its three theme names. `device` and `dark` are already identical;
collapsing them is a logic change and a separate decision (D5).

## 5. Rollout order

| Step | Lands | Looks like afterwards | Still Iris | Depends on |
|---|---|---|---|---|
| R0 | Token hoist, new tokens, primitive classes, `pl-btn` hooks, the two scripts | Pixel-identical | everything but the wizard | - |
| R1 | Ground for the whole page, top bar, mini strip, battery glyph, unplugged overlay | The wizard is finished (no Iris bar over the field). Other screens: Iris content on the Field ground under a Field bar | Connect, Home, Settings, Effects | R0 |
| R2 | Connect screens | First contact is Field, and Connect -> "Install or update firmware" -> wizard is one look | Home, Settings, Effects | R0 |
| R3 | Home | The landing view after connect is Field | Settings, Effects | R0 |
| R4 | Settings cards, Advanced, Controller card, gate | Settings is Field except the two backup cards | Backup / Restore, Effects | R0 |
| R5 | Backup, Restore, Review (11 flow states) | Settings fully Field | Effects | R0 |
| R6 | Effects: library, editor, canvas, table, dialogs | Whole product Field | Dev scaffold | R0 |
| R7 | Delete Iris, hoist `field` to the root, Dev scaffold | No visual change intended | nothing | R1-R6 |

Why this order: R1 first because it repairs a seam that is already shipped and removes the one thing
that would otherwise flash on every tab change (the ground). Then the path a new user walks:
Connect, Home, Settings (where the wizard is launched from). Effects last because it is the
largest, has the canvas, and is the screen where a regression costs the user unsaved work.

Independence: R2-R6 each depend on R0 only. Any of them can be reverted, skipped or reordered. If
R1 is reverted while later steps stay, Field panels sit on the flat Iris background `#080810`, which
is darker than every field corner, so every measured pair gets better, not worse. R4 and R5 are split
so a restore-flow regression can be reverted without losing the Settings cards.

**The mixed state is usable, and measured** (sec 7.2): Iris text on the Field ground stays above
4.5:1 for every token that passes today. Opaque Iris cards on the gradient read as slightly cooler
slabs; odd, not broken.

## 6. Acceptance common to every step

1. Files touched: the step's components, its block in `index.css`, class-name expectations in tests.
   `git diff` shows no change to a handler, prop, hook, copy string or `data-testid`.
2. `npm test` in `web/`: same test count as before the step, all passing.
3. `shoot-rollout.mjs` with the step's jobs, dark and light at 1200 and 390, saved to
   `web/screenshots/rollout-<step>/`; every shot inspected at 2x zoom, BR corner first.
4. Pixel diff of every screen **not** in the step against the previous step's set is empty outside
   the live meter.
5. Keyboard pass over CDP (real Tab events): every stop shows the 2 px accent ring with its 2 px gap.
6. `prefers-reduced-motion: reduce` and `forced-colors: active` emulated on one shot per step.
7. Network panel: own origin only.

## 7. Contrast

Method: `web/screenshots/field-contrast.mjs`, the sec 8.2 method of the tokens doc (WCAG 2.x relative
luminance, sRGB alpha compositing, every dark stack at all four ground corners, worst / best). The
numbers below are its output; the W6 columns reproduce sec 8.2 to the second decimal.

### 7.1 New surface stacks

Dark (worst / best of TL, TR, BL, BR):

| Foreground | bare ground | panel | selected row or in-panel button | in-panel button, hover | **panel in panel** | dialog `#302a36` |
|---|---|---|---|---|---|---|
| ink 100% | 13.29 / 16.04 | 11.08 / 13.77 | 9.67 / 12.10 | 8.45 / 10.56 | 9.20 / 11.51 | 12.30 |
| ink 82% | 9.39 / 10.98 | 8.02 / 9.68 | 7.11 / 8.66 | 6.32 / 7.69 | 6.81 / 8.29 | 8.79 |
| ink 60% | 5.73 / 6.36 | 5.09 / 5.86 | 4.63 / 5.39 | **4.22** / 4.92 | **4.47** / 5.22 | 5.46 |
| ink 40% (non-text) | 3.36 / 3.50 | 3.13 / 3.41 | **2.94** / 3.25 | 2.76 / 3.07 | 2.88 / 3.19 | 3.28 |
| accent `#ac9fff` | 6.53 / 7.89 | 5.45 / 6.77 | 4.75 / 5.95 | 4.16 / 5.19 | 4.52 / 5.66 | 6.05 |
| err-text `#ff8a80` | 6.56 / 7.92 | 5.47 / 6.80 | 4.78 / 5.98 | 4.18 / 5.22 | 4.55 / 5.69 | 6.08 |
| ERR `#ff6054` (UI) | 5.03 / 6.08 | 4.20 / 5.22 | 3.66 / 4.58 | 3.20 / 4.00 | 3.48 / 4.36 | 4.66 |
| WARN `#ffba40` | 8.81 / 10.64 | 7.35 / 9.13 | 6.41 / 8.02 | 5.61 / 7.01 | 6.10 / 7.64 | 8.16 |
| OK `#6ede96` (glyph) | 8.96 / 10.81 | 7.47 / 9.28 | 6.52 / 8.16 | 5.70 / 7.12 | 6.20 / 7.76 | 8.29 |

Light (flat):

| Foreground | bare ground | panel | selected row or in-panel button | in-panel button, hover | panel in panel | dialog `#ebebee` |
|---|---|---|---|---|---|---|
| ink 100% | 16.95 | 15.33 | 14.11 | 12.99 | 13.88 | 15.33 |
| ink 82% | 10.01 | 9.34 | 8.81 | 8.31 | 8.71 | 9.34 |
| ink 66% | 5.70 | 5.47 | 5.28 | 5.09 | 5.24 | 5.47 |
| ink 48% (non-text) | 3.20 | 3.13 | 3.07 | 3.01 | 3.06 | 3.13 |
| accent `#4a39c2` | 7.33 | 6.63 | 6.10 | 5.62 | 6.00 | 6.63 |
| ERR / err-text `#c0145e` | 5.56 | 5.03 | 4.63 | **4.26** | 4.55 | 5.03 |
| WARN `#8c5800` | 5.55 | 5.01 | 4.62 | **4.25** | 4.54 | 5.01 |
| OK `#137a4b` (glyph) | 4.98 | 4.50 | 4.14 | 3.81 | 4.07 | 4.50 |

Rules these numbers force:

| Finding | Rule |
|---|---|
| Panel in panel: ink 60% is 4.47 | No card inside a card. Advanced's inner sections are `field-group`, the Controller card inside Advanced is a group. |
| In-panel button hover: ink 60% 4.22, accent 4.16, light ERR / WARN 4.25 | A button label is always ink-1 (8.45 worst) or, for danger, err-text; and the danger button's hover does not add a second lift in dark (4.18): it underlines instead. No ink-3, accent or WARN text on a hovered in-panel control. |
| Ink-4 input boundary on a selected row: 2.94 | Inputs with a boundary never sit on a selected row. The band table's inputs are borderless grid cells (as today) and identified by the column header and the focus ring. |
| Dialog surface must be opaque | `--field-dialog-surface` is a solid colour (the 8% dialog lift over the mean of the four corners, `#1f1926` -> `#302a36`; light `#ebebee`). ink 60% on it is 5.46. |

Single pairs:

| Pair | Dark worst / best | Light | Bar |
|---|---|---|---|
| Input boundary (ink-4) vs panel / vs bare ground | 3.13 / 3.41, 3.36 / 3.50 | 3.13, 3.20 | 3 |
| Switch off: track (ink-4) vs panel; thumb vs track | 3.13; 3.54 | 3.13; 3.73 | 3 |
| Switch on: ERR fill vs panel; thumb vs fill | 4.20; 6.61 | 5.03; 5.99 | 3 |
| Segmented: on-accent on accent; accent fill vs the unselected button beside it | 8.58; 4.75 | 7.91; 6.10 | 4.5; 3 |
| Meter: lit safe / WARN / ERR / peak vs an unlit segment | 10.28 / 6.82 / 3.89 / 5.05 | 14.10 / 4.61 / 4.62 / 6.10 | 3 |
| Curve: accent vs panel; zero line (ink-4) vs panel; node fill vs ring | 5.45; 3.13; 8.58 | 6.63; 3.13; 7.91 | 3 |
| MIC pill label on ERR | 6.61 | 5.99 | 4.5 |
| Hero NO LINK (ERR, 48 px and up) on the ground | 5.03 | 5.56 | 3 (large) |
| Fault row, recent tier, ERR at 60% opacity (today's treatment carried over) | **2.70** | **2.96** | fails 4.5: use ink-3 for the name (5.73 / 5.70) |
| Top bar surface (panel lift at the top corners only) | TL `#27243c`, TR `#1a2436`: the panel column, minus its BR worst case | `#ebebee` | - |

### 7.2 The mixed state (after R1, before a screen's own step)

| Iris token | on the Field ground (worst / best) | on Iris background today | on an Iris card today |
|---|---|---|---|
| foreground `#f7f7f7` | 13.99 / 16.88 | 18.62 | 16.42 |
| muted-foreground `#a5a2bd` | 6.07 / 7.32 | 8.08 | 7.12 |
| warning `#ffb221` | 8.31 / 10.03 | 11.06 | 9.75 |
| destructive `#ff595a` | 4.87 / 5.88 | 6.49 | 5.72 |
| accent `#948aff` | 5.24 / 6.32 | 6.97 | 6.15 |
| success `#42db8c` | 8.38 / 10.11 | 11.16 | 9.84 |
| text-3 `#6e6b85` | 2.93 / 3.54 | 3.90 | **3.44** |

Everything that passes today still passes on the ground. `--text-3` (13 px fine print in the Backup
and Controller cards, the recent fault meta) **already fails AA today**; it sits on opaque cards so
R1 does not make it worse, and R3-R5 fix it by moving it to ink-3. The Iris primary button fill
against its surround goes from 3.19 to 2.40 worst; its label (5.84) is what identifies it and is
unchanged. Opaque Iris cards against the ground are 1.00-1.17 (1.13 today); their border 1.18-1.42
(1.57 today). Light is identical to today in the mixed state (the light ground is the same flat
`#f6f6f9`).

### 7.3 Re-measurement plan (per step, by Tess)

1. Run `field-contrast.mjs`; paste its tables into the step's "As built" section. If the step added a
   surface stack that is not a column yet, add the column first.
2. Sample the screenshots, not the tokens: for the step's worst-corner shot, read the rendered
   foreground and background pixels of the smallest text on each surface at 2x and compute the ratio.
   The W6 doc found the rendered corners are not the token corners (`#31211b` vs `#34231a`).
3. Light and dark, 1200 and 390. At 390 the bottom of a long page scrolls over the BR corner, so the
   last card of Settings and the Used-by card of Effects are the ones to sample.
4. Focus: Tab through every stop of the step's screen in both themes; ring is accent against its
   adjacent surface (4.75 worst on a selected row, 6.53 on the ground; light 6.10 / 7.33).
5. `prefers-reduced-motion`: computed `animation-name: none` and `transition-duration: 0s` on anything
   the step animates (switch thumb, progress fill, hover transitions).
6. `forced-colors: active`: every `field-card`, `field-input`, `field-row`, `field-bar`, `field-dialog`
   and button has a `CanvasText` border; selected rows and pressed segments use `Highlight`; the
   meter's lit segments keep their colours through `forced-color-adjust: none` and the unlit ones
   become `GrayText`.
7. Touch targets at 390: 40 px buttons, 44 px rows, switches and `summary`; segmented brightness
   buttons in their five-column grid are the tight case.

## 8. Risks

### 8.1 Sticky top bar

Content scrolls under the bar, so it cannot be a translucent lift: it would show text through it,
and the fix for that (blur) is ruled out. Design: the bar is opaque and paints its own copy of the
ground under a panel lift. It is `sticky top-0` and the first child of the page, so its viewport
position never changes; the same four radial gradients with `background-size: 100vw 100lvh`,
`background-position: 0 0`, `no-repeat`, over the base colour, line up with the page ground to the
pixel without `background-attachment: fixed` (slow, and unreliable on mobile). Checks: a zoomed shot
of the bar's bottom edge at scroll 0 and mid-scroll shows no step in the gradient; the unplugged
overlay (`fixed top-13`) still starts exactly under it; the bar keeps `z-10` over the wizard column
(`z-index: 1`). Forced colours: a `CanvasText` bottom border.

### 8.2 Ground cost on low-end phones

The ground is one viewport-sized layer of four gradients. Fixed elements get their own compositor
layer, so scrolling does not repaint it; the cost is rasterising it once, and again on resize. On
Android Chrome the URL bar collapsing changes the viewport height while scrolling, which would
re-raster an `inset: 0` layer every time: size it to `100lvh` so it does not change. Translucent
lifts are plain alpha blending. Rules that keep it cheap: no `backdrop-filter`, no
`background-attachment: fixed`, no animated property on the ground. Home's meter flips its segment
colours at 30 Hz above the ground: give the meter `contain: layout paint` so those repaints do not
invalidate anything else. Measure in R1 and R3 over CDP with `Emulation.setCPUThrottlingRate` 6 at
390x844: a 10 s trace of Home with the fake meter running, before and after; accept if the 95th
percentile frame time and the paint area per frame are not worse than before, and scrolling Settings
adds no raster of the ground. If it fails, the fallback is a flat ground at `pointer: coarse` (the
base colour plus one linear gradient); the contrast table still holds because the corners bound it.
(WebUSB on phones means Android Chrome only; iOS never reaches Home.)

### 8.3 Font loading on Home

Until R3 the fonts load only when the wizard opens. From R1 (the bar) they are on the landing view,
and from R3 the 140 px hero is set in Geist. With `font-display: swap` the hero is painted in
`system-ui` and re-set when Geist arrives: a visible jump in the widest element on the page. Height
is already reserved in `HomeStack` (the `min-h` slots), so the shift is horizontal only. Mitigation,
all static: preload `Geist-Variable.woff2` (69 KB; not Geist Mono, 71 KB, which is small text and can
swap) from `index.html`, and declare a metric-matched fallback face (`"Geist Fallback"`, local Arial
with `size-adjust` and ascent / descent overrides) ahead of `system-ui` in `--field-font`. Fonts stay
self-hosted under OFL 1.1 with `OFL.txt` and `LICENSE.geist` as today; no font host, and acceptance
item 7 checks it. Check: throttle the network to Slow 4G over CDP, capture Home at 200 ms steps, and
confirm the hero's width changes by under 2% at the swap.

### 8.4 WebUSB gesture handlers

`navigator.usb.requestDevice` needs a user activation. Connect and Retry are raw `<button>`s whose
`onClick` calls `onConnect` directly; the plan changes their `className` only. Do not replace them
with the shared `Button` in R2 if that changes anything but the class, do not wrap them, do not
add a pointer-events overlay or an animation that delays the click, and keep them real `<button
type="button">`s. Same for the hidden file inputs (`className="hidden"`, triggered by a button
click) and the drag-and-drop targets. Check in R2: a diff of `ConnectScreens.tsx` shows only
`className` attributes; and one manual click on real hardware opens the chooser (the fake cannot
prove this: it never calls WebUSB).

### 8.5 Others

- **Geist is wider than the system font in the top bar.** `TopBar` switches layouts on measured
  widths (860 / 920 / 700 / 380 px, `TopBar.tsx:33-41`). Re-shoot `screenshots/topbar/` at all six
  widths with and without the MIC pill in R1; if something collides the fix is letter-spacing or the
  chip's padding, not the breakpoints (those are logic).
- **Class-coupled test** (`TopBar.test.tsx:60`), sec 4.4.
- **Canvas colour reads happen from `documentElement`**, so the tokens must be on the root (R0's
  hoist), not on `.field`. This is the reason R0 exists as its own step.
- **Unsaved work on Effects.** R6 must not remount the editor differently; class changes do not, but
  a wrapper element would. No new wrappers in R6.
- **Light theme changes character**: cards go from white-on-grey to a 5% darker lift on the same
  grey, as the wizard already does. Expected, called out so it is not filed as a bug (D6).
- **Scope creep in R7.** Deleting Iris is the step where "while I am here" refactors happen. Its
  acceptance is the grep in 4.5 plus an empty pixel diff, nothing more.

## 9. Bead breakdown

One bead per step, one supervisor dispatch each, Tess proves each. All are children of a new epic
"Field for web: whole companion". Common acceptance (sec 6) applies to every bead and is not repeated.

| Bead | Title | Files | Acceptance, beyond sec 6 |
|---|---|---|---|
| R0 | Field web foundations: token hoist, primitives, button hooks, scripts | `index.css`, `components/ui/button.tsx`, `screenshots/shoot-rollout.mjs`, `screenshots/field-contrast.mjs` | All 27 `rollout-before` shots and the 17 `wizard-w6` shots reproduce with an empty pixel diff outside the live meter. `getComputedStyle(document.documentElement).getPropertyValue("--field-ink")` is non-empty on Home. New classes exist and are unused. `field-contrast.mjs` output matches sec 7.1. |
| R1 | Field shell: page ground, top bar, mini strip, unplugged overlay | `HomeApp.tsx` (root class), `TopBar.tsx`, `MiniLiveStrip.tsx`, `BatteryGlyph.tsx`, `UnpluggedOverlay.tsx`, `UpdateWizard.tsx` (ground `div` out), `index.css`, `index.html` (preload) | Wizard shots: no Iris bar, bar and ground continuous at 2x. `screenshots/topbar/` re-shot at 390 / 500 / 640 / 760 / 840 / 1200 on all three tabs, with `voice=on` and `battery=15`: nothing overlaps or clips. Bar is opaque mid-scroll on Settings. Perf trace per 8.2. Mixed-state shots of Home, Settings, Effects, Connect reviewed and kept. Tabs keep `role="tab"`, `aria-selected`, `disabled`. |
| R2 | Field Connect screens | `ConnectScreens.tsx`, `index.css` | Diff is `className`-only. `connect`, `connect` with note, `nochromium` shot in both themes and at 390; `busy` and `oldfw` per D4. Connect and Retry are 40 px; install link has a 40 px hit height. One real-hardware click opens the chooser (Andreas or Tess with a board). |
| R3 | Field Home | `HomeStack.tsx`, `OutMeter.tsx`, `FaultStrip.tsx`, `VoiceRow.tsx`, `ControllerDownBanner.tsx`, `index.css` | Shots: streaming, NO LINK, voice on / off / refused, chip down, at least one live and one recent fault row of each severity, at 1200 and 390, both themes. No slot changes height between empty and full (compare bounding boxes of the five reserved slots with today's). Meter lit / unlit pairs sampled from pixels. Recent fault name sampled at 4.5 or better. Font-swap check per 8.3. Perf trace per 8.2. Switch keeps `role="switch"` and `aria-checked`. |
| R4 | Field Settings cards | `SettingsTab.tsx`, `ScreenCard.tsx`, `CodecCard.tsx`, `SoftwareCard.tsx`, `ControllerCard.tsx`, `index.css` | No panel inside a panel anywhere (DOM check: no `.field-card .field-card`). Shots: idle, gate, Advanced open, Controller card in three `esp=` scenarios including the confirm box and progress, Screen and Codec cards per D4. Software values are mono. Last card sampled over the BR corner at 390. `summary` and segmented buttons meet the touch sizes. |
| R5 | Field backup and restore | `BackupCard.tsx`, `RestoreCard.tsx`, `RestoreReview.tsx`, `index.css` | Shots of all `fakeBackup=` scenarios (`idle`, `review`, `reviewMixed`, `emptyBoard`, `editor`, `newerFirmware`, `upToDate`, `storeFull`, `deviceBusy`, `invalid`, `applying`, `done`, `partial`), dark and light. Headings that take programmatic focus (`tabIndex={-1}`) still receive it and show no ring artefact. Live regions and `role="alert"` nodes unchanged in the DOM diff. Drag state shot. |
| R6 | Field Effects | `EffectsTab.tsx`, `LibraryPanel.tsx`, `BandTable.tsx`, `CurveEditor.tsx`, `index.css` | Shots: editor, empty, gate, loading, all four dialogs, drop overlay, bypassed, dirty, name invalid, clip warning, at 1200 and 390, both themes. Canvas pixels sampled: curve, zero line, node ring, labels against sec 7.1. Keyboard: curve nodes, table cells, dialog trap all show the ring. Editing a band, switching tabs and returning keeps the draft (no remount). No new wrapper elements in the diff. |
| R7 | Delete Iris; one scope; Dev scaffold | `index.css`, `button.tsx`, every screen root (remove per-screen `field`), `DevPage.tsx`, `MeterCanvas.tsx`, `web/README.md`, this doc's As-built section | The grep in 4.5 prints nothing. Pixel diff of the full R6 set is empty outside the live meter. `index.css` no longer contains `--card`, `--muted-foreground` or `@theme inline` colour lines. Built CSS is smaller than before R0 plus the Field block (record both sizes). The tokens doc and INDEX rows are updated to "whole companion". |

Dependencies: R1-R6 each depend on R0. R7 depends on R1-R6. R5 after R4 only by convention (shared
`index.css` block for Settings); no hard dependency.

## 10. Open decisions (Andreas)

| # | Decision | Recommendation |
|---|---|---|
| D1 | Shell first (a few merges of Iris content on the Field ground) or hold everything for one release? | Shell first. Each step ships; the mixed state is measured and usable. |
| D2 | Allow the four non-class edits in sec 4.4 (canvas token names, one test assertion, a `data-selected` hook, one preload link)? | Yes. The alternative keeps nine Iris variable names alive permanently. |
| D3 | Dev scaffold (`?dev`): restyle in R7, or freeze a private copy of the Iris values for it? | Restyle in R7; it is 20 lines of classes and removes the last consumer. |
| D4 | Four states have no fake: `busy`, `oldfw`, unplugged, and the Screen / Codec cards. Add dev-only query knobs (a small logic change in dev-gated code, its own bead before R2), or cover them with jsdom renders and hardware only? | Add the knobs. Otherwise three first-contact screens ship unseen. |
| D5 | Collapse the `device` and `dark` themes (identical today) into one? | Not in this rollout; it is ThemeProvider logic. File separately if wanted. |
| D6 | Light theme: cards become a 5% darker lift instead of white, as the wizard already is. Keep? | Keep; one rule for both themes. |
| D7 | The Bluetooth-chip-down banner becomes a WARN alert (it is a repair prompt and audio still works over the cable) rather than a neutral card. | WARN. Say if you want it ERR. |

## 11. Not in scope

Copy, layout structure, breakpoints, any new feature, the device UI, the board line on screens
other than the wizard (it needs model data the screens do not have), splitting result lines into
label and mono value where the copy model does not carry them apart (W6 sec 8.1 item 8 stands).

## As built: R1 shell (pico-link-e5td.4)

- Ground: `.field-page::before` (fixed, `100vw x 100lvh`, z-index -1) on the app root, which has `isolation: isolate`; the wizard's own ground `div` is gone. `field` is NOT on the app root (it would turn the whole page Geist and apply the `.pl-btn` rules to unreviewed screens); it is on the top bar and on the unplugged overlay only. Light ground is flat `#f6f6f9`, as before.
- Bar: `field field-bar` (opaque, sec 8.1 recipe, unchanged CSS from R0). Tabs: `.field-tab` (ink-3, selected ink-1 + 2 px accent underline). Mini strip: `field-chip field-mini` (codec Geist 12/600, kbps mono ink-3, tracks hairline, bars accent). Overlay: `field-scrim` + `field-dialog`.
- D2 edits used: `TopBar.test.tsx:60` (`text-destructive` -> `field-c-err`) and the Geist preload in `index.html` (Vite rewrites it to the hashed asset, verified in `dist/index.html`). `text-muted-foreground` / `text-warning` stay on the battery glyph's normal / low tiers because two other TopBar tests assert them; `field-c-*` is appended so the Field colour wins. R7 removes both.
- Deviation: the link dot is `.field-dot` (8 px) instead of 10 px.
- Tests: 908 passed / 57 files, before and after (`vitest run`); `tsc -b` and `npm run build` clean.
- Pixel diff vs `rollout-before` (light, below the bar): max channel delta 2 (settings, connect) to 9 (fx-light, canvas edges), i.e. antialiasing only; dark differs everywhere by design (the ground replaces the flat `#080810`).
- Contrast: `field-contrast.mjs` reproduces sec 7.1 exactly; R1 uses these stacks. Bar surface at the top corners is TL `#27243c` / TR `#1c2536` (rendered pixels (39,37,59) / (28,37,54), match). Worst cases on the bar (dark, panel column): ink-3 tabs and USB chip 5.09 (rendered 5.68 TL, 5.80 TR); ink-1 11.08; accent update dot / BT glyph 5.45; err-text on the mini strip NO LINK 5.47; WARN muted volume 7.35 and low battery 7.35; OK dot 7.47; ink-4 off BT glyph and off dot 3.13 (non-text, bar 3); MIC label on ERR 6.61 dark / 5.99 light; unplugged dialog ink-2 8.79, ink-1 12.30. Light: ink-3 5.47, accent 6.63, ERR / err-text 5.03, WARN 5.01 on the panel lift.
- Shots: `web/screenshots/rollout-r1/` (27 screens + 13 wizard + `topbar/` 18 at 390/500/640/760/840/1200 on all tabs with `voice=on&battery=15`: nothing collides). Dark JPEGs are the recipe's q82. Not covered: unplugged overlay has no fake (D4), perf trace per 8.2, forced-colors / reduced-motion emulation (rules added, not emulated).
- Font cost (R1 review): the Geist preload makes every page fetch about 140 KB of fonts (Geist 69.8 KB + Geist Mono 71.5 KB), ending the W6 property that pages without `.field` download no font. Allowed by D2.

## As built: R2 Connect screens (pico-link-e5td.5)

- `ConnectScreens.tsx` diff is `className`-only (the `<b>` loses its class). Root is `field field-connect` (type scope plus the focus ring); `field` is on the Connect root only, so no other screen moves. CSS is the delimited `/* R2 Connect */ ... /* end R2 */` block at the end of `index.css`.
- Classes: `field-dongle` (2 px ink-4 outline, radius 12) with `field-dongle-screen` (`--field-lift-active`); `field-title`; `field-connect-body` (16/1.55 ink-3, `--strong` ink-1, `b` ink-1 600); `field-note` (existing WARN + `!` badge); Connect and Retry `field-btn field-btn--primary` (40 px, measured); `field-hint`; `field-install` (hairline rule, 14 ink-3) with the install button `field-btn field-btn--tertiary field-install-link` (40 px hit height, accent, underline on hover and focus, zero inline padding so a wrapped link at 390 aligns with the text).
- All Connect surfaces are bare ground (no panel, no in-panel button), so only the bare-ground column of `field-contrast.mjs` applies. Dark worst / best, light: ink-1 13.29 / 16.04, 16.95; ink-3 body, hint, install text 5.73 / 6.36, 5.70; accent install link 6.53 / 7.89, 7.33; WARN note 8.81 / 10.64, 5.55; on-accent label on the primary button 8.58, 7.91; dongle outline ink-4 3.36 / 3.50, 3.20 (non-text, bar 3). Hover on the buttons adds no lift (primary is solid, tertiary only underlines). Rendered samples (light, connect-light): accent 7.33, ink-3 5.68, matching the tokens.
- Shots: `web/screenshots/rollout-r2/` (the full recipe set plus `connect-note-*` via a stubbed `requestDevice` NotFoundError, `jobs-connect.json`, `jobs-note.json`). Reviewed against `rollout-before` and `rollout-r1` at 2x in dark, light and 390. Connect, nochromium, busy, oldfw and the cancelled note are changed; every other shot differs from r1 only in live regions (top-bar mini strip, Home hero and meter, dev canvas), confirmed by re-shooting the same page twice, which differs in the same regions.
- Keyboard (real Tab events over CDP): every stop (Connect or Retry, install link) shows the 2 px accent ring with 2 px offset, dark and light, all five Connect states. Reduced motion: `animation-name: none`, `transition-duration: 0s` on both buttons. Forced colors: dongle and rules `CanvasText`, buttons 1 px `CanvasText` border, install link `LinkText` underlined (`connect-forced-colors-busy.png`).
- Not covered: the real-hardware click that opens the chooser (the handlers are untouched; needs Andreas or Tess with a board).
- Tests: 913 passed / 58 files before and after; `tsc -b` and `npm run build` clean.

## As built: R3 Home (pico-link-e5td.6)

- Scope: `HomeStack`, `OutMeter`, `FaultStrip`, `VoiceRow`, `ControllerDownBanner` (class strings only) and one delimited block in `index.css` (`/* R3 Home */ ... /* end R3 */`). `field` is on HomeStack's root, the voice card and the chip-down banner (not on `HomeApp`). No handler, prop, copy or `data-testid` change; `HomeApp.tsx` untouched.
- Hero: ink-1 on the inherited `field` colour; NO LINK is `--field-err` (`.field-home-nolink`). ADAPTIVE and OUT / L / R are `field-eyebrow`. FX preset is an accent link, underline on hover and focus (no dashed border). Banner is WARN 600. Rule above faults is `--field-lift-hair`.
- Fault rows: live audible `--field-err-text`, live concealed WARN, glyph keeps `--field-err` / WARN. Recent rows have NO opacity: name ink-3, glyph at full tone. Meta is ink-3 in both tiers (the 3.44:1 `--text-3` is gone from Home). Count ink-2 `tabular-nums`.
- Voice row: `field-card`; switch off = ink-4 track, ink thumb (white in light); on = ERR track, `--field-on-state` thumb; 44 px hit height via `::after`. Caption is ink-3 (WARN when refused) and keeps its 13 px / 1.3 / 2.6em reservation (not `field-hint`, whose 1.45 line height would overflow the two-line slot).
- Chip-down banner: `field-alert field-alert--warn` (D7), row layout, WARN badge on the title, body `field-text`, `field-btn--secondary` (ink-1 label).
- Meter (D2 non-class edit, constants only in `OutMeter.tsx`): the canvas reads `--field-meter-unlit` (alias of `--field-lift-hair`, `GrayText` in forced colours), `--field-meter-safe` (alias of `--field-ink`, `CanvasText` forced), `--field-warn`, `--field-err`, `--field-accent`; fallbacks are the dark values. Segments are `.field-meter-seg` with `forced-color-adjust: none`; the meter root has `contain: layout paint`. Dark and light compared: lit ink / WARN / ERR / peak against unlit read correctly in both.
- Layout: the five reserved slots keep their heights (fault rule at y 395 before and after). The voice card is 12 px taller (16 px padding vs 10/14), so the rule below it moves from 491 to 503; the chip-down banner is 9 px shorter.
- Contrast: `field-contrast.mjs` unchanged and sufficient (no new stack). Worst cases used: ink-3 on the bare ground (fault meta, recent name, FX label, voice caption on the panel) 5.73 dark / 5.70 light on the ground, 5.09 / 5.47 on the voice panel; err-text live name 6.56 / 5.56; WARN 8.81 / 5.55; ERR NO LINK 5.03 / 5.56 (large); switch off track 3.13 / 3.13, on 4.20 / 5.03, thumb on ERR 6.61 / 5.99. Rendered light sample (2x, 390): ink-3 on `#f6f6f9` = 5.68 for the recent name, the meta and the FX label.
- Checks: real Tab over CDP, 2 px accent ring with 2 px offset on every stop (tabs, Repair Bluetooth, FX preset link, switch) in dark and light; `prefers-reduced-motion`: switch and thumb `transition-duration: 0s`; `forced-colors: active`: cards, alert and switch have `CanvasText` borders, switch uses `Highlight`, unlit segments `GrayText`, lit safe `CanvasText`.
- Pixel diff vs `rollout-r1` (tol 12) for every non-Home screen: empty except the live regions (mini strip kbps at y 16-32 x 856-919, and the dev page meter canvas).
- Shots: `web/screenshots/rollout-r3/` (all 28 jobs plus nolink, faults x4, voice on / off / failed, chip-down light and 390, `forced-colors.png`, `focus-*.png`). The fault and NO LINK shots used a temporary, uncommitted query knob (there is no fake with recent or multi-severity faults or NO LINK).
- Not done: perf trace per 8.2 and the font-swap check per 8.3 (needs throttling runs); Now Playing is not on Home in this tree.
- Tests: 913 passed / 58 files, `tsc -b` and `npm run build` clean.

## As built: R4 Settings cards (pico-link-e5td.7)

- Scope: `SettingsTab` (h1, h2, gate, Advanced), `ScreenCard`, `CodecCard`, `SoftwareCard`, `ControllerCard`: class strings only, plus one delimited block `/* R4 Settings */ ... /* end R4 */` at the end of `index.css`. `field` sits on each card, the h1, the h2 and the gate wrapper, not on the Settings root, so Backup and Restore (R5) stay Iris. Handlers, props, copy, testids, the hidden `.uf2` input and its click untouched.
- `field-sc` (on every R4 card) scopes the in-panel button rules: shared `Button` outline = `--field-lift-active-in-panel` fill with an ink-1 label (hover stacks one more lift, still ink-1 only), 40 px min height (`sm` keeps 36 / 40 coarse), pressed = accent fill. Reduced motion: `transition: none` on those buttons (Tailwind's `transition-colors` also animates `outline-color`).
- No card inside a card: Advanced is the one `field-card` (`field-adv`, 44 px summary hit), the file section is a `field-group`, and the Controller card is `field-controller` (card look standalone, above Connect during recovery; group look under `.field-adv`). DOM check on `fakeBackup=cards&esp=different` with Advanced open and a result showing: `.field-card .field-card` count 0 in dark and light. The confirm box is `field-confirm` (active-in-panel lift + 2 px accent bar), a class instead of `field-row[data-selected]` to avoid a new attribute. Progress is a native `<progress>` restyled (`field-progress`, hairline track, accent value), no markup move.
- Software: labels ink-3 13 px, values Geist Mono 13 ink-1, update-available accent, chip-down value WARN with the badge (`field-note`). The Iris 3.44:1 `--text-3` fine print is gone from Settings (the Controller timing line is now `field-hint`); the one remaining `--text-3` node on the Settings tab is BackupCard's file note, R5.
- Contrast (`field-contrast.mjs`, no new stack needed): ink-1 labels on in-panel button 9.67 / 15.33 (hover 8.45 / 12.99 worst dark / light); ink-2 body on the panel 8.02 / 9.34, on the confirm box 7.11 / 8.81; ink-3 hints, dt on the panel 5.09 / 5.47; accent update text 5.45 / 6.63; err-text on the panel 5.47 / 5.03; WARN chip-down and bundled-problem on the panel 7.35 / 5.01; pressed segment on-accent 8.58 / 7.91, accent fill vs unselected in-panel button 4.75 / 6.10 (bar 3).
- Checks (real Tab over CDP, dark and light, read after the 150 ms colour transition): every stop shows a 2 px accent outline at 2 px offset (tabs, mini strip, all ten brightness buttons). Reduced motion: button `transition-duration: 0s`. Forced colors: card, Advanced and Controller cards have 1 px `CanvasText` borders (`forced-colors.png`).
- Pixel diff of non-Settings screens vs `rollout-r3` (tol 12): empty or live regions only (mini strip kbps, Home hero / meter, dev canvas). Connect, busy, nochromium, oldfw differ from r3 only by the R2 install-link underline fix (r3 reused pre-fix Connect shots); vs `rollout-r2` they differ by 170-700 px along that underline.
- Shots: `web/screenshots/rollout-r4/` (all 33 `rollout-before` jobs, plus cards light and 390, gate light / 390 / with Advanced, Controller idle / result / confirm / updating / failed / recovery / above Connect, `focus-*.png`, `forced-colors.png`). Not covered: touch-size measurement at 390 beyond the visual check, the last-card BR-corner pixel sample.
- Tests: 913 passed / 58 files; `tsc -b` and `npm run build` clean.

## As built: R6 Effects (pico-link-e5td.9)

- Scope: `EffectsTab`, `LibraryPanel`, `BandTable`, `CurveEditor` (class strings plus the D2 non-class edits below) and one delimited block in `index.css` (`/* R6 Effects */ ... /* end R6 */`, appended after R3). `field field-fx` is on the tab root and on its gate, loading and error states; dialogs, tooltip and drop overlay live inside it, so no new wrapper element exists. No handler, prop, copy, `data-testid` or `src/session` / `src/update` change.
- Primitives used: `field-card` (12 px via `.field-fx-card`), `field-eyebrow`, `field-row[data-selected]` on the effect row (the D2 `data-selected` hook; hover is half the in-panel lift, `--field-lift-hover-in-panel`), `field-dot[data-on]`, `field-input` (name 18/600; header select 32 px, 36 coarse; preamp and paste textarea mono), `field-dialog` + `field-scrim`, `field-error`, WARN badge on the clip warning (`.field-fx-clip::before`), dashed ink-4 empty state. Buttons are untouched call sites: secondary, primary and the aria-pressed accent fill come from the R0 `.field .pl-btn*` rules; Delete (`text-destructive`) is err-text and underlines on hover (no second lift).
- Deviation, band rows: a `<tr>` cannot carry `.field-row` (its absolutely positioned `::before` becomes a phantom cell and shifts the selected row right, seen in the first shoot). Selected band = lift on the `tr` plus a 2 px inset accent edge on its first cell; `data-selected` still marks it. The first version used fixed 4.25 rem numeric cells and overflowed the card at 390 (review blocker); the table is now `table-layout: fixed` with column shares 8 / 22 / 20 / 21 / 16 / 13 %, number spin buttons hidden (they ate ~15 px per cell and truncated values), tighter cell padding at 480 and 360 px. Measured with `shoot-r6-narrow.mjs` (selected, bypass and 10 bands, dark and light): scrollWidth 1200 / 390 / 320 equals the viewport; table right edge 733 / 363 / 293 vs card right edge 746 / 376 / 306; remove buttons 32 x 32, right edge 719 / 353 / 291 (inside the table); shots in `rollout-r6/narrow/`.
- Deviation, native `select` popup: `.field-fx select option` gets the dialog surface and ink-1, because a transparent select with ink-1 text opens light-on-light.
- Deviation, drop overlay: its scrim is 70% black with fixed `#f4f1ea` text (it sits straight on the page, not on a dialog surface; ink-1 would be dark on a dimmed light page).
- Curve canvas (D2, constants plus two additions in `CurveEditor.tsx`): colours come from `--field-curve-grid|label|zero|wash|line|line-off|node|ink|on-sel` (aliases of Field tokens; forced colours map them to `GrayText`, `CanvasText`, `Highlight`, `Canvas`, `HighlightText`), read at draw time with dark fallbacks. New: `onSel` token so the selected node number is on-accent (ink-1 on an accent fill would be 2:1), and a `MutationObserver` on `data-theme` plus a `forced-colors` media listener that redraw. Geometry untouched. Proven over CDP: flipping `data-theme` live changes the wash pixel (171,159,255,180 <-> 74,57,194,180, both directions).
- Contrast (`field-contrast.mjs` unchanged; curve extras computed with the same method). Dark worst / best, light: line accent on panel 5.45 / 6.77, 6.63; line over its own 15% wash 4.17 / 5.11, 5.25; bypass dashed ink-3 on panel 5.09 / 5.86, 5.47 (on wash 3.89 / 4.42, 4.33); node ring accent on panel 5.45 / 6.77, 6.63; unselected fill vs ring 8.58, 7.91; selected ring ink on panel 11.08 / 13.77, 15.33; selected number on-accent on accent 8.58, 7.91; zero line ink-4 on panel 3.13 / 3.41, 3.13; axis labels ink-3 5.09 / 5.86, 5.47; tooltip ink-1 on dialog 12.33, 15.37. The selected-node ring is decorative (WCAG 1.4.11 does not apply to it): selection reads through the larger accent-filled node, not through ring against fill, which is only 2.03 / 2.31; so selected is not carried by that pair: it is a larger node (11 vs 9 px) with an accent fill, each over 5:1 against the panel. Band table `#` and header ink-3 on a selected row 4.63 (dark worst) and light 5.28; remove hover err-text on a selected row 4.78 dark, 4.63 light.
- Real pointer over CDP (`shoot-r6-interact.mjs`, `rollout-r6/interact/`): hover on node 1 gives cursor `grab` and the tooltip (`1 - 100 Hz - +2.0 dB - Q 0.70`); press-and-drag gives `grabbing`, node and curve follow (214 Hz, +9.7 dB); bypass shows the dashed ink-3 curve; selected node is accent-filled with an ink ring; dark and light. Editing and returning to the tab keeps the draft (no markup moved).
- Keyboard (real Tab): 2 px accent ring with 2 px offset on every stop reachable by Tab (Bypass, Duplicate, Delete, Revert, Save, the curve group, band type / frequency / gain / Q / remove, Add band, every mic boost, crossfeed and preamp segment, the Used-by checkbox), dark and light. Effect rows, name input, header selects are `field` descendants and take the same rule. The curve group traps Tab (existing behaviour), so the walk past it started from the band table.
- Reduced motion: `transition-duration: 0s` on buttons, effect rows, remove. Forced colors: `field-card` and `field-input` `CanvasText` 1 px borders, selected row and band `Highlight` 2 px outline, pressed segments Highlight / HighlightText (`rollout-r6/interact/forced-colors.png`).
- Shots: `web/screenshots/rollout-r6/` (the 34 recipe jobs plus `jobs.json` for Effects: editor, 390, empty, gate, paste dialog, delete dialog, unsaved-changes dialog, drop overlay, bypassed, dirty, name invalid, clip warning; dark and light). Not shot: the import-replace dialog (same `ConfirmModals` structure as the two-button dialogs shot) and loading / load-error (no fake).
- Non-Effects screens vs a fresh run of `main` (ee0cebd9) in the same session, tol 12: every difference falls in a live region, confirmed with `elementFromPoint` on sampled diff pixels (mini strip kbps and bars, `home-bitrate` digits, `meter-col-r` and `out-meter`, dev `debug-readout`, the unplugged overlay over the bitrate); a handful of sampled points in `home-voice` and `home-chipdown` landed on the bare ground at antialiased edges of the same regions. (`rollout-r3` has stale Connect shots, so it is not a usable baseline for those; `rollout-r2` plus the R2 underline fix on main matches.)
- Not covered: the real-device save / delete / import round trips (handlers untouched; Tess with a board).
- Tests: 913 passed / 58 files (`vitest run`), `tsc -b` and `npm run build` clean.

## As built: R5 Backup and restore (pico-link-e5td.8)

- Scope: `BackupCard`, `RestoreCard` (all flow states: idle, file error, checking, staging, storeFull, backingUp, backupFailed, applying, done, partial, failed) and `RestoreReview` (review, upToDate): class strings only, plus the delimited `/* R5 Backup */ ... /* end R5 */` block at the end of `index.css`. No handler, prop, copy, `data-testid`, file-input, download or `src/session` / `src/update` change. The only non-class edit is dropping the inline `style={{ accentColor }}` on the Applying `<progress>` (it is `field-progress` now, the R4 class). There are no modal dialogs in this flow: confirmation is the inline review (Escape dismisses, unchanged), so there is no focus trap to move.
- Both cards are `field field-card field-sc` (R4's in-panel button rules apply: ink-1 labels only, 40 px). No card in a card: DOM check `.field-card .field-card` = 0 in dark and light. Tinted rows are alerts, not cards: pairing-after, store-full (`field-alert`), review notes and re-plan notice (`field-alert--warn`), all with an ink-1 message (`field-bk-msg`).
- Iris fine print gone: the file note is `field-hint`; a computed-colour sweep of the Settings page for Iris `--text-3` (`rgb(110,107,133)` dark, `rgb(143,140,160)` light) finds 0 nodes in both themes. `grep` of the three files for `text-muted|text-sm|border-border|bg-card|text-success|text-warning|text-destructive|--text-3` is empty.
- Mapping: titles `field-card-title`, review / result headings `field-section` (20/600, `field-bk-h` keeps the programmatic-focus heading ring-free: focus lands, `outline: none`); file name mono 13 ink-2; "Made on" `field-hint`; review rows hairline with ink-3 `dt`, ink-1 `dd`, ink-3 tags, "needs pairing" WARN (the word stays); icons OK / WARN / ERR glyphs with an ink word; errors `field-bk-err` (err-text) or `field-error` (Backup card, with its badge); store-full link accent, always underlined, 40 px hit; the back-up-first label is the 40 px target; drag = 1 px dashed accent edge plus the in-panel lift (same border width, nothing moves); action rows end-aligned, full-width stacked under 480 px.
- Contrast (`field-contrast.mjs`, new "R5 stacks" section appended; worst / best over the four corners, light flat):

| Foreground | panel + ERR tint (dark / light) | panel + WARN tint | panel + drag lift |
|---|---|---|---|
| ink 100% (messages) | 10.10 / 12.71, 13.71 | 9.50 / 11.97, 13.98 | 9.67 / 12.10, 14.11 |
| ink 60 / 66% (hint on drag lift) | 4.76 / 5.58, 5.21 | 4.57 / 5.37, 5.26 | 4.63 / 5.39, 5.28 |
| accent (store-full link) | 4.97 / 6.25, 5.93 | 4.67 / 5.89, 6.05 | 4.75 / 5.95, 6.10 |
| err-text (not used on a tint) | 4.99 / 6.28, 4.49 | 4.69 / 5.92, 4.58 | 4.78 / 5.98, 4.63 |

  Used elsewhere unchanged from R4's stacks: ink-2 body on the panel 8.02 / 9.34, ink-3 hints 5.09 / 5.47, err-text errors on the panel 5.47 / 5.03, WARN on the panel 7.35 / 5.01, OK glyph 7.47 / 4.50 (non-text, bar 3, word beside it is ink). Every text pair is at or above 4.5.
- Checks (`check-r5.mjs`, real Tab over CDP, 1200 dark and light): every stop in review and store-full (checkbox, Cancel, Restore, the link, Check again, Choose, Download) shows a 2 px accent outline at 2 px offset (dark `rgb(172,159,255)`, light `rgb(74,57,194)`); the review heading takes focus with outline none; Escape in the review returns focus to `restore-choose`. Touch at 390 via `getBoundingClientRect` (idle, review, store-full, partial, device-busy): every button 40 px high, the checkbox label 40, the store-full link 40; stacked actions 328 px wide. Reduced motion: button `transition-duration: 0s`, spinner `animation-name: none`. Forced colors: cards and alert rows 1 px solid `CanvasText`-mapped border, buttons 1 px `ButtonText` border (`rollout-r5/forced-colors-review.png`), rows `GrayText`.
- Shots: `web/screenshots/rollout-r5/`. Every `fakeBackup=` scenario (idle, cards, old, review, reviewMixed, emptyBoard, editor, newerFirmware, upToDate, storeFull, deviceBusy, invalid, applying, done, partial, conflictOnce, noSessionOnce, transportMidApply; the last four end in their settled states) at 1200 dark, 1200 light and 390 dark, plus scripted extras on `idle`: Backup saved (clicking download), file error (dropping a non-JSON file), drag over. `jobs.json`, `shoot-masked.mjs` (PNG plus the DOM rects of the live regions), `compare-masked.py`, `check-r5.mjs` are the recipe. Not reachable by a fake: Backup preparing (spinner), restore checking / staging / backingUp / backupFailed (transient or no scenario).
- Pixel diff vs a re-shot of main (tol 12, explicit DOM-rect mask over mini strip, canvases, meter, kbps and hero digits, dev readout): 0 differing pixels on all 24 non-Backup screens (home x6, fx x6, connect x3, busy, oldfw, nochromium, dev, unplugged, settings gate x4). Screens that contain the Backup cards change height by design (Settings pages grow or shrink 6 to 28 px).
- Tests: 913 passed / 58 files; `tsc -b` and `npm run build` clean.

## As built: R7 Iris deleted, dev page on Field (pico-link-e5td.2)

- Deleted from `index.css`: the Iris `:root/[data-theme=device|dark]` and `[data-theme=light]` token blocks (`--background ... --zero`, incl. `--radius`), the 40-line Iris provenance comment (in git history), the whole `@theme inline` block (all colour lines plus `--radius-lg|md|sm`, which equalled Tailwind's defaults 8/6/4 px so `rounded-*` is unchanged), the old `body` (system-ui font, Iris bg/fg) and the dead `.field-ground` rules (no reader). Kept: `#root`.
- Added: `body` now reads `--field-ground-base` / `--field-ink-1` / `--field-font`; light overrides `--field-ground-base` to `#f6f6f9` (the old Iris light background, so light is unchanged; dark body base goes `#080810` to `#0a0a12`, hidden under the fixed ground).
- Components: `button.tsx` loses every Iris string (`bg-primary`, `text-primary-foreground`, `bg-secondary`, `border-border`, `hover:bg-secondary`, the focus-ring utilities); looks come from the `.field .pl-btn--*` rules, so a Button must sit in a `field` scope. `text-destructive` on two EffectsTab buttons was a CSS hook only; it is now `pl-btn--danger` (same specificity, 0 visual change). `BatteryGlyph` drops `text-muted-foreground` / `text-warning` (the `field-c-*` classes already won), `TopBar.test.tsx` asserts the `field-c-*` classes. `HomeApp` drops `text-foreground`. `EffectsPlaceholder.tsx` deleted (unused). `MeterCanvas` reads `--field-meter-unlit|safe`, `--field-warn|err`; its card fill is the `field-card` class. `DevPage`: root `field field-page`, `field-card`, `field-hint`, `field-error`.
- Deviation from sec 4.5: `field` was NOT hoisted to the app root and the `.field` prefix stays on the `.pl-btn` and focus rules. Hoisting would put Geist and ink-1 on invisible wrappers for no gain; every screen already carries its own scope. D5 untouched (device and dark themes still identical).
- Gate: the sec 4.5 grep (plus fill/stroke/decoration/placeholder prefixes, `var(--radius|color)`) prints nothing over `web/src` and `index.html`.
- Proof (`rollout-r7/shoot-styles.mjs`, `compare.py`, `jobs.json`: all 146 jobs of rollout-before + wizard-w6 + R5 + R6 incl. Backup states; before and after from the same tree, CDP 9511, vite 5311): masked pixel diff (tol 12, DOM-rect mask over mini strip, canvases, meter, kbps and hero digits, dev readout) is 0 px outside the mask on 144 product screens; `wiz-gap-indeterminate-dark` shows 208 px in a 1-row band (the indeterminate progress animation); `dev-dark` differs by design. Computed style (color, background-color, 4 border colors, font-family, font-size, box-shadow, opacity, outline colour/style/width, font-weight, text-decoration) per element: every product-screen difference is inherited-only (`body`, wrappers, `main`, `#settings-tab` take ink-1 / Geist instead of `#f7f7f7` / system-ui; body bg as above); no element carrying text or a fill changed, except 4 Home meter segments (live telemetry, masked). The dev page has 34 differing elements, all intended.
- Sizes: built CSS 47.54 kB (9.99 gzip) before, 44.28 kB (9.30 gzip) after.
- Checks: `vitest run` 913 passed / 58 files, `tsc -b` and `npm run build` clean. Dev page forced-colors and reduced-motion rules added (`.field .pl-btn` border CanvasText, `transition: none`); headless forced-colors emulation only half-applies to the page, so those two are rule-level, not screenshot-proven.
- Shots: `rollout-r7/dev-dark|dev-light|dev-390-dark.jpg` (q88).
