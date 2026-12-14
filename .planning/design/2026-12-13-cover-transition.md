# Cover transition: implementation design (u4vc v3, Fern, 2026-12-13, main cc935be8)

Implementer: Sonnet, unattended. Every choice is settled here. If something proves
impossible, do the simplest thing that keeps the invariants in section 2, write down
what you did and why in the bead, and continue.

## Corrections applied in bead A (pico-link-u4vc.8)

These override the text below.

1. **Blend is a linear crossfade:** old `(1-p)`, new `p`, over black where only one
   cover is present (the approved mock uses plus-lighter). The `(1-p)^2` reading in
   4.1 is wrong. `XfadeParams` carries `wo`, `wn` (`wo + wn == 256`).
2. **Power cancel is on `Off` only** (4.6): the idle now-playing view reports
   `DisplayPower::Dim`, so "not On" would have cancelled every transition.
3. **No art_row copy (4.1, 4.2):** the blend writes straight into the strip and
   `row666_over(ground, ui, y, out)` draws only the non-art UI over it.
4. **thumbv8m is strict-align:** unaligned word reads compile to four byte loads,
   so the kernel reads aligned words and funnel-shifts (const shift per variant).
   `blend_row` takes the slot-pair row as words and the scratch is `Vec<u32>`.

## Corrections applied in bead B (pico-link-u4vc.9, device-measured)

5. **Prefetch goes through the XIP stream FIFO during a transition** (`stage_dma.c`,
   `pl_stage_dma_set_stream`). A DMA reading uncached PSRAM directly holds the engine's
   one read port and starves the SPI channel: blit 34.6 ms instead of 24.6.
6. **The transition kernels and `row666_over` run from SRAM** (`.time_critical.pl_xf`).
   From flash, with PSRAM traffic on the QMI, the blend cost 15,000 cycles a row
   (6,000 in SRAM).
7. **The transition blit starts with 1,1,2,4-row strips** (`st7789_set_rows666_ramp`).
8. Result: 27.8 fps before 5-7, 39.0 fps after (median period 25.6 ms, wire 24.6 ms),
   38.8 with USB audio, 30.0 with `STAGEDMA 0`. LDAC untested (no antenna).

## 0. Spec and verdict

- **Board:** custom only (pico_link_hw, 320x240, 666, SPI 75 MHz, 24.6 ms wire per frame).
- **Motion:** the old cover slides left 0 -> -30 px and fades out. The new cover slides
  in +30 -> 0 px and fades in, drawn over the old one. No scale. 500 ms. Both
  position and opacity use ease-out cubic.
- **Toggle:** none since 2026-12-14 (bead pico-link-8033): always on where the panel is
  18-bit and PSRAM works, in both Cover and Split. The v0.15.0 Debug row is gone; the
  debug remote's `XFADE 0|1` remains as a RAM-only override. Pimoroni (565): none.
  Sections below that describe the Debug row or "default Off" are superseded.
- **Andreas's approach is a GO:** two pre-composed art-only frames in PSRAM, then per
  frame a row offset, a per-byte weighted add, and the UI on top. It is wire-bound at
  about 36-38 fps idle with DMA prefetch, and about 32 fps without.
- **Where his ~40 fps estimate was optimistic:**
  - Compute is 10-11 ms per frame, not 5. The SWAR blend is about 5 ms. The UI overlay
    pass adds about 4 ms and per-row overhead about 1 ms.
  - Fixed costs push the period to about 26-28 ms. These are: the first strip is
    composed before CS goes low (~0.6 ms), tick, step and the loop poll (0.5-1 ms), and
    a UI render on frames where the UI is dirty (1-3 ms).
  - The 18.6 ms of reads overlap only as ONE DMA per row. Two lanes on the one
    stage_dma channel serialise, and the CPU then waits in wait_idle for the first
    lane's transfer on every row. The fix is to interleave the two slots row by row in
    PSRAM, so each output row is a single 1920 B transfer (section 3).
- **16-bit motion mode: do not offer it.**
  - To beat 666, the slots must also be 565, otherwise the 18.6 ms read stays the bound.
    That means a second prep format, a 565 SWAR blend (about twice the ops on 5/6/5
    fields), a 565 overlay and a COLMOD switch, for about 50-55 fps.
  - The gain is small. Peak motion is 180 px/s, which is 4.9 px per frame at 37 fps
    against 3.3 at 55, and the fade dominates.
  - The cost is visible. The end frame jumps from 565 banding to 666 on the dark scrim
    gradient, which is the banding 666 exists to remove.
  - Revisit only if Andreas sees judder on the panel.
- **Fallback if the live path misses:** section 9. The row-wise flipbook is a
  contingency, not tonight's work.

## 1. Inputs (measured) and the per-frame budget

| Quantity | Value | Source |
|---|---|---|
| PSRAM -> SRAM copy | 24.8 MB/s idle, 24.3 with USB audio; dma32 28.4 | u4vc.1 |
| PSRAM fill under wire DMA | 26.6 MB/s | u4vc.1 |
| PSRAM read under live LDAC | 13.5 MB/s (stream fill) | buffered-frame design |
| SRAM -> PSRAM store | 29.7 MB/s (7.8 ms per 230,400 B) | ju78.1 |
| Expand pass (key test + expand666) | 0.044 us/px = 3.4 ms/frame | v2 |
| Keys-path compute per row | ~173 us (gap) | u4vc.7 |
| Prefetch engine | no wait when DMA < compute; fetch 3.7 us/row | u4vc.7 |
| Wire | 24.6 ms per 230,400 B | ju78 |

Budget (ESTIMATED):

- **CPU per frame:** blend ~5 + fused overlay ~4 + fetch/kick/row overhead ~1.5 =
  ~10.5 ms.
- **Reads:** 460,800 B per frame by DMA = 18.6 ms, i.e. 77 us per row against ~45 us
  of CPU per row.
- **Result:** an 8-row strip is DMA-bound at 0.62 ms against 0.82 ms of wire, so the
  frame is wire-bound.
- **STAGEDMA 0** (no prefetch): serial, ~29-30 ms of compose, about 32 fps.
- **Under LDAC** (untested, no antenna): ~142 us per row, ~34 ms per frame, about
  29 fps. A risk, not a blocker; the feature is Debug-only.

## 2. Invariants (enforced by tests and acceptance)

- **X1:** the frame after a transition is the normal Cover frame through the normal
  path; finish calls App::mark_dirty(). A debug CRC also checks that the p=1
  transition compose is byte-equal to it.
- **X0:** p=0 is byte-equal to the normal compose of the old art over the current
  framebuffer.
- **OFF:** nothing arms, no flag is set, step returns false, and the slots are never
  touched. C pays one pl_ui_xfade_step call per iteration.
- **No edits to:** rows666, keys_to_art666, compose_keys565,
  Compositor::compose_rows666. New functions only (objdump-identity policy).
  art_xfade.rs (the u4vc.4 kernel) stays untouched and unreferenced; it is superseded
  for the device path. Do not delete it tonight.
- **np FFI art contract unchanged:** no view of the old art buffer is kept, because
  the old frame was pre-composed while it was on screen.

## 3. PSRAM

New region PL_PSRAM_XFADE in firmware/src/psram.h, plus its row in psram.c:

- Offset 0x0A8C00 (end of FRAME666), size 460800 (0x70800), end 0x119400.
- _Static_asserts: no overlap with FRAME666, within 8 MB, 1 KB aligned.
- **Layout: interleaved.** Row y = bytes [y*1920, y*1920+1920): slot 0's row is the
  first 960 B, slot 1's the last 960 B. In general: row stride 6*W, slot s at s*3*W.
- **Slot content:** one art-only frame in panel wire bytes (R, G, B; 6 bits in D7..D2;
  scrim and dither applied).
- **Why interleaved:** a transition reads row y of both slots as ONE 1920 B chunk,
  whichever slot is old. The roles flip each swap, because the new slot becomes the
  next old.

## 4. Core (Rust): files and contracts

### 4.1 core/src/render/cover_xfade.rs (new; pub mod in render/mod.rs)

```rust
pub const TRAVEL_PX: u32 = 30;
pub const DURATION_US: u32 = 500_000;

/// The interleaved two-slot region (section 3): C's PSRAM region, a leaked Vec on host.
pub struct XfadeSlots { buf: &'static mut [u8], w: u32, h: u32 }
impl XfadeSlots {
    /// None unless buf.len() >= 6*w*h, ptr 4-aligned, (3*w) % 4 == 0, w <= ROW_SCRATCH.
    pub fn new(buf: &'static mut [u8], w: u32, h: u32) -> Option<Self>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XfadeParams { pub old: u8, pub new: u8, pub dxo: u32, pub dxn: u32,
                         pub wo_a: u32, pub wo_b: u32, pub wn_b: u32, pub wn_c: u32, pub p_q15: u32 }

/// Pure; elapsed_us clamped to DURATION_US.
pub fn params(elapsed_us: u32, old: u8, new: u8) -> XfadeParams;

/// Art-only rows of `layer` into slot s. Per row: keys_to_art666(None, y, &ALL_KEYS[..w], &mut row)
/// into a 3*ROW_SCRATCH stack row, then one copy_from_slice into the slot row
/// (never byte stores into PSRAM).
pub(crate) fn prep_slot(layer: &ArtLayer<'_>, slots: &mut XfadeSlots, s: usize);

/// One blended art row (3*w bytes) from a 6*w slot-pair row. SWAR.
pub fn blend_row(pair: &[u8], w: u32, p: &XfadeParams, out: &mut [u8]);

/// The frame fill: rows y0..y0+rows into out (3*w per row); bytes written, or 0 if out
/// is too small or the rows are outside. Per row:
///   pair = stage_dma::fetch(slots.buf, 0, y*6w, 6w, 6w), or on None a copy into `scratch`;
///   blend_row into a 3*ROW_SCRATCH stack art_row;
///   art_layer::row666_over(ground, fb_row, y, &art_row, out_row).
pub(crate) fn compose_rows666(slots: &XfadeSlots, p: &XfadeParams, ground: GroundRef<'_>,
                              fb: &[u16], width: u32, y0: u32, rows: u32,
                              scratch: &mut [u8], out: &mut [u8]) -> usize;
```

**ALL_KEYS** is `static ALL_KEYS: [u16; ROW_SCRATCH] = [ART_KEY; ROW_SCRATCH];`.

- Prep goes through keys_to_art666 with ground None. keys_to_art666 is pub(super) in
  art_layer, so render::cover_xfade can reach it.
- This makes the slot bytes exactly what the normal path writes into ART_KEY pixels.
  That is what makes X1 hold.
- It is valid only for TileFrame::SQUARE, which Cover is.

**params(elapsed):**

- t15 = elapsed*32768/D (u64); u = 32768 - t15; p15 = 32768 - ((u^3) >> 30) (u64).
- dxo = (30*p15 + 16384) >> 15; dxn = 30 - dxo; p8 = (p15 + 64) >> 7, in 0..=256.
- **Span A**, x in [0, dxn), old only: wo_a = 256 - p8.
- **Span B**, x in [dxn, W - dxo), overlap: wn_b = p8; wo_b = ((256 - p8)^2 + 128) >> 8.
  This is CSS source-over of new (alpha p) on old (alpha 1-p) over a black ground, as
  in the approved mock.
- **Span C**, x in [W - dxo, W), new only: wn_c = p8.
- The ground is black (0), so it adds no term. The Cover scrim colour [6,6,8] is
  within 1-2 LSB of black; accepted.

**Blend, per output byte j (pixel x = j/3):**

- o = old_row[j + 3*dxo]; n = new_row[j - 3*dxn].
- A: (o*wo_a + 512) >> 8 & 0xFC
- B: (o*wo_b + n*wn_b + 512) >> 8 & 0xFC
- C: (n*wn_c + 512) >> 8 & 0xFC
- The +512 with &0xFC rounds to the nearest 6-bit value. Inputs are <= 252 and weights
  sum to <= 256, so a lane stays <= 65,024 with no overflow.
- Consequence: p=0 gives old and p=1 gives new, exactly.

**SWAR, 4 bytes per word:**

```
M = 0x00FF00FF, R = 0x02000200, K = 0xFCFCFCFC
lo  = (o & M)*wo + (n & M)*wn + R
hi  = ((o >> 8) & M)*wo + ((n >> 8) & M)*wn + R
out = (((lo >> 8) & M) | (hi & !M)) & K
```

- Output words are aligned. Source words come from u32::from_le_bytes on unaligned
  slices of the SRAM pair; on thumbv8m that is a plain LDR.
- Each span runs a scalar head to a 4-byte output boundary, then words, then a scalar
  tail.
- Spans A and C get their own loops without the n term.
- Keep a scalar blend_row_ref under #[cfg(test)] as the oracle.

### 4.2 core/src/render/art_layer.rs: one new function (append only)

```rust
/// One full panel row for a full-panel SQUARE art rect: UI pixels expanded, lift keys from
/// `ground`, ART_KEY pixels copied from `art_row`. Same bytes as rows666 for a Cover row
/// whose art layer produced `art_row`.
pub(super) fn row666_over(ground: GroundRef<'_>, ui: &[u16], y: u32, art_row: &[u8], out: &mut [u8]);
```

Body:

1. One pass over the row. For `s == ART_KEY`, copy 3 bytes from art_row. Otherwise
   call `expand666(s, o)`, and if `is_key(s)`, track lo/hi.
2. Then, if lo <= hi:
   - call `ground.resolve666(y, lo, hi+1, ui, out)`;
   - re-copy art_row for the ART_KEY pixels in lo..=hi, because resolve666 writes
     every key, ART_KEY included.

This mirrors the ground branch of rows666 with a=0, b=W. Its resolve666_fresh calls
cover empty ranges there and are omitted.

### 4.3 core/src/render/stage_dma.rs

- **ROW:** change `pub const ROW: usize = 3 * ROW_SCRATCH;` to `6 * ROW_SCRATCH` (1920).
  That is +1920 B of bss, still zero-initialised.
- **Docs:** update the doc comment (the transition uses lane 0 with n = 1920;
  interleaving replaces the two-lane plan).
- **LANES:** stays 1. Nothing else changes.
- **If the firmware link fails on SRAM:** lower PL_UI_HEAP_NONFB_BYTES (board.h:164) by
  2048, but only after pl_ui_heap_stats shows >= 8 KB of heap headroom at boot plus one
  transition. Otherwise stop and report.

### 4.4 core/src/app/xfade_state.rs (new) and the App field xfade: XfadeState

```rust
pub(crate) struct SlotTag { generation: u32, placement: ArtPlacement }   // PartialEq, Copy
pub(crate) enum ArmKind { Start, PrepOnly }
pub(crate) enum EndReason { None=0, End=1, Input=2, View=3, Power=4, BlitFail=5, PrepFail=6, Toggle=7, NewArt=8 }
enum Phase {
    Idle,
    Armed { kind: ArmKind, new_idx: u8, tag: SlotTag },
    Running { t0_us: Option<u64>, old_idx: u8, new_idx: u8, tag: SlotTag, params: XfadeParams, due: bool, frames: u16 },
}
pub(crate) struct XfadeState {
    slots: Option<XfadeSlots>,
    scratch: core::cell::RefCell<Vec<u8>>, // 6*W, allocated at install (STAGEDMA 0 / host path)
    cur: Option<(u8, SlotTag)>,            // slot holding the art-only frame of the displayed Cover art
    last_cover_gen: Option<u32>,           // art generation of the last rendered eligible Cover frame
    failed: Option<SlotTag>,               // prep failed for this tag: never re-arm it
    last_pair: Option<(u8, u8)>,           // (old, new) of the last transition, for the debug p=1 CRC
    phase: Phase, last_reason: EndReason,
}
```

**Toggle:** in DisplaySettingsState (ui_state.rs, beside debug_buffered), add
`debug_xfade: bool` and `debug_xfade_available: bool`. `App::debug_xfade()` returns
available && on.

**A frame is eligible when all of these hold:**

- debug_xfade() is on and slots are installed;
- backdrop.pending is Pending::Art { placement };
- the placement is x=0, y=0, w=W, h=H with frame == TileFrame::SQUARE (Cover; Split
  never qualifies);
- art is Some with w==W and h==H.

**Evaluate in render_idle_view, right after set_idle_frame** (placement and art are
known there):

1. **Running:**
   - Not eligible, or tag(art.generation, placement) differs from the running tag:
     finish(View), or finish(NewArt) if only the generation changed. Fall through to
     step 2 as Idle.
   - Otherwise keep running and return.
2. **Idle and eligible:**
   - cur holds this tag, or failed == this tag: nothing.
   - Else, if cur = Some((i, c)) with c.placement == placement,
     last_cover_gen == Some(c.generation) and a different generation: arm Start with
     new_idx = 1 - i.
   - Else arm PrepOnly with new_idx = cur.map_or(0, |(i, _)| 1 - i).
3. **Always:** last_cover_gen = Some(art.generation) if eligible, else None.

**render_navigator and render_saver** call xfade.leave() at entry: finish(View) if
Running, last_cover_gen = None, and Armed -> Idle.

- The last_cover_gen rule means returning to Cover after a track change in a menu is a
  plain repaint plus a PrepOnly, never a transition.

**finish(reason), from Running:**

- cur = Some((new_idx, tag)); last_pair = Some((old_idx, new_idx)); phase = Idle;
  last_reason = reason.
- Then App::mark_dirty(): a full normal repaint, which is the final frame (X1).

**prepare(art), from Armed:**

1. stage_dma::invalidate().
2. Check art is Some with generation == tag.generation, and build
   ArtLayer::new(placement, &art).
3. prep_slot(layer, slots, new_idx); stage_dma::invalidate().
4. Start -> Running { t0 None, old_idx = cur.0, due false, frames 0 }.
   PrepOnly -> cur = Some((new_idx, tag)), Idle.
5. On failure: failed = Some(tag), cur = None, Idle, last_reason = PrepFail.
6. Returns bool.

**step(now_us):**

- Running only. Set t0 if None; elapsed = now - t0.
- If elapsed >= D: finish(End) and return false.
- Else params = params(elapsed, old, new); due = true; frames += 1; return true.
- Any other phase: due = false; return false.

**Input:** App::handle_input, before dispatch: if Running, finish(Input).

**Toggle Off** (Debug row or debug FFI): finish(Toggle) if Running; cur = None;
failed = None; Idle.

**Accessors:**

- armed() -> Option<ArmKind>: for ui-ffi's render flags.
- compose_rows666_xfade(&self, y0, rows, out): Running with due only. Uses
  self.backdrop.current.ground_ref(), the framebuffer, slots, params and
  scratch.borrow_mut().
- compose_rows666_xfade_final(&self, ...): the same with params(D, last_pair.0,
  last_pair.1). Debug CRC only.

### 4.5 Settings > Debug row (core/src/app/screens/settings.rs:1116-1190)

- Second row "Cover transition", key ListItemKey::from_u64(1).
- Label n/a / On / Off, with the same tone rule as Buffered frame.
- Activate toggles debug_xfade only if available. Turning it Off applies the toggle-off
  rule from 4.4.
- Fold debug_xfade_available and debug_xfade into debug_key.
- RAM-only: never persisted, never in a backup.

### 4.6 ui-ffi (ui-ffi/src/lib.rs; header regenerated by the cbindgen step)

- **Render flags:** PL_RENDER_FLAG_XFADE_START = 2, PL_RENDER_FLAG_XFADE_PREP = 4, set in
  pl_ui_render_ex from ui.app.xfade_armed(). ABI version stays 4 (the bits are
  additive).
- **pl_ui_xfade_install(ui, buf: *mut u8, len: usize) -> bool:** builds XfadeSlots (W, H
  from the framebuffer), allocates the scratch, sets debug_xfade_available = true.
- **pl_ui_xfade_prepare(ui) -> bool:** calls
  ui.app.xfade_prepare(np_idle_art(&ui.np, ui.np_view)).
- **pl_ui_xfade_step(ui, now_us: u64) -> bool:** if ui.idle.display_power() != On,
  finish(Power) and return false; else step.
- **pl_ui_xfade_due(ui: *const) -> bool**
- **pl_ui_xfade_rows666(ui: *const, y0: u16, rows: u16, out: *mut u8, cap: usize) -> usize**
- **pl_ui_xfade_cancel(ui):** finish(BlitFail) if Running.
- **Info:** a #[repr(C)] struct
  `PlXfadeInfo { phase: u8, last_reason: u8, frames: u16, elapsed_us: u32, p_q15: u16, dxo: u8, cur_slot: u8 /*0xFF none*/ }`,
  read with pl_ui_xfade_info(ui: *const, out: *mut PlXfadeInfo).
- **Debug** (C calls these only under PL_DEBUG_REMOTE): pl_ui_debug_set_xfade(ui, on: bool)
  and pl_ui_xfade_debug_final_rows666(ui: *const, y0, rows, out, cap) -> usize.
- All functions are null-safe, like their siblings.

## 5. Firmware (C)

### 5.1 CMake (firmware/CMakeLists.txt, next to PL_BUFFERED_FRAME)

- option(PL_XFADE "Cover transition capability (pico-link-u4vc)" <default>).
- Default ON unless PL_CORE1_COMPOSE or PL_CHASE: those own the strips and bypass the
  fill.
- Explicit ON together with either is FATAL_ERROR.
- ON adds PL_XFADE=1.
- No cargo feature: the Rust is always built, and the linker drops whatever C never
  calls.

### 5.2 main.c

**Boot**, after pl_stage_dma_init():

```c
#ifdef PL_XFADE
static bool s_xf_on;
uint8_t *xf = pl_psram_region(PL_PSRAM_XFADE);
s_xf_on = PL_BOARD_LCD_ART666 && art666_on && xf != NULL && pl_psram_ok() &&
          pl_ui_xfade_install(ui, xf, PL_PSRAM_XFADE_SIZE);
pl_log("ui: xfade %s\r\n", s_xf_on ? "available" : "off");
#endif
```

Also clear s_xf_on where art666_on is cleared (the render ABI mismatch branch).

**Fill:**

```c
static size_t ui_fill_xfade(void *ctx, uint16_t y, uint16_t rows, uint8_t *out, size_t cap) {
    return pl_ui_xfade_rows666((const struct PlUi *)ctx, y, rows, out, cap);
}
```

**Superloop pacing:** free-running, at most one frame per iteration, as fast as the
blit returns, no sleep. The timeline is time-indexed, so overruns drop frames and the
transition ends at 500 ms.

1. pl_ui_tick(ui, frame_start_us) is unchanged.
2. `bool xf_due = s_xf_on && pl_ui_xfade_step(ui, time_us_64());`
   - Call it every iteration when s_xf_on, display on or not (step cancels on power
     itself).
   - Call it BEFORE needs_paint is read: finish marks dirty, so the final frame paints
     in the same iteration.
3. The paint gate becomes `if (display_on && (needs_paint || xf_due))`.
4. Inside the gate:
   - **Render:** pl_ui_render_ex only if needs_paint (existing debug resets kept); else
     render_out stays zeroed.
   - **Start flag:** if needs_paint && (render_out.flags & PL_RENDER_FLAG_XFADE_START),
     time pl_ui_xfade_prepare(ui) into s_xf_prep_us.
     - True: SKIP every blit this iteration. Frame 0 comes next iteration, with t0 at
       that step; last_blit_us is unchanged.
     - False: fall through to the normal blit (plain swap).
   - **Otherwise:** xf_due = xf_due && pl_ui_xfade_due(ui), because a render can
     cancel.
     - If xf_due, run xfade_blit(ui): st7789_blit_rows666(0, PANEL_HEIGHT,
       ui_fill_xfade, ui, &st); on false, pl_ui_xfade_cancel(ui). Set
       blit_happened = true and do NOT blit render_out's damage (the full transition
       frame covers it).
     - Else run the existing normal damage blit code, unchanged.
   - **Prep flag:** after the blits, if needs_paint && (render_out.flags &
     PL_RENDER_FLAG_XFADE_PREP), call (void)pl_ui_xfade_prepare(ui). The frame is
     already on the panel, so it is invisible (~40-48 ms).
5. When pl_ui_xfade_info shows an end this iteration (Running -> Idle), log once, in
   ALL builds:
   `ui: xfade end=<reason> frames=<n> ms=<frame0 start -> end> prep=<us>`

**Buffered frame:** transition frames never use ui_blit_band, so it never applies to
them. The final frame is normal ui_blit_band and may be buffered if that toggle is On.

### 5.3 Debug instrumentation (PL_DEBUG_REMOTE only)

**Per transition frame**, recorded into a static array of 64 entries, with no logging
during the run:

- k, t_us (step elapsed), period_us (frame start minus the previous frame start);
- c_us (st.compose_us), b_us (st.total_us), r_us (render this iteration, else 0);
- hits and misses (deltas of pl_stage_dma_stats).

**At end**, print one line per frame, then a summary:

```
xf:  n=<swap#> k=<k> t=<t_us> per=<period_us> c=<c_us> b=<b_us> r=<r_us> hit=<h> miss=<m>
xfs: n=<swap#> frames=<n> ms=<dur> prep=<us> reason=<r> sd=<0|1>
```

**PL_BLIT_CRC builds:**

- After the final normal frame's blit (the first ui_blit_band after an end, a
  full-panel band), compute xcrc: run pl_ui_xfade_debug_final_rows666 row by row into
  a static 960 B buffer and fold st7789_crc32_update over 240 rows.
- Compare xcrc with that blit's stats.crc and log
  `xff: n=<swap#> crc=%08lx xcrc=%08lx match=<0|1>`.
- The cost is ~15 ms, debug only, after the frame is on the panel.

**debug_remote.c:** add `XFADE 1|0|?`.

- 1 and 0 call pl_ui_debug_set_xfade.
- ? logs available, on, phase, cur_slot, last_reason and frames (pl_ui_xfade_info),
  plus pl_stage_dma_stats.

### 5.4 Pimoroni

- PL_XFADE ON compiles. PL_BOARD_LCD_ART666 = 0, so s_xf_on is false, nothing is
  installed, and the row reads n/a.
- Hiding the row there is acceptable but not needed.

## 6. Lifetimes and cancel rules

**What each step reads:**

- **Old frame:** pre-composed into a slot while that art was displayed, either by
  PrepOnly when Cover first showed it, or as the previous transition's new slot. The
  old ART buffer is never read again.
- **New frame:** prepare reads the newly committed art buffer in the same superloop
  iteration as the render that armed it. np guarantees that buffer until the next
  commit or drop, and no tud_task runs in between.
- **Transition frames:** read only the XFADE region, the framebuffer and the backdrop.
- **A new commit during a transition:** its render does finish(NewArt) and re-arms a
  Start from the just-finished new slot. The screen jumps to the current target, then
  animates to the newest art.

| Event | Effect |
|---|---|
| Input intent | finish(Input) -> final normal frame |
| Render not an eligible Cover frame (menu, saver, Split, art dropped, placement change e.g. pause/meter) | finish(View) |
| Different art generation rendered | finish(NewArt), then Start/PrepOnly re-evaluated in the same render |
| Display power != On | finish(Power) |
| Blit fill short | pl_ui_xfade_cancel -> finish(BlitFail) |
| Prep fails | no transition (plain swap); tag kept in failed (no retry loop) |
| Toggle Off | finish(Toggle); slots forgotten |
| elapsed >= 500 ms | finish(End) |

## 7. Implementation beads (sequential, at most 3)

### Bead A: core + ui-ffi, host only (Ruby)

Scope: sections 4.1-4.6. No firmware changes apart from the generated header, if it
is committed.

Acceptance: run `cargo test --workspace` and quote the counts.

1. **SWAR == scalar:** random 6w pair rows (bytes & 0xFC); p8 sampled over 0..=256;
   every dxo in 0..=30; w = 320 and 240.
2. **params:**
   - t=0: dxo 0, wo_a = wo_b = 256, wn_b = 0;
   - t=250 ms: p15 ~ 28672 (0.875), dxo 26;
   - dxo monotone non-decreasing, and p8 reaches 256 at D.
3. **Host App** (320x240, Cover with art A, panel_art666, slots in a leaked Vec of
   460,800 B). Commit art B and render. Check:
   - flags carry START, prepare returns true, step(t0) and step(t0+250 ms) are due;
   - **X1:** the p=1 compose (debug final fn) is byte-equal to App::compose_rows666(art B)
     for all 240 rows;
   - **X0:** p=0 is byte-equal to a Compositor with ArtLayer(placement, A) over the same
     framebuffer;
   - **mid frame:** non-ART_KEY pixels equal the normal compose byte for byte, and
     ART_KEY pixels equal blend_row_ref of the two slots.
4. **State machine:**
   - Off never arms, and step is false.
   - The first Cover render gives PrepOnly; an art change on Cover gives Start.
   - An art change while in a menu, then back to Cover, gives PrepOnly and no Start.
   - Input while Running gives finish(Input), dirty, cur = new. Leaving Cover gives
     finish(View). elapsed >= D gives finish(End) and dirty.
   - New art while Running gives finish(NewArt) and then Start.
   - A pause or placement change gives PrepOnly.
   - A prep failure does not re-arm.
5. **Debug row:** n/a until available, RAM-only toggle, never arms a save (copy the
   Buffered-frame tests; the open_debug_page helper adds one Down for row 2).
6. **ui-ffi:** the flag bits follow the armed state, every new fn is null-safe, and step
   with display power Off gives finish(Power).
7. **No regressions:** all existing goldens are unchanged (compose666 hashes, xfade
   goldens); `git diff <merge-base> -- core/src/render/art_layer.rs` shows additions
   only; stage_dma tests pass, plus a new fake-DMA test with n = stride = 1920 over a
   2-row-pair buffer.
8. **Builds:** both boards' firmware still build (no flashing needed).

### Bead B: firmware wiring + device numbers (Ruby builds and measures in the same bead)

Scope:

- Sections 3 and 5.
- tools/compose-bench/device/xfade_stats.py. It parses xf:/xfs:/xff:, prints per
  transition the median and p95 period, fps = 1e6/median, frames, prep and crc
  matches, then totals.
- A README section in tools/compose-bench/device/README.md.

Setup:

- Custom board, PL_DEBUG_REMOTE=ON, a fresh build dir, PICO_SDK_PATH exported,
  toolchain /Applications/ArmGNUToolchain/15.2.rel1/arm-none-eabi/bin.
- Flash: `python3 tools/usb-console/cdc_sender.py --bootsel`, then copy the .uf2 to
  /Volumes/RP2350.
- Only one USB tool on the bus at a time. Send commands with no reader running.

Device run:

1. **Cover scene:** `np_send.py --track "T" "A" --art <png> --state playing`. Get onto the
   Cover view as in the u4vc.7 runs (README "static Cover scene").
2. **Enable:** `cdc_sender.py --raw "XFADE 1" --raw "XFADE ?"`.
   - Once, prove the Settings row with NAV:
     `cdc_sender.py Y DOWN DOWN SELECT DOWN DOWN DOWN DOWN DOWN DOWN SELECT DOWN SELECT BACK BACK BACK`.
   - Confirm the page with `--raw "RBLOG 1"` (rb: t=Debug), and the value with XFADE ?.
   - The custom board is knob-only: if DOWN is ignored, use CW instead.
3. **Saver off:** Settings > Screensaver, Starts after 30 min, or the SAVER command with
   a 65535 s timeout (see its usage line).
4. **Swaps:** start cdc_reader.py to a file. Then run
   `tools/compose-bench/device/art_cycle.py --interval 4` for >= 25 swaps (iface 7, so
   it runs alongside the reader); stop it with kill <pid>.
   - The first swap after XFADE 1 may be a PrepOnly.
5. **Variants:** repeat with STAGEDMA 0 (sent with the reader stopped), and again with
   host USB audio playing to the dongle (as in u4vc.1).
6. **Identity:** a -DPL_BLIT_CRC=ON build, >= 10 swaps; every xff: shows match=1.
7. **OFF check:** XFADE 0, then RBENCH on a static Cover (np_send --state paused
   --duration 0, fixed art), against a main build of the same scene.
   - Compose median within +-0.3 ms.
   - The same crc= on PL_BLIT_CRC builds of both.
   - No xf: lines on swaps.

Pass:

- Idle median period <= 33.3 ms (>= 30 fps) with STAGEDMA 1. Expected 26-28 ms.
- Every transition shows reason=End, >= 14 frames, and ms (frame 0 to end) <= 600.
- xcrc matches on 100% of transitions, and the OFF checks hold.
- 50 swaps with no hang or panic; quiesce/lockout timeouts stay 0.
- The Pimoroni default build compiles.
- Report the STAGEDMA 0 and USB-audio numbers whatever they are.

**Stop rule:** two device rounds. If the period is still over 33.3 ms but everything
else passes, ship anyway (Debug-only, default Off) and file the core-1 lever from
section 9.

### Bead C: release gate (orchestrator + Tess)

1. Merge A and B to main.
2. On main: run cargo test --workspace (quote the counts) and the release builds of
   both boards.
3. Flash the custom board with the release build and check:
   - it boots;
   - 2 art swaps with the toggle Off look normal;
   - the boot log has "ui: xfade available".
4. Accepted gap: release builds have no debug remote, so the agent cannot flip the
   toggle. The On path is proven by bead B's debug build.
5. Flash the debug build of main and repeat bead B's pass list in short form: 10 swaps
   with match=1, median period printed.
6. Update progress.md and the design INDEX, tag (standing OK for hardware-tested work),
   push main.

## 8. Not measured / risks

- **Kernel cost:** the real cost of the new kernels (blend ~5 ms and overlay ~4 ms are
  scaled from the measured expand pass).
- **LDAC:** PSRAM reads under live LDAC, and LDAC itself under 500 ms of near-100%
  core-0 duty. Untestable without an antenna; accepted by Andreas on 2026-12-12.
- **Look on the panel:**
  - tearing: no TE and a ~25 ms rolling write, so up to ~5 px of shear at peak speed;
  - 1 px position steps in the last ~200 ms (integer offsets; the fade carries it).
  - Release is authorised without a visual check.
- **SRAM:** +1920 B bss (stage_dma ROW) and +1920 B of UI heap (scratch).

## 9. Fallback ladder (only if bead B misses)

1. **Already built in:**
   - the time-indexed timeline drops frames and keeps the end time;
   - a prep failure gives a plain swap;
   - a blit failure gives a cancel and a normal repaint.
2. **Core-1 compose** of the transition strips when not streaming. Use the existing
   st7789_blit_rows666_core1 with a fill that never touches PlUi: a PlXfadeFrame
   descriptor like PlComposeFrame, holding slots, params, ground and fb. Follow-up only.
   Needs core 1 free, so idle only.
3. **Row-wise flipbook** (Andreas): each slot-pair row is read once and blended for all
   N frames.
   - Prep for N=18: 4.1 MB written to PSRAM at 29.7 MB/s (~140 ms) plus 18 blends
     (~90 ms) = ~230 ms before motion starts. The overlay is applied at playback.
   - Playback: 230 KB read (9.3 ms) plus the overlay; wire-bound.
   - It contradicts the 2026-12-11 no-delay decision, so it needs Andreas's OK and a
     4.1 MB PSRAM region.

## 10. Split view (bead pico-link-8033, 2026-12-14)

Same motion and timing, on the Split art tile only (164x164, 156 under the status bar).

- **Column window:** frames go through `st7789_blit_window666` (80,688 B, ~8.6 ms of wire
  at 75 MHz, against 16.8 ms for full-width rows). The loop's 16 ms budget paces it.
- **Slots hold the 8-bit art**, interleaved at the tile's width in the same PSRAM region.
  Per frame: 8-bit blend, then the rounded corners and ring at fixed positions, then the
  panel-anchored dither (`v + t/64`, the normal path's), then the UI. p=0 and p=1 are
  byte-equal to the normal compose, edges included.
- **Frame 0** is the render's own damage (text, field) with the old cover in the tile.
- **Damage during a transition** (meter, progress, toast) takes the normal path;
  `App::compose_rows666` overlays the transition tile, so the new cover never shows early.
- Cover to Split (or a tile size change) only re-prepares; 565 art is a plain swap.
- Host-tested only; not measured on the device.
