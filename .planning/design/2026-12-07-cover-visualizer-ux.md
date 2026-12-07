# Level meter in the Now Playing Cover view (UX)

Uma, 2026-12-07, bead `pico-link-iri0`. Code read at 184d313: `core/src/render/hero.rs`
(OUT meter), `theme.rs` (`draw_vertical_level_meter`), `app/model.rs` (`OutLevelSample`),
`firmware/src/a2dp.c` (level accumulator), `idle_art.rs`, `idle_view.rs`. Builds on
`2026-12-06-now-playing-ui.md` (Cover band, idle tiers) and `2026-12-07-art-18bit.md`
(compositor, blit times). Mocks: `mocks/2026-12-07-cover-visualizer/` (generator
`viz_mock.py`; all PNGs are 3x nearest-neighbour).

## 1. What the Home "visualizer" actually is

- A **stereo peak meter**, not a spectrum. Two columns of 32 segments (4px + 1px gap),
  dBFS-scaled, colour zones safe 20/32 (METER_SAFE, near-white), warning 8/32, error
  top 4/32; a BRAND_BRIGHT peak-hold cap (red at clip); unlit segments DIVIDER.
- Source: `pl_a2dp_fill` accumulates peak and sum-of-squares on the PCM **about to be
  encoded**, published every 50 ms (`PL_A2DP_LEVEL_PUSH_INTERVAL_MS`). Volume is AVRCP
  absolute volume applied in the headphones, so the meter reads **signal level, not
  loudness**: at 5% volume it still swings near full scale. The render-time release
  ballistic (~20 dB/s, `decay_peak`) runs in core.
- Rule carried over unchanged: **absent, never frozen.** No reading for 200 ms
  (`OUT_LEVEL_STALE_AFTER`) = meter not drawn at all.
- There is no frequency data. A spectrum would need an FFT on the audio core, which
  the LDAC encoder already loads; not proposed here.

## 2. Constraints that decide the design

- Blits are **full-width row bands**, one bounding rect per frame. A meter costs every
  row it spans, across the whole panel width, not its own pixels.
- In Cover the whole panel is the art rect, so every meter row goes through the
  18-bit compositor: ~102 us SPI per 320 px row plus PSRAM read and compose
  (art-18bit 2.4); budget **~0.12 ms/row at 320, ~0.09 ms/row at 240**.
- No TE sync. Tearing only shows on pixels that change between frames; re-blitting
  identical art is invisible. A short horizontal band tears invisibly; a tall column
  can kink for one refresh.
- The view runs at the dimmed `VIEW_BRIGHT` backlight, today ~1 Hz repaints (progress
  rows 211..234). A meter turns it into a 10-20 Hz view; the cost must stay a rounding
  error on core 0.

## 3. Options

Mocks over two procedural covers: dark (night skyline, lit windows under the band) and
light (pale paper, black serif lettering through the band rows, the worst case).

### A. Stereo rule at the top of the band (recommended)

`viz-A-rule-320x240.png`, `viz-A-rule-240.png`, `viz-A-rule-light-*.png`,
`viz-A-rule-clip-320x240.png`, `viz-A-rule-paused-320x240.png`, `viz-A-rule-muted-240.png`

```
+--------------------------------------+
|            (cover art)               |
|~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~|  y146 band top (was 156) + 6-row soft edge
| ##################====--#--------    |  y155..157  L, 32 segments, x12..W-13
| #################===----#--------    |  y159..161  R
| Everything In Its Right Place        |  y168 title (unchanged)
| Radiohead                            |  y188
| >  ==========---------------------   |  y215 bar, y221 times (unchanged)
+--------------------------------------+
```

- Home's meter turned on its side: same 32-segment dBFS scale, same zones, same hold
  cap, same absent rule. One meter language on the device.
- Lives **inside the darkened band** (keep 1/8), so contrast is identical on any art:
  the band's brightest pixel is ~32/255, so METER_SAFE >12:1 and even DIVIDER unlit
  segments read as a scale (light mock).
- Reads as different from the progress bar: segmented, stereo, coloured, at the top of
  the band; the bar is one continuous 2px line at the bottom.
- 3px rows (not 2): thin lines wash out at the dimmed backlight.
- Band moves up 10 rows **only when the setting is On** (a configuration, not a
  per-track jump); text rows do not move.
- Cost: **7 rows**, ~0.8 ms (320) / ~0.6 ms (240) per meter frame. At 20 Hz ~16 ms/s,
  about 1.6% of core 0. Tear: invisible.

### B. Vertical columns at the right edge (Home's shape)

`viz-B-columns-320x240.png`, `viz-B-columns-240.png`, `viz-B-columns-light-*.png`

- Most recognisable as "the Home meter". At 320 it sits in the blurred pillarbox side
  and covers none of the cover; at 240 it covers the art's right edge. Needs a keep-1/8
  backing plate to be legible over pale art.
- Cost: **~139 rows** (columns plus plate), ~17 ms (320) / ~12 ms (240) per frame; at 20 Hz ~330 ms/s,
  ~33% of core 0, for an ornament. Only acceptable with column-clipped blits
  (CASET window, driver asserts x==0 today; `7h5.11` unbuilt), which would cut it to
  ~1-2 ms. The tall column can show a one-refresh tear kink. Not recommended now.

### C. Mono "horizon" line from the centre

`viz-C-horizon-320x240.png`, `viz-C-horizon-240.png`, `viz-C-horizon-light-*.png`

- max(L, R), 2px line growing outward from the centre, hold ticks, no zones. Calmest
  and cheapest (**4 rows**, ~0.5 ms).
- But in the mock it reads as **a second progress bar** above the title. Loses stereo
  and clip warning. Rejected on legibility of meaning, kept as a fallback style.

Damage overlay of all three: `viz-damage-rows-320x240.png`. Baseline:
`viz-0-today-320x240.png`.

## 4. Behaviour (recommended option A; B and C follow the same rules)

| State | Meter |
|---|---|
| Playing, fresh reading | drawn; unlit segments drawn (scale) |
| No reading for 200 ms | absent (whole rule, including unlit segments) |
| Paused (cover dims to keep 1/2) | absent, even if the host still streams silence: a still meter over a paused cover is noise |
| MUTED (host mute) or headphone volume 0 | absent. The meter reads pre-volume PCM; motion next to MUTED would contradict what you hear (same reasoning as volume living in the title bar) |
| No-art / loading field | drawn: the band exists over the SURFACE field |
| Split and Text layouts | not drawn in v1 |
| Asleep, faults | unchanged: asleep never blits; a fault wake shows Home with its own meter |

Rows when absent are band background, so hiding costs one 7-row repaint.

## 5. Setting

**Settings > Now Playing > LEVEL METER: On / Off. Default On.** It is the user's
request, it is cheap in option A, and the view only appears while the helper reports
Playing, so it is not on screen during calls. Off restores today's layout exactly
(band at 156) and today's 1 Hz cadence. Persist with the other Now Playing settings.

## 6. Handoff

**Fern:**
- A fourth idle paint key/rect, **meter**, rows 155..161: folds per channel the lit
  segment count and hold index (fold only what is drawn), plus visibility. Not the raw
  peak bytes: unchanged segments must not blit.
- `redraw_after` while live: follow Home (sample arrival plus the 250 ms ballistic
  tick), capped at 20 Hz.
- Damage is one bounding rect: a meter frame coinciding with the 1 Hz progress update
  becomes rows 155..234 (~80 rows, ~10 ms once a second). Acceptable; a two-rect
  `PlRenderOut` would make it ~3.5 ms. Fern's call.
- Band top becomes a function of the setting (146 On, 156 Off); `cover_keep` and the
  art key fold it.

**Ruby:**
- Horizontal variant of `draw_vertical_level_meter` sharing `level_segment_color`
  proportions and the dBFS segment mapping (do not port literal indices; vertical
  design 5 warns about exactly this).
- Plumb `out_level`, `muted`, volume-zero into `IdleViewContent`; setting in storage
  and the Now Playing settings list.
- Tests: absent at stale/paused/muted/volume 0; meter key unchanged when only the raw
  peak changes within a segment; Off renders pixel-identical to today's fixtures.

**Tess:** on the custom panel, measure the meter-row blit (expect <1 ms) and LDAC A/B
with the meter live for 10 min (no new resync drops); webcam the dimmed view for
legibility of the 3px rows.
