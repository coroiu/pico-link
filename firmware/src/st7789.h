// ST7789 panel driver for the Waveshare Pico-LCD-1.3 (240x240, 4-wire SPI).
//
// Ported from firmware-spike/src/main.rs:285-410's embassy-rp version,
// verbatim IN BEHAVIOUR -- same command sequence, same hard-won fixes (CS
// held low across command AND parameters, INVON mandatory on this panel,
// CASET/RASET ends inclusive). See st7789.c for the fix-by-fix commentary
// carried over from that spike.
//
// Pins come from board.h. Default board (Waveshare Pico-LCD-1.3):
//   GP8 DC, GP9 CS, GP10 SCK, GP11 MOSI, GP12 RST, GP13 BL.
// Custom board (PICO_BOARD=pico_link_hw): GP29 CS, GP30 SCK, GP31 MOSI,
// GP32 DC, GP33 RST, GP34 BL -- same spi1 instance. The command sequence,
// MADCTL, INVON and the 240x240 size below are still the Waveshare panel's;
// the custom board's 240x320 CFAF240320A0-024SN has not been brought up with
// this driver (no panel fitted yet).
#ifndef PICO_LINK_ST7789_H
#define PICO_LINK_ST7789_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "board.h"
#include "hardware/spi.h"

// Geometry and GRAM offsets live per board in board.h.
#define ST7789_WIDTH PL_BOARD_LCD_WIDTH
#define ST7789_HEIGHT PL_BOARD_LCD_HEIGHT
#define ST7789_X_OFFSET PL_BOARD_LCD_X_OFFSET
#define ST7789_Y_OFFSET PL_BOARD_LCD_Y_OFFSET

#define ST7789_PIN_DC PL_BOARD_LCD_PIN_DC
#define ST7789_PIN_CS PL_BOARD_LCD_PIN_CS
#define ST7789_PIN_SCK PL_BOARD_LCD_PIN_SCK
#define ST7789_PIN_MOSI PL_BOARD_LCD_PIN_MOSI
#define ST7789_PIN_RST PL_BOARD_LCD_PIN_RST
#define ST7789_PIN_BL PL_BOARD_LCD_PIN_BL

// CS framing is confirmed on this board (pico-link-cz0.2/pico-link-14l) --
// the earlier white screen at 20MHz predated the CS-held-low-across-
// parameters fix and is not evidence against a fast clock. Raised from the
// deliberately-conservative 1MHz bring-up value, verified clean on real
// hardware (webcam) at 40MHz and 62MHz -- both landed on the SAME actual
// 37.5MHz (spi_set_baudrate rounds down to the nearest achievable
// clk_peri/(prescale*postdiv); with prescale's 2-254 even-only floor, 75MHz
// (prescale=2, postdiv=1) is the next step up but exceeds a 62MHz request,
// so it wasn't picked). Requesting 75MHz directly hits that divisor exactly
// and is ALSO clean on hardware (blit time roughly halved, 26.9ms -> 13.5ms,
// matching the clock ratio). With prescale's floor of 2 and a 150MHz
// peripheral clock, clk_peri/2 = 75MHz is the SPI hardware ceiling here --
// there is no higher clean divisor to try. st7789_init prints the
// requested-vs-actual Hz achieved (st7789.c) -- re-check that line if this
// peripheral clock configuration ever changes.
#ifdef PL_SPI_MHZ
// EXPERIMENT (pico-link-vxci, debug-remote builds only): SPI baud request in
// MHz, decoupled from the clk_sys knob. The achieved rate is clk_peri/even
// divisor (peri follows sys). 100 MHz (clk_sys=200) is panel-FAIL (heavy colour
// noise); 90 MHz (clk_sys=180) is the highest verified clean point, 75 stock
// (.planning/design/2026-12-10-panel-speed.md Step 2). st7789_init logs the actual.
#define ST7789_INIT_BAUDRATE_HZ (PL_SPI_MHZ * 1000 * 1000)
#else
#define ST7789_INIT_BAUDRATE_HZ (75 * 1000 * 1000)
#endif

// SPI mode (pico-link-dv01). Mode 0 (default) makes the PL022 pulse its frame
// signal between back-to-back words, ~1.5 SCK of dead time per 8- or 16-bit
// frame (blit = 1.19x the bit time at 8 bits). Mode 3 (CPOL=1, CPHA=1) streams
// words back to back. The ST7789 samples SDA on the rising SCL edge in both.
// Default OFF until a real panel has shown mode 3 renders correctly
// (CMake option PL_SPI_MODE3).
#ifdef PL_SPI_MODE3
#define ST7789_SPI_CPOL SPI_CPOL_1
#define ST7789_SPI_CPHA SPI_CPHA_1
#else
#define ST7789_SPI_CPOL SPI_CPOL_0
#define ST7789_SPI_CPHA SPI_CPHA_0
#endif

void st7789_init(spi_inst_t *spi);

// Hardware reset, register init, and a full-screen solid-colour fill
// (blocking, one SPI byte-write at a time -- st7789_blit_framebuffer below
// is the DMA fast path once the framebuffer stage is reached). `color` is a
// native RGB565 value; the byte order sent over the wire is big-endian
// (MSB first) regardless of host endianness, matching the panel's expected
// wire format.
void st7789_init_and_fill(spi_inst_t *spi, uint16_t color);

// One-line wrapper over st7789_blit_rect (pico-link-7h5.7): blits the WHOLE
// `pixel_count`-pixel framebuffer at `px` via st7789_blit_rect(px,
// ST7789_WIDTH, 0, 0, ST7789_WIDTH, ST7789_HEIGHT). Kept as a separate
// entry point (rather than inlining the call at every caller) so the
// full-frame case reads as its own named operation, but it is deliberately
// NOT a separate code path -- see st7789_blit_rect's doc comment for why
// that matters. `pixel_count` must equal ST7789_WIDTH * ST7789_HEIGHT
// (asserted). Blocks until the DMA transfer completes -- callers must not
// call into the Rust side again (pl_ui_render etc, which would overwrite
// the framebuffer memory this DMA is reading from) until this returns.
void st7789_blit_framebuffer(spi_inst_t *spi, const uint16_t *px, uint32_t pixel_count);

// Blits an `w`x`h` rect of native-endian (little-endian on this target)
// RGB565 pixels, starting at framebuffer offset (`x`,`y`) in a buffer whose
// row stride is `stride` pixels, to the panel via DMA. Byte-swaps to the
// panel's big-endian wire format in hardware on the way out
// (channel_config_set_bswap) -- this is what removes the need for a 115KB
// byte-swapped staging buffer; see ui-ffi's FrameBuffer565::as_raw_u16 doc
// comment.
//
// SETS THE WINDOW ITSELF (st7789_set_window) on every call -- this is the
// ONE path to the panel's address window, replacing the retired M1b
// "set the window once at init, rely on write-pointer wraparound"
// contract. st7789_blit_framebuffer is a thin wrapper over this function
// for exactly that reason: the full-frame case must exercise the same
// window code as every partial blit, so a window bug can't hide behind the
// path that never re-addresses the panel.
//
// PHASE 1 RESTRICTION (pico-link-7h5.7): asserts `x == 0 && w == stride`,
// i.e. full-width row bands only, so the source pixels stay contiguous
// (`fb + y*stride`, count `h*stride`) and the blit is one DMA transfer with
// CASET fixed and only RASET varying. Column-clipped (per-row chained DMA)
// blits are pico-link-7h5.11, not yet implemented.
//
// Applies pico-link-7h5.1's measured framebuffer-rect -> panel-window
// transform (IDENTITY under MADCTL 0x60 -- no axis swap, no mirror, no
// offset); the caller passes framebuffer coordinates, not panel ones.
//
// Assumes st7789_init_and_fill already ran and blocks until the DMA
// transfer completes -- callers must not call into the Rust side again
// (pl_ui_render etc, which would overwrite the framebuffer memory this DMA
// is reading from) until this returns.
void st7789_blit_rect(const uint16_t *fb, uint16_t stride, uint16_t x, uint16_t y, uint16_t w, uint16_t h);

// Rows per 18-bit strip. Two strips are static SRAM (15,360 B at 320 px wide);
// 4 halves that if the room is needed.
#define ST7789_STRIP666_ROWS 8u
#define ST7789_STRIP666_BYTES (ST7789_STRIP666_ROWS * ST7789_WIDTH * 3u)

// Writes `rows` full-width panel rows from `y` into `out` as bytes R, G, B
// (6 bits in D7..D2) and returns the bytes written, `rows * ST7789_WIDTH * 3`.
typedef size_t (*st7789_fill_rows666_fn)(void *ctx, uint16_t y, uint16_t rows, uint8_t *out, size_t cap);

typedef struct {
    uint32_t compose_us; // time inside `fill`
    uint32_t total_us;   // whole blit, composing and sending overlapped
#ifdef PL_BLIT_CRC
    uint32_t crc;        // CRC-32 of every strip as sent, in order (debug audit)
#endif
#ifdef PL_CORE1_COMPOSE
    uint32_t wake_us;    // job posted -> core 1 started on it
#endif
#ifdef PL_BUFFERED_FRAME
    uint32_t store_us;   // buffered only: SRAM strip -> FRAME666 memcpy sum (phase A)
    uint32_t stream_us;  // buffered only: phase B, the visible wipe
#endif
} st7789_blit666_stats_t;

#ifdef PL_XFADE
// st7789_blit_rows666 starts with 1,1,2,4 row strips before the full ones (bead
// pico-link-u4vc.9): 0.3 ms off the gap before the first byte. Sticky; the
// cover transition blit sets and clears it.
void st7789_set_rows666_ramp(bool on);
#endif

// Sends full-width rows `y..y+h` as 18-bit (COLMOD 0x66) in one window, `fill`
// producing them strip by strip while DMA sends the previous strip. Blocks
// until the wire is idle. The 16-bit paths switch COLMOD back themselves.
// Returns false if `fill` came up short on any strip; those rows are black.
bool st7789_blit_rows666(uint16_t y, uint16_t h, st7789_fill_rows666_fn fill, void *ctx, st7789_blit666_stats_t *stats);
// st7789_blit_rows666 into the column window x..x+w: `fill` writes w*3 bytes a
// row. The cover transition's Split tile (bead pico-link-8033).
bool st7789_blit_window666(uint16_t x, uint16_t w, uint16_t y, uint16_t h, st7789_fill_rows666_fn fill, void *ctx,
                           st7789_blit666_stats_t *stats);

#ifdef PL_BUFFERED_FRAME
// ju78 J3. Phase A (no SPI): `fill` strip by strip into SRAM, then memcpy into
// `frame` (PSRAM, h * ST7789_WIDTH * 3 bytes). Phase B: the streamed blit with a
// fill that copies out of `frame`. Returns false with the panel UNTOUCHED if the
// frame does not fit or any strip failed to compose; the caller then streams.
// stats: compose_us/store_us = phase A, stream_us = phase B, total_us = both.
bool st7789_blit_rows666_buffered(uint16_t y, uint16_t h, st7789_fill_rows666_fn fill, void *ctx, uint8_t *frame,
                                  size_t frame_cap, st7789_blit666_stats_t *stats);
// Time on the wire for `bytes` at the SPI's actual baud rate, microseconds.
uint32_t st7789_wire_us(uint32_t bytes);
#endif

#ifdef PL_BLIT_CRC
// Debug audit (needs PL_DEBUG_REMOTE): CRC-32 continuation over `n` bytes.
uint32_t st7789_crc32_update(uint32_t crc, const uint8_t *p, size_t n);
#endif

#ifdef PL_CORE1_COMPOSE
// Bead pico-link-naq0 (P1 of the core-1 compose chase, design
// .planning/design/2026-12-10-fps-next-lever.md 14.3): same contract as
// st7789_blit_rows666, but `fill` runs on CORE 1 and core 0 only sets the
// window up and waits (WFE). `fill` must be the free function that touches
// nothing but its ctx (no allocator, no logging, no flash). Falls back to
// st7789_blit_rows666 when core 1 is not running its loop.
bool st7789_blit_rows666_core1(uint16_t y, uint16_t h, st7789_fill_rows666_fn fill, void *ctx, st7789_blit666_stats_t *stats);

// CORE 1 ONLY, from the encoder loop. Advances the posted blit job by at most
// one strip compose (0.7-0.85 ms) or one non-blocking check. Returns true while a
// job is in flight (or the synthetic load is on): the caller must loop, not park.
bool st7789_c1_step(void);
// CORE 1 ONLY, once, before the loop: lets core 0 post jobs.
void st7789_c1_mark_ready(void);

#ifdef PL_CHASE
// Bead pico-link-0t5h: the chase. Core 0 calls begin at the render's `open`
// (it sends colour mode, window and RAMWR itself and posts the job), release
// from each `release` callback, finish after the render returns. Returns false
// from begin when core 1 is not ready (no job posted: blit serially).
bool st7789_chase_begin(uint16_t y, uint16_t h, st7789_fill_rows666_fn fill, void *ctx, const uint16_t *fb);
void st7789_chase_release(uint16_t y);
// Blocks until the wire is idle and CS is high. False if the job timed out.
bool st7789_chase_finish(st7789_blit666_stats_t *stats);
#ifdef PL_CHASE_AUDIT
typedef struct {
    uint32_t frames, strips_total, strips_early, mismatch, first_frame, first_y;
} st7789_chase_audit_t;
void st7789_chase_audit_get(st7789_chase_audit_t *out);
#endif
#endif

#ifdef PL_CORE1_COMPOSE_SYNTH
// Synthetic encoder stand-in on core 1 (no antenna board here, so no LDAC):
// every `period_us` a busy loop of `block_us`. block_us == 0 turns it off.
// Core 0 only. Resets the counters.
void st7789_c1_synth_set(uint32_t block_us, uint32_t period_us);
void st7789_c1_debug_stall(uint32_t ms);
// CORE 1 ONLY. Runs one block if due; true while enabled.
bool st7789_c1_synth_poll(void);
// Core 0: counters since the last set. late = block start minus its due time.
void st7789_c1_synth_stats(uint32_t *blocks, uint32_t *late_max_us, uint32_t *late_sum_us);
#endif
#endif

// Re-issues the MADCTL command with a new parameter byte after init. Used
// by the PL_DIAG_MADCTL_TEST diagnostic (main.c) to cycle candidates
// without a full re-init/reset cycle; not used by normal boot (MADCTL is
// set once inside st7789_init_and_fill). Safe to call any time after
// st7789_init_and_fill has run -- the CASET/RASET window is already the
// full 0..239 square on both axes, which is invariant under MADCTL's
// row/column exchange since the panel is square.
void st7789_set_madctl(uint8_t madctl_param);

// Diagnostic-only (pico-link-zzq): re-issues CASET with an arbitrary
// [x0, x0+239] column window instead of the fixed [0,239] st7789_init_and_fill
// programs. Used to test whether this panel's MY-toggled addressing needs a
// GRAM offset compensation (the classic ST7789-in-a-320-row-GRAM quirk) --
// see the PL_DIAG_MADCTL_TEST block in main.c. Not used by normal boot.
void st7789_set_caset_offset(uint16_t x0);

// Diagnostic-only (pico-link-zzq): re-issues BOTH CASET and RASET to the
// fixed full-frame [0,239]x[0,239] window. Tests the hypothesis that
// changing MADCTL's row/column scan-direction bits at runtime (as the
// PL_DIAG_MADCTL_TEST loop does, unlike normal boot which sets MADCTL once
// before the one-time CASET/RASET in st7789_init_and_fill) leaves the
// panel's internal address counter in a state inconsistent with the new
// scan direction until the window commands are reissued -- st7789_blit_
// framebuffer's RAMWR-only fast path assumes that never needs to happen.
void st7789_reset_window(void);

// Sets the backlight PWM level (GP13) only -- `permille` in [0,1000],
// clamped above 1000; 0 = off, 1000 = full brightness. Deliberately NOT
// DISPOFF/SLPIN (the panel-controller sleep commands): GP13 is a hardware
// PWM output wired straight to the backlight driver, entirely out of band
// from the SPI1 bus st7789_blit_framebuffer's DMA uses, so changing it can
// never race an in-flight blit and needs no panel re-init on the next wake
// (see pico-link-i3e / pico-link-qivj.2 /
// .planning/design/2026-09-01-idle-policy-across-the-ffi-seam.md). Safe to
// call every superloop iteration -- idempotent, skips the PWM write when
// the level is unchanged from the last call. Requires st7789_init to have
// run first (it owns GP13's PWM init/config).
void st7789_set_backlight_permille(uint16_t permille);

// Diagnostic-only (pico-link-7h5.1, M-1): sets CASET/RASET to the RAW
// [x0,x1]x[y0,y1] window (inclusive, no MADCTL/axis correction applied --
// that correction is exactly the unknown this diagnostic exists to
// measure) and blocking-fills it with `color`. Used to paint a single known
// off-centre, non-square band and photograph where it actually lands on
// the panel, to determine the framebuffer-rect -> panel-window transform
// under MADCTL 0x60 (MV set: CASET/RASET may address the panel's axes, not
// the framebuffer's). Not used by normal boot. Blocking, one SPI
// byte-write at a time, matching st7789_init_and_fill's fill style --
// clarity over speed for a one-shot diagnostic.
void st7789_diag_fill_window(uint16_t x0, uint16_t y0, uint16_t x1, uint16_t y1, uint16_t color);

#endif // PICO_LINK_ST7789_H
