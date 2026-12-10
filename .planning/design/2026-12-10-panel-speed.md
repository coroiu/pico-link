# Panel speed experiments on the custom board (bead pico-link-vxci, Ruby, 2026-12-10)

Board: pico_link_hw with 320x240 ST7789V on USB (serial B8E03B8A7EE0B2E1), webcam aimed at it, main fad3464f
(SPI mode 3 default ON). Builds: Release + PL_DEBUG_REMOTE=ON. Captures (panel crops, jpg, 520x400 of the 1080p still):
`tools/compose-bench/device/captures/vxci/`. Instrument: `rb:` via panel_proof.py / analyze.py. Goal: write time
< scan period (~16.7 ms at 60 Hz); TE not routed so no vsync. The webcam sees the panel at ~160 px and has a
screen-protector streak pattern; single-pixel and 1-bit colour errors are below its resolution. Webcam white balance
drifted during the session (control reflash of baseline went from grey to blue), so colour tint is not comparable
across sessions, only within a session.

## Step 1: 565 vs 666 (PL_DEBUG_FORCE_565) - device rounds 2 (+1 art retry)

| | 666 mode 3 (main) | 565 mode 3 | 666 mode 0 |
|---|---|---|---|
| blit home / menu / settings / headphones, ms median | 26.14 / 29.57 / 28.95 / 30.65 | 16.48 constant (71 frames, 16.475..16.518) | 30.13 / 33.42 / 32.79 / 34.22 |
| compose | 21.8 / 24.9 / 25.3 / 25.8 | (rb c666=0, compose is inside render) render 23.4 | same as 666 |

- 565 blit is 10-14 ms shorter than 666 but still 16.48 ms, i.e. ~equal to the 60 Hz period, not below it. Render grows to ~23.4 ms
  (565 path composes in the render) so no frame-rate win without more work.
- Visual: Home/menu/Settings/Headphones identical at webcam resolution between 666 and 565 (compare images `s1-compare-*`).
- Banding: the album-art gradient chart (np_send --art, 320x240) displays fine in 666 mode 3 and mode 0 (`s1-art-compare-*`).
  In the FORCE_565 build the art is committed (format 1) but Home shows the fallback aurora instead of the art, so the chart could not be compared in
  565; the fallback gradient shows no banding difference at this resolution. Banding in 565 NOT proven either way.
- Per-scene mode 0 blit (menu 33.42, Settings 32.79, Headphones 34.22, Home 30.13) vs mode 3 (29.57 / 28.95 / 30.65 / 26.14): -3.85 / -3.84 / -3.57 / -3.99.
- Verdict: 565 is not a route under the scan period (16.48 vs 16.7 ms is a coin flip) and costs render time; PASS as a measurement, no recommendation to ship.

## Step 2: SPI 100 MHz via decoupled request - device rounds 3 (+ soak)

Knobs (default OFF, require PL_DEBUG_REMOTE=ON): `PL_SYS_CLK_MHZ` (cherry-pick of iu5o 6c86da85, extended with 160 and 180), `PL_SPI_MHZ`
(SPI baud request in MHz, `ST7789_INIT_BAUDRATE_HZ`). With clk_peri following clk_sys the SPI rate is clk_sys/2, so 100 MHz needs sys 200.
I did NOT build the clk_peri decoupling (PLL_USB source, Ada's Plan A in 2k07): the request knob is decoupled from the CMake clk_sys knob only. 87.5 MHz needs
clk_sys 175, which the 12 MHz XOSC PLL cannot make (VCO would be 2100 MHz); substituted 90 (sys 180) and 80 (sys 160).

| Config | sysinfo | die C | blit menu/Settings/Headphones/Home | webcam |
|---|---|---|---|---|
| base 150 / 75 | | | 29.57 / 28.95 / 30.65 / 26.14 | clean |
| sys 200 / SPI 100 (actual 100.0) | vreg 1.15, uart_hci 2996254 | 34.1 | 22.36 / 21.88 / 23.05 / 19.67 | FAIL: heavy colour noise on every frame (`s2-compare-base-vs-100.jpg`) |
| sys 180 / SPI 90 (actual 90.0) | uart_hci 3000000 | 35.5-36.0 | 24.86 / 24.32 / 25.68 / 21.96 | clean, 10.5 min soak 11 stills clean (`s2-s180_90-soak-strip.jpg`), art chart clean |
| sys 160 / SPI 80 (actual 80.0) | uart_hci 3004694 | 35.5 | 28.09 / 27.46 / 28.94 / 24.62 | clean (stills only) |

Compose/render at sys 180: menu 21.0 / 10.3, Home 18.3 / 16.3 (base 24.9 / 10.9, 21.8 / 17.6). 100 MHz passes the SPI clock request but the panel/wiring
does not take it; 90 MHz is the highest clean point found. 90 MHz blit 22-25.7 ms is still above 16.7 ms.
Audio/USB/BT not checked (no antenna on this board, not requested). OFF build identity: see Gates.

## Step 3: panel refresh via FRCTRL2 (PL_ST7789_FRAME_RATE_HZ) - device rounds 3

Register verified against the Sitronix ST7789V datasheet v1.3 section 9.2.16 (not from memory): C6h, one parameter, D7..D5 NLA (inversion, 0 = dot), D4..D0 RTNA;
frame rate = 10 MHz / ((320+FPA+BPA) x (250+RTNA x 16)) with FPA=BPA=0Ch (our B2h PORCTRL): 0x00=119, 0x0F=60 (init already writes 0x0F, so 60 is
the stock value), 0x15=50, 0x19=45, 0x1F=39 Hz. The knob rewrites C6h after the init table with NLA=0; request is rounded down to the nearest table entry.
Logged on boot: `st7789: FRCTRL2 RTNA=0x15 (50 Hz, requested 50)`.

| Hz | RTNA | blit menu | flicker (30 fps webcam) |
|---|---|---|---|
| 60 | 0x0F | 29.74 | none seen |
| 50 | 0x15 | 29.61 | none seen |
| 45 | 0x19 | 29.72 | none seen |

Blit time does not depend on the panel rate (as expected). Flicker metric: temporal std of mean panel brightness over 30 still-scene frames 1.64 / 1.94 / 1.58,
per-row temporal std 1.86 / 2.25 / 2.15: no trend, within camera noise. Tear look: not observable. The camera runs 30 fps with an exposure spanning one or more
panel refreshes, so a single-frame discontinuity (tear line) at the write/scan crossing cannot be resolved, and a 45-60 Hz panel against a 30 fps camera aliases
(the nav-clip changed-frame count rose at 45 Hz, 132 vs 12 frames, which I read as beating, not tearing). The tear question needs a scope or a high-speed camera
on a moving test pattern. Lowering the refresh rate does not change the write time, so by itself it only moves where the tear line sits, it does not remove tearing.

## Gates

- `cargo test --workspace`: 1459 passed, 0 failed.
- OFF identity, fresh dirs, Release, no PL_DEBUG_REMOTE, main fad3464f vs this branch (text/data/bss): pico_link_hw 1099212/0/399788 both,
  pimoroni_pico_plus2_w_rp2350 1244128/0/326984 both. Per-function normalised objdump (addresses stripped, sorted by symbol) IDENTICAL on both
  boards. Raw `objdump -s` is NOT byte-identical: the linker veneers in SRAM are emitted in a different order (nm diff: 12 veneer symbols reordered,
  the same symbols, same size). Cause not isolated (probably the different checkout path or the added hardware_adc/hardware_vreg link libraries).
