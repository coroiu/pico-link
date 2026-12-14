# Row finality: the contract for the core-1 compose chase

Fern, 2026-12-09. Bead `pico-link-lo19` (F2). Design only, no code, no device
round. Prerequisite for `pico-link-naq0`; follows Ada's
`2026-12-10-fps-next-lever.md` section 14.3. Read at `main` `c8f1032d`.

## 0. Answers

1. **A frame does not paint top to bottom today, and the framework does not
   stop a widget drawing outside its area.** Navigator frames: clear all bands,
   strip (status line *or* toast), widgets, rail last. Album frames: layout,
   progress, bar, toast last. Details in section 1.
2. **The contract is a clip, not a promise.** `Canvas::release(y)` publishes the
   watermark *and* raises a floor in the canvas clip: after it, no canvas write
   can land on a row above `y`. A paint-order mistake then becomes a dropped
   draw that is identical on the host, in the emulator and on the panel, and a
   golden test fails. It can no longer be a device-only race.
3. **Two corrections to Ada's ladder** (sections 3 and 6):
   - Every production screen is one widget of 216 rows
     (`Screen::new(title, vec![Box::new(view)])` at all 14 call sites). Release
     "after each widget" therefore releases the strip and then nothing until
     the end. Screen-level release is worth about 4-6 ms, not the <= 33 ms F3
     acceptance. The <= 33 ms target belongs to F4, and F4 must cover the Home
     hero and the field list, not only list and menu.
   - The toast is painted last only in the album views. On navigator screens
     it *replaces* the status line and is painted first (`screen.rs:538-541`).
4. **One finding for Ada's P1 seam:** `Compositor::compose_rows666` takes the
   whole framebuffer as `&[u16]` (`backdrop.rs:633`). Called on core 1 while
   core 0 holds `&mut FrameBuffer565`, that is aliasing UB whatever rows are
   read. The free function must build its slice over the released rows only.

## 1. What a frame paints today, in order

### 1.1 Navigator screens (`screen.rs:436-554`)

| # | Step | Rows | Line |
|---|---|---|---|
| 0 | `update_backdrop`, `sync_top` (no pixels) | - | `app/mod.rs:1493-1496` |
| 1 | Layout, paint plans, diff: damage known here | - | `screen.rs:467-523` |
| 2 | Clear every damage band to the ground | all damaged | `screen.rs:531-533` |
| 3 | Strip: toast if one is up, else status line | 0..24, full width | `screen.rs:537-542` |
| 4 | Widgets in order (always exactly one) | 24..240, content columns | `screen.rs:544-548` |
| 5 | Rail | 16..240, rail column (34 px) | `screen.rs:550-552` |
| 6 | `finish_navigator_frame` sets what the compositor resolves | - | `app/mod.rs:1500` |

Damage is at most 4 full-width bands, sorted, disjoint, gaps < 8 rows merged
(`damage.rs`). All writes go through `Canvas`, clipped to those bands.

### 1.2 Album views (`idle_view.rs:276-321`, `idle_art.rs:256-273`)

Clear bands, layout (Cover / Split / Text), progress, bar (rows 0..24), toast
last over rows 0..24 when there is no bar. On a 565 panel `compose_565` then
rewrites every damaged row in place (`idle_view.rs:316-319`).

### 1.3 What can write above rows already drawn

| Source | Where | Today | Under this contract |
|---|---|---|---|
| Rail painted last | rows 16..240 | Nothing is final until the end | Paint first (section 3) |
| Widget not clipped to its area | `screen.rs:546` passes the band canvas | Menu, list, fields, hero, confirm, message clip themselves. Wizard `draw_progress` / `draw_status` / `draw_connecting` (`wizard.rs:187, 221, 232`) and the effect editor footer (`effects.rs:1092-1100`) draw on the unclipped canvas | `Screen` applies `with_clip(area)` itself |
| Scroll track after the rows | list `list.rs:669-675`, fields `fields.rs:615-621` | Spans every slot, drawn after all of them | Drawn per slot, clipped to the slot |
| List row not clipped to its slot | `list.rs:661` calls `draw_row` without `with_clip(slot)` | Descenders, bars or the selection could cross a slot edge (menu and fields do clip: `menu.rs:480`, `fields.rs:611`) | Clip to the slot |
| List footer | `list.rs:677-680` | Bottom rows, after the slots: harmless, it is below them | Stays last |
| Album bar and toast last | rows 0..24 | Top rows written last | Album views release nothing early |
| `compose_565` in place | all damaged rows | Rewrites everything after the draw | 565 panels release nothing early |
| AA edges, rings, lifts, descenders | - | All go through the canvas clip (`paint.rs:296-299, 410-414`, `canvas.rs:83-97, 120-155`). No shadow primitive exists | Bounded by the slot or area clip |
| Hero | `hero.rs:996-1018` | Label, main, slot, stat, card: already top to bottom (rows 38, 56, 104, 124, 140) | Release between blocks |
| Updater screen | own framebuffer and FFI object | Not in the navigator | Out of scope, blits as today |

## 2. The contract

### 2.1 Core types (`core/src/render/finality.rs`, platform-free)

```rust
/// Receives one frame's row-finality events. Called on the rendering thread.
pub trait RowSink {
    /// Once per frame with damage, before the first `release`. Everything the
    /// consumer reads besides framebuffer rows is in `frame` and stays
    /// unchanged until the next mutating call on the app.
    fn open(&mut self, frame: &FrameOpen<'_>);
    /// No row above `y` (rows `0..y`) is written again this frame.
    /// Non-decreasing. The last call of every frame is `release(height)`.
    fn release(&mut self, y: u16);
}

pub struct FrameOpen<'a> {
    pub damage: &'a Damage,          // sorted, disjoint, full-width bands
    pub compose: ComposeFrame<'a>,   // Ada's P1 POD source: ground, art, resolve
}
```

`Canvas` gains two things:

- `sink: Option<&'a mut dyn RowSink>` (absent: today's behaviour exactly).
- `floor: i32`, separate from `clip` so that `with_clip`'s restore
  (`canvas.rs:100-106`) cannot lower it.

`Canvas::release(&mut self, y: i32)`:

1. `y = y.clamp(floor, height)`; if `y == floor`, return.
2. `floor = y`. From here every canvas write path treats rows `< floor` as
   outside the clip. This is the guarantee; the watermark is its publication.
3. `sink.release(y)`.

Rules:

- **R1** Only `Canvas::release` advances the watermark. Widgets never see the
  sink.
- **R2** A release is a statement about rows, not about a widget. It may be
  called anywhere the caller knows nothing above `y` remains to be drawn.
- **R3** `App` (not the screen) calls `open` and the closing
  `release(height)`, so a screen that never releases behaves as today.
- **R4** What the compositor reads must be decided before `open`. Today
  `finish_navigator_frame` runs after render (`app/mod.rs:1500`); its decision
  (`panel_art666 && field.is_some()`, `backdrop_state.rs:164-167`) depends only
  on state settled by `update_backdrop`, so it moves before render.
- **R5** Early release is enabled only for navigator frames on a 666 panel
  (`Resolve::Keys`). Album views and 565 panels get `open` then
  `release(height)` at the end.

### 2.2 Damage rects

The watermark is one panel row number for the whole frame. For rect `i` with
rows `[t_i, b_i)`:

- rows available to the consumer: `[t_i, min(W, b_i))`;
- a strip of 8 rows may be composed when all 8 are available, or when
  `W >= b_i` (short last strip);
- rects are consumed in order; rect `i+1` cannot start before `W > t_(i+1)`.

Rows outside the damage are never written (the band clip), so one watermark is
enough for any number of rects. A consumer may ignore early releases and wait
for `release(height)`: that is today's behaviour and always correct.

### 2.3 FFI (`ui-ffi`)

```c
struct PlFrameOpen {
    uint16_t rect_count;
    struct PlDamageRect rects[4];
    struct PlComposeFrame compose;   /* Ada's P1 struct, by value */
};
struct PlRowSink {
    void *ctx;
    void (*open)(void *ctx, const struct PlFrameOpen *frame);
    void (*release)(void *ctx, uint16_t y);
};
void pl_ui_render_chase(struct PlUi *ui, struct PlRenderOut *out,
                        const struct PlRowSink *sink);   /* NULL sink == pl_ui_render_ex */
```

- Callbacks run on core 0 inside the render call. They must not call any
  `pl_ui_*` function (`&mut PlUi` is live) and must not block: an atomic store
  and a wake.
- `open` receives the compose description by pointer for that reason: C cannot
  call `pl_ui_compose_frame(ui, ...)` from inside the callback.
- `PL_RENDER_ABI_VERSION` is bumped.
- A callback (not a bare `uint16_t *`) because C also has to publish the frame
  and wake core 1, and because core must not name an atomic type owned by the
  platform.

### 2.4 Memory ordering

- Watermark: one `uint16_t` atomic. Core 0 stores with release ordering after
  the last write to the rows it covers; core 1 loads with acquire ordering
  before it reads any of them. Use the compiler atomics
  (`__atomic_store_n(.., __ATOMIC_RELEASE)`, `__ATOMIC_ACQUIRE`); they emit
  the barrier the framebuffer's plain stores need. No hand-written DMB.
- `open` publishes `PlFrameOpen` (plain memory) and then the frame sequence
  with a release store; core 1 reads the sequence with acquire first.
- Reverse direction: core 1 publishes "frame consumed" with a release store.
  Core 0 makes no mutating `pl_ui_*` call (`pl_ui_tick`, `pl_ui_input`,
  render) until it has loaded that with acquire. Not only the framebuffer:
  the art buffer and the backdrop are read by core 1 too.
- Rust side of core 1: the compose function builds `&[u16]` only over rows
  `[y0, y0 + rows)` with `y0 + rows <= W`. Never over the whole framebuffer.

### 2.5 Failure mode

| Fault | Effect with the floor | Caught by |
|---|---|---|
| A widget draws above a row it released | The draw is dropped; framebuffer and panel agree; wrong pixels, deterministic | Host test A (section 5) |
| Something writes the framebuffer outside `Canvas` after a release | Race: stale rows on the panel until next damaged | Host test B, device strip hash |
| C reads before the barrier, or renders before "consumed" | Race | Device strip hash |

## 3. Release points per screen class

Order for every navigator screen, replacing steps 2-5 of section 1.1:

1. clear bands;
2. rail (its slots are clipped; it draws nothing in rows 16..24, which the
   strip then covers: `chrome.rs:124-129`);
3. strip (status line or toast);
4. `release(24)`;
5. each widget inside `with_clip(area)`, releasing as below;
6. `App`: `release(height)`.

Step 2 before step 3 must not change a pixel; test A proves it.

| Screen | Widget | Release points in F3 | Added in F4 |
|---|---|---|---|
| Home, status face | `HeroStatusView` | 24, end | at the top of `MAIN_ROWS`, of `SLOT_ROWS` and at `LOWER_TOP` (`hero.rs:77-86`), then end (card or fault panel) |
| Home, menu face; other menus | `MenuList` (`menu.rs:477-483`) | 24, end | bottom of each slot |
| Settings, Now playing, device page, effects list, effect editor | `FieldList` (`fields.rs:602-622`) | 24, end | bottom of each slot, scroll thumb drawn per slot; effect editor footer after the last slot |
| Devices, pickers, why page, wizard scan | `VerticalList` (`list.rs:657-681`) | 24, end | bottom of each slot (row clipped to slot, track per slot); footer last |
| Confirm | `ConfirmView` | 24, end | none: card, text, buttons overlap vertically |
| Message, controller-down, wizard progress phases | `MessageView`, wizard draws | 24, end | none (little ink, render is short) |
| Album Cover / Split / Text | `IdleViewContent` | end only | none (bar and toast are painted last over rows 0..24) |
| Updater | own object | not in scope | - |

Slots that are culled (`needs(slot)` false) still release: the row is not in
the damage, so it is final by definition. The release goes outside the `if`.

### Expected gain (estimates, 666, idle, after SPI mode 3)

Full frame = max(render, t_first + wire) where wire is 24.6 ms per 240 rows.

| Version | Home | Settings | Menu / Headphones |
|---|---|---|---|
| Today, mode 3 (Ada) | ~44 | ~50 | ~43-44 |
| F3: strip at 24, rest at end: render + 216 rows of wire (22.1) | ~40 | ~44 | ~37 |
| F4: per slot / per hero block | 28-31 | 28-31 | 28-31 |

F3 does not reach Ada's "<= 33 ms" and would trip her "> 38 ms: stop" rule
while working correctly. F3's acceptance should be correctness plus a small
measured gain; the speed target moves to F4. Not measured; derived from Ada's
render and wire figures.

## 4. The toast

- **Navigator screens:** the toast occupies the strip slot and is painted in
  step 3, before `release(24)`. The strip key is the toast's key
  (`screen.rs:494-498`). No interaction with early release. The T5 slide
  positions change only what is drawn inside rows 0..24 in that same step.
  A toast frame off Home damages 24 rows: three strips, no chase to speak of.
- **Album views:** toast last over rows 0..24, so those rows are final only at
  the end. Album views release nothing early (R5). Their frequent frames
  (progress, meter, toast) are narrow bands where a chase gains nothing; the
  full repaint happens on a track change.
- **Rule for T6/T7 and anything later:** an overlay that is painted after
  content over rows already released is a contract violation the floor will
  turn into a missing overlay. Either it is painted in the strip step, or its
  screen class is added to R5. Test A fails if neither is done.

## 5. Guard tests

### Host (in F3, extended in F4)

- **A. Floor equivalence.** For every scene and step in `app/invariants.rs`,
  both panel modes, full and partial frames, with a toast in each phase:
  render once with releases honoured and once with a sink whose canvas ignores
  `release` (floor stays 0). Framebuffers must be byte-identical. This is the
  test that proves no draw was attempted above the watermark.
- **B. Recorded writes.** A test-only framebuffer hook records, for every pixel
  write, the watermark at the time. Any write at `y < watermark` fails with
  screen title, row and the widget in progress. This covers writers that
  bypass `Canvas` (the choke-point assumption test A relies on).
- **C. Compose at release.** At each `release(y)` compose rows
  `[previous, y)` of every rect through the P1 free function; after render,
  compose the same rows again; bytes must match (Ada's host obligation).
- **D. Protocol.** `open` exactly once before the first release; releases
  non-decreasing; last is `height`; none on a frame with no damage; album and
  565 frames release only `height`.
- **E. Order swap.** Rail-before-strip and `Screen`-applied area clip leave
  every existing golden unchanged.
- **F. Progress** (F4): on a full Home, Settings, menu and Devices frame the
  watermark passes at least 5 distinct values, so a refactor that silently
  stops releasing fails here rather than on the device.

### Device (debug builds, behind its own flag, off for timing runs)

Strip-hash audit, `PL_CHASE_AUDIT`:

- When core 1 takes a strip it hashes the strip's **source** framebuffer rows
  (32-bit, word-wise; about 0.1 ms per 8 x 320 strip, hence the separate flag)
  into a per-frame table, at most 34 entries, returned in the job struct.
- After render returns and the frame is consumed, core 0 rehashes the same
  rows and compares.
- Counters, read over the debug channel by core 0 only: `strips_total`,
  `strips_early` (taken while `W < height`), `mismatch`, and the first
  mismatch `{frame, y, rect}`.
- Pass: `mismatch == 0` **and** `strips_early > 0` over the scripted tour.
  `strips_early == 0` means the chase never ran, not that it is safe.
- The source rows are hashed, not the composed bytes: the other compose inputs
  cannot change within a frame (R4, section 2.4).

## 6. Beads, in order

| # | Bead | Work | Acceptance |
|---|---|---|---|
| 1 | F3a (Ruby, host only) | `finality.rs`, `Canvas` floor and sink, `Screen` order (rail, strip, widgets) and area clip, R3/R4/R5 in `App`, release at 24 and end. No FFI, no C | Tests A, B, D, E green; every golden and the 666 oracle unchanged; `cargo test --workspace` count stated |
| 2 | F3b (Ruby, after `naq0` P1 passes its contention gate) | `pl_ui_render_chase`, `PlRowSink`, `PlFrameOpen`; test C against the P1 free function; core 1 slice over released rows only | Host: test C green. Device (Tess): `mismatch == 0`, `strips_early > 0`; full-frame Home at or under the mode-3 baseline. No speed target |
| 3 | F4a (Ruby) | Per-slot release in `MenuList`, `FieldList`, `VerticalList` (slot clip, per-slot track) | Tests A, B, C, F green; device: menu, Settings, Headphones <= 33 ms full frame, audit pass |
| 4 | F4b (Ruby) | Hero block releases | Same tests; Home <= 33 ms full frame, audit pass |

Stop rule for F3b, F4a, F4b: Ada's (<= 3 device rounds, frame > 38 ms after
F4: stop and report where the time went). F3a needs no device.

## 7. What the C superloop must change (list only; design is Ada's)

1. Call `pl_ui_render_chase` with a sink instead of render-then-blit; keep the
   present path for `sink == NULL`, ABI mismatch and 565 boards.
2. `open` callback: publish the frame (rects, compose POD), reset the
   watermark, wake core 1.
3. `release` callback: release-store the watermark, wake core 1.
4. Core 1 RUNNING loop: encoder block if due, else one strip if rows are
   available (ADR 2026-09-03 cooperative sharing), else wait.
5. Who sends CASET / RASET / RAMWR for the second and later rects while core 0
   is still rendering. Simplest: chase only single-rect frames above a row
   threshold; everything else waits for `release(height)`.
6. After render returns: wait for "frame consumed" before any mutating
   `pl_ui_*` call; watchdog marks stay on core 0 during that wait.
7. Flash lockout: core 1 parks mid-frame, the wire pauses, the watermark is
   untouched.
8. Stats and the audit table come back in the job struct; no `pl_log` on
   core 1.
9. `PL_CHASE_AUDIT` build flag and its counters on the debug channel.

## 8. Old-shape habits this retires

- "Widgets clip themselves": seven do, three draws do not. The framework owns
  the area clip from F3a.
- Rail painted last because it was added last. It is chrome and goes first.
- Scroll track drawn once across all rows after the rows.

## 9. Not verified

- The gain table: derived, not measured.
- That rail-before-strip and the area clip change no pixel: expected from
  reading, proven only by test E.
- Whether `VerticalList` rows already stay inside their slots.
- Cross-core contention (Ada's P1 gate) and everything about the C side.
- Emission of a barrier for release/acquire on `thumbv8m.main` by the Arm GNU
  15.2 toolchain: check the disassembly in F3b.
