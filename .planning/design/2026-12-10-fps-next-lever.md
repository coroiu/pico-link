# FPS next lever: wire gap, pipelining, clock decoupling, render

Ada, 2026-12-09. Beads `pico-link-2k07`, `pico-link-naq0`. Desk design, no code,
no hardware round. Intended as **section 14** of
`2026-12-10-compose-speed.md` (written as its own file because Ada does not
commit; fold it in or index it as is). Custom board, 320x240, 666 path, idle
(Bluetooth up, no stream) unless stated.

## 14.0 Answers

1. **The wire is 29.2 ms, not 24.6.** The SPI runs Motorola mode 0 with 8-bit
   frames; the PL022 inserts ~1.5 SCK between frames. Measured on three clocks.
   SPI mode 3 removes the gap: about -4.6 ms per full 666 frame for a
   three-line change. This is the cheapest lever and it was not on the list.
2. **The frame today is 48-55 ms, not 41-48.** Blit after B2' is 30-34 ms
   (captures), not compose + 1.1.
3. **Pipelining on one core is worth 0-3 ms.** Compose is CPU on core 0 and
   fills the whole blit. Overlap needs compose on core 1.
4. **A second framebuffer does not fit.** 51.8 KB of SRAM is free; a shadow is
   153.6 KB. Recommended instead: core 1 composes and sends rows of frame N
   *while core 0 is still rendering frame N*, behind a row watermark. No second
   buffer, no extra frame of input latency, no render-ahead baseline hazard.
   Est. full frame 48-55 -> 28-31 ms.
5. **clk_peri can be decoupled.** RP2350 has `CLK_PERI_DIV` (integer 1-4) and
   PLL_USB as a source. PLL_USB at 144 MHz gives SPI 72 MHz and exactly
   3.000 Mbaud at any clk_sys. But after pipelining the frame is wire-bound, so
   overclock buys 1-3 ms idle. Park it.
6. **Render:** per-slot culling already exists; the 68-row cost is not a missing
   cull. Cause still unknown; N1 stays the next step. After pipelining, render
   only matters for narrow frames and under LDAC.

## 14.1 Correction: measured blit and the inter-frame gap

Full-frame blit after B2' (`captures/pmnd-b2p-1.log`, `iu5o-clk250.log` on
`bd-pico-link-iu5o`), ms:

| Build | SCK | Compose | Blit | Gap-free wire (1,843,200 bits) | (Blit - first strip) / wire |
|---|---|---|---|---|---|
| 150 MHz, Home | 75 | 21.1 | 30.1 | 24.58 | compose-mixed |
| 150 MHz, Settings | 75 | 24.6 | 32.6 | 24.58 | compose-mixed |
| 150 MHz, Headphones | 75 | 25.1 | 34.0 | 24.58 | compose-mixed |
| 200 MHz, Home | 50 | 16.1 | 44.5 | 36.86 | 1.193 |
| 250 MHz, Home | 62.5 | 12.9 | 35.6 | 29.49 | 1.193 |
| 565 path, 16-bit frames (sec 4) | 75 | - | 18.0 | 16.38 | 1.099 |

At 200 and 250 compose is far below the wire, so blit is the wire: 1.193x the
bit count, the same ratio on both. 1.193 = (8 + 1.54) / 8. The 16-bit path gives
(16 + 1.58) / 16. Three independent points agree on ~1.5 SCK of dead time per
SPI frame. That is PL022 behaviour for SPO=0, SPH=0: SSPFSSOUT is pulsed high
between back-to-back words (`st7789.c:162`, `:348`, `:376` all set
`SPI_CPOL_0, SPI_CPHA_0`). With SPH=1 consecutive frames are sent without a
gap. **Inferred from timing, not read from a scope.**

Consequences:

- 666 wire at 75 MHz is **29.2 ms**; in mode 3 it would be 24.6. 565 wire is
  17.9 -> 16.4.
- "Blit = compose + 1.1" held only while compose (31-35 ms) exceeded 29.2.
  After B2' the frame is wire-bound at 29.2, plus 1-5 ms of per-strip
  imbalance (blit = sum over strips of max(compose_k, wire_k), and heavy strips
  do not average against light ones).
- Section 12's "blit 33 at 150" and the B2' ledger are consistent with this;
  the 24.6 figure in sections 0, 4 and 10 is the gap-free number.

## 14.2 Lever W1: SPI mode 3

Change the three `spi_set_format` calls to `SPI_CPOL_1, SPI_CPHA_1`. The ST7789
samples SDA on the rising edge of SCL in both modes; mode 3 is in common use
with this controller. SCK then idles high: the format must be set before the
first CS-low, which `st7789_init` already does.

| | Now | Mode 3 (est.) |
|---|---|---|
| 666 full-frame wire | 29.2 | 24.6 |
| 666 full blit, Home / Settings / Headphones | 30.1 / 32.6 / 34.0 | ~26 / ~28 / ~29 |
| 565 full blit (Pimoroni too) | 18.0 | ~16.5 |
| 68-row 666 wire | 8.3 | 7.0 |

Cheap and right: no architecture, both boards, reversible. Risk: a panel that
dislikes mode 3. The Pimoroni has a panel now, so pixel-correctness is provable
today on the 565 path; the custom panel is unfitted and stays unverified like
everything else about it. Timing is provable on the sacrificial board.

## 14.3 Pipelining

### What happens today (read)

- `main.c:1077-1130`: `pl_ui_render_ex`, then `ui_blit_band` per rect, in line.
  The superloop blocks for the whole blit.
- `st7789_blit_rows666` (`st7789.c:396`): two 8-row ping-pong strips
  (`s_strip666`, 2 x 7,680 B, SRAM). Core 0 composes strip k+1 while DMA sends
  strip k, then waits. Composed rows never exist as a frame.
- `pico-link-3uq` (blit_start / blit_wait) is unmerged and from September, for
  the 565 path. Nothing uses it. It does not apply to the 666 path, where the
  CPU is the producer.
- Compose is already a pure function: `Compositor { backdrop, art, resolve }
  .compose_rows666(fb, width, y0, rows, out)` (`backdrop_state.rs:192-203`).
  The FFI entry takes `*const PlUi` only to find those three things.
- Core 1 runs the encoder thread loop (`a2dp.c:2694`), parked in WFE when not
  streaming, 30-35% busy at LDAC 990 (core-placement sec 1).

### Why one core cannot pipeline

Core 0 must spend render + compose per frame: 36-47 ms. The blit already
overlaps compose with the wire. Starting render N+1 during blit N gains only
the wire time compose does not fill: 0-3 ms after mode 3. Section 4's verdict
stands, more strongly.

### Memory (measured from `bd-pico-link-92pw/firmware/build-hwon/pico_link.elf`)

`__bss_end__` 0x2007358C, main RAM ends 0x20080000: **51,828 B free**.
`s_ui_heap` is 235,008 B (153,600 framebuffer + 81,408 other).

| Snapshot option | Cost | Verdict |
|---|---|---|
| Second framebuffer in SRAM | 153,600 B; 102 KB short | Does not fit |
| Shadow in PSRAM | write 28.4 MB/s = 5.4 ms on core 0 per full frame, read 23.8 MB/s = 6.5 ms on core 1 (iface7 results T3), on the QMI bus flash code fetches share | Costs back a third of the gain |
| Run-compressed shadow in the free 50 KB | fits ~33% non-bare pixels, needs an overflow fallback | Over-engineered |
| **No snapshot: release rows during render** | 0 B | **Recommended** |

### Recommended shape: core 1 chases the render

- Core 0 renders frame N as now. As rows become final it advances a watermark
  (one atomic u16).
- Core 1 composes 8-row strips below the watermark and kicks the DMA for each.
  It waits when it catches up (SCK pauses are already harmless).
- Core 0 finishes render, then waits for core 1 to finish the frame before the
  next `pl_ui_tick` / render. Rust still never writes rows that DMA or compose
  reads.

Frame time = max(render, t0 + max(compose on core 1, wire)) + ~1 ms, where t0
is when the first rows are released (bar + rail, 2-3 ms).

| Scene | Render | Today (measured) | Mode 3 (est.) | Mode 3 + chase (est.) |
|---|---|---|---|---|
| Home | 17.8 | 47.9 | ~44 | 28-31 |
| menu | 14.9 | ~48 | ~43 | 28-31 |
| Settings | 22.3 | 54.9 | ~50 | 28-31 |
| Headphones | 14.8 | 48.8 | ~44 | 28-31 |
| Focus move, 68 rows | 10.7-11.5 | ~20 | ~19 | ~12 (render-bound) |

Floor: 24.6 ms wire = 40.7 fps for a full 666 frame. Nothing on the CPU side
passes it. The 28-31 range assumes <= 15% cross-core contention; that is an
assumption (core 1 cost core 0 1.61x when libldac ran from flash, `7s1`).

Against a double buffer this has: no memory cost, no +1 frame input latency,
and **no baseline hazard**: nothing is rendered ahead, every rendered frame is
shown, so `paint_cache` advances exactly as today. Tearing is unchanged (rows
still arrive top to bottom at wire speed; the panel has no TE pin in use).

### What it costs (the seams)

1. **Compose leaves `PlUi`.** New FFI pair: `pl_ui_compose_frame(ui, *mut
   PlComposeFrame)` on core 0 fills a POD (framebuffer pointer and stride,
   ground parameters by value, art rect and pixel pointer);
   `pl_compose_rows666(*const PlComposeFrame, y, rows, out, cap)` is a free
   function that touches nothing else. Core 1 never sees `PlUi`, the allocator
   or `App`. This is the only Rust entered from core 1, and it is `no_alloc`.
   It narrows the 2026-09-02 objection rather than overturning it: render
   stays on core 0.
2. **Row finality contract (Fern).** Today: clear bands, title, widgets in
   order, rail last (`screen.rs:536-556`). The rail spans all rows, so nothing
   is final until the end. Needed: rail before widgets; `Canvas` release after
   each widget; `list.rs:661` and `menu.rs:480` release after each slot (a
   menu is one 216-row widget, so without this there is no gain on list
   screens). Screens that draw late over earlier rows (album views with the
   toast last) release nothing early and behave exactly as today.
3. **Core 1 is shared with the encoder, cooperatively.** In the RUNNING loop:
   encode if a block is due, else compose one strip (0.7-0.85 ms). Encode
   jitter <= one strip against a 170 ms ring. No scheduler, no IRQ-level
   encoder. At LDAC 990 core 1 gives compose ~65%: 33-38 ms, so the streaming
   frame is compose-bound, not wire-bound.
4. **Core 1 rules stay:** no `pl_log`, no `pl_wdt_mark`, no flash. Stats come
   back in the job struct. Core 0 sets the window and RAMWR; core 1 only feeds
   data strips. During a flash lockout core 1 parks and the wire pauses.
5. **Compose kernels in SRAM** (`.time_critical`), as libldac had to be.

### Proof obligations

- Host: for every scripted scene and step in `app/invariants.rs`, rows composed
  at each release point equal the rows composed after render completes.
- Device, debug builds: hash each strip's source rows when sent and again after
  render; a mismatch counter that must read 0 and a sent-strip counter that
  must not.
- Existing oracle, goldens and adversarial sweep run through the new free
  function unchanged.

### Risks

- A row released early and drawn later is a glitch that persists until those
  rows are next damaged. The two checks above exist for this.
- Contention may eat the gain. P1 below measures it before the render layer is
  touched.
- Under LDAC the encoder's `enc_max_us` / dwell bounds must hold; needs the
  antenna board.

## 14.4 Clock decoupling (2k07)

Read from pico-sdk 2.1.1 `rp2350/hardware_regs/.../clocks.h` and
`runtime_init_clocks.c`:

- `CLK_PERI_CTRL_AUXSRC`: clk_sys, pll_sys, pll_usb, rosc, xosc, gpin0, gpin1.
- `CLK_PERI_DIV_INT` exists on RP2350: 2 bits, 1-3 and 0 = 4. Integer only.
- `CLK_USB_DIV_INT` and `CLK_ADC_DIV_INT`: 4 bits. `CLK_SYS_DIV`: 16.16.
- SPI: SCK = clk_peri / (even prescale x postdiv), so SCK <= clk_peri / 2
  (`hardware_spi/spi.c:53`).
- The SDK sets clk_peri = clk_sys undivided (`runtime_init_clocks.c:140`).

| Plan | clk_sys | clk_peri | SPI | UART1 3 Mbaud | Verdict |
|---|---|---|---|---|---|
| **A: PLL_USB 144 MHz** (VCO 1440, /5 /2); clk_usb and clk_adc = /3 = 48; clk_peri = pll_usb | any (200, 250) | 144 | **72 MHz** | 144 / 48 = 3.000 exact | Recommended if ever needed. Peripherals no longer move with clk_sys. |
| B: PLL_SYS out 450 (VCO 1350 /3), clk_sys /2, clk_peri /3 | 225 | 150 | 75 exact | exact | Unverified: 450 MHz into the clock dividers is outside anything specified |
| C: PLL_SYS out 600, clk_sys /3, clk_peri /4 | 200 | 150 | 75 exact | exact | Same, worse |
| D: PLL_SYS 300, clk_sys fractional /1.5 | "200" | 150 | 75 | exact | **Reject**: a fractional divider's shortest cycle is the 300 MHz period |
| E: today's knob | 200 / 250 | = clk_sys | 50 / 62.5 | -0.12% / +0.10% | Net loss (sec 12) |

Plan A notes: the SDK's init must be followed by our own retune before
`tusb_init` (stop clk_usb, clk_adc, clk_peri; `pll_init(pll_usb, 1, 1440 MHz,
5, 2)`; reconfigure with `clock_configure_int_divider`). No PIO program exists
in the firmware. ADC stays at 48 MHz. Backlight PWM, PSRAM and flash dividers
already follow `clock_get_hz(clk_sys)`. The Pimoroni's CYW43 gSPI is PIO and
clk_sys-timed: plan A is a custom-board knob only. PL022 wants SSPCLK <= PCLK;
144 <= 200 holds (check the datasheet wording before building).

**Is it worth it after pipelining? No.** Then frame = max(render, compose,
wire) and the wire (24.6 at 75, 25.6 at 72) is the largest term at idle on
every scene. Overclock would only shorten terms that are already hidden: 1-3 ms
idle. It pays under LDAC, where render and core-1 compose exceed the wire, and
on narrow frames. Reopen only if B5 / `s4n8` shows the streaming frame more
than 30% above the wire after pipelining; the margin study (boards, heat,
voltage) is the real cost and is still unpaid.

## 14.5 Render (15-22 ms)

- Desk finding: the suspected missing cull is not it. `menu.rs:480` and
  `list.rs:661` already skip slots outside the band; `screen.rs:550` skips
  widgets. What still runs on every band is the rail (`screen.rs:553`) and
  everything inside the damaged slots.
- 68 rows cost 10.7-11.5 ms = ~74 cycles per damaged pixel, against ~29 for a
  whole frame. So the cost is concentrated in what a focus move redraws (the
  focused tile's blended fill, its text, the rail), not spread by rows.
  **Hypothesis only.** N1 (`rkjz`) must name it; do not design N2 before.
- After mode 3 + chase, full frames are wire-bound and render is hidden at
  idle. Render then matters for focus moves (render-bound at ~12 ms; N2's
  <= 6 ms target would make them ~8 ms) and under LDAC.

## 14.6 Ranked ladder

Each step: Ruby builds, Tess measures (section 5 protocol), <= 3 device rounds,
stop and record if the acceptance fails.

| # | Bead | Work | Acceptance | Stop |
|---|---|---|---|---|
| 1 | new F1 | SPI mode 3 | Sacrificial board: Home blit <= 27.5 ms (from 30.1), 565 full blit <= 16.8. Pimoroni panel: image correct at zoom by webcam, 10 min no artefacts | Blit drops < 3 ms: revert, the gap reading is wrong. 2 rounds |
| 2 | `rkjz` N1 | Census, per-region render time | As section 6 | 1 round |
| 3 | `naq0` P1 (reopen) | Compose seam (`PlComposeFrame` + free function), kernels in SRAM, core 1 composes and feeds DMA while core 0 **waits**. No render-layer change | Pixel-identical through oracle and goldens. Idle blit within +1.5 ms of step 1 (this is the contention measurement). Under LDAC (antenna board, Andreas): encoder bounds unchanged | Contention > 15% after one tuning round: stop, pipelining is dead, record |
| 4 | new F2 | Fern designs row finality (rail first, `Canvas` release, list/menu per slot, late-draw screens opt out) | Design doc + host test spec | - |
| 5 | new F3 | Build F2 at screen level, core 0 renders while core 1 chases | Home and Settings <= 33 ms full frame; mismatch counter 0 with sent-strip counter > 0 | Frame > 38 ms: stop and report where the time went |
| 6 | new F4 | Per-slot release in list and menu | menu and Headphones <= 33 ms | Same |
| 7 | N2 | Only if N1 names a cause | Focus-move render <= 6 ms | As section 6 |
| - | `2k07` | Answered here (plan A). Park with the reopen trigger in 14.4 | | |
| - | `92pw` B1 | Not merged; below the wire | | |
| - | `3uq` | Superseded for the 666 path by step 3 (core 0 is free during the blit) | | |

Quick path against sustainable path for pipelining: the quick path is step 3's
core-1 compose with a PSRAM shadow (no render-layer contract, about two beads,
est. 32-36 ms, and a permanent 12 ms of PSRAM traffic per frame on the bus the
flash shares). The sustainable path is the release contract (two more beads and
a Fern design, est. 28-31 ms, zero memory). Step 3 is common to both, so the
choice can wait for its contention number.

## 14.7 Not verified

- The gap is inferred from blit timing on three clock settings; no scope.
- Mode 3 on either panel.
- Cross-core contention of compose on core 1 (assumed <= 15%).
- Core 0 interrupt share on the custom board under LDAC (`s4n8`).
- Whether widgets draw only inside their own area (the release contract needs
  it enforced by a per-widget clip, not assumed).
- PL022 SSPCLK <= PCLK wording; PLL output above 300 MHz (plans B, C).
