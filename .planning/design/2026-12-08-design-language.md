# Design language exploration: "Field"

**Date:** 2026-12-08 · **Bead:** `pico-link-pvly` · **Status:** Proposed, for Andreas to judge. Nothing built.
**Review page (private artifact):** https://claude.ai/artifact/BCcgvjHE6TJDg8mEmEHjgG
**Mocks and generator:** `mockups/2026-12-08-design-language/` (`design_language_mock.py`, `build_page.py`)

## Brief

Make the on-device UI look refined rather than cheap, starting from what works:
the album views on the custom board (320x240, 18-bit art path).

## Why today reads cheap

1. 1-bit X11 Helvetica at every size (`theme::font`, u8g2).
2. Title bar + rail are 16.6% of the panel; the rail draws dead buttons.
3. ALL-CAPS light labels at the same size as their values.
4. Full-width dividers and a flat selection bar do the structuring.
5. Connected Home uses a third of its area; the hero is the codec name, which never changes.
6. Album views and menus look like two different products.

## Three directions (five key screens each, in the mocks)

- **A, Field (recommended).** Anti-aliased Geist over the blurred cover field on
  every screen (house field when nothing plays), soft lifted panels, sentence
  case, accent computed from the cover. About 16-18 beads.
- **B, Faceplate.** Instrument Serif names and titles, tracked small caps,
  hairlines, one brass accent, flat warm black. AA atlas only. About 10-12 beads.
- **C, Instrument.** Barlow Condensed capitals, huge numerals, IBM Plex Mono data,
  tick meters, inverse selection, black/white/orange. Survives 1-bit fonts.
  About 7-9 beads.

All fonts are SIL OFL 1.1 (google/fonts `ofl/geist`, `geistmono`,
`instrumentserif`, `instrumentsans`, `barlowcondensed`, `ibmplexmono`).

## Language A in brief

- **Type:** Geist 50/600 digits (hero), 20/600, 15/600, 14/500, 13/500+600,
  11/500, 11/600 caps +1.2px (label), Geist Mono 10 (times, counts). Measured
  A4 atlas size, ASCII + Latin-1, all eight faces: 76 KB.
- **Colour:** ground is the cover field at `FIELD_L_MAX` (0.035), house field at
  0.02; ink #F4F1EA at 100/82/60/40%; lift = ink at 6.5% (panel) / 11%
  (selected); accent from cover hue (house #AC9FFF); amber #FFBA40, red #FF6054,
  green #6EDE96 for state only.
- **Shape:** 24-row status line replaces the title bar; rail keeps 34px and its
  four slot centres but loses boxes and dead letters; row pitch 29 / 42; radii
  6 / 8 / 10 / 12; meter is two 3px rules of 32 segments.
- **Motion:** cuts only, small fixed damage rects (focus = two rows, volume =
  hero block in place, meter 9 lines, progress 3 lines). No slides or fades.

## Build order

1. AA type: bake tool, A4 atlas renderer with framebuffer read-back, swap `theme::font` (3 beads).
2. Tokens and chrome: palette, sentence case, lifted selection, status line, quiet rail (3).
3. Home: hero number, horizontal meter, track card, in-place volume, states (3).
4. Field everywhere: navigator backdrop + backdrop sampler for AA text + panel lifts in the compositor (3-4; needs a Fern design; highest risk).
5. Wizard stepper, dialogs, fault panel (2).
6. Album views: rounded art, gradient scrim, chip (1-2).
7. 240 face and fixture regeneration (1-2).

Steps 1-3 need no compositor change and carry most of the visible gain.

## Not real / open

- Mocks are a Python render, not the Rust renderer; nothing ran on hardware.
- AA text over the keyed field needs a backdrop sampler that does not exist yet.
- CPU figures are estimates; only the atlas size is measured.
- Decisions for Andreas: direction; field behind menus while playing; bitrate
  vs codec as hero; horizontal vs vertical Home meter; cover vs fixed accent;
  typeface; stop after step 3 or commit to all seven.

## Regenerating

    python3 design_language_mock.py OUTDIR FONTDIR [REPO]
    python3 build_page.py OUTDIR index.html

`FONTDIR` holds the OFL TTFs named in `FONTS` at the top of the generator
(not committed). `today_*.png` are the committed emulator fixtures at 1x.
