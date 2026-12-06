# Panel faces: the widget's area is the only layout input; pin-and-stretch, no virtual pixels

**Date:** 2026-12-06
**Status:** Accepted (designed, not yet implemented)
**Bead:** `pico-link-24wp.3`
**Author:** Fern (fe-architect)
**Extends:** [2026-08-11 fixed chrome regions + linear stacks](2026-08-11-ui-framework-reuse-vs-rewrite.md). It does not reopen that ADR.
**Design:** `.planning/design/2026-12-06-two-face-layout.md`

## Context

One firmware codebase now drives two panels: the Waveshare 240x240 and the custom
board's 320x240 landscape panel (same 240 rows, 80 more columns). Andreas asked for
percentage or virtual-pixel layout. Uma found that bitmap fonts and fixed-size art
cannot land on 1.33x-scaled coordinates, and proposed pin-to-edge, stretch, and
width-conditional compositions. When the code was read, the render pipeline turned
out to be runtime-sized already (`pl_ui_create(w,h)`, `App::new(w,h)`, a runtime
`FrameBuffer565`, and `compute_chrome(fb.size())` every frame), and nearly every
widget positions relative to its own area. Only one hero constant, a few
app-layer budgets, the C driver header, the emulator and the Rust heap size
assume 240x240.

## Decision

1. **No face descriptor.** Widgets learn the space they have from their `area` and
   from `measure`'s `constraints` only. Panel size is not added to `RenderCtx`
   (ADR 2026-08-31 keeps that type for frame-scoped facts), and there is no
   global or cargo feature for it. The app may read `App::panel_size()` to
   report it over a protocol (for example the art size it asks the helper
   for). It must not branch screen construction on it.
2. **Vertical grid fixed, horizontal pin-and-stretch.** y constants stay absolute
   and area-relative. Every x is pinned to an edge of the widget's own area or to
   `PANEL.button_edge()`, or it stretches as `area width minus pinned parts`.
   Proportional positions and virtual pixels are not allowed.
3. **Chrome regions keep fixed sizes** (title 16, rail 34). The content region
   absorbs extra panel width. This is ADR 2026-08-11 applied to a second panel
   size, not a new layout engine.
4. **Width-conditional compositions are a per-widget convention, not a framework.**
   A widget with two compositions picks one by comparing its area width with a
   threshold built from its own parts (never a panel literal). One function feeds
   `render`, `measure` and `damage_hint`. A shared helper is extracted only when a
   second widget needs it.
5. **Text budgets resolve at render time** against the real area. The app layer
   does not measure text against a hardcoded width.
6. **Supported envelope:** 240-row panels, content width of 206 or more. Any other
   height, or a narrower panel, is a new design pass. Hero guards its minimum
   height, and golden tests cover exactly the supported faces.
7. **Sizing:** Rust stays runtime-sized. Firmware panel geometry is per-board
   compile-time C in `board.h`. The FFI ABI is unchanged.

## Rationale

- Area-only layout means a widget cannot disagree with the space it was given,
  and the same widget works in the chrome content region, full screen, or in a split.
- Pin-and-stretch matches how the code is already written, so the 240 face can
  stay byte-identical at every migration step.
- Wider faces only grow text budgets, so every string measured on the 240 face still fits.

## Alternatives

- **Virtual pixels / percentages:** rejected. Fixed-size glyphs and art would sit
  at fractional positions, and the measured string budgets would become
  meaningless.
- **Face descriptor in `RenderCtx`:** rejected. It duplicates the area, invites
  panel-absolute coordinates, and mixes a device constant into a frame-scoped value.
- **General "slot visible if width >= N" system:** rejected under ADR 2026-08-11.
  Only one widget (the fullscreen now-playing Split view) needs two compositions.
- **`FrameBuffer565<const W, const H>`:** rejected. It puts generics on every widget,
  the emulator cannot switch at runtime, and it gains nothing.

## Consequences

- `hero.rs` `FAULT_COUNT_RIGHT_X` becomes a derived right rule. `device_page.rs`/
  `effects.rs` 182px budgets move into a render-time `ValueVariants`.
- `st7789.h` 240 constants are replaced by per-board `board.h` geometry. The emulator gains `--panel`.
- The fixed 192 KiB Rust heap must become per-board. At 320x240 the framebuffer
  leaves ~38 KiB instead of ~77 KiB (mechanism is Ada's call).
- Golden screenshots exist for both faces, and CI gains a `cargo test` job (none exists today).
