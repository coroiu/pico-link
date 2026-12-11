# Aurora screensaver and screensaver types

> **Amended by sube.17 (2026-12-11): see the last section, "One type per link state". It replaces the Show aurora scope (`SaverScope`) described in sec 2, 4.4, 4.5, 4.6 and 6; read those with it in mind.**

- Date: 2026-12-10
- Author: Fern (frontend architect)
- Bead: `pico-link-sube.1` (epic `pico-link-sube`)
- Status: Proposed. Design only; no code changed.
- Numbers are tagged MEASURED (with source) or ESTIMATED. Nothing here was measured for this design.

## 0. Summary

- **Aurora is an animated ground, not a new pixel path.** It is an `ArtField` (the 16 px node grid the Field
  language already draws behind every screen) whose nodes are regenerated over time. Both existing resolvers
  (`compose_565` on Pimoroni, `compose_rows666` on the custom board) draw it unchanged. No new kernel, no new
  buffer: ~2 KB of heap for the nodes, up to 512 B of flash for a sine table, 0 PSRAM.
- **Rolling node-row update.** Each step regenerates ONE node row and repaints the two 16-row cells that touch
  it (32 rows; 16 at the top and bottom edge). The panel always equals a full compose of the current node
  array, so there is no seam and the invariant is testable. ESTIMATED ~4.5 ms per step at 320x240/666,
  ~3.7 ms at 240x240/565; at 10 steps/s that is ~4.5% of core 0 in blocks of <= 5 ms. A full frame every time
  would be 30 ms blocks (MEASURED tier 0 blit 29.8-30.1 ms).
- **Type is the existing `ScreensaverMode`, extended.** `Off` is relabelled **Black** (it already is: backlight
  0, render skipped), `Dim` stays, `Aurora` is new (wire 3). No second "type" setting.
- **Settings:** one Settings > Screensaver page: Type (Aurora / Dim / Black), Starts after (30 sec .. 30 min,
  Never), Brightness (Aurora and Dim only), Show aurora (Always / No headphones / Connected; Aurora only).
  "Not at all" is not a scope value: it is Type = Black or Dim, or Starts after = Never.
- **Persistence:** `PL:S:0` keeps its layout (new values fit); one new 2-byte record `PL:S:9` (brightness,
  scope). Backup gets a new key 6 and keeps key 1 as a legacy projection, because old readers reject unknown
  values in key 1 and would fail the whole restore.
- **Firmware render loop: no change.** C already blits whatever damage rects core reports while display power
  is not Off. C changes are persistence and one payload only.
- **Not provable on the custom board yet:** it has no panel (`isko.21`). Cost can be measured there; the look
  can only be judged on the Pimoroni (565 path) until a panel is fitted.

## 1. What exists (read for this design)

| Fact | Where |
|---|---|
| `ScreensaverMode { Off = 1, Dim = 2 }`, `ScreensaverTimeout { 30 s, 1, 2, 5 min, Never }`, `DisplaySettings { mode, timeout }`, wire `(u8, u16 secs)` | `core/src/power.rs:211-395` |
| `const` assert: longest timeout (5 min) < deep sleep (600 s). `DEEP_SLEEP_ARMED = false` | `core/src/power.rs:47,66,73-76` |
| `DIM_BACKLIGHT_PERMILLE = 100`; `ScreenBrightness::scale` floors lit levels at 10 permille | `core/src/power.rs:71,80,181` |
| `PowerState { Active, Asleep, View }`; `display_power()`: View -> Dim, Asleep -> Dim if `mode == Dim` or `dim_floor`, else Off | `core/src/run.rs:209-217,762-775` |
| `backlight_permille()`: view level in View, else the `DisplayPower` level, scaled by brightness | `core/src/run.rs:449-459` |
| `panel_content_valid_on_wake()` = Asleep and power Dim (N3: wake from a dimmed panel skips the full repaint) | `core/src/run.rs:487-489` |
| Arm rule: Active, at Home root, no fault hold; View wins while Playing with IDLE VIEW on | `core/src/run.rs:666-679` |
| Per-frame idle wiring on the device | `ui-ffi/src/lib.rs:811-858` (`pl_ui_tick`) |
| Per-frame idle wiring in the emulator | `core/src/run.rs:925-990` (`Runner::step`) |
| Idle tier packing: 0 Active, 1 Screensaver (lit), 2 View, 3 Asleep (dark) | `ui-ffi/src/lib.rs:937-956` |
| C applies power and backlight every frame; render + blit only when power != Off and dirty; one `ui_blit_band` per damage rect | `firmware/src/main.c:1106-1108,1155,1299-1308` |
| Superloop frame budget 16 ms | `firmware/src/main.c:856` |
| `ArtField`: nodes every 16 px (`CELL`), bilinear, pure function of (x, y); ~2 KB | `core/src/render/art_field.rs:44,264-272,356,375` |
| `Backdrop { Ground::Flat / Ground::Field }`, `Compositor { backdrop, art, resolve }`, `Resolve::InPlace` (565) / `Keys` (666) | `core/src/render/backdrop.rs:469-562,648-664` |
| Idle view owns its own render path beside the navigator | `core/src/app/mod.rs:1737-1757` (`render_with_art`, `render_idle_view`) |
| `App::tick` marks dirty when `next_redraw_at` is due | `core/src/app/mod.rs:1270-1281` |
| `Damage`: up to 4 row bands | `core/src/render/damage.rs:8-17` |
| Display settings mailbox (apply latch + save latch) | `core/src/app/ui_state.rs:143-163` |
| FFI payload `PlDisplaySettingsPayload { mode: u8, timeout_s: u16 }`, event `DisplaySettingsLoaded = 18`, command `SetDisplaySettings = 9` | `ui-ffi/src/lib.rs:1825-1828,2727,3662` |
| Flash records: `PL:S:0` display, 1 cushion, 2 ABR floor, 3, 4, 5 brightness, 6/7/8 now-playing extras. 9 is free | `firmware/src/persist.c:121-318,565-613` |
| Backup: `KEY_DISPLAY = 1` decoded STRICTLY (`to_wire` must round-trip or `InvalidSetting`); unknown keys are skipped | `core/src/app/backup.rs:67,362-372,411` |
| Settings root rows "Idle screen" and "Idle after" | `core/src/app/screens/settings.rs:73-74,258-281` |

Measured costs this design leans on:

- MEASURED (`2026-12-10-buffered-frame.md` sec 0): 320x240/666 wire floor 230,400 B x 8 / 75 MHz = 24.6 ms;
  tier 0 full frame blit 29.8-30.1 ms with compose 25.5 ms. So ~0.103 ms/row on the wire, ~0.125 ms/row all in.
- MEASURED (Current State, B2'): compose 24-25 ms on list scenes, i.e. the field/lift key kernels already run
  at the wire floor. Aurora pixels are field pixels, the cheapest case of that kernel.
- From `2026-12-08-split-meter-ux.md`: a 7-row full-width tick is ~1.0 ms at 320, ~0.75 ms at 240
  (0.14 / 0.107 ms per row including per-blit overhead).
- SRAM: UI heap is 235 KB and a frame cannot live in it (`2026-12-10-buffered-frame.md` 10.2). PSRAM memcpy is
  28 MB/s idle and halves under LDAC. This design uses neither a frame buffer nor PSRAM.
- LDAC encodes on core 1 from SRAM by default; core 0 keeps BTstack, USB and the UI. 30 ms UI blocks are
  routine today, 173 ms has shipped. What is new here is a block that repeats forever while idle.

## 2. Animation technique

### 2.1 The field

New module `core/src/render/aurora.rs`, platform-free, integer only:

```rust
/// Colour of node (nx, ny) of a cols x rows grid at t_ms since the saver started.
pub fn node(nx: u32, ny: u32, cols: u32, rows: u32, t_ms: u32) -> [u16; 3]; // 8.8 per channel, as ArtField::Node
```

- Sum of three drifting sine bands along x whose phase also depends on y and t (curtains that lean and
  wander), times a vertical envelope (bright band in the upper-middle, dark toward the bottom), mapped through
  a three-stop palette (green, teal, violet). One 256-entry `i16` sine table (512 B flash; 128 B if quarter
  wave).
- Constants in one table: palette stops, three (spatial frequency, drift speed, phase) triples, envelope,
  `AURORA_L_MAX`. Uma owns the values; Ruby ships placeholders. Changing them changes goldens only.
- `AURORA_L_MAX` is separate from `FIELD_L_MAX` (that cap exists to keep text legible; nothing is drawn over
  the aurora). The existing `cap()` in `art_field.rs` is reused.
- **Slew contract (unit-tested):** for every node, the colour change over one sweep period (sec 2.2) is at
  most `AURORA_MAX_STEP` (start at 3 of 255 per channel). This is what makes the low update rate read as a
  smooth drift instead of stepping. The speeds in the table are derived from it, not the other way round.

`ArtField` gains three crate-private entry points (`core/src/render/art_field.rs`):

```rust
pub(crate) fn blank(panel_w: u32, panel_h: u32, key: PaintKey, accent: Rgb8) -> Self; // nodes allocated once
pub(crate) fn set_node_row(&mut self, ny: usize, row: impl Iterator<Item = Node>);    // no allocation
pub(crate) fn grid(&self) -> (usize, usize);                                           // (cols, rows)
```

Grid sizes: 320x240 -> 21 x 16 nodes (2,016 B); 240x240 -> 16 x 16 (1,536 B). Allocated on saver entry, freed
on exit.

Limit to state plainly: a 16 px bilinear grid draws soft glowing bands, not fine vertical rays. That matches
the Field language and costs nothing new. Finer structure needs a second kernel and is rejected for this epic
(sec 9).

### 2.2 Rolling node-row update (the cadence)

Per step, in `App`:

1. Pick node row `j` from a fixed permutation of `0..rows` (stride 7 mod 16, so no visible top-down sweep).
2. `field.set_node_row(j, aurora::node(.., j, .., t_ms))` with `t_ms` = now - saver start.
3. Damage = rows `16*(j-1) .. 16*(j+1)` clipped to the panel (32 rows, 16 at either edge).
4. `next_redraw_at = now + AURORA_STEP` (100 ms).

Why it is seam-free: a 16-row cell only reads the node rows above and below it. Changing row `j` changes
exactly the two cells that are repainted. So after every step the panel equals `compose(current nodes)`
everywhere. Different node rows carry slightly different timestamps (up to one sweep, 1.6 s); with the slew
contract that is a shear of at most 3 levels across the whole height, not a line.

Per path:

- **666 (custom board, `Resolve::Keys`):** the framebuffer is cleared to `KEY_FIELD` once on entry and never
  written again. A step is node maths plus a damage rect; all pixel work is the existing blit-time
  `compose_rows666` with the aurora backdrop.
- **565 (Pimoroni, `Resolve::InPlace`):** a step re-keys the 32 damaged rows in the framebuffer and calls
  `Compositor::compose_565(fb, w, y0, y1)` on them (same call the idle art frames use), then reports the rect.

Entry and exit are ordinary full frames (one each, ~30 ms at 320/666), the same as entering and leaving the
idle view today.

### 2.3 Cost

| | 320x240 / 666 (custom) | 240x240 / 565 (Pimoroni) |
|---|---|---|
| Node row maths | ESTIMATED < 0.05 ms (21 nodes) | ESTIMATED < 0.05 ms |
| Render | none (fb untouched) | ESTIMATED ~0.3 ms (32 rows re-key + resolve) |
| Blit 32 rows | ESTIMATED 4.0-4.5 ms (0.125-0.14 ms/row) | ESTIMATED ~3.4 ms (0.107 ms/row) |
| Step total | ESTIMATED ~4.5 ms | ESTIMATED ~3.7 ms |
| At 10 steps/s | ~45 ms/s = 4.5% of core 0 | ~3.7% |
| Longest core-0 block | ~5 ms (30 ms once on entry/exit) | ~4 ms |
| Sweep (every node refreshed) | 1.6 s | 1.6 s |
| Memory | 2.0 KB heap, 0 PSRAM | 1.5 KB heap |

`AURORA_STEP` is one constant. 100 ms is the starting value; 50 ms doubles both the smoothness headroom and
the cost (9%). Do not go below 50 ms without an audio A/B (sec 7, D3).

Compared and rejected:

- **Full frame at 2 fps:** same ~6% duty but 30 ms blocks twice a second forever, and each is a 25 ms wipe
  across more than one 16.7 ms scan.
- **Frame in PSRAM + buffered delivery (`ju78`):** adds 8-16 ms of PSRAM copy per frame to remove a wipe that
  the rolling update does not have.
- **Core 1 compose (`PL_CORE1_COMPOSE`):** not default, and core 1 is the encoder.

### 2.4 Spline reconstruction (bead `pico-link-sube.13`, supersedes the bilinear reading of 2.1-2.3)

Bilinear sampling of a 16 px node grid put a visible straight crease (a luma
slope jump) on every cell edge. Measured on the pre-dither field (luma
second difference D2, 8-bit units, 320x240): x 5.1-5.9, y 7.3-7.6, 100% of it
on the grid lines. Not the cause: the L_MAX cap, gamma vs linear-light
interpolation, rolling-row time skew. The generator has slope kinks of its own
(profile join at d=0), so a finer grid sampled directly does not help; a
smoothing C1 reconstruction is needed. Smoothstep/parabolic ease (D2 1.2-2.5)
was rejected on sight: zero slope at every node makes 16 px terraces, so the
crease test carries a threshold that the eased variants fail too.

Chosen: **quadratic B-spline, nodes every 16 px in x and 8 px in y, aurora
only** (`SplineField`, `Ground::Spline`, kernels `bare_run666_q` and
`fill_run_q`; `ArtField` stays immutable and bilinear, so house and cover fields
are byte-identical). 16x16 nodes would also work (D2 0.3-0.4) but a node row
would span 48 panel rows, 46 KB on the wire, so y uses 8 px nodes and a step
takes two adjacent node rows (a pair), keeping the 32-row band, the band
schedule and `SWEEP_MS`.

- Grid: `cols = ceil(w/16)+2`, `rows = ceil(h/8)+2` (22x32 at 320x240, 17x32 at
  240x240). Node (j,k) at panel x = 16j-8, y = 8k-4. Generator:
  `aurora::node_q8(x_q8, y_q8, rows16, t_ms)` (position in 1/256 of 16 px,
  `rows16 = h/16+1` keeps the ribbon where it was); `node()` is a wrapper, so
  the node golden table is unchanged.
- Row y: `i = y>>3`, `m = y&7`; weights (sum 128) `(8-m)^2, 64+16m-2m^2, m^2` on
  node rows i..i+2; per column and channel `V = (w0 a + w1 b + w2 c + 128) >> 8`.
  Cell `cx = x>>4`, `n = x&15`, columns cx..cx+2 give V0,V1,V2:
  `acc(n) = 256 (V0+V1) + 32 (V1-V0) n + (V0-2 V1+V2) n^2`, same scale as
  before (`acc >> 13` is the 11-bit value). Along a run: `value += step;
  step += step2`, `step = 32 (V1-V0) + C (2 n0 + 1)`, `step2 = 2C`, all wrapping
  u32. Weights are non-negative: no pixel is brighter than its brightest node,
  and the kernels need no clamp.
- A node row k reaches panel rows `8k-16 .. 8k+8`, so the pair 2p, 2p+1 reaches
  `16p-16 .. 16p+16`: the band is unchanged.
- Result (exact integer model, pixel-identical to the goldens): D2 x 0.52-0.53,
  y 0.82-0.93; on the dithered glass the coherent crease (k=4, 16 px segment
  mean) went 1.10-1.81 to 0.34-0.81. Mean luma unchanged. Slightly softer: the
  3.4-node rays keep 0.65 of their depth (was 0.75); `RAY_DEPTH` restores it.
- Tests: crease on pre-dither values <= 1.25 (new 0.5-0.9; bilinear, smoothstep
  and parabolic all fail it), glass line crease <= 1.0 in `aurora_goldens`,
  kernels equal the per-pixel closed form and the frozen compose oracle, 565/666
  parity, luminance bound, one band per step.
- Cost, **estimated, not yet measured on device**: same bytes and band, so the
  wire stays 3.28 ms of the 4.07 ms step blit; kernel +3..+8 cycles/px plus
  about 1.5 cycles/px cell setup, i.e. +0.3..+0.65 ms, step blit about 4.4-4.7 ms
  (limit 5.0); 240/565 about +0.25 ms; generator 44 node evaluations per step
  instead of 21 (render about 0.5 to 1.0 ms), entry frame 704 evaluations (about
  +8 ms once); heap +2.2 KB (320) / +1.7 KB (240). Disassembly: `step2` is passed
  by reference and the loop reloads it from the stack (3 loads per pixel), the
  spill the estimate allows for. Device proof (D1 again with `SAVER 1`, `rb:`
  lines) is still to run.

## 3. Idle policy changes

### 3.1 State model

`PowerState` stays `{ Active, Asleep, View }`. What `Asleep` shows becomes explicit instead of being inferred
from a power level. New in `core/src/run.rs`:

```rust
pub enum IdleFace { Home, HomeDimmed, NowPlaying, Aurora, Dark }
impl IdlePolicy {
    pub fn face(&self) -> IdleFace;
    pub fn configure_saver(&mut self, bright: SaverBright, scope: SaverScope);
    pub fn set_headphones_connected(&mut self, connected: bool); // once per frame, like set_mic_live
}
```

`face()` while `Asleep`, first match wins:

1. `dim_floor` (muted or volume 0) -> `HomeDimmed`. Unchanged ruling: a muted device never hides that it is
   muted, whatever the type. Aurora does not override it.
2. `mode == Aurora` and scope matches the connection state -> `Aurora`.
3. `mode == Aurora` and scope does not match -> `Dark`.
4. `mode == Dim` -> `HomeDimmed`.
5. otherwise -> `Dark`.

Derived from the face, replacing today's `match`es:

- `display_power()`: `Home` On; `HomeDimmed`, `NowPlaying`, `Aurora` Dim (lit, content drawn); `Dark` Off.
- `backlight_permille()`: `Aurora` and `HomeDimmed`-by-mode use the saver brightness (sec 4.3); `HomeDimmed`
  from the mute floor keeps `DIM_BACKLIGHT_PERMILLE`; `NowPlaying` keeps the view level. All through
  `ScreenBrightness::scale` as today.
- `panel_content_valid_on_wake()`: **true only for `HomeDimmed`.** Today it is "Asleep and power Dim", which
  would be true under the aurora and the wake would skip the full repaint, leaving aurora rows on Home. This
  is the one place where adding a type silently breaks an existing optimisation (N3).

Scope is evaluated every tick, so headphones connecting or dropping while idle switches Aurora <-> Dark
without a wake. That switch is a face change: full frame in, or power Off out.

### 3.2 Interactions

| With | Rule |
|---|---|
| Arming | Unchanged: Active, at Home root, no fault hold, idle >= Starts after. Never away from Home. |
| Idle now-playing view | Unchanged: View wins while Playing with IDLE VIEW on. The aurora shows with headphones connected only when nothing is playing, IDLE VIEW is Off, or the helper is absent. |
| View -> saver (pause grace, track gone) | Lands in `Asleep` as today. "Brightness never rises without a press" holds: the saver backlight is clamped to the view level until the next wake (`IdlePolicy` keeps a `ceiling_permille` set on a View -> Asleep transition, cleared on `on_input`). |
| Playback starts while in saver (D2) | Unchanged: Asleep -> View on the playing edge, from Aurora too. |
| Wake on input | Unchanged: any input wakes to Home, the batch is swallowed (knob/volume intents are still applied, existing test `a_screensaver_dim_or_off_panel_still_wakes_on_a_knob_detent_and_applies_it`). Full repaint. |
| Volume | Unchanged Asleep rules: a sink/device volume change wakes; a host volume change does not. No toast over the aurora (the toast needs a navigator frame); `App::volume_toast` returns `None` while the saver draws. |
| Mute / volume 0 | Floor wins (sec 3.1 rule 1). |
| Fault wake / strip | Unchanged: an eligible Audible fault goes Active for 20 s (aurora exits with a full frame), then re-arms at once. Concealed faults never wake. |
| Live mic | Unchanged: inhibits every tier. |
| Message pushed over Home | Arming needs Home root, so a pushed screen is never covered. If one is pushed while in the saver: treat like View does today and wake to it (`!at_home_root` while `Asleep` -> Active). This is a behaviour change for Black/Dim too; flag for Andreas (sec 10, Q4). |
| Deep sleep | Not armed. The `const` assert at `power.rs:73` must go: with 30 min it cannot hold against a fixed 600 s. `deep_sleep_timeout()` becomes `max(600 s, timeout + 300 s)` and a test checks that expression for every option. |
| `rb:` / idle tier | Aurora reports tier 1 (Screensaver, lit). No new tier value; bit 5 of `pl_ui_idle_status` = "animated" so console logs can tell Aurora from Dim. |

### 3.3 One wiring function

`pl_ui_tick` and `Runner::step` each hand-copy the per-frame feed into `IdlePolicy` (settings apply,
brightness, preview, mic, playback, tick, then push the result back into `App`). The slice of `Runner::step`
read for this design (925-990) has no `configure_view` / `set_playback` / `set_idle_view` calls; Ruby must
confirm, but if so the emulator's own loop has never shown the idle view, and it would not show the aurora
either. Step S3 adds one core function both adapters call:

```rust
// core/src/run.rs
pub fn idle_frame(idle: &mut IdlePolicy, app: &mut App, now: Instant, had_input: bool, on_external_power: bool) -> IdleDecision;
```

It does everything between "inputs known" and "app.tick": feeds the policy from `App`, ticks it, then calls
`app.set_idle_view(..)` and `app.set_saver(..)`. The helper lease / art sync lines stay in `pl_ui_tick`
(they are FFI-only state).

## 4. Settings model

### 4.1 Type

`ScreensaverMode` is the type. No new enum.

| Variant | Wire | Label | Behaviour |
|---|---|---|---|
| `Off` | 1 | **Black** (was "Off") | Backlight 0, render and blit skipped. Zero cost. Existing behaviour and existing default. |
| `Dim` | 2 | Dim | Home stays drawn at the saver brightness. |
| `Aurora` | 3 | Aurora | Sec 2, where the scope allows; Black elsewhere. |

`from_wire` stays lenient (unknown -> `Off`). Black is the existing blank mode, not a new type: it already
turns the backlight off and stops drawing. Painting black pixels with the backlight on would cost a frame and
leak light on an IPS panel. Panel sleep (SLPIN/DISPOFF) is a possible later power saving and is out of scope.

How type interacts with the other three settings:

| Type | Starts after | Brightness | Show aurora |
|---|---|---|---|
| Aurora | applies | applies (Auto = 30%) | applies; outside the scope -> Black |
| Dim | applies | applies (Auto = 10%) | hidden, ignored (value kept) |
| Black | applies | hidden, ignored (value kept) | hidden, ignored (value kept) |
| any, Starts after = Never | no screensaver | - | - |

### 4.2 Starts after

`ScreensaverTimeout` gains `Min10, Min15, Min20, Min30` (600, 900, 1200, 1800 s). `Sec30` and `Never` stay:
`Sec30` is a value boards already have saved; `Never` is "no screensaver at all". Wire stays seconds in a
`u16`. Options in order: 30 sec, 1, 2, 5, 10, 15, 20, 30 min, Never. Default stays 1 min.

Applies to every type. `IdleViewDelay` (max 5 min) is independent and unchanged.

### 4.3 Brightness

New `SaverBright` in `power.rs`, same shape as `ViewBright` (percent of the global brightness, 10..100 in
steps of 10), plus `Auto`:

- Wire: `0` = Auto, `10..=100` = percent. Unknown -> Auto.
- Auto resolves per type: Dim -> 10% (today's `DIM_BACKLIGHT_PERMILLE`, so existing boards do not change),
  Aurora -> 30%.
- Applies to Aurora and Dim. Not applicable to Black: the row is hidden.
- The picker previews live through the existing `IdlePolicy::set_view_preview` path.

### 4.4 Show aurora (Home scope)

New `SaverScope` in `power.rs`:

| Variant | Wire | Label | Aurora shows when |
|---|---|---|---|
| `Always` (default) | 0 | Always | idle at Home |
| `NoHeadphones` | 1 | No headphones | no headphones connected |
| `Connected` | 2 | Connected | headphones connected |

- Only meaningful for Type = Aurora; the row is hidden otherwise.
- Outside the scope the screen goes Black at the same trigger time.
- "Not at all" from the request is Type = Black (or Dim), or Starts after = Never. A fourth scope value would
  be a second way to say the same thing.
- "Connected" means the A2DP link is up (the predicate the Home hero uses for its connected state), not
  "audio is streaming".

### 4.5 Core type

```rust
pub struct DisplaySettings { pub mode: ScreensaverMode, pub timeout: ScreensaverTimeout,
                             pub saver_bright: SaverBright, pub saver_scope: SaverScope }
```

- `to_wire() -> (u8, u16)` keeps its meaning (exact mode and seconds). New `extras_to_wire() -> [u8; 2]` and
  `with_extras(bright, scope)`, mirroring `NowPlayingSettings::with_*`.
- Emulator storage (`disp_set`): 5 bytes `[mode, secs_lo, secs_hi, bright, scope]`; `load` accepts the old
  3-byte form (extras default).
- One mailbox, one apply latch, one save latch, as today (`DisplaySettingsState`).

### 4.6 FFI and flash

- `PlDisplaySettingsPayload` grows to `{ mode: u8, timeout_s: u16, saver_bright: u8, saver_scope: u8 }`. It is
  an existing tag's payload in both unions, so bump `PL_EVENT_ABI_VERSION` and `PL_COMMAND_ABI_VERSION`.
  Rust and C build together; nothing external reads these.
- `PL:S:0` layout unchanged; it now may hold mode 3 and seconds up to 1800. An older firmware reading it
  falls back per field (mode -> Black, seconds -> 1 min). Ruby must check that C's `SetDisplaySettings`
  handler (`firmware/src/bt.c`, near :2270) and `persist.c` do not range-check those two fields.
- New singleton record `PL:S:9` = `[saver_bright, saver_scope]`, same version + CRC16 envelope and same
  deferred-write idiom as `PL:S:5` (`persist.c:609-613,862`; `bt.c:1399,1805,1862`). Absent -> `(0, 0)` =
  Auto / Always. Written from the same `SetDisplaySettings` command, only when the pair changed.
- Boot: `main.c:707` push carries all four fields.

### 4.7 Backup (vu67)

Old readers decode key 1 strictly and return `InvalidSetting`, which fails the whole restore. So a new image
must not put mode 3 or 600+ seconds in key 1.

- `KEY_DISPLAY = 1` (unchanged layout) carries a **legacy projection**: mode Aurora -> 1 (Black), others
  as is; seconds above 300 -> 300, others as is.
- New `KEY_SCREENSAVER = 6`, 5 bytes: `[mode, secs_lo, secs_hi, bright, scope]`, exact values, decoded
  strictly by new readers (longer values tolerated, shorter is `Malformed`). When present it wins over key 1.
- Old firmware restoring a new image: skips key 6, takes the projection. New firmware restoring an old image:
  no key 6, takes key 1 with extras default.
- `BACKUP_PROTO` stays 1. `BACKUP_MAX_LEN` grows by 7 (1090 -> 1097): check every buffer sized from it
  (`pl_ui_backup_image`, the C side, the web companion's constant if it mirrors one).
- `import.rs` compares whole `DisplaySettings`, so the plan/diff picks the new fields up; fixtures in
  `backup_fixtures.rs` need one image with key 6 and one without.

No host-protocol op reads or writes display settings today (`host_op.rs`), so the web companion is untouched
apart from backups passing through.

## 5. App and render touch points

- `core/src/render/aurora.rs` (new): `node()`, constants table, slew test.
- `core/src/render/art_field.rs`: `blank`, `set_node_row`, `grid`.
- `core/src/app/saver_state.rs` (new, beside `backdrop_state.rs`): owns the aurora `Backdrop`, start time,
  permutation index, and whether the entry frame has been drawn. State lives in `App` because widgets are
  rebuilt every frame and cannot hold it.
- `core/src/app/mod.rs`:
  - `pub fn set_saver(&mut self, active: bool)`: like `set_idle_view` (:1601): on change drop cached keys,
    `backdrop.forget_frame()`, mark dirty; on leave free the field.
  - `render_with_art` (:1737): `if self.saver.active() { return self.render_saver(); }` ahead of the idle view.
  - `render_saver`: entry frame = clear to `KEY_FIELD` (666) or key + `compose_565` over the whole panel
    (565), damage = full. Later frames = sec 2.2. Sets `next_redraw_at`. Returns the same `RenderOutput`
    shape with the aurora `Compositor { backdrop, art: None, resolve }`.
  - `composed_rows()` / `art_placement()` return "no art" while the saver draws, so `delivery::classify`
    never flags a buffered-frame candidate.
  - `handle_wake_input_from`: unchanged; it is passed `false` for an aurora wake by the corrected
    `panel_content_valid_on_wake`.
- `core/src/run.rs`: sec 3. `core/src/power.rs`: sec 4.
- `ui-ffi/src/lib.rs`: payload + ABI bumps; decode in `DisplaySettingsLoaded` (:3084 area) and encode in
  `pl_ui_poll_command` (:4156 area); `pl_ui_tick` calls `idle_frame`; `pack_idle_status` bit 5.
- `firmware/src/persist.c`, `bt.c`, `main.c`: sec 4.6. Render loop untouched.
- `core/src/app/screens/settings.rs`: sec 6.

## 6. Settings placement and copy

Root list today has "Idle screen" and "Idle after" (`settings.rs:73-74`). Replace both with one row that
opens a page, so the root does not grow from two rows to four:

```
Settings
  ...
  Brightness        100%
  Screensaver       Aurora      -> page
  ...

Screensaver
  Type              Aurora      (Aurora / Dim / Black)
  Starts after      5 min       (30 sec, 1, 2, 5, 10, 15, 20, 30 min, Never)
  Brightness        Auto        (Auto, 100% .. 10%)     hidden when Type = Black
  Show aurora       Always      (Always / No headphones / Connected)   hidden unless Type = Aurora
```

- Rows are hidden, not greyed: a labelled row that does nothing is forbidden by the design of record.
- When Starts after = Never the root row value reads "Never" and the page still shows all rows.
- Width: the longest pair is "Show aurora" + "No headphones". Whether it fits at 240 depends on `FieldRow`'s
  value clamp, which was not measured here. If it does not: label "Show", same values. Uma owns the final
  copy and checks it at 240 and 320 from real renders.
- The same strings serve both panels; nothing here is width-specific.

## 7. Testability

Core unit tests (host, `cargo test -p pico-link-core`):

| Test | Proves |
|---|---|
| `aurora::node` value table at t = 0, 5 s, 60 s for 16x16 and 21x16 | determinism (goldens are node values, not PNGs) |
| slew: max per-node change over one sweep <= `AURORA_MAX_STEP`, sampled over 10 min | the smoothness contract |
| luminance of every node <= `AURORA_L_MAX` over 10 min | brightness bound |
| **accumulated bands == full compose**, 565 and 666, after 1, 16, 100 steps | the seam-free invariant (sec 2.2) |
| 565 vs 666 of the same node state agree within quantisation | path parity |
| step damage is exactly one band of <= 32 rows; entry and exit are full | cost contract |
| `IdlePolicy::face` truth table (type x scope x connected x muted x playing) | sec 3.1 |
| wake from Aurora: batch swallowed, full damage, `panel_content_valid_on_wake == false` | the N3 trap |
| View -> saver never raises the backlight | ceiling rule |
| settings wire round trip; old 3-byte storage; unknown values fall back per field | sec 4 |
| backup: new image decodes on the OLD decoder (frozen copy of today's `decode_settings` in the test), old image decodes on the new one, key 6 wins | vu67 compat |
| `deep_sleep_timeout` > every timeout option | replaces the const assert |

`ui-ffi` tests: `pl_ui_tick` reaches Aurora at the configured time through the FFI, `pl_ui_backlight_permille`
gives the saver level, `pl_ui_display_power` is Dim, an input returns to On; payload round trip.

Emulator / headless (Tess):

- `emulator/tests/idle_wake_headless_e2e.rs`: advance the fake clock past the trigger, assert the face,
  capture PNGs at entry and after N steps at 240x240 and 320x240, inspect at zoom; inject input, assert Home
  is fully repainted.
- `emulator/tests/panel_sizes_headless.rs`: one committed aurora PNG per panel size at a fixed `t` (full
  frame). Constants changes by Uma regenerate these on purpose.
- Windowed: `screencapture` of the live window twice a few seconds apart; the frames must differ.
- A way to reach the saver without waiting: the headless HTTP drive already steps the clock; for the
  windowed binary add `--saver-now` (starts in the saver) rather than shortening a product timeout.

Device (Tess, then Andreas):

- Debug-remote command `SAVER 1|0` forces the face (debug builds only), so measurement does not depend on
  the idle timer; the usual four traps for UI measurement apply.
- D1 cost: `rb:` lines on aurora steps. Pass: p50 step blit <= 5.0 ms at 320/666 (panel-less custom board is
  fine for this), <= 4.0 ms at 240/565; exactly one band per step; no frame over 6 ms after entry.
- D2 loop: superloop iteration p99 with Aurora vs Black, same build.
- D3 audio: LDAC 990 for 10 min Aurora vs 10 min Black, same session and RF environment, alternating arms;
  compare `resync_drops` (baseline ~0.7%, bead `2rte`) and the fault counters. Pass: no difference beyond
  run-to-run spread. A zero reading on both arms means the test did not run.
- D4 look: Pimoroni panel by webcam and by eye (smoothness, banding, brightness at Auto). The custom board
  cannot do this until it has a panel.
- D5 persistence: set all four, power cycle (prove the reboot), read back; backup on new, restore on a
  `v0.11.0` board.

## 8. Step beads

| # | Title | Scope | Depends on | Owner |
|---|---|---|---|---|
| S1 | Aurora field generator | `render/aurora.rs`, `ArtField::{blank,set_node_row,grid}`, node/slew/luminance tests. Pure, no App. | - | Ruby |
| S2 | Settings model + backup | `power.rs` (Aurora type, Black label, timeouts to 30 min, `SaverBright`, `SaverScope`, 4-field `DisplaySettings`, deep-sleep expression), `backup.rs` key 6 + projection, `import.rs`, fixtures, emulator storage. | - | Ruby |
| S3 | Idle policy faces | `IdleFace`, `configure_saver`, `set_headphones_connected`, backlight, ceiling, corrected `panel_content_valid_on_wake`, `idle_frame` used by `Runner::step`. Truth-table tests. | S2 | Ruby |
| S4 | Saver render path | `app/saver_state.rs`, `set_saver`, `render_saver` for 565 and 666, cadence, wake. Invariant and parity tests. | S1, S3 | Ruby |
| S5 | FFI + firmware persistence | Payload + ABI bumps, `pl_ui_tick` -> `idle_frame`, idle-status bit, `PL:S:9`, `bt.c`, `main.c` boot push, debug `SAVER`. Cross-compile the firmware for both boards. | S2, S3, S4 | Ruby |
| S6 | Settings page | Screensaver page, four pickers (Type incl. Black), hidden rows, brightness preview, root row. Uma reviews copy from renders. | S2 | Ruby (+ Uma) |
| S7 | Palette and motion | Constants table values, mocks, Auto brightness value. Can run any time after S1; regenerates goldens. | S1 | Uma |
| S8 | Headless + windowed proof | Sec 7 emulator items, committed PNGs. | S4, S6 | Tess |
| S9 | Device proof | D1-D5. One agent on the board at a time. | S5, S8 | Tess + Andreas |

S1 and S2 can run in parallel. S5 is the only step that touches C.

## 9. Rejected

- A separate "screensaver type" setting beside `ScreensaverMode`: two settings that both decide what the
  idle screen shows, with combinations that mean nothing.
- Black as painted black pixels with the backlight on: costs a frame, glows on IPS, saves nothing.
- A fourth scope value "Off": duplicates Type.
- Per-pixel aurora (noise or rays at pixel resolution): needs a new kernel in SRAM and a full-frame cadence.
- A generic screensaver plugin trait: one animated type exists. `render_saver` matching on the type is enough;
  extract a trait when a second animated type is asked for.

## 10. Hacks flagged, and open questions

Old constraints this design refuses to carry forward:

1. `panel_content_valid_on_wake` infers "the panel shows Home" from "power is Dim". Replaced by `IdleFace`.
2. `DisplayPower::Dim` means three things (Home dimmed, now-playing view, and now aurora). `IdleFace` is the
   content identity; `DisplayPower` goes back to being a backlight class.
3. The per-frame idle feed is copied by hand in `pl_ui_tick` and `Runner::step`, and they appear to have
   drifted. `idle_frame` (S3).
4. The compile-time "5 min < 600 s" assert encodes a specific options list. Replaced by an expression.
5. The label "Off" for a mode that means "blank the screen", next to a timeout "Never" that means off.
6. The dim level is a constant (10%) while every other level is a setting. Folded into Brightness = Auto.

Questions for Andreas (each with a recommendation; none blocks S1-S4):

- Q1 Default type. Recommend it stays **Black**: boards without a `PL:S:0` record (every board that never
  touched the setting) would otherwise start animating after an update, before the aurora has been seen on a
  panel. Flip the default after D4.
- Q2 Muted / volume 0 while idle shows dimmed Home instead of the aurora. Recommend keeping it.
- Q3 Outside the scope the screen goes Black. Alternative: Dim. Recommend Black.
- Q4 A message screen pushed while the saver is up wakes the display (today it stays dark under Black).
  Recommend yes for Aurora at least; say if Black should stay as is.
- Q5 Feel: 10 steps/s with a 1.6 s sweep is a slow drift. If it should move faster, the cost is linear
  (20 steps/s ~9% of core 0) and needs D3 again.

Risks:

- All costs are ESTIMATED from per-row figures of other scenes. D1 is the first real number.
- The custom board has no panel: the 666 look is unverified until `isko.21`.
- A repeating core-0 block while streaming is new. It is small (5 ms vs 30 ms routine) but continuous; D3
  decides, and the fallback is a slower `AURORA_STEP`.
- 16 px softness may read as "gradient" rather than "aurora". S7 judges on the Pimoroni panel.

## 2.5 Slow structural variety (bead sube.14)

`node_q8` modulates its own shape with eight slow LFOs (periods 43 s to 367 s, pairwise incommensurate, own start phases): meander amplitude 0.6x..1.7x, a cross-fade between two meander sets of different spatial frequency (a stretched frequency would add phase velocity and break the slew bound), edge height +-14/256, a third meander term faded 0..1, ray depth, hue span, and the glow: height (FALL_HI +-340 Q8 rows, 43 s), gain (0.84..1.03, 67 s) and a shimmer that grows with height above the edge (edge stays steady). Cost: ~15 more `sin` per node, ~44 nodes per step, est. +0.2 ms per step (not device-measured); flash +2976 B. `AURORA_MAX_STEP` rose from 8 to 24 of 255 per sweep: the steep edge turns a few node rows of motion into a large channel delta (measured worst 5851 of 6144 over 10 min). Goldens at t=0/10/60/300 s differ clearly; the 10 s one is close to t=0 by design.


## One type per link state (bead sube.17)

**Bug that prompted it:** Type = Aurora with Show aurora = Disconnected gave a BLACK screen with the headphones
connected (the face was `Dark` outside the scope). The user wanted Dim there.

**Decision:** `SaverScope` is removed. Settings > Screensaver is now: Starts after, Brightness, **Disconnected**,
**Connected** (each Black / Dim / Aurora), Speed. Brightness shows unless both types are Black; Speed shows when
either type is Aurora. New installs: Black on both (unchanged behaviour).

- **Core:** `DisplaySettings { mode (= the DISCONNECTED type), connected_mode, timeout, saver_bright, saver_speed }`;
  `mode_for(connected)`. `IdlePolicy` holds both types and `face()` / `saver_permille()` use `mode_now()` (the type for
  the current link), so the face, the animated bit, the backlight level and the brightness preview all follow the face in
  effect, and a link change while asleep re-picks them live with no wake. `deep_sleep_after` depends only on the timeout.
- **Migration of an old `(type T, scope S)`:** the scope only ever applied to Aurora, so for Black and Dim both link
  states keep T. For Aurora: disconnected = Aurora unless S = Connected-only (then Dim); connected = Aurora unless
  S = Disconnected-only (then Dim). Always -> Aurora on both. (The bead text said "T if S allows else Dim" for any T;
  applying it to Black would have turned an inert scope into a behaviour change.)
  Same function in three places: `DisplaySettings::migrate_scope` (core: emulator storage, backup), the web
  `decodeScreensaver`, and `pl_persist_migrate_scope` (firmware).
- **PL:S:0:** the mode byte keeps the DISCONNECTED type, so old firmware / strict readers still see a valid single type.
- **PL:S:9 v3:** same 6-byte layout as v2, the scope byte is now `saver_connected` (ScreensaverMode wire 1..3). v1 and v2
  are still READ and migrated at boot (in RAM; init never rewrites flash). Absent record: connected follows mode. The
  first display write after a v1/v2/absent load ALWAYS writes v3 (else a reboot would re-migrate over a changed PL:S:0
  type); later writes only on change.
- **Backup key 6:** 7 bytes `[mode, secs_lo, secs_hi, bright, 0 (reserved, the old scope slot), speed, connected]`;
  an older reader sees scope 0 = Always, a valid setting. 5- and 6-byte images are read as `(mode, scope)` and
  migrated (strict like before: scope > 2 or unknown speed/bright is rejected). **Key 1 legacy projection** is the
  DISCONNECTED type with Aurora -> Black, timeout capped at 300 s, unchanged in shape. `BACKUP_MAX_LEN` 1098 -> 1099
  (`PL_CFG_BACKUP_MAX_LEN` follows). Migration fixtures: `fixtures/backup/backup-scope-connected-v6` and
  `backup-scope-disconnected-v5`; the fixture JSON gains `display_connected_mode`.
- **Emulator `disp_set` storage:** 7 bytes `[.., bright, connected, speed, 3]`; the 3/5/6-byte forms still load (5/6 migrate).
- **ABI:** `PlDisplaySettingsPayload.saver_scope` -> `saver_connected` (same slot), event ABI 10 -> 11, command ABI 7 -> 8.
  `Event::DisplaySettingsLoaded.saver_scope` -> `saver_connected`. C migrates before the event, so Rust never sees a scope.
- **debug-remote:** `SAVER <disconnected 1..3> <timeout_s> <bright 0|10..100> <connected 1..3> [speed 0..3]`.
- **Root row value:** the type when both match, else "Mixed".

## Addendum (bead sube.19): Aurora is unavailable on RGB565 panels

The 565 path (Pimoroni + Waveshare 240x240) bands badly under the aurora, so Aurora is a 666-only
type. Signal: the existing `pl_ui_set_panel_caps` / `App::set_panel_art666` (no ABI change); the
settings mailbox carries `aurora_blocked = !art666`. On a 565 panel: the Disconnected/Connected
pickers omit Aurora, the Speed row is hidden, the rows and the root summary show a stored Aurora as
Dim, and `run::idle_frame` runs it as Dim every frame. Stored settings (`PL:S:0`/`PL:S:9`, backup)
are never rewritten, so a backup restored onto a 666 board keeps Aurora. A caps change re-arms the
apply latch. The emulator keeps Aurora available unless caps are set (art-preview `--art666` aside).
The web companion has no Screensaver UI (only the backup codec), so nothing to mirror.
