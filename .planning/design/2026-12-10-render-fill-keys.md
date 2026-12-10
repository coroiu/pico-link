# Render N2: run-based fill for Resolve::Keys (bead pico-link-w45u)

Follow-up to the render census (pico-link-rkjz). `Canvas::fill_rrect` had a run
fast path only for `Resolve::InPlace`; on the device 666 path (`Resolve::Keys`)
every pill pixel went through `paint_pixel` + `Shape::at`.

## Change (core/src/render/paint.rs)

- `fill_rrect` with `Paint::Lift` or `Paint::Surface` on `Resolve::Keys` goes to
  `fill_keys`: per row the fully covered run (same bounds as `lift_in_place`),
  corner/edge pixels still per pixel via `paint_pixel`.
- Run semantics are `paint_pixel` at coverage FULL, nothing else:
  - Surface: constant (lift key on a field ground, else the flat ground raised).
  - Lift: bare-field key on a field ground takes the lift key; any other pixel is
    `lift.over(sample565(x, y, slot))`, memoised by slot value only when the
    result cannot depend on position (flat ground, no art).
- `fill_pixelwise` is the old path, kept as the fallback and (cfg(test)) as
  `fill_rrect_reference`.

## Proof of identity

- Differential test `run_based_key_fills_match_the_per_pixel_reference`
  (paint/tests.rs): 400 random rrects (radius 0..4000/16 px, a quarter past 256 for the untabulated corner, sizes 1..200,
  partly off-screen, random clip and F3a floor via `release`), field and flat
  grounds, with and without art, all 4 lifts, Lift and Surface paints, three
  seed mixes of keys and concrete pixels: 12800 cases, buffers and
  `compose_565` outputs identical.
- Mutations (each fails the test): interior run starts 1 late; ends 1 early;
  wrong key on last pixel of a Surface run.
- `cargo test --workspace --no-fail-fast`: 1459 passed, 0 failed (main: 1458;
  +1 new). All goldens unchanged. clippy: 37 warnings, same as main.

## Device (pico_link_hw, PL_DEBUG_REMOTE build, same session, B0 `rb:` instrument)

Render ms median, RBENCH 15, main -> n2fill:

| scene | main | n2fill | delta |
|---|---|---|---|
| menu | 15.69 | 11.04 | -4.65 |
| Settings | 23.88 | 19.13 | -4.75 |
| Headphones | 15.48 | 10.02 | -5.46 |
| Home | 19.23 | 17.77 | -1.46 |

Compose and blit unchanged (within 0.3 ms). Focus move (menu, NAV DOWN/UP x24,
`RBLOG 1`, 68-row frames, `measure_focus.py`): 10.91 [10.74..11.18] ->
6.55 [6.48..6.82] ms (-4.4). One device round per arm; effect is 20x the A/A
noise (0.2 ms) so no repeat was needed.

## Size

Release `pico_link_hw` text 1,091,836 -> 1,099,212 (+7,376 B), data 0, bss equal;
`pimoroni_pico_plus2_w_rp2350` release text 1,244,128 (new). check_ldac / psram /
dsp not-in-flash all OK on both.

## Not done

`GroundRef::sample565` per-glyph-pixel cache (census 13%): not attempted; the
fill change already clears the bar, and a text cache needs its own identity proof.
