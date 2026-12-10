# Buffered frame delivery for compose-bound full repaints (bead pico-link-ju78)

Author: Fern (design), 2026-12-10. Base: main 1b31331e. Board: `pico_link_hw` (320x240, 666 art path).
Status: design + bead plan. Nothing implemented. Numbers marked MEASURED come from beads 57rl / 5b9x / 0f36,
`2026-12-10-panel-speed.md` and `2026-12-06-hardware-results-psram-iface7.md`; everything else is ESTIMATED.

## 0. Answers first

- **`tier=` in the `rb:` line is the idle tier**, not a clock mode and not a damage tier:
  `pl_ui_idle_status(ui) & 3` (`firmware/src/main.c:1310`, packed at `ui-ffi/src/lib.rs:935-963`).
  0 Active, 1 Screensaver (dim), 2 View (the idle now-playing view), 3 Asleep. The bead text "tier 2, meaning
  undecoded" is wrong. Tier 2 frames are the idle Cover view: art placement is the whole panel with a scrim
  (`core/src/render/idle_art.rs:161-168`), so every pixel goes through `keys_to_art666`. Tier 0 is Home, where
  the art tile is a fraction of the panel.
- **Only the tier-2 (Cover) art frame is compose-bound.** MEASURED at 1b31331e: tier 0 blit 29.8-30.1 ms
  (c666 25.5), tier 2 blit 52.2-52.4 ms (c666 51.3). Wire floor is 230,400 B x 8 / 75 MHz = 24.6 ms (9.375 MB/s).
- **Design in one line:** compose strips into the existing SRAM strip, block-copy each to a new PSRAM frame
  region (invisible), then run the EXISTING `st7789_blit_rows666` with a fill callback that is a `memcpy` out of
  PSRAM. No direct PSRAM-to-SPI DMA, no new bus master, no double buffer, no state that outlives the call.
- **Expected (tier 2):** visible wipe 52.3 -> ~25.5 ms; blit phase 52.3 -> ~85 ms (+33 ms latency); the whole
  superloop block on an art swap 118 -> ~151 ms (it was 173 ms at a14ed875).
- **A 25 ms wipe is still longer than one 16.7 ms scan.** Without TE the seam stays visible for ~1.5 refreshes.
  Buffering halves it; it does not remove it.
- **Recommendation:** do J1 (bench + explain the staging anomaly, section 9) first. It is small and it decides
  the size of the win: if staging returns to the 9.6 ms the 24 MB/s bench predicts, streamed tier 2 falls to
  ~36 ms and buffering buys ~10 ms of wipe instead of ~27. Then build J2-J4 behind a default-OFF knob either
  way: it is ~150 lines of C plus one pure core function, it reuses the blit pipeline unchanged, and it is the
  only lever that reaches the wire floor independent of what the compositor costs. Default-ON is decided by
  Andreas's 240 fps clip, not by the rb: numbers.

## 1. Trigger rule

Two parties, one direction of authority: **core marks a candidate, C decides.** The flag is advisory; C ignoring
it is always correct (invariant B6).

### 1.1 Core (pure, tested)

New module `core/src/render/delivery.rs`:

```rust
pub enum FrameDelivery { Streamed, BufferCandidate }
/// `damage`: this frame's rects. `composed`: the 666 rows (App::composed_rows). `art`: the keyed placement.
pub fn classify(panel: Size, damage: &[Rectangle], composed: Option<(u32, u32)>, art: Option<&ArtPlacement>) -> FrameDelivery
```

`BufferCandidate` iff ALL of:
1. damage is exactly one rect covering rows `0..panel.height` (full-screen repaint);
2. `composed == Some((0, panel.height))` (every row goes through the 666 compositor);
3. the art placement covers at least 3/4 of the panel: `4 * art.w * art.h >= 3 * panel.w * panel.h`.

Rule 3 is the static proxy for "compose-bound": Cover is 100%, the Home/Split tile (160x160 on 320x240) is 33%.
List scenes have no art placement and partial damage, so they fail 1-3 (invariant B2). The rule looks at the
frame's content, never at its cause (art swap, entering the idle view and a forced repaint of the view all qualify).

Surfaced as `PlRenderOut.flags: u32` (bit 0 `PL_RENDER_FLAG_BUFFER_CANDIDATE`), `PL_RENDER_ABI_VERSION` 3 -> 4
(`ui-ffi/src/lib.rs:1066,1103-1112,1191-1202`). Same lifetime as `art_y/art_h`: valid until the next mutation.

### 1.2 C (owns the buffer and the measurement)

In `ui_blit_band` (`firmware/src/main.c:186`), buffer iff ALL of:
- `PL_BUFFERED_FRAME` build knob (default OFF until section 8 passes);
- `PL_BOARD_LCD_ART666` and neither `PL_CORE1_COMPOSE` nor `PL_CHASE` (those own the strips; a build with
  both knobs is a CMake error for now);
- `out->flags & PL_RENDER_FLAG_BUFFER_CANDIDATE`, band is the whole panel;
- `pl_psram_region(PL_PSRAM_FRAME666) != NULL`;
- **measured guard:** `s_cand_compose_us > wire_us * 5 / 4`, where `wire_us = bytes * 8e6 / baud` and
  `s_cand_compose_us` is `stats.compose_us` of the last candidate frame (either mode; initial value UINT32_MAX,
  so the first candidate is buffered). When a later compose speed-up makes Cover wire-bound the device stops
  buffering by itself and the feature is pure dead weight to delete, not a latency regression.

## 2. Buffer layout

- One new row in the fixed region table (`firmware/src/psram.h:31-41`, `psram.c:46-49,271-272`):
  `PL_PSRAM_FRAME666`, offset `0x070800` (end of ART1: 0x038400 + 0x038400), size 230,400 B, 1 KB aligned,
  plus the two `_Static_assert`s. 691 KB of 8 MB used.
- **Format: the wire bytes** (R, G, B, six bits in D7..D2), row-major, full width. Not 565: a 565 buffer with
  expansion at send time cannot hold the 18-bit art, which is the reason the 666 path exists
  (`2026-12-07-art-18bit.md`). Storing wire bytes also makes phase B a plain copy.
- **No double buffering.** The panel GRAM is the front buffer. The region is written then read inside one
  blocking call on the core-0 superloop; nothing reads it afterwards and there is no "buffer valid" flag (B3).
- ART0/ART1: unchanged. Phase A reads the displayed art region exactly as today; the art receiver writes the
  other one from the superloop, which is blocked for the whole call (same as today's blit).

## 3. Compose-to-PSRAM write path (phase A, invisible)

Per 8-row strip (7,680 B): `fill_strip666()` into `s_strip666[0]` (`st7789.c:404-420`, unchanged compose),
then `memcpy(frame + off, s_strip666[0], n)`.

- Never compose straight into PSRAM: the compositor stores bytes one at a time, and each store through the
  uncached alias is its own QMI write transfer.
- Cost: MEASURED `memcpy` SRAM -> uncached PSRAM 28.4 MB/s idle (25.6 min / 14.5 median under live LDAC), so
  230,400 B = 8.1 ms idle, ~16 ms worst seen. DMA for the write buys nothing (28.4 is already near the 37.5
  MB/s raw quad rate) and would add a second bus master.
- Phase A total ESTIMATED 51.3 (compose, no longer overlapped but it was the bound anyway) + 8.1 = ~59.5 ms.
- If `fill` comes up short on any strip: abandon, call the streamed path. The panel has not been touched (B5).

## 4. PSRAM-to-SPI stream (phase B, visible)

`st7789_blit_rows666(y, h, fill_from_frame, &cursor, &stats_b)` - the existing function, unchanged
(`st7789.c:422-475`). `fill_from_frame` is `memcpy(strip, frame + (y - y0) * W * 3, rows * W * 3)`.
`s_strip666[2]` ping-pong, DMA, window, COLMOD, drain and watchdog marks are all reused; the strip buffers are
free because phase A finished.

- Rate: fill 7,680 B at MEASURED 23.8 MB/s = 0.32 ms per strip, wire 0.82 ms per strip. Fill is 2.5x faster than
  the wire idle, 1.4x at the 13.5 MB/s median seen under live LDAC. A slow strip only pauses SCK (CS and window
  hold), so the failure mode is a slightly longer wipe, never corruption.
- ESTIMATED 24.6 + first strip 0.3 + setup ~0.5 = ~25.5 ms.
- **Rejected: DMA reading PSRAM straight into SPI DR.** Byte-wide, DREQ-paced reads through the uncached alias
  are unmeasured (whether QMI chains them into one burst is unknown; if not, ~3 MB/s, below the wire), and an
  asynchronous DMA master on PSRAM breaks the `psram.h` rule "core0 superloop only, never while a flash write
  is in flight". The memcpy fill needs no rule change. Fallback order if J1 shows fill < wire: DMA32
  PSRAM -> SRAM strip (MEASURED 27.6 MB/s), then 16-row strips; if still below 9.4 MB/s sustained, buffered
  delivery from PSRAM cannot be wire-bound and ju78 stops there (section 10 alternatives remain).

New entry point in `st7789.c`/`.h` (next to :157):

```c
// Phase A then phase B. `frame` holds h * ST7789_WIDTH * 3 bytes. Returns false (panel untouched) if any
// strip failed to compose; the caller then streams. stats: compose_us = phase A fill, store_us, stream_us,
// total_us; crc as st7789_blit_rows666 (CRC of what was SENT).
bool st7789_blit_rows666_buffered(uint16_t y, uint16_t h, st7789_fill_rows666_fn fill, void *ctx,
                                  uint8_t *frame, size_t frame_cap, st7789_blit666_stats_t *stats);
```

`rb:` gains `bf=<0|1> st=<store_us> wr=<stream_us>` (`main.c:1306`); `c666` stays phase-A compose, `b666` total.

## 5. QMI contention

- Bus load: today 230 KB of art reads in 52 ms (4.4 MB/s). Buffered: phase A 460 KB in ~60 ms (7.7 MB/s),
  phase B 230 KB in 25 ms (9.2 MB/s). About 2x today's density for ~85 ms per art swap.
- Evidence it arbitrates rather than stalls: T3 under live LDAC roughly halves PSRAM throughput and T4
  (153.6 KB read + 11 KB write every 100 ms for 300 s, LDAC 990) passed on audio proxies. Uncached access means
  PSRAM never evicts flash lines from the 16 KB XIP cache. ESTIMATED worst wait for a flash miss: one PSRAM
  word transfer plus a burst restart, under 1 us. Not measured at this density: that is what J1/J5 are for.
- Who fetches flash meanwhile: core 1 runs libldac from SRAM; core 0 runs `memcpy`, `rows666` and the blit loop,
  all in flash (verified in the 1b31331e variant-A ELF: `rows666` 0x1006a614, `__aeabi_memcpy` 0x100b9324) but
  hot in cache; IRQ handlers in flash (USB, HCI UART at 3 Mbaud) are the exposed party.
- The larger audio risk is not QMI, it is the **core-0 block growing 118 -> ~151 ms** (BTstack's run loop is on
  the superloop). 173 ms shipped at a14ed875 without a report, so 151 is inside prior experience, not proven safe.

Acceptance (Tess; numbers are pass lines):

| # | Board | Test | Pass |
|---|---|---|---|
| A1 | sacrificial, no panel needed | J1 bench (section 9) idle and with USB audio streaming | stream total <= 27.0 ms, fill sum <= 15 ms, store 230 KB <= 12 ms |
| A2 | custom + panel | idle view (tier 2), `np_send --art` x10, `PL_BLIT_CRC` builds knob OFF and ON, same images | `wr` <= 27.0 ms, `st` <= 12 ms, blit <= 95 ms; crc equal OFF vs ON 10/10 |
| A3 | custom + panel | RBENCH menu / Settings / Headphones / Home, knob ON | medians within 0.3 ms of 29.57 / 28.95 / 30.65 / 26.14; zero lines with `bf=1` |
| A4 | antenna custom board | LDAC 990, 300 s, art swap every 5 s (60 swaps), knob OFF then ON, same RF session | underruns, fifo_shortfall, usb_lost_bytes, stall episodes, resync_drops: ON not worse than OFF; a swap count of 0 is "did not run" |
| A5 | custom + panel, Andreas | 240 fps clip of an art swap in the idle view | wipe <= 7 clip frames (29 ms); today ~12-13 |

A4 cannot run on the sacrificial board (no antenna). Until it runs the knob stays OFF.

## 6. Latency budget (tier 2 art swap, ms)

| Phase | Today (MEASURED 1b31331e) | Buffered (ESTIMATED) | Visible |
|---|---|---|---|
| render (backdrop rebuild 55 + draw 10) | 66 | 66 | no |
| compose | 51.3, overlapped with the wire | 51.3 (phase A) | today yes |
| store to PSRAM | - | 8.1 | no |
| stream | (inside the 52.3) | 25.5 | yes |
| **blit phase** | **52.3** | **~85** | |
| **visible wipe** | **52.3** | **~25.5** | |
| **TRACK-held frame to finished frame** | **118** | **~151** | |

Tier 0 (Home): 30 visible today; buffered would be 25.5 visible for +30 ms. Not a candidate (rule 3).
The +33 ms lands on a path that already waits ~650 ms from TRACK to commit behind the staged hold (cd5x), so
it is not perceptible as lag.

## 7. Invariants and failure modes

- **B1 byte identity:** the bytes sent buffered equal the bytes sent streamed for the same frame (A2 crc).
- **B2 lists never buffer:** candidates need full-screen damage, full-height 666 rows and art >= 3/4 of the panel.
  Knob OFF builds are identical to main (per-function normalised objdump, as in panel-speed.md Gates).
- **B3 no surviving state:** the frame region is written and read only inside `st7789_blit_rows666_buffered`,
  from the core-0 superloop. No validity flag, so no stale buffer and no "buffer not ready" state exists.
- **B4 capability:** PSRAM absent or failed -> region NULL -> streamed. Pimoroni (`PL_BOARD_LCD_ART666 0`,
  565 path): the constant folds the code away, as it does the strips today (`main.c:192`).
- **B5 phase A failure:** streamed fallback with the panel untouched.
- **B6 advisory flag:** C may ignore the flag in any frame.
- **B7 PSRAM rules kept:** still thread context, core-0 superloop only, blocking, so no flash write can be in
  flight. No change to `psram.h` rules, only a region row.
- Input during the frame: the call is synchronous, so nothing interrupts it; the input is served on the next
  loop, up to +33 ms later than today. Candidates are not input-driven in practice (leaving the view repaints
  Home, which is not a candidate).
- Idle-tier or damage change between render and blit: cannot happen, existing contract (no `ui` mutation
  until the blit returns, `main.c:1251-1256`).
- Panel dimmed/off: C does not render then; N3 (wake from dim without repaint) is untouched.
- Watchdog: phase A is ~60 ms without a panel write; add a `PL_WDT_CP_BLIT_BUFFER` mark per strip.

## 8. Tests

Core (pure Rust, `core/src/render/delivery.rs`, each names the mutation it kills):
- cover placement + full damage -> candidate; same with damage 0..H-1 -> streamed (kills "any large rect").
- two rects that together cover the panel -> streamed (kills union logic creeping in).
- Split tile 160x160 on 320x240, full damage -> streamed; art at exactly 3/4 -> candidate, one pixel less -> streamed.
- `art None` or `composed None` or composed rows not `(0, H)` -> streamed (kills the 565 board buffering).
- consumer test in `ui-ffi`: drive the real idle view through an art commit and assert `flags` bit 0 on that
  frame and 0 on the next progress frame, and 0 on every frame of a menu/Settings/Home walk
  (the machinery-built-but-never-reached trap: test the consumer, not `classify`).
- 240x240 panel with full-panel art -> candidate (resolution-independent, no 320 literal anywhere).

Host C tests are not available for `st7789.c`; byte identity is proven on the device by CRC (A2).
Only the board can prove: store/stream bandwidth (A1), wipe length (A2, A5), no list regression (A3), audio (A4).

## 9. Bead breakdown (one bead per dispatch, in order)

| # | Bead | Scope | Depends | Proof |
|---|---|---|---|---|
| J1 | Bench: PSRAM frame store + stream | `psram.h/.c` add `PL_PSRAM_FRAME666` row. `psram_test.c` BENCH (run_bench, ~:206) gains (f) 30 x 7,680 B `memcpy` SRAM -> frame region, (g) `st7789_blit_rows666` over a pattern frame with a memcpy-from-PSRAM fill (real SPI, works panel-less), reporting total, fill sum, and (a) on the same boot. Debug builds only. Also report why `st` is 26.1 ms when (a) predicts 9.6 (see 10.1). | - | A1. Stop rule: if fill < 9.4 MB/s after the two fallbacks in section 4, close ju78 as not viable |
| J2 | Core: `classify` + `PlRenderOut.flags` | `core/src/render/delivery.rs`, `App` accessor beside `composed_rows` (`core/src/app/backdrop_state.rs:181`), `ui-ffi/src/lib.rs:1066,1103-1112,1191-1202`, ABI 3 -> 4, header regen, C version check `main.c:1216` | - (parallel with J1) | section 8 core tests; `cargo test --workspace` count stated |
| J3 | C: `st7789_blit_rows666_buffered` + knob | `st7789.c/.h`, `ui_blit_band` (`main.c:186-262`), `rb:` fields (`main.c:1306`), `PL_BUFFERED_FRAME` option default OFF next to `CMakeLists.txt:843`, measured guard | J1 pass, J2 | OFF identity; firmware cross-compiles for both boards |
| J4 | Tess: A2, A3 on the panel board | measurement only | J3 | table in the bead |
| J5 | Tess + Andreas: A4, A5; decide default | antenna board + 240 fps clip | J4 | default-ON decision recorded as an ADR line |

## 10. Alternatives weighed

### 10.1 Cheaper wins first? (tier 2, c666 51.3 = st 26.1 + pk 12.3 + ex 3.7 + ~9 other)

| Option | Wipe effect (ESTIMATED) | Verdict |
|---|---|---|
| **Staging anomaly.** `st` was 9.6 ms at 703d0581 (24 MB/s, matches the bench) and is 26.1 ms after 59e8a365 (8.8 MB/s). Both ELFs call `__aeabi_memcpy` for the staging copy (checked), so the lowering did not change. Unexplained. | up to -16.5 ms: tier 2 wipe 52 -> ~36 | Investigate inside J1. Free if real |
| RGB565 art stored at receive | staging bytes -1/3: -3 ms if the anomaly is fixed, -9 ms if not | Rejected by this design: discards the 18-bit art. Needs Andreas + Uma if wanted |
| Sample `block_means` | 0 ms of wipe (render is invisible); -25..-30 ms latency | Separate latency work (57rl), unrelated to the wipe |
| Move the 66 ms render into the staged hold | 0 ms of wipe, 0 ms of latency (the hold just ends 66 ms later) | No visible gain. Only value: splits one 151 ms core-0 block into 66 + 85. Do it only if A4 fails |
| `PL_CORE1_COMPOSE` (exists, default OFF) | compose roughly halves -> ~wire-bound without a buffer | Blocked on its own gates (naq0); if it ships, the measured guard in 1.2 turns buffering off automatically |
| Buffered delivery (this doc) | 52 -> 25.5 (or 36 -> 25.5 after the anomaly fix) | Build behind the knob after J1 |

### 10.2 Shrink `s_ui_heap` to hold the frame in SRAM

230,400 B out of a 235 KB heap is impossible; a 154 KB 565 shadow leaves 81 KB of heap with no measured
high-water mark and loses the 18-bit art. Rejected.

## 11. Hacks not to carry forward

- A "special frame" enum keyed on cause (art swap) would be a one-off in the render path. The rule above
  classifies by content and resolution-independent ratios; no 320/240 literal, no screen names.
- The 8-row strip constant stays the single strip size for both phases; do not add a second strip buffer.

## 12. Open questions

1. Default-ON criterion is Andreas's eye on the 240 fps clip (A5). If 25 ms still reads as a wipe, the next
   lever is hardware (TE line) and not more software.
2. PSRAM rule ownership is Ada's: this design adds a region row only. If J1 pushes to the DMA32 fallback, Ada
   reviews it (it is still synchronous and superloop-owned).
3. The A4 audio proof needs the antenna board; until then the knob cannot default ON.
