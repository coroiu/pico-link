# PSRAM bring-up and art allocator

Bead `pico-link-24wp.2` (epic `pico-link-24wp`, milestone G). Author: Ada. Status:
design, awaiting Andreas's review; Ruby implements, Tess proves.
Consumer: album art in the now-playing view,
`.planning/design/2026-12-06-now-playing-ui.md` section 3.2 (271 KB for Cover
on 240x240, 361 KB for Cover on 320x240, double-buffered, plus a band cache).

## 1. What was verified (not recalled)

| Fact | Source |
|---|---|
| pico-sdk 2.1.1 ships **no PSRAM init**: no `pico_psram`, no `PICO_USE_PSRAM`, no setup function. Only register headers, the board's CS pin, and PSRAM-aware code in `hardware_flash` and `hardware_xip_cache`. | grep of `~/.pico-sdk/sdk/2.1.1/src` |
| Pimoroni board header gives `PIMORONI_PICO_PLUS2_W_PSRAM_CS_PIN 47`, flash `PICO_FLASH_SPI_CLKDIV 2` (75 MHz at 150 MHz). | `boards/pimoroni_pico_plus2_w_rp2350.h:25,75` |
| `flash_range_erase/program` call `xip_cache_clean_all()` first and save/restore QMI M1 `timing/rcmd/rfmt` around the ROM's `flash_exit_xip()`, when FLASH_DEVINFO says CS1 has no device ("case 1"). With CS1 declared in DEVINFO ("case 2") the ROM sends an XIP-exit sequence to CS1 and the SDK only restores `wfmt/wcmd`. | `hardware_flash/flash.c:83-107,127,163` |
| Address map: cached XIP `0x10000000`, uncached no-allocate alias `0x14000000`. CS1 (M1) is the second 16 MB of each: **cached `0x11000000`, uncached `0x15000000`**. | `regs/addressmap.h:24-29`, `test_memory.c:23` |
| `XIP_CTRL_WRITABLE_M1` must be set or writes to the M1 window fault. | `regs/xip.h:23-52` |
| **The custom board has PSRAM:** U103, AP Memory **APS6404L-3SQR-ZR**, 8 MB QSPI, on QMI CS1 = **GPIO47**, 100k pull-up R105 (the `pilink-6b0` boot-strap risk). Same part family and CS pin as the Pimoroni. | pico-link-hw `hardware/BOM.md:149`, `firmware/src/board_pins.h:43` |
| pico-link-hw's test firmware already contains a complete APS6404L init (`psram_setup`, `psram_timing`, `test_memory.c:148-235`): reset, ID, enter QPI (0x35), M1 read 0xEB quad / 6 dummy clocks, write 0x38 quad, 75 MHz, COOLDOWN 1, PAGEBREAK 1024, MAX_SELECT 8 us, MIN_DESELECT 50 ns. Its README says **none of it is verified on hardware yet** (`firmware/README.md:227-232`). | pico-link-hw |
| This firmware never changes `clk_sys` after `runtime_init` (no `set_sys_clock*` in `firmware/src`). | grep |
| Audio rules already settled: PCM ring stays in SRAM, no PSRAM from IRQ context (`.planning/design/2026-08-29-a2dp-source-pipeline.md` sec 3.4, `pcm_ring.h:30`); libldac and the DSP kernel run from SRAM to keep core1 off the shared 16 KB XIP cache (`firmware/CMakeLists.txt:263-302`, `cmake/check_*_not_in_flash.cmake`). | repo |
| Flash writes go through `flash_safe_execute` with core1 locked out (`flash_lockout.c`). | repo |

## 2. Decisions

### D1. Both boards get PSRAM art. No SRAM fallback.

Both boards carry the same APS6404L on CS1/GPIO47, so one init path serves both,
compiled for both. If PSRAM fails to come up on either board, **art is disabled
on that unit** (section 7); there is no SRAM fallback. SRAM cannot hold it: the
320x240 framebuffer (153.6 KB) plus the Rust heap (192 KB, `ui-ffi/src/lib.rs:157`)
already take 345 KB of 520 KB before BTstack, TinyUSB, cyw43, the PCM ring and
the stacks. A single 320x240 art buffer (153.6 KB) does not fit, and squeezing
in a degraded art mode for SRAM would be special-case code for a failure case.
*(Andreas: decision A below.)*

### D2. Use the APS6404L sequence from pico-link-hw, in C, owned by the firmware

New `firmware/src/psram.c` / `psram.h`. It is a port of `test_memory.c:148-235`
(our own sibling repo, so licence is not a concern), not a copy of
USBPods/CircuitPython code. Sequence, all with IRQs disabled and every function
`__no_inline_not_in_flash_func` (QMI direct mode turns off XIP, so code running
from flash would fetch garbage):

1. `gpio_set_function(47, GPIO_FUNC_XIP_CS1)`. On the custom board this takes
   over from `board_early_init.c`'s SIO-high; QMI drives CS1 high when idle.
2. Direct mode on, CLKDIV 30 (slow serial for commands).
3. Send QPI-mode exit (0xF5 on four lines). The chip is not reset by a
   soft reset or reflash of the RP2350 and may still be in QPI from the last boot.
4. Reset-enable 0x66, reset 0x99, then read ID 0x9F (3 address bytes + MF ID,
   KGD, EID).
5. **Gate:** MF ID `0x0D` and KGD `0x5D`, or stop here (section 7).
6. Enter QPI 0x35. Direct mode off (restore saved `direct_csr`).
7. M1 timing at the final `clk_sys` (150 MHz): CLKDIV 2 (75 MHz, same as
   flash, inside the part's limits, and the clock the hw test was written for),
   RXDELAY 2, COOLDOWN 1, PAGEBREAK 1024 (the APS6404L's 1 KB page: a burst
   must not cross it), MAX_SELECT = 8 us in units of 64 sysclks (the part's
   tCEM refresh limit: CS may not stay low longer), MIN_DESELECT 50 ns minus half
   a clock. Keep the formula from `psram_timing()`, computed from
   `clock_get_hz(clk_sys)`, not hard-coded, so a future clock change cannot
   silently break it.
8. M1 rfmt/rcmd = quad 0xEB, 6 dummy clocks; wfmt/wcmd = quad 0x38.
9. Set `XIP_CTRL_WRITABLE_M1`.
10. Smoke test (section 7).

Do not raise the clock above 75 MHz in this bead. A faster PSRAM clock is the only
lever that would need a different flash/PSRAM divider, and nothing in the art
budget needs it.

### D3. Where in boot: early in `main()`, before `tusb_init`

Right after `pl_log_ring_init()` (`main.c:122`), before `tusb_init()`
(`main.c:150`), cyw43, BTstack's flash bank, and `pl_a2dp_launch_core1()`
(`main.c:528`). This is the last point where nothing else is running: core1 is
not launched, no USB or radio IRQs, no flash writes. The result is stored in a
struct and logged with `pl_log` once the console is up.

A runtime-init hook (like `board_early_init.c` at slot 00360) is rejected: that slot
runs before `PICO_RUNTIME_INIT_CLOCKS` (00500), so the timing would be computed
for the wrong clock. Moving to a later slot would only gain an invisible failure.

### D4. FLASH_DEVINFO keeps CS1 = NONE

Do not declare the PSRAM in FLASH_DEVINFO. With CS1 = NONE the SDK restores our
M1 registers after every flash write, and the ROM never sends a flash XIP-exit
to the PSRAM, so the PSRAM stays in QPI. Declaring it (case 2) would return the
chip to serial mode behind our 0xEB/0x38 quad config. A flash write must leave
PSRAM working; test T2c covers this.

### D5. One alias: uncached `0x15000000`. The cached alias is never exposed.

All PSRAM reads and writes go through the uncached, no-allocate window
`0x15000000..0x15800000`. `psram.h` exposes only pointers in that window.
Nothing in the firmware uses `0x11000000`.

Why:
- **The XIP cache is 16 KB, shared by both cores and by flash.** A 153.6 KB art
  read through the cached alias evicts every flash line in it, so core0's BTstack,
  TinyUSB and UI code, and whatever core1 still fetches from flash, run cold
  afterwards. That is the same class of failure as the XIP contention that made
  libldac move to SRAM (`CMakeLists.txt:263-277`). Art is touched once per event
  and streamed sequentially, so the cache would gain nothing anyway.
- **Coherence becomes a non-issue.** With no cached writes there are never dirty
  PSRAM lines. Mixing aliases is the only way to get stale reads, and it is
  ruled out by construction.
- Uncached sequential accesses still run as bursts: COOLDOWN keeps CS1 asserted
  between sequential accesses (up to MAX_SELECT), so there is no command and
  address per word. T3 measures this rather than assuming it.

If T3 shows the cached alias is much faster *and* T4 shows no audio cost, revisit
with numbers. Until then: uncached.

### D6. Allocator: static region table, no heap, no Rust global allocator in PSRAM

8 MB against a 361 KB need. A heap would be complexity serving nothing, and
fragmentation would be one more invisible failure. `psram.h` defines a
compile-time region table with fixed offsets:

| Region | Offset | Size | Use |
|---|---|---|---|
| `PL_PSRAM_ART0` | 0x000000 | 153,600 (0x25800) | art buffer A |
| `PL_PSRAM_ART1` | 0x025800 | 153,600 | art buffer B |
| `PL_PSRAM_BAND` | 0x04B000 | 53,760 (0xD200) | darkened-band cache (84 rows x 320 x 2) |
| free | 0x058200 | ~7.65 MB | unallocated (DSP HRIRs, see `2026-09-25-dsp-effects-stage.md:257`, or a second framebuffer, ADR 2026-09-02 A4) |

- Each region is sized for the **largest** style/face (Cover 320x240) and reused
  by every style. This replaces the now-playing doc's "only the active style's
  buffers exist": with fixed regions the question does not arise, and nothing
  allocates on a VIEW STYLE change.
- `_Static_assert`s check that no regions overlap, all fit in 8 MB, and every
  offset is 1 KB aligned (the page size, so a row-band copy never starts
  mid-page). A new consumer adds a named row; it does not get a malloc.
- **Rust's global allocator stays in SRAM.** The heap holds the DMA-blitted
  framebuffer and short-lived widget allocations. Moving it would change the
  blit's DMA source timing (ADR 2026-09-02 A4) and add PSRAM latency to every
  allocation, all to free memory nobody is short of.

### D7. Ownership across the FFI seam (for Fern to confirm)

- **C owns** PSRAM init, the region table, the receive buffer and the
  front/back flip. The art transport (helper to device over USB) writes into the
  back buffer **from the core0 superloop, never from a USB or audio IRQ**: endpoint
  data is staged in SRAM by TinyUSB and copied to PSRAM in thread context. The
  flip (swap front/back index, bump art generation) happens only between
  `pl_ui_tick` calls, so the front buffer never changes while Rust reads it.
- **Rust sees** a borrowed `&[u16]` (w, h, generation), handed over the existing
  event/FFI surface. `core/` never sees an address, a region or the word
  "PSRAM". The emulator backs the same view with a `Vec<u16>`. This keeps the
  `core`/platform seam clean and lets the art views be built and tested headless
  before the hardware is up.
- A Rust slice over the uncached window is ordinary Normal memory to the core;
  no volatile access is needed for reads of a buffer that C has finished
  writing and flipped.
- Rust's `copy_from_slice` lowers to whatever `memcpy` the final link resolves
  (pico-sdk may wrap it). T3 times **that** symbol, not a hand-written loop.

## 3. Contention: XIP, both cores, DMA, the audio path

There is one QMI. Every cache miss on flash (CS0) and every PSRAM access (CS1)
goes through it one transfer at a time. The risks, ranked:

1. **Core0 flash misses wait behind a PSRAM burst.** A non-sequential request
   ends the burst, so the expected cost is about one PSRAM transfer per miss
   (well under 1 us), bounded above by MAX_SELECT (8 us). Unmeasured; T4.
2. **Core1 encoder.** libldac and the DSP kernel are in SRAM (build-checked),
   and the PCM ring is SRAM, so core1's hot loop should not touch the QMI at
   all. Core1 code still in flash (a2dp core1 loop glue, SBC) can miss, and is
   exposed to (1). The encoder already runs close to its budget, so this is the
   number to watch. T4.
3. **USB ISO re-arm (1 ms deadline).** Runs from the 1 ms timer into a user IRQ
   (`pico-link-tfj`), so it preempts a core0 art copy. Its flash-resident code
   is exposed to (1). Baseline worst interval ~1.03 ms against a 2 ms bar. T4.
4. **DMA.** The display blit (SRAM to SPI1) and cyw43's PIO/DMA never touch the
   QMI and are unaffected. A DMA copy out of PSRAM (option in T3) sits on the QMI
   exactly like a CPU copy. **No DMA or core may touch PSRAM during a flash
   write**: QMI is in direct mode and an M1 access would read garbage or stall.
   This holds by construction because art copies and flash writes both run
   synchronously in the core0 superloop and core1 never touches PSRAM. Keep it
   that way: **any PSRAM access from core1 or from IRQ context is out of scope
   and needs a new design.**
5. **Superloop latency.** A whole-image copy (estimated 4-10 ms) is the same order
   as a Home full repaint today, and the now-playing design already counts it in
   its 17-29 ms art-event repaint. It happens only on an art event (track change,
   art arrival, pause dim, view entry), never per frame; the per-second update
   reads 11 KB from the band cache. Accepted. If T3 comes in under 10 MB/s,
   split the copy into row bands across superloop passes before touching
   anything else.

## 4. Implementation tasks (Ruby, then Tess)

1. `firmware/src/psram.c/.h`: init (D2), result struct (`ok`, ID bytes, MHz,
   timing word, smoke-test result), region table and accessors (D6),
   `pl_psram_ok()`. All QMI-touching functions in SRAM. -> Ruby
2. Call it from `main.c` at D3; one `pl_log` line with the result, for example
   `psram: OK id 0D 5D xx 8MB 75MHz timing=0x... smoke=pass` or
   `psram: DISABLED (<reason>)`. -> Ruby
3. Build check `cmake/check_psram_not_in_flash.cmake`, modelled on
   `check_ldac_not_in_flash.cmake`: every symbol from `psram.c.o` that touches
   direct mode must resolve outside `0x10000000-0x13FFFFFF`. -> Ruby
4. Debug-remote commands (`PL_DEBUG_REMOTE=ON` only) for T2-T4: `psram test`,
   `psram bench`, `psram stress <period_ms> <seconds>`. Not in release builds. -> Ruby
5. Bring-up runs T1-T5 on the Pimoroni, then on the custom board. -> Tess
   (one agent on the board at a time)
6. Art transport and the Rust art view are **not** in this bead (`24wp.5` and
   its siblings); they consume `pl_psram_ok()` and the regions.

## 5. Bring-up test plan (hardware; pass criteria are hard)

Timing uses `time_us_64()` for durations of 1 ms and up, and the DWT cycle
counter for anything shorter. Every number is reported as min/median/max over
at least 10 runs. Read the panic record before any reflash. Run each test
on the Pimoroni first, then the custom board.

| # | Test | Method | Pass |
|---|---|---|---|
| T0 | Build | Firmware builds for both `PICO_BOARD`s; T4.3 check passes; `arm-none-eabi-size` SRAM delta under 4 KB | All three |
| T1 | Init and ID | Cold power-on boot, 3 times, plus 3 soft resets (watchdog reboot, BOOTSEL return) to exercise the "chip still in QPI" path | Log shows `OK`, MF `0x0D`, KGD `0x5D`, 6/6 boots |
| T2a | Integrity, full 8 MB | Port `psram_pass` (address-hash pattern and its inverse) on the uncached window, 3 passes | 0 mismatches |
| T2b | Address lines | Walking-ones offsets 4, 8, ... 4 MB: write unique word, read all back | 0 aliases |
| T2c | **Survives a flash write** | Fill ART0 with the pattern, trigger a real persistence write (e.g. change a setting, so `flash_safe_execute` runs), read ART0 back, then write and read a fresh pattern | Both intact; proves the D4 restore path |
| T3 | Throughput | 153,600 B per op: (a) `memcpy` uncached PSRAM to SRAM, using the symbol Rust links; (b) the same through the cached alias after `xip_cache_invalidate_all` (**bench only**, D5); (c) DMA uncached to SRAM, 32-bit, synchronous; (d) `memcpy` SRAM to uncached PSRAM; (e) the XIP stream FIFO (`XIP_STREAM_ADDR/CTR`, DMA from the FIFO) **if** it accepts M1 addresses (record "unsupported" if not; do not assume either way) | Best read path **>= 15 MB/s** (320x240 copy <= 10.2 ms); write **>= 10 MB/s**. Record all paths; the art code uses the fastest path that passes T4 |
| T4 | Audio under PSRAM load | Streaming LDAC to the test headphones (core1 encoder, the default), A/B in the same RF environment: arm A PSRAM initialised and idle, arm B `psram stress 100 300` (a 153.6 KB read and an 11 KB write every 100 ms, about 100x the real art rate), 5 min per arm | B vs A: USB pump worst interval < 2 ms; core1 encode time p99 within +5%; no new PCM ring underruns or overflows, A2DP drops, or fault-strip entries. Counters must be non-zero where they count work (packets sent): **a zero is "did not run", not a pass**. Andreas's ear: no crackle in B |
| T5 | Failure path | Build with `PL_PSRAM_FORCE_FAIL=1` (pretends the ID check failed) | Boot completes; log shows `DISABLED`; Home, Bluetooth, audio and settings all normal; the now-playing view shows the no-art layout; no PSRAM address dereferenced (fault handler silent) |

T4 is the one ~10-minute measurement round; T1-T3 and T5 take seconds to a
minute each.

## 6. Risks

- **Custom board `pilink-6b0`:** the 100k CS pull-up may let the PSRAM disturb
  boot-time flash reads. The board already boots, so boot is fine in practice,
  but the PSRAM itself is untested on that PCB (its README: "not verified on
  hardware"). T1/T2 are the first real test. A failure there disables art
  (D1/section 7) and goes back to pico-link-hw as a hardware bead, not a
  firmware workaround.
- **Uncached burst speed** is the one load-bearing unknown (D5). If (a) < 15 MB/s
  and (b) is much faster, there is a real trade: cache pollution vs copy time.
  Do not decide it without T4 data for both.
- **Clock changes:** the timing is computed at init. If `clk_sys` ever changes
  at runtime, init must re-run. Put an assert in the clock-change path if one is
  ever added.
- **Scope creep:** the free 7.6 MB will attract "just put X in PSRAM". The audio
  path rule (sec 3.4 of the A2DP design) and point 4 of section 3 stand. Any new
  consumer gets a region row and its own contention check.

## 7. Failure behaviour

If any step fails (QMI timeout, wrong ID, smoke test mismatch):

- Put GPIO47 back to SIO output high (the safe state from
  `board_early_init.c`, now on both boards), leave M1 unconfigured and
  `WRITABLE_M1` clear. Any stray access then faults loudly instead of
  corrupting quietly.
- `pl_psram_ok()` returns false. Every region accessor returns NULL, and the art
  module treats NULL as "no art capability".
- The art feature degrades to what the now-playing design already defines for
  "helper cannot supply art": the handshake advertises **no art size**, so the
  helper sends none, and the views use the no-art layouts (section 2.4 / 2.5
  no-art). No new UI state is invented.
- Log line plus a line in Diagnostics/About (`PSRAM: not detected`). **Not** a
  fault-strip entry: art is cosmetic, and the fault strip is for things that
  affect the audio. *(decision B)*
- Nothing else changes: audio, Bluetooth, USB, UI and persistence do not depend
  on PSRAM, and must not start to.

Smoke test at boot (cheap, catches wiring): write and read a pattern over the
first and last 4 KB of the 8 MB, plus walking-ones at the power-of-two offsets.
That is well under 1 ms. The full 8 MB test is debug-only (T2a).

## 8. Decisions for Andreas

- **A. No SRAM fallback:** if PSRAM is absent or broken on a unit, art is
  disabled there and everything else works. Recommended (SRAM cannot fit even
  one 320x240 buffer next to today's framebuffer and heap).
- **B. Where a PSRAM failure shows:** recommended Diagnostics/About only, not
  the fault strip.
- Everything else (uncached-only alias, static regions, boot placement, 75 MHz)
  is decided here, and reversible with T3/T4 numbers.
