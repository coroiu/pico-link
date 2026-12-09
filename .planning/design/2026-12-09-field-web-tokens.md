# Field for web: W6 token and wizard styling spec (pico-link-hzhp.7)

**Status:** Implemented on `bd-pico-link-hzhp.7` (sec 8 records what was built, the re-measured contrast and where it departs from secs 1-6).
**Author:** Uma (report-only). **Parent:** `2026-12-09-update-wizard.md` sec 9.
**Scope:** tokens in `web/src/index.css`, applied to the wizard only through `.field`.

This refines sec 9 with measured contrast (WCAG 2.x relative luminance, computed for
every surface at all four field corners) and maps each token onto the class names
that exist in `web/src/home/update/UpdateWizard.tsx` today.

## 1. Measured contrast (worst corner is BR `#34231a` in every row)

Dark, ink `#F4F1EA`, worst / best corner:

| Foreground | bare field | panel lift 6.5% | active lift 11% | alert lift ERR 7% |
|---|---|---|---|---|
| ink 100% | 13.29 / 16.04 | 11.08 / 13.77 | 9.66 / 12.09 | 12.04 / 14.96 |
| ink 82% | 9.39 / 10.98 | 8.02 / 9.68 | 7.11 / 8.66 | 8.61 / 10.39 |
| ink 60% | 5.73 / 6.36 | 5.09 / 5.86 | 4.63 / 5.39 | 5.36 / 6.16 |
| ink 40% | 3.36 / 3.50 | **3.13** / 3.41 | **2.94** / 3.25 | 3.23 / 3.49 |
| accent `#AC9FFF` | 6.53 / 7.89 | 5.45 / 6.77 | 4.75 / 5.95 | 5.92 / 7.36 |
| ERR `#FF6054` | 5.03 / 6.08 | **4.20** / 5.22 | **3.66** / 4.58 | 4.56 / 5.67 |
| WARN `#FFBA40` | 8.81 | 7.35 | 6.41 | 7.99 |
| OK `#6EDE96` | 8.96 | 7.47 | 6.51 | 8.12 |

Button text `#0B0A14` on accent: 8.58.

Sec 9 quoted accent "6.5:1 on the field": true at the worst corner (6.53). It quoted
60% ink as "about 4.4 on a panel lift"; measured worst case is 5.09 (4.63 on the
active lift), so 60% passes AA body everywhere. The 82%-on-panels rule stays as a
legibility preference, not a compliance need.

### Pairs under AA, and the fix

| Pair | Measured | Fix |
|---|---|---|
| ink 40% as text, any surface | 2.94 - 3.50 (fails 4.5 body; fails 3.0 on the active lift) | `--field-ink-4` is NOT a text colour. Use it for pending step glyphs, dividers and disabled marks only. Smallest text token is ink 60%. Disabled button label uses ink 55% on a panel lift only if it is also `aria-disabled` (exempt), otherwise 60%. |
| ERR `#FF6054` as body text on panel / active lift | 4.20 / 3.66 | Add `--field-err-text: #FF8A80` (5.47 panel, 4.77 active, 5.95 alert). `#FF6054` stays for the glyph, the alert fill tint and the 2 px alert edge (UI, 3:1 passes everywhere). Failure message body is ink 100% inside the alert lift; only the heading line uses `--field-err-text`. |
| light: ink 60% on lifts | 4.50 on 5%, 4.37 on 9% | light secondary is ink **66%** (5.70 / 5.47 / 5.27). |
| light: ink 40% | 2.5 | same rule: not text. |
| light: OK `#137a4b` on 9% lift | 4.14 | OK text in light only on flat ground or 5% lift (4.98 / 4.50), or keep it a glyph plus an ink word. Rows marked done use an OK glyph and ink label, so this is satisfied by construction. |

Light, ink `#15141c` on `#f6f6f9`: 100% 16.95, 82% 10.01; accent `#4a39c2` 7.33 flat,
6.10 on the 9% lift; white on accent 7.91. ERR `#c0145e` and WARN `#8c5800` are 4.6+
on every light surface.

## 2. Tokens (one block in `web/src/index.css`, beside the Iris ones)

Names are prefixed `--field-` so nothing collides with Iris. They are defined on
`.field`, not `:root`, so nothing outside the wizard changes in W6.

```
.field {                              /* dark and device themes */
  --field-ground-base: #0a0a12;
  --field-tl: #191630; --field-tr: #0b1629; --field-bl: #231323; --field-br: #34231a;
  --field-ink: #F4F1EA;
  --field-ink-1: rgb(244 241 234 / 100%);   /* primary */
  --field-ink-2: rgb(244 241 234 / 82%);    /* body on lifts */
  --field-ink-3: rgb(244 241 234 / 60%);    /* secondary; smallest TEXT level */
  --field-ink-4: rgb(244 241 234 / 40%);    /* non-text only */
  --field-lift-panel: rgb(244 241 234 / 6.5%);
  --field-lift-hair: rgb(244 241 234 / 9%);
  --field-lift-active: rgb(244 241 234 / 11%);
  --field-lift-dialog: rgb(244 241 234 / 8%);
  --field-lift-alert: rgb(255 96 84 / 7%);
  --field-accent: #AC9FFF;
  --field-on-accent: #0B0A14;
  --field-warn: #FFBA40; --field-err: #FF6054; --field-err-text: #FF8A80; --field-ok: #6EDE96;
  --field-r-panel: 12px; --field-r-control: 8px;
  --field-font: "Geist", system-ui, sans-serif;
  --field-mono: "Geist Mono", ui-monospace, monospace;
}
.light .field {                       /* flat, same roles; match the app's light selector */
  --field-ink: #15141c;
  --field-ink-1: rgb(21 20 28 / 100%); --field-ink-2: rgb(21 20 28 / 82%);
  --field-ink-3: rgb(21 20 28 / 66%);  --field-ink-4: rgb(21 20 28 / 40%);
  --field-lift-panel: rgb(21 20 28 / 5%); --field-lift-hair: rgb(21 20 28 / 9%);
  --field-lift-active: rgb(21 20 28 / 9%); --field-lift-dialog: rgb(21 20 28 / 5%);
  --field-lift-alert: rgb(192 20 94 / 7%);
  --field-accent: #4a39c2; --field-on-accent: #ffffff;
  --field-warn: #8c5800; --field-err: #c0145e; --field-err-text: #c0145e; --field-ok: #137a4b;
}
```

Ground (dark): the four-corner field cannot be one `linear-gradient`. Use four radial
layers over the base, each corner colour fading to transparent at about 75% of the
diagonal, on the `.field` root, with `background-attachment: fixed` so a scrolling
wizard does not drag the field:

```
.field { background:
  radial-gradient(farthest-corner at 0 0,     var(--field-tl), transparent 75%),
  radial-gradient(farthest-corner at 100% 0,  var(--field-tr), transparent 75%),
  radial-gradient(farthest-corner at 0 100%,  var(--field-bl), transparent 75%),
  radial-gradient(farthest-corner at 100% 100%, var(--field-br), transparent 75%),
  var(--field-ground-base);
  background-attachment: fixed; }
.light .field { background: var(--background); }   /* flat */
```

No surface in W6 may be lighter than the BR corner's luminance, or the table in sec 1
stops being the worst case. No cover backdrop, no image, no blur.

## 3. Mapping onto `UpdateWizard.tsx` (class names only; no logic, props or testids)

| Element (line today) | Today | Field |
|---|---|---|
| wizard root (265) | `max-w-[640px] rounded-md border border-border bg-card p-4 gap-4` | `.field` scope goes on the full-page wrapper that owns the ground; the column becomes `max-w-[720px]`, NO border, NO card fill, `gap-6`, padding 32 px top / 24 px sides. The wizard sits directly on the field. |
| `h2#wizard-title` (194-248) | `text-lg font-semibold` | 28/600, ink-1, tracking -0.01em. Warn tone: title stays ink-1 and gains a WARN glyph before it (state is never colour alone). |
| body `p` | `text-sm text-muted-foreground` | 14/500, ink-3 on bare field (5.73 worst). `strong` inside: ink-1 600. |
| `wizard-note` (196) | `text-[13px] text-warning` | 13/500 `--field-warn` with a leading glyph. |
| board line (33) | 13 px toned | Geist Mono 12, ink-3; tone colours from the state tokens; always-present, directly under the title. |
| stepper `ol` (66) | `gap-2` | one panel lift: `--field-lift-panel`, 1 px `--field-lift-hair`, radius 12, padding 4, `gap-0.5`. |
| step row `li` (77) | `rounded-md border border-border px-3 py-2` | no border. radius 8, `px-3 py-2.5`. Active row: `--field-lift-active` fill plus a 2 px accent bar on the inline-start edge. Done: ink-2 label, OK glyph. Pending: ink-3 label, ink-4 glyph. Label 15/600. Note 13/500 ink-3 (4.63 worst on the active lift). |
| progress track (49) | `h-1.5 bg-secondary` | `h-1`, track `--field-lift-hair`, fill `--field-accent`, `transition: width 150ms linear`. Indeterminate: a 1/3-width fill sliding, replacing `animate-pulse`. Percent readout, if shown, Geist Mono 12 ink-2. |
| phase text (105-106) | 14 / 13 muted | 14/500 ink-2; hint 13/500 ink-3. |
| failure block (113) | `text-destructive` on the whole block | alert lift: `--field-lift-alert` fill, 2 px `--field-err` inline-start edge, radius 12, padding 12-16. Message 14/500 **ink-1**; a leading ERR glyph; board-state line 13 ink-3. `role="alert"` unchanged. |
| file error (242) | `text-sm text-destructive` | `--field-err-text` with glyph. |
| confirm fieldset (128-131) | plain labels | each option a control row, radius 8, `min-h-11`; checked row gets `--field-lift-active`; radio `accent-color: var(--field-accent)`. |
| actions (158) | existing buttons | primary: fill `--field-accent`, text `--field-on-accent`, 14/600, radius 8, `h-10 px-4`. Secondary: `--field-lift-panel` fill plus hairline, ink-1. Tertiary / link: accent text, underline on hover and focus. Disabled: 55% opacity plus `aria-disabled` or `disabled`. |
| result lines (205) | `text-sm text-muted-foreground` | panel lift list; version values in Geist Mono 13 ink-1, labels ink-3. |

Type applies only inside `.field`: `font-family: var(--field-font)`; anything that is
a version, percentage, address or byte count takes `var(--field-mono)` with
`font-variant-numeric: tabular-nums` so the percentage does not jitter while running.

## 4. Focus, motion, forced colours

- Focus ring: `:focus-visible { outline: 2px solid var(--field-accent); outline-offset: 2px; }`
  on every interactive element in `.field`. Accent against its adjacent surface is
  4.75 worst (active lift), 6.53 on the field: passes the 3:1 UI requirement
  everywhere. On the PRIMARY button the ring is accent on accent, so the 2 px offset
  gap (field showing through) is what makes it visible; do not drop the offset. Never
  `outline: none` without this replacement.
- Motion: 150 ms opacity / translateY(4 px) on step content change, width transition
  on the bar, indeterminate slide. Under `@media (prefers-reduced-motion: reduce)`:
  all three off; the indeterminate bar becomes a static 1/3 fill at 60% opacity and
  the `sr-only` live region keeps carrying progress (unchanged).
- `@media (forced-colors: active)`: lifts vanish, so give the stepper panel, step
  rows and alert a `1px solid CanvasText` border there, and let the active row use
  `Highlight`.
- Touch / pointer targets: 40 px min height for buttons, 44 px for radio rows.

## 5. Fonts and licence

Geist and Geist Mono are SIL OFL 1.1 (the npm package `geist`, 1.9.2 at the time of
writing, declares "SIL OPEN FONT LICENSE"; the implementer must confirm against the
`LICENSE` file shipped in the package rather than this note). OFL permits bundling
and self-hosting; it requires the licence text and copyright notice to travel with
the font files, and forbids selling the fonts alone.

- Ship the variable woff2 for each family (one file each covers 500/600), copied
  into the repo (`web/src/assets/fonts/` so Vite hashes them) with the OFL text
  beside them, and listed wherever the web's other bundled third-party assets are
  credited. I did not find an existing web NOTICE / licences file; if there is none,
  add `web/src/assets/fonts/OFL.txt` and a line in `web/README.md`.
- `@font-face` with `font-display: swap`, `font-weight: 100 900`, in the same
  `index.css` token block. No `<link>` to any font host; the site loads nothing
  third-party. If the files cannot be obtained, stop: fall back is `system-ui`, not
  a CDN.
- Preload is not needed for W6 (the wizard is not the landing view).

## 6. Acceptance (for Tess / the reviewer)

1. Only `web/src/index.css`, the font assets, their licence file and class names in
   `UpdateWizard.tsx` change. No selector, controller, prop, copy or `data-testid`
   change; test edits limited to class-name expectations.
2. 2x screenshots of plan, running, finish, failure and result in the fake scenarios
   (same recipe as `web/screenshots/wizard-w3/`), in dark and light, compared against
   the W3 set. Inspect at zoom: no 1 px card border survives; the field's four
   corners are visibly different hues but no banding; text on the BR corner is the
   one to check first.
3. Keyboard: Tab through plan and failure; ring visible on every stop including the
   primary button.
4. `prefers-reduced-motion` emulated: no animation, indeterminate bar static.
5. Network panel / built `dist`: zero requests to any other origin.
6. Outside the wizard, a pixel diff of Home and Settings against main is empty.

## 7. Open

- The alert-lift ERR tint is computed on the bare field. If the failure block ever
  sits inside a panel lift, re-measure; ink-1 body text has margin (9.66 worst).
- Sec 9's "82% on panels" figure was conservative; left as is.

## 8. As built (Ruby, 2026-12-09)

Code: `web/src/index.css` (the `FIELD FOR WEB` block), `web/src/home/update/UpdateWizard.tsx`
(class names plus one `aria-hidden` ground `div`), fonts in `web/src/assets/fonts/`.
Screenshots and the recipe: `web/screenshots/wizard-w6/`, `web/screenshots/shoot-wizard-w6.mjs`.

### 8.1 Departures from secs 1-6, and why

1. **Light selector is `[data-theme="light"] .field`**, the app's real one (`ThemeProvider` sets
   `data-theme` on `<html>`); `.light .field` in sec 2 was a placeholder.
2. **The ground is a fixed layer the wizard renders itself** (`<div class="field field-ground" aria-hidden>`,
   `position: fixed; inset: 0; z-index: 0`, the wizard column at `z-index: 1`), not a class on the page
   wrapper. It sits under the sticky TopBar and over the page's flat background, so `HomeApp.tsx` is
   untouched and the field leaves with the wizard. Same picture as `background-attachment: fixed`,
   without it.
3. **The active row is inside the stepper panel, so lifts stack.** Sec 1 measured the 11% active lift on
   the bare field; 11% painted over the 6.5% panel is 16.8% and drops ink 60% to 4.07 (fail). New token
   `--field-lift-active-in-panel` (dark 4.8%, light 4.2%) composites with the panel to exactly the 11%
   (light 9%) lift, which restores sec 1's active-lift column.
4. **The failure block also sits inside the panel** (sec 7's open item). Re-measured below: fine on the
   panel; on an active row ink 60% would be 4.36, so the board-state line inside the alert is ink 82%.
   The failed row itself takes no active lift.
5. **Light `--field-ink-4` is 48%, not 40%.** It is non-text in both themes, but a pending-step glyph
   still needs 3:1 and 40% is 2.5 in light (48% is 3.13 on the panel, the same as dark).
6. **State glyphs are CSS `::before` badges** (a filled circle with `!`, empty alt text) on the warn
   title, the note, the file error and the failure message, so no markup or test changed for them.
7. **Board line directly under the title on every screen** is done with flex `order` (the DOM keeps
   the result lines before it on the result screen).
8. **Result lines** are a panel-lift list in ink 82% with tabular numerals. Splitting each line into an
   ink-60 label and a Geist Mono value needs the copy model to carry them apart; not done here (no
   logic or prop changes in W6).
9. **Column padding:** the page's `<main>` already pads 14/24 px sides and 18/28 px top, so the column
   adds only 12 px on top rather than 32/24.
10. **OFL text ships twice**: `web/src/assets/fonts/OFL.txt` beside the woff2 in the repo, and
    `web/public/LICENSE.geist` so it is served beside the hashed font files (same convention as
    `LICENSE.esptool-js`). Credited in `NOTICE` and `web/README.md`. Verified against `LICENSE.txt`
    in the `geist` 1.9.2 tarball: SIL OFL 1.1, Copyright (c) 2023 Vercel, in collaboration with
    basement.studio; no Reserved Font Name declared.
11. No percent readout exists in the wizard today, so none was styled. The board-confirm radio rows are
    styled but no fake scenario reaches them; they are not in the screenshots.

### 8.2 Contrast, re-measured for the surfaces as they actually composite

WCAG 2.x relative luminance, alpha composited in sRGB as the browser does. Every dark surface is
computed at all four field corners (worst / best); the base `#0a0a12` is darker than every corner, so
BR stays the worst case for light-on-dark. "panel" is the 6.5% (light 5%) lift on the ground, "active"
the in-panel active lift on top of it, "alert" the 7% ERR tint on top of that.
### Dark (worst / best of TL, TR, BL, BR)

| Foreground | bare ground | panel | panel+active | panel+alert | panel+active+alert |
|---|---|---|---|---|---|
| ink 100% | 13.29 / 16.04 | 11.08 / 13.77 | 9.67 / 12.10 | 10.10 / 12.71 | 8.88 / 11.16 |
| ink 82% | 9.39 / 10.98 | 8.02 / 9.68 | 7.11 / 8.66 | 7.38 / 9.04 | 6.59 / 8.08 |
| ink 60% | 5.73 / 6.36 | 5.09 / 5.86 | 4.63 / 5.39 | 4.76 / 5.58 | 4.36 / 5.12 |
| ink 40% | 3.36 / 3.50 | 3.13 / 3.41 | 2.94 / 3.25 | 2.99 / 3.32 | 2.82 / 3.15 |
| accent #AC9FFF | 6.53 / 7.89 | 5.45 / 6.77 | 4.75 / 5.95 | 4.97 / 6.25 | 4.37 / 5.49 |
| ERR #FF6054 (UI only) | 5.03 / 6.08 | 4.20 / 5.22 | 3.66 / 4.58 | 3.83 / 4.82 | 3.37 / 4.23 |
| err-text #FF8A80 | 6.56 / 7.92 | 5.47 / 6.80 | 4.78 / 5.98 | 4.99 / 6.28 | 4.39 / 5.52 |
| WARN #FFBA40 | 8.81 / 10.64 | 7.35 / 9.13 | 6.41 / 8.02 | 6.70 / 8.43 | 5.89 / 7.41 |
| OK #6EDE96 (glyph) | 8.96 / 10.81 | 7.47 / 9.28 | 6.52 / 8.16 | 6.81 / 8.57 | 5.99 / 7.53 |


### Light (flat ground, one value)

| Foreground | bare ground | panel | panel+active | panel+alert | panel+active+alert |
|---|---|---|---|---|---|
| ink 100% | 16.95 / 16.95 | 15.33 / 15.33 | 14.11 / 14.11 | 13.71 / 13.71 | 12.65 / 12.65 |
| ink 82% | 10.01 / 10.01 | 9.34 / 9.34 | 8.81 / 8.81 | 8.63 / 8.63 | 8.15 / 8.15 |
| ink 66% | 5.70 / 5.70 | 5.47 / 5.47 | 5.28 / 5.28 | 5.21 / 5.21 | 5.02 / 5.02 |
| ink 48% | 3.20 / 3.20 | 3.13 / 3.13 | 3.07 / 3.07 | 3.05 / 3.05 | 2.99 / 2.99 |
| accent #4a39c2 | 7.33 / 7.33 | 6.63 / 6.63 | 6.10 / 6.10 | 5.93 / 5.93 | 5.47 / 5.47 |
| ERR / err-text #c0145e | 5.56 / 5.56 | 5.03 / 5.03 | 4.63 / 4.63 | 4.49 / 4.49 | 4.15 / 4.15 |
| WARN #8c5800 | 5.55 / 5.55 | 5.01 / 5.01 | 4.62 / 4.62 | 4.48 / 4.48 | 4.14 / 4.14 |
| OK #137a4b (glyph) | 4.98 / 4.98 | 4.50 / 4.50 | 4.14 / 4.14 | 4.02 / 4.02 | 3.71 / 3.71 |


- on-accent #0B0A14 on accent #AC9FFF: 8.58; on WARN badge: 11.57; on ERR badge: 6.61
- base #0a0a12 is darker than every corner: True
- TL fill accent vs track on active 4.39; vs track on panel 5.03; accent bar vs active 5.70; secondary-button hover (11%) ink-1 11.58; ring accent vs ground 7.64
- TR fill accent vs track on active 4.58; vs track on panel 5.25; accent bar vs active 5.95; secondary-button hover (11%) ink-1 12.09; ring accent vs ground 7.89
- BL fill accent vs track on active 4.44; vs track on panel 5.08; accent bar vs active 5.76; secondary-button hover (11%) ink-1 11.71; ring accent vs ground 7.70
- BR fill accent vs track on active 3.69; vs track on panel 4.20; accent bar vs active 4.75; secondary-button hover (11%) ink-1 9.66; ring accent vs ground 6.53
- white on accent #4a39c2: 7.91; white on WARN badge: 5.98; white on ERR badge: 5.99
- light: fill vs track on active 5.10; ring vs ground 7.33

How each pair is used, against its bar:

| Pair | Where | Worst | Bar |
|---|---|---|---|
| ink 100% | title, active label, alert message, buttons | 8.88 dark / 12.65 light | 4.5 |
| ink 82% | phase text, done label, result lines, alert second line | 6.59 / 8.15 | 4.5 |
| ink 60% dark, 66% light | body on the ground, pending label and notes on the panel, hint on the active row | 4.63 / 5.28 | 4.5 |
| ink 40% dark, 48% light | pending / skipped glyph on the panel only | 3.13 / 3.13 | 3 (non-text) |
| accent | board line and link on the ground, active glyph and bar, progress fill, focus ring | 4.75 text; 3.69 fill against its track on the active row | 4.5 text, 3 UI |
| err-text | file error on the ground | 6.56 / 5.56 | 4.5 |
| ERR | failed glyph on the panel, alert edge, badge fill | 3.83 / 4.49 | 3 (non-text) |
| WARN | note and board line on the ground, row note on panel or active row | 6.41 / 4.62 | 4.5 |
| OK | done glyph on the panel (label beside it is ink) | 7.47 / 4.50 | 3 (non-text) |
| on-accent, badge marks | primary button label, `!` in the badges | 8.58, 6.61 / 7.91, 5.98 | 4.5 |

Not used, and failing if it ever is: ink 60% or accent as text on an alert that sits on an active row
(4.36 / 4.37), ERR `#FF6054` as text anywhere on a lift, light OK as text on any lift.

### 8.3 Checked

- Ground at 2x: Chrome dithers the gradients (no run of identical pixels longer than 15 px along any
  sampled row or column, steps of at most 4/255), so there is no banding to see; corner pixels read
  TL `#18152d`, TR `#0d1628`, BL `#221324`, BR `#31211b`.
- Keyboard: real Tab / Shift+Tab over CDP; `:focus-visible` matches and the ring is 2 px accent with a
  2 px gap on the primary button in both themes (`zoom-focus-primary-*.png`).
- `prefers-reduced-motion: reduce` emulated: the indeterminate fill's `animation-name` is `none`.
- `forced-colors: active` emulated: `failure-forced-colors.png`.
- Network: the only origin requested by the dev page is its own; the built CSS references
  `./Geist-Variable-*.woff2` and `./GeistMono-Variable-*.woff2` only. Home and Settings do not load
  the fonts at all.
- Outside the wizard: Settings (light) is pixel-identical before and after; Settings (dark) and Home
  differ only inside the live meter / level readout, which animates.
