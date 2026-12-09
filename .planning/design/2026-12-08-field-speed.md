# Field UI draw speed: where the time goes and the fix plan

Fern, 2026-12-08. Bead `pico-link-isko.23`. Inputs: device logs of `pico-link-isko.21`
(main 8c07d9d, Pimoroni 240x240 565), host profiling and micro-benchmarks
(scratch crate, `opt-level=3` like the firmware's `pico-link-core` override), the
isko.21 `build-clean` ELF/map (disassembly of the hot loops).

## 1. Findings

**The cost is instruction count in the per-pixel paths, not XIP or PSRAM.**

- Calibration. `GroundRef::resolve565`'s KEY_FIELD inner loop disassembles to ~60
  Thumb instructions per pixel (5 stack reloads per pixel from register spills, a
  bounds-check compare, three saturating quantises, key re-test). That is ~70
  cycles/px, so a full 240x240 compose is ~28 ms at 150 MHz. The same compose takes
  169 us on the host, giving a host-to-M33 factor of ~165. Applied to whole frames
  the factor predicts 40 ms (menu/home full) and 18 ms (menu focus move); the device
  measured 51-66 ms and 22.5 ms without the encoder. So ~80% of device time is
  explained by plain work at SRAM speed; the remaining 1.2-1.3x is XIP misses and
  interrupts. LDAC adds a further ~1.7-2x (core0 ISR load, shared XIP cache, SRAM
  contention with core1). That part cannot be fixed in the renderer except by doing
  less work.
- Placement. All of `pico_link_core` (.text 339 KB, of which render 147 KB, pixel
  path ~30 KB) and the font atlases are in flash (0x10xxxxxx). The framebuffer,
  field nodes and thumbnail live in `s_ui_heap` (0x20018b50, SRAM). **PSRAM is not
  in the navigator render path.** The album art is read from PSRAM only when a
  backdrop is built (once per image) and by the idle view.

Host profile, full frame (share of samples):

| Bucket | Home full | Menu focus move |
|---|---|---|
| `resolve565` (565 compose of the bands) | 54% | 47% |
| `Shape::coverage` (AA corners/strokes) | 8% | 19% |
| Text glyph loop + `sample565` + `ArtField::at` + `blend565` | 34% | 27% |
| Everything else (plans, layout, strings) | <4% | <4% |

Micro-benchmarks, converted with the 165x factor (device, no encoder):

| Operation | Host | Device est. |
|---|---|---|
| Compose full frame | 169 us | 28 ms |
| `stroke_rrect` 216x160 r12 hairline (confirm card) | 333 us | **55 ms** |
| `fill_rrect` Ink 90% 96x30 (confirm red button) | 57 us | 9 ms |
| One 60% Row text line | 23 us | 4 ms |
| `fill_rrect` Lift 216x160 (full coverage writes keys) | 45 us | 7 ms |

Three root causes:

1. **`stroke_rrect` supersamples a band as wide as the radius.** `edge =
   max(r, width)` makes the hollow ring 10-12 px wide. Every pixel in it runs 16
   samples x 2 `holds` (outer and hole), including the straight edges where the
   answer is a constant. Hits: the confirm/forget card (r12), the Home now-playing
   card (r10), and the four rail rings (r6) on **every** frame whose full-width
   damage band crosses the rail, which includes every focus move.
2. **Every translucent or anti-aliased pixel re-derives the ground.** `blend_over`
   calls `Compositor::sample565`, which runs `ArtField::at` (4 node loads x 3
   channels, bounds-checked), dither, quantise and lift lookup, then `blend565` (3
   divides by 255). About 20 ns host / ~3 us device per pixel. All text, the meter
   segments, track bars and the 90% button go through it.
3. **The 565 compose is a second full pass with a poor inner loop.** Bands are
   cleared to keys, painted, then every key pixel is resolved again. The loop spills
   and bounds-checks per pixel.

Meter tick 14 ms vs H3's 2-4 ms: H3 predates the field. Now the 10-row band is
composed full width (~1.1 ms), every meter segment pixel is a translucent ink over a
key (cause 2, ~4 ms), and at 4 Hz the render code is cold in the 16 KB XIP cache
after BTstack/USB have run (estimated 2-5 ms of misses; to be measured, see step 3),
times the LDAC factor.

"Visible top-to-bottom scanning": the panel sweep itself is the 13.6 ms SPI blit,
which this plan does not change. What reads as a slow scan is a 100-300 ms render
in front of it (and several consecutive full frames on some transitions). After
steps 1-2 the render is shorter than the blit.

## 2. Fix plan (ranked by gain per effort)

### Step 1: exact, cheap AA coverage (bead A, small, isolated to `paint.rs`)

- `stroke_rrect` visits only the four `ceil(r)` corner squares plus straight edges
  `ceil(width_16/16)` px wide. Straight-edge coverage is computed once per edge
  (identical for every pixel along it by symmetry of the 4x4 sample grid) and the
  interior is never touched.
- Corner coverage: compute one quadrant's table once per call (stack array, radius up
  to 16 px = 256 bytes; larger radii keep today's per-pixel path) and mirror it to
  the other three corners. `fill_rrect` and `image565` use the same table.
- Must be **bit-identical** to today. Keep the current `Shape::coverage` as a test
  oracle and sweep sizes 1..64, radii 0..16 px in 1/16 steps, widths 1..3 px.
- Gain: confirm card stroke 55 ms -> <1 ms; Home card ~35 ms -> <1 ms; rail rings
  ~5-7 ms -> <0.5 ms on every frame that crosses the rail. Expected: forget card 299
  -> ~150 ms under LDAC, focus moves -5..10 ms, before step 2.

### Step 2: resolve the ground in place on 565 panels (bead B, the big one)

Retire the key-then-compose pass on the 565 path. The framebuffer becomes its own
"composed ground cache": each pixel is resolved once, when it is cleared.

Contract (`canvas.rs`, `paint.rs`, `backdrop.rs`, `app/backdrop_state.rs`):

- `Compositor` gains `mode: Resolve`, either `InPlace` (565 panel, navigator
  frames, no art layer) or `Keys` (666 strip path, idle art frames: unchanged).
- `GroundRef::fill_row565(y, x0, x1, row: &mut [u16])` writes the dithered ground
  for a run with no key test. `Canvas::clear` calls it per row in `InPlace`.
- `GroundRef::lift_row565(y, x0, x1, lift, row)`: per pixel, if
  `dst == ground565(x,y)` write `quantise(over11(q))` (exactly what the key path
  produces), else `lift.over(dst)` (exactly what a lift over a non-key produces).
  `fill_rrect(Paint::Lift)` uses it for full-coverage runs; corner pixels use
  `at()` as today.
- `blend_over` in `InPlace` reads `*slot` directly: no `sample565`, no field
  maths per text pixel.
- `finish_navigator_frame` skips `compose_565` for `InPlace` frames.
- Row kernel: written over slice iterators (no indexing, so no bounds checks), the
  dither row loaded once into locals, and no `min()` saturation (the field cap
  bounds every channel well below the clamp: assert it in a unit test over the
  worst-case nodes). Gate: the thumbv8m inner loop is at most ~20 instructions per
  pixel (count with `arm-none-eabi-objdump`); the same kernel shape also replaces
  the loop inside `resolve666` for the custom board.
- `blend565`: replace the three divides with the `((x + 128) * 257) >> 16` form
  **only if** an exhaustive test (all dst x src x alpha, 16.7M cases, seconds on
  the host) proves it bit-identical; otherwise leave it alone.
- Equivalence: an `InPlace` frame must equal the `Keys` frame plus `compose_565`
  pixel for pixel on every screen fixture. The single theoretical difference (a
  non-ground pixel that happens to equal the ground value takes the 11-bit lift)
  is visually identical; document it in the test if a fixture ever hits it.
  `invariants.rs` partial-equals-full keeps holding because every value is still a
  pure function of (x, y, what was painted).

Gain (device, no encoder): compose 28 ms -> ~7 ms of ground fill. Text, meter and
ink fills 5-10x cheaper (a text line 4 -> <1 ms). Expected: full frames 51-66 ->
~15-20 ms (~30-40 under LDAC); focus moves 22 -> ~6 ms; meter tick 14 -> ~3-4 ms.

### Step 3: hot kernels in SRAM, plus measuring the cache (bead C)

- Add a `core` cargo feature `sram-hot` (enabled only by `ui-ffi`) that puts
  `#[cfg_attr(feature = "sram-hot", link_section = ".time_critical.pl_ui")]` on the
  row kernels: ground/lift row fill, `blend565`, the glyph loop, the coverage
  table, `Damage::contains`. They must be `#[inline(never)]` at row/glyph
  granularity, or they inline back into flash callers. Budget about 8 KB. Check free
  SRAM in the map first: .bss+.data are ~376 KB, and C malloc use must be measured,
  not assumed. Fonts stay in flash (170 KB).
- Firmware: log RP2350 `XIP_CTR_HIT`/`XIP_CTR_ACC` deltas per rendered frame, so the
  cold-cache share is a measured number before and after. A/B under LDAC in one RF
  session.
- Gain: expected 10-30% of what remains under LDAC. **Ship only if the XIP counters
  show the misses.** If steps 1-2 already land frames under the blit time, close it
  as not needed.

## 3. Hacks this retires, and what not to do

- The "lifts are keys on 565 too, compose afterwards" choice (field-impl 4.3) made
  every AA pixel pay for a field sample. It was a parity convenience, not a need.
  Keys stay only where they are needed: the 666 strip path, which composes at blit
  time.
- Do not cache a whole composed ground frame (115 KB). It does not fit next to the
  framebuffer in SRAM, and in PSRAM its reads go through the shared XIP cache and
  evict exactly the code we are trying to keep hot.
- Do not fix this with `opt-level` or LTO tweaks. The 3x gains are algorithmic.

## 4. Open

- The 666 custom board still samples per AA pixel in `Keys` mode (no panel fitted
  yet). It benefits from steps 1 and 3 and from the kernel rewrite in `resolve666`.
  A blit-time text layer would be its own design if it ever matters.
- Backdrop build (`ArtField::build` + `thumbnail_of`) reads art from PSRAM byte by
  byte through the cached window, once per track. It is not measured; P2 should log
  it on a track change.

## 5. Step 3 measured (`pico-link-isko.26`, 2026-12-08): `sram-hot` not shipped

Pimoroni, f2bea43, temporary DWT/XIP-counter instrumentation, LDAC 990 unless said.

- **Core0 interrupt load is the LDAC factor.** An SRAM spin loop loses 50% of its
  time to interrupts while streaming (8% before the link is up). A full frame is
  ~32 ms before streaming and 60-80 ms under LDAC.
- **Own time of a full frame (before streaming):** ground fill 15 ms (~39
  cycles/px; section 2 assumed 7 ms), glyphs 9 ms, plan 3 ms, rail 2.4 ms, status
  bar 1.4 ms, rest widget painting. First house-field build adds ~11 ms once.
- **XIP misses:** ~11-12k per full frame from the render itself, ~110-130 cycles
  each, spread over one-shot code. The hot kernels barely miss. Under LDAC most
  counted misses are interrupt/core1 traffic (~500k/s).
- **A/B, kernels in SRAM** (`fill_run`, `lift_row565`, `blend565`, glyph loop,
  3 KB): before streaming 43.0 -> 43.8 ms; under LDAC full frames ~0-9% faster,
  forget card and focus move unchanged. Does not pay. Not shipped.
- **Found instead:** flash runs at 50 MHz (bootrom XIP setup, M0 CLKDIV 3).
  CLKDIV 2 gave ~20% on every frame type and cut interrupt load to ~42%.
  Follow-up: `pico-link-r1l6`.

## 6. Flash at 75 MHz (`pico-link-r1l6`, 2026-12-08): shipped

- **Parts.** Pimoroni Pico Plus 2 W: W25Q128JVPIQ (schematic; the board reads
  JEDEC `EF 40 18`). `pico_link_hw`: W25Q128JVSIQ (pico-link-hw BOM). Quad I/O
  is rated 133 MHz at 3.0-3.6 V, 104 MHz at 2.7-3.0 V.
- **How.** `PICO_EMBED_XIP_SETUP=1` with `firmware/src/boot2_pl_xip.S`
  (`-DPL_FLASH_FAST_XIP`, on by default for every board). The SDK keeps a copy in
  boot RAM and re-runs it after every erase/program, so nothing re-applies it by
  hand. M0 timing `0x60007203` -> `0x60007202`: only CLKDIV changes; read format,
  `RXDELAY` 2 and `MIN_DESELECT` 7 are the bootrom's. PSRAM (M1) is untouched.
  The bootrom (BOOTSEL, web updater) sets up flash itself.
- **Not the stock `boot2_w25q080`:** continuous read, a status register write,
  and `MIN_DESELECT` 0 (6.7 ns /CS high against 10 ns tSHSL1). Continuous read
  remains unmeasured.
- **Measured (Pimoroni, LDAC 990, render median):** full frame 77 -> 62 ms,
  focus move 33 -> 25 ms, 10-row meter band 12.4 -> 9.4 ms.
- **`pico_link_hw`: on (`pico-link-hv7l`, 2026-12-09).** Sacrificial board
  booted with it: flash-clk timing `0x60007202` live, PSRAM OK, a persisted
  settings write survived a reboot, ESP32 ROM proxy ident and guard passed
  under XIP. Caveats: the "reboot" was CDC BOOTSEL plus reflash, not a true
  power cycle; boot2 runs before the knob-to-BOOTSEL hook, so a bad boot2
  there cannot use it; continuous read stays unmeasured.
- **Knob-held safe mode (`pico-link-c56b`, 2026-12-09).** On `pico_link_hw` boot2
  releases IO_BANK0/PADS_BANK0 from reset, pulls GPIO28 (encoder switch) up,
  waits ~4k loop iterations and samples once; low = held = M0 timing with the
  bootrom's CLKDIV 3 (`0x60007203`) instead of 2, so the knob-to-BOOTSEL hook
  (`board_early_init.c`) still gets a safe flash. Repeats on every flash write
  (hardware_flash re-runs the copy). Boot2 is 96 of 252 bytes on that board;
  the Pimoroni image is byte-identical to before.
