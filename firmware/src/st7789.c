// ST7789 panel driver -- see st7789.h. Ported from
// firmware-spike/src/main.rs:285-410 (embassy-rp) verbatim IN BEHAVIOUR;
// the fix-by-fix comments below are carried over from that spike because
// they were hard-won there and the mistakes they guard against are just as
// easy to reintroduce in a from-scratch C port.

#include "st7789.h"
#include "watchdog_sup.h"

#include <assert.h>
#include <stdio.h>
#include <string.h>

#include "hardware/clocks.h"
#include "hardware/dma.h"
#include "hardware/gpio.h"
#include "hardware/pwm.h"
#include "hardware/sync.h"
#include "pico/stdlib.h"

#include "usb_pump.h"

#define ST7789_CMD_CASET 0x2A
#define ST7789_CMD_RASET 0x2B
#define ST7789_CMD_RAMWR 0x2C
#define ST7789_CMD_MADCTL 0x36
#define ST7789_CMD_COLMOD 0x3A
#define ST7789_COLMOD_565 0x55
#define ST7789_COLMOD_666 0x66
#define ST7789_CMD_SLPOUT 0x11
#define ST7789_CMD_DISPON 0x29
#define ST7789_CMD_SWRESET 0x01
#define ST7789_CMD_INVON 0x21
#define ST7789_CMD_NORON 0x13

#if PL_BOARD_LCD_CRYSTALFONTZ_INIT
// Crystalfontz CFAF240320A0-024SN init (github.com/crystalfontz/
// CFAF240320A0-024SN, via pico-link-hw test_display.c), RGB565.
// VCOMS, VRHS, VDVS and the E0/E1 gamma differ from the vendor's: theirs
// merged the light grey steps and looked washed out. These are the Linux
// fbtft HSD20 IPS values (v6.6 fb_st7789v.c), picked by eye on hardware
// 2026-12-07 (pico-link-kpmh).
typedef struct {
    uint8_t cmd;
    uint8_t len;
    uint8_t data[14];
} lcd_init_step_t;
static const lcd_init_step_t LCD_INIT[] = {
    {0xb2, 5, {0x0c, 0x0c, 0x00, 0x33, 0x33}}, // PORCTRL
    {0xb7, 1, {0x35}},                         // GCTRL
    {0xbb, 1, {0x22}},                         // VCOMS
    {0xc0, 1, {0x2c}},                         // LCMCTRL
    {0xc2, 2, {0x01, 0xff}},                   // VDVVRHEN
    {0xc3, 1, {0x13}},                         // VRHS
    {0xc4, 1, {0x20}},                         // VDVS
    {0xc6, 1, {0x0f}},                         // FRCTRL2
    {0xd0, 2, {0xa4, 0xa1}},                   // PWCTRL1
    {0xe0, 14, {0xd0, 0x05, 0x0a, 0x09, 0x08, 0x05, 0x2e, 0x44, 0x45, 0x0f, 0x17, 0x16, 0x2b, 0x33}},
    {0xe1, 14, {0xd0, 0x05, 0x0a, 0x09, 0x08, 0x05, 0x2e, 0x43, 0x45, 0x0f, 0x16, 0x16, 0x2b, 0x33}},
};
#endif

static spi_inst_t *s_spi;
static int s_dma_chan = -1;
// Last COLMOD sent; 0 = unknown (after reset). Only st7789_ensure_colmod sends
// it, and every pixel path calls that before its RAMWR.
static uint8_t s_colmod;
// Ping-pong strips for st7789_blit_rows666. Dropped by --gc-sections on boards
// that never call it.
static uint8_t s_strip666[2][ST7789_STRIP666_BYTES] __attribute__((aligned(4)));

// PWM backlight (pico-link-qivj.2, S9). The frequency is per board
// (board.h); the period in counts is derived at init and permille is scaled
// onto it. The last level is cached to skip redundant writes -- see
// st7789_set_backlight_permille.
static uint32_t s_bl_period = 1; // PWM counts per cycle
static uint s_bl_pwm_slice;
static uint s_bl_pwm_chan;
static uint16_t s_bl_last_permille = 0xffffu; // sentinel: force the first apply

static inline void cs_low(void) { gpio_put(ST7789_PIN_CS, 0); }
static inline void cs_high(void) { gpio_put(ST7789_PIN_CS, 1); }
static inline void dc_low(void) { gpio_put(ST7789_PIN_DC, 0); }
static inline void dc_high(void) { gpio_put(ST7789_PIN_DC, 1); }

// A single CS-low window covers the command byte AND its parameter bytes
// (DC toggled low-then-high in between, CS held throughout). The ST7789
// datasheet's write sequences show CSX staying asserted for the whole
// command+parameter transaction; raising CS between the command and its
// data (the spike's original bug) makes many panels discard the command or
// ignore the parameters that follow.
static void st7789_command(uint8_t cmd, const uint8_t *params, size_t len) {
    cs_low();
    dc_low();
    spi_write_blocking(s_spi, &cmd, 1);
    if (len > 0) {
        dc_high();
        spi_write_blocking(s_spi, params, len);
    }
    cs_high();
}

static void st7789_ensure_colmod(uint8_t colmod) {
    if (colmod != s_colmod) {
        st7789_command(ST7789_CMD_COLMOD, &colmod, 1);
        s_colmod = colmod;
    }
}

// Sets the panel's CASET/RASET address window, inclusive on both ends
// (x1/y1 are the LAST column/row painted, not one-past-the-end -- see the
// comment this superseded in st7789_init_and_fill for why that off-by-one
// matters on a 240px axis). This is the ONE path to the panel's address
// window; every blit (st7789_blit_rect, and the init solid fill) goes
// through it, replacing the retired M1b "set the window once at init"
// contract. Per pico-link-7h5.1's measured transform under MADCTL 0x60,
// the framebuffer rect -> panel window mapping is IDENTITY -- no axis
// swap, no mirror, no offset, despite MV being set -- so (x0,y0,x1,y1) are
// passed straight through to CASET/RASET with no correction term.
static void st7789_set_window(uint16_t x0, uint16_t y0, uint16_t x1, uint16_t y1) {
    // Per-board GRAM offsets (board.h); 0 on the default board.
    x0 += ST7789_X_OFFSET;
    x1 += ST7789_X_OFFSET;
    y0 += ST7789_Y_OFFSET;
    y1 += ST7789_Y_OFFSET;
    uint8_t caset_params[4] = {(uint8_t)(x0 >> 8), (uint8_t)(x0 & 0xff), (uint8_t)(x1 >> 8), (uint8_t)(x1 & 0xff)};
    st7789_command(ST7789_CMD_CASET, caset_params, sizeof(caset_params));
    uint8_t raset_params[4] = {(uint8_t)(y0 >> 8), (uint8_t)(y0 & 0xff), (uint8_t)(y1 >> 8), (uint8_t)(y1 & 0xff)};
    st7789_command(ST7789_CMD_RASET, raset_params, sizeof(raset_params));
}

void st7789_init(spi_inst_t *spi) {
    s_spi = spi;

    gpio_init(ST7789_PIN_DC);
    gpio_set_dir(ST7789_PIN_DC, GPIO_OUT);
    gpio_init(ST7789_PIN_CS);
    gpio_set_dir(ST7789_PIN_CS, GPIO_OUT);
    gpio_put(ST7789_PIN_CS, 1);
    gpio_init(ST7789_PIN_RST);
    gpio_set_dir(ST7789_PIN_RST, GPIO_OUT);
    // Backlight PWM (pico-link-qivj.2, S9): hardware PWM instead of a plain
    // GPIO so core's levels are real brightnesses, not just on/off.
    gpio_set_function(ST7789_PIN_BL, GPIO_FUNC_PWM);
    s_bl_pwm_slice = pwm_gpio_to_slice_num(ST7789_PIN_BL);
    s_bl_pwm_chan = pwm_gpio_to_channel(ST7789_PIN_BL);
    uint32_t bl_counts = clock_get_hz(clk_sys) / PL_BOARD_LCD_BL_PWM_HZ;
    uint32_t bl_div = bl_counts / 65535u + 1u; // keep period (and a 100% level) in 16 bits
    s_bl_period = bl_counts / bl_div;
    pwm_config bl_cfg = pwm_get_default_config();
    pwm_config_set_wrap(&bl_cfg, (uint16_t)(s_bl_period - 1u));
    pwm_config_set_clkdiv_int(&bl_cfg, bl_div);
    pwm_init(s_bl_pwm_slice, &bl_cfg, true);
    pwm_set_chan_level(s_bl_pwm_slice, s_bl_pwm_chan, 0);
    pl_log("st7789: backlight PWM slice=%u chan=%u hz=%u div=%u period=%u\r\n", s_bl_pwm_slice, s_bl_pwm_chan,
           (unsigned)PL_BOARD_LCD_BL_PWM_HZ, (unsigned)bl_div, (unsigned)s_bl_period);

    gpio_set_function(ST7789_PIN_SCK, GPIO_FUNC_SPI);
    gpio_set_function(ST7789_PIN_MOSI, GPIO_FUNC_SPI);

    uint actual_baud = spi_init(s_spi, ST7789_INIT_BAUDRATE_HZ);
    pl_log("st7789: requested %d Hz, actual %u Hz\r\n", ST7789_INIT_BAUDRATE_HZ, actual_baud);
    spi_set_format(s_spi, 8, ST7789_SPI_CPOL, ST7789_SPI_CPHA, SPI_MSB_FIRST);

    s_dma_chan = dma_claim_unused_channel(true);
}

void st7789_init_and_fill(spi_inst_t *spi, uint16_t color) {
    (void)spi; // already stashed by st7789_init; kept as a parameter so the
               // caller's intent (which SPI instance) is visible at the
               // call site without a second global to keep in sync.

    // Hardware reset: active low.
    gpio_put(ST7789_PIN_RST, 1);
    sleep_ms(10);
    gpio_put(ST7789_PIN_RST, 0);
    sleep_ms(10);
    gpio_put(ST7789_PIN_RST, 1);
    sleep_ms(120);

#if !PL_BOARD_LCD_CRYSTALFONTZ_INIT
    // Crystalfontz reference init does no SWRESET (hardware reset only).
    st7789_command(ST7789_CMD_SWRESET, NULL, 0);
    sleep_ms(150);
#endif

    st7789_command(ST7789_CMD_SLPOUT, NULL, 0);
    sleep_ms(120);

    s_colmod = 0; // the reset above forgot it
    st7789_ensure_colmod(ST7789_COLMOD_565);
    // MADCTL = 0x60 (MX | MV, no MY) -- the only value of the four pure-
    // rotation candidates {0x00, 0x60, 0xA0, 0xC0} that this specific panel
    // renders correctly. Corrected 2026-08-28 (bead pico-link-zzq), a
    // follow-up to pico-link-g7o: that bead's 0xA0 was chosen from a
    // low-resolution webcam photo of TEXT, which cannot distinguish a
    // 180-degree rotation from a horizontal mirror -- both read "reversed".
    // This time was measured with an ASYMMETRIC CORNER TEST PATTERN (solid
    // RED/GREEN/BLUE/WHITE quadrants, RED carrying N dots to identify the
    // candidate) cycled through all four MADCTL values with the SAME
    // physical setup, so the four results are directly comparable:
    //   0x00 -- clean full-frame image, but a 90-degree-CCW rotation of
    //           0x60's result (see below), not upright in this mounting.
    //   0x60 -- clean full-frame image, IDENTITY mapping: the software's
    //           top-left/top-right/bottom-left/bottom-right quadrants land
    //           on the matching physical corners with no rotation and no
    //           mirroring. Confirmed upright, cable exiting LEFT, matching
    //           Andreas's independent by-hand inspection (the bead's "known
    //           good" baseline, established BEFORE any camera was involved).
    //   0xA0, 0xC0 -- NOT clean rotations on this panel: both render as a
    //           corrupted three-band image (~80px / ~120px / ~40px column
    //           bands instead of a clean 120/120 split), reproduced
    //           identically across two full test cycles and unaffected by
    //           reissuing CASET/RASET after the MADCTL write (ruled out a
    //           stale address-counter as the cause) and by sweeping a CASET
    //           column offset 0/20/40/60/80 (ruled out a simple GRAM-offset
    //           fix at those values). Both corrupted candidates are exactly
    //           the two with MY set, so the defect tracks the MY (row scan
    //           direction) bit specifically, not MX or MV.
    //
    // NET RESULT: no MADCTL value among the four pure rotations gives
    // "upright, cable exiting right" on this hardware -- that would need a
    // clean 180-degree rotation from 0x60, and both candidates that should
    // supply it are the corrupted ones. Reverting to 0x60 (upright, cable
    // LEFT) rather than shipping 0xA0's mirror or a known-corrupted 0xC0/
    // 0xA0 image. The cable-exits-right requirement is tracked as follow-up
    // work (needs the MY-addressing defect fixed first, a different bug
    // than "pick the right MADCTL byte") -- see bead comments for the full
    // four-candidate photo evidence.
    //
    // This panel is square (240x240), so the CASET/RASET window below is
    // unaffected by MV's row/column exchange for the WORKING candidates
    // (0x00, 0x60) -- no per-rotation offset is needed for those. If a
    // future fix for the MY defect needs one, it is added to
    // caset_params/raset_params below, NOT here.
    // (The comment above is the Waveshare measurement; the value now comes
    // from board.h, 0x60 there, so that board is unchanged.)
    uint8_t madctl_param = PL_BOARD_LCD_MADCTL;
    st7789_command(ST7789_CMD_MADCTL, &madctl_param, 1);
#if PL_BOARD_LCD_CRYSTALFONTZ_INIT
    // Crystalfontz register set, in the reference order (after MADCTL,
    // before INVON). COLMOD (0x55) was already sent above. With MV set the
    // CASET range spans the 320-px axis, so the full 0..319 x 0..239 window
    // set below covers the whole panel and no stale GRAM remains.
    for (size_t i = 0; i < sizeof(LCD_INIT) / sizeof(LCD_INIT[0]); i++) {
        st7789_command(LCD_INIT[i].cmd, LCD_INIT[i].data, LCD_INIT[i].len);
    }
#endif
#ifdef PL_ST7789_FRAME_RATE_HZ
    // EXPERIMENT (bead pico-link-vxci, default OFF): panel refresh rate via
    // FRCTRL2 (C6h), RTNA[4:0] in D4..D0, NLA (D7..D5) left 0 = dot inversion.
    // Table from the Sitronix ST7789V datasheet v1.3 section 9.2.16, valid for
    // the B2h defaults FPA=BPA=0Ch: RTNA 0x00=119 Hz .. 0x0F=60 Hz .. 0x1F=39 Hz.
    // The nearest tabulated rate at or below the request is used.
    {
        static const uint8_t rtna_hz[32] = {119, 111, 105, 99, 94, 90, 86, 82, 78, 75, 72,
                                            69,  67,  64,  62, 60, 58, 57, 55, 53, 52, 50,
                                            49,  48,  46,  45, 44, 43, 42, 41, 40, 39};
        uint8_t rtna = 0x1f;
        for (uint8_t i = 0; i < 32; i++) {
            if (rtna_hz[i] <= PL_ST7789_FRAME_RATE_HZ) {
                rtna = i;
                break;
            }
        }
        st7789_command(0xc6, &rtna, 1);
        pl_log("st7789: FRCTRL2 RTNA=0x%02x (%u Hz, requested %d)\r\n", rtna, rtna_hz[rtna],
               PL_ST7789_FRAME_RATE_HZ);
    }
#endif
    // The Waveshare Pico-LCD-1.3 panel needs display inversion on, or
    // colours render photo-negative. Wrong colour alone wouldn't explain an
    // all-white screen, but it will bite the moment the fill itself is
    // fixed, so it goes in now.
#if PL_BOARD_LCD_INVERT
    st7789_command(ST7789_CMD_INVON, NULL, 0);
#endif
#if PL_BOARD_LCD_CRYSTALFONTZ_INIT
    st7789_command(ST7789_CMD_NORON, NULL, 0);
#endif

    // RETIRED M1b CONTRACT: this used to set CASET/RASET ONCE HERE, full
    // 0..239 on both axes, and every subsequent blit (st7789_blit_
    // framebuffer) just reissued a bare RAMWR and relied on the panel's own
    // write-pointer wraparound. Superseded by st7789_blit_rect
    // (pico-link-7h5.7): every blit now sets its own window via
    // st7789_set_window, including this init fill, so a window bug can't
    // hide behind a full-frame path that never re-addresses the panel.
    st7789_set_window(0, 0, ST7789_WIDTH - 1, ST7789_HEIGHT - 1);

    // RAMWR's pixel stream is itself parameter data to the command, so it
    // must stay inside the same CS-low window as the command byte too --
    // same fix as above, just with a big params stream instead of a few
    // register bytes. Written directly rather than through st7789_command
    // to avoid building a 115200-byte buffer just to prove a solid fill.
    cs_low();
    dc_low();
    uint8_t ramwr = ST7789_CMD_RAMWR;
    spi_write_blocking(s_spi, &ramwr, 1);
    dc_high();
    uint8_t px[2] = {(uint8_t)(color >> 8), (uint8_t)(color & 0xff)};
    for (uint32_t i = 0; i < (uint32_t)ST7789_WIDTH * (uint32_t)ST7789_HEIGHT; i++) {
        spi_write_blocking(s_spi, px, 2);
    }
    cs_high();

    st7789_command(ST7789_CMD_DISPON, NULL, 0);
    sleep_ms(20);

    // Backlight on, full brightness. The panel is otherwise driven
    // correctly with the backlight off, but nothing would be visible.
    st7789_set_backlight_permille(1000);
}

void st7789_blit_rect(const uint16_t *fb, uint16_t stride, uint16_t x, uint16_t y, uint16_t w, uint16_t h) {
    pl_wdt_mark(PL_WDT_CP_BLIT_ENTER);

    // Phase 1 (pico-link-7h5.7): full-width row bands only. Restricting to
    // x==0, w==stride keeps the source pixels contiguous in the
    // framebuffer (fb + y*stride, count h*stride) so this stays ONE DMA
    // transfer with CASET fixed and only RASET varying -- no per-row DMA,
    // no chaining. Column-clipped blit is pico-link-7h5.11, explicitly out
    // of scope here; the assert below is the boundary of what this
    // function is allowed to do until that bead lands.
    assert(x == 0 && w == stride);

    const uint16_t x1 = (uint16_t)(x + w - 1);
    const uint16_t y1 = (uint16_t)(y + h - 1);
    st7789_ensure_colmod(ST7789_COLMOD_565);
    st7789_set_window(x, y, x1, y1);

    const uint16_t *px = fb + (uint32_t)y * stride;
    uint32_t pixel_count = (uint32_t)h * stride;

    // RAMWR in 8-bit mode (a single command byte), matching every other
    // command write. st7789_set_window above just reprogrammed CASET/RASET
    // and left the panel's internal write pointer at the window's start,
    // so a bare RAMWR (re)arms the write -- no separate address-counter
    // reset needed.
    cs_low();
    dc_low();
    uint8_t ramwr = ST7789_CMD_RAMWR;
    spi_write_blocking(s_spi, &ramwr, 1);
    dc_high();

    // Switch to 16-bit SPI frames for the pixel burst: each 16-bit-wide
    // DMA write to spi_get_hw(spi)->dr below pushes one RGB565 pixel VALUE
    // into the PL022 TX FIFO in a single frame; the PL022 then shifts that
    // 16-bit value out MSB-first per its DSS=16 configuration, which is
    // exactly the same byte order st7789_init_and_fill's manual two-byte
    // write above (color >> 8, then color & 0xff) already sends.
    //
    // NO byte-swap here -- deliberately corrected from the original M1b
    // design, which called for channel_config_set_bswap(true). A same-width
    // (16-bit-to-16-bit) DMA transfer on this bus is endianness-transparent:
    // it copies the bit pattern of the source halfword into the destination
    // halfword without reinterpreting it as a byte stream, so it already
    // reconstructs the correct native RGB565 VALUE with no swap needed --
    // identical in effect to the blocking path above. Evidence (bd
    // pico-link-cz0.2, coordinator's webcam review): a solid RED/GREEN/BLUE
    // fill via the blocking path (this function's sibling, no DMA, no
    // bswap) photographed correctly on the real panel, proving INVON/MADCTL/
    // CS-framing are all fine; the REAL UI content, rendered via THIS DMA
    // path with bswap enabled, photographed as almost exactly the bitwise
    // inversion (~value) of the emulator's reference colours -- not the
    // scrambled-but-not-inverted result plain byte-reordering of a 16-bit
    // value would produce (checked numerically against the actual
    // background/header RGB565 constants in core/src/render/theme.rs).
    // Removing the unneeded swap converges this path back to the
    // already-proven-correct blocking-path behaviour.
    spi_set_format(s_spi, 16, ST7789_SPI_CPOL, ST7789_SPI_CPHA, SPI_MSB_FIRST);

    dma_channel_config c = dma_channel_get_default_config(s_dma_chan);
    channel_config_set_transfer_data_size(&c, DMA_SIZE_16);
    channel_config_set_dreq(&c, spi_get_dreq(s_spi, true));
    channel_config_set_read_increment(&c, true);
    channel_config_set_write_increment(&c, false);
    channel_config_set_bswap(&c, false);

    pl_wdt_mark(PL_WDT_CP_BLIT_DMA_WAIT);
    dma_channel_configure(s_dma_chan, &c, &spi_get_hw(s_spi)->dr, px, pixel_count, true);
    dma_channel_wait_for_finish_blocking(s_dma_chan);

    // Wait for the SPI peripheral itself to finish shifting out the last
    // frame (the DMA engine only guarantees the FIFO was fully written,
    // not that the wire transfer completed) before dropping CS -- matches
    // the datasheet's requirement that CSX stay asserted for the whole
    // transaction.
    pl_wdt_mark(PL_WDT_CP_BLIT_SPI_DRAIN);
    while (spi_is_busy(s_spi)) {
        tight_loop_contents();
    }

    cs_high();

    // Switch back to 8-bit framing so the next command write (this
    // function's own next RAMWR, or any other register command) doesn't
    // silently get sent as a 16-bit frame.
    spi_set_format(s_spi, 8, ST7789_SPI_CPOL, ST7789_SPI_CPHA, SPI_MSB_FIRST);
    pl_wdt_mark(PL_WDT_CP_BLIT_EXIT);
}

// Composes `rows` rows into `strip`, black if the callback cannot. Returns
// false in that case.
static bool fill_strip666_w(st7789_fill_rows666_fn fill, void *ctx, uint16_t y, uint16_t rows, uint16_t width,
                            uint8_t *strip, st7789_blit666_stats_t *stats) {
    const size_t want = (size_t)rows * width * 3u;
    pl_wdt_mark(PL_WDT_CP_BLIT_ENTER); // a hang in the compositor reads as BLIT_ENTER
    const uint32_t start_us = time_us_32();
    const size_t got = fill(ctx, y, rows, strip, ST7789_STRIP666_BYTES);
    stats->compose_us += time_us_32() - start_us;
    if (got != want) {
        memset(strip, 0, want);
        return false;
    }
#ifdef PL_BLIT_CRC
    stats->crc = st7789_crc32_update(stats->crc, strip, want);
#endif
    return true;
}

// A full-width strip.
static bool fill_strip666(st7789_fill_rows666_fn fill, void *ctx, uint16_t y, uint16_t rows, uint8_t *strip,
                          st7789_blit666_stats_t *stats) {
    return fill_strip666_w(fill, ctx, y, rows, ST7789_WIDTH, strip, stats);
}

#ifdef PL_XFADE
static bool s_rows666_ramp;

void st7789_set_rows666_ramp(bool on) {
    s_rows666_ramp = on;
}
#else
#define s_rows666_ramp false
#endif

bool st7789_blit_rows666(uint16_t y, uint16_t h, st7789_fill_rows666_fn fill, void *ctx, st7789_blit666_stats_t *stats) {
    return st7789_blit_window666(0, ST7789_WIDTH, y, h, fill, ctx, stats);
}

bool st7789_blit_window666(uint16_t x, uint16_t w, uint16_t y, uint16_t h, st7789_fill_rows666_fn fill, void *ctx,
                           st7789_blit666_stats_t *stats) {
    *stats = (st7789_blit666_stats_t){0};
    if (h == 0 || w == 0) {
        return true;
    }
    assert((uint32_t)y + h <= ST7789_HEIGHT && (uint32_t)x + w <= ST7789_WIDTH);
    const uint32_t start_us = time_us_32();
    const uint16_t end = (uint16_t)(y + h);

    // First strip before CS goes low.
    // With the ramp the strips are 1,1,2,4,8,8... rows: the wire is idle while
    // the first one is composed, so it is one row instead of eight.
    uint16_t next_rows = s_rows666_ramp ? 1u : ST7789_STRIP666_ROWS;
    uint16_t rows = h < next_rows ? h : next_rows;
    bool ok = fill_strip666_w(fill, ctx, y, rows, w, s_strip666[0], stats);

    st7789_ensure_colmod(ST7789_COLMOD_666);
    st7789_set_window(x, y, (uint16_t)(x + w - 1), (uint16_t)(end - 1));
    cs_low();
    dc_low();
    uint8_t ramwr = ST7789_CMD_RAMWR;
    spi_write_blocking(s_spi, &ramwr, 1);
    dc_high();

    // SPI stays in 8-bit frames: the stream is bytes R, G, B.
    dma_channel_config c = dma_channel_get_default_config(s_dma_chan);
    channel_config_set_transfer_data_size(&c, DMA_SIZE_8);
    channel_config_set_dreq(&c, spi_get_dreq(s_spi, true));
    channel_config_set_read_increment(&c, true);
    channel_config_set_write_increment(&c, false);

    // CPU composes the next strip while DMA sends the current one. SCK pauses
    // between strips are harmless: CS and the window stay put.
    unsigned sending = 0;
    uint16_t next = y;
    for (;;) {
        dma_channel_configure(s_dma_chan, &c, &spi_get_hw(s_spi)->dr, s_strip666[sending],
                              (uint32_t)rows * w * 3u, true);
        next = (uint16_t)(next + rows);
        if (next >= end) {
            break;
        }
        rows = (uint16_t)(end - next) < next_rows ? (uint16_t)(end - next) : next_rows;
        if (s_rows666_ramp && next_rows < ST7789_STRIP666_ROWS) {
            next_rows = (uint16_t)(next_rows * 2u);
        }
        sending ^= 1u;
        ok &= fill_strip666_w(fill, ctx, next, rows, w, s_strip666[sending], stats);
        pl_wdt_mark(PL_WDT_CP_BLIT_DMA_WAIT);
        dma_channel_wait_for_finish_blocking(s_dma_chan);
    }
    pl_wdt_mark(PL_WDT_CP_BLIT_DMA_WAIT);
    dma_channel_wait_for_finish_blocking(s_dma_chan);
    pl_wdt_mark(PL_WDT_CP_BLIT_SPI_DRAIN);
    while (spi_is_busy(s_spi)) {
        tight_loop_contents();
    }
    cs_high();
    pl_wdt_mark(PL_WDT_CP_BLIT_EXIT);
    stats->total_us = time_us_32() - start_us;
    return ok;
}

#ifdef PL_BUFFERED_FRAME
typedef struct {
    const uint8_t *frame;
    uint16_t y0;
} frame_src_t;

static size_t frame_fill(void *ctx, uint16_t y, uint16_t rows, uint8_t *out, size_t cap) {
    const frame_src_t *src = ctx;
    const size_t n = (size_t)rows * ST7789_WIDTH * 3u;
    if (n > cap) {
        return 0;
    }
    memcpy(out, src->frame + (size_t)(y - src->y0) * ST7789_WIDTH * 3u, n);
    return n;
}

uint32_t st7789_wire_us(uint32_t bytes) {
    const uint32_t baud = spi_get_baudrate(s_spi);
    return baud == 0 ? 0 : (uint32_t)(((uint64_t)bytes * 8u * 1000000u) / baud);
}

bool st7789_blit_rows666_buffered(uint16_t y, uint16_t h, st7789_fill_rows666_fn fill, void *ctx, uint8_t *frame,
                                  size_t frame_cap, st7789_blit666_stats_t *stats) {
    *stats = (st7789_blit666_stats_t){0};
    if (h == 0 || frame == NULL || (size_t)h * ST7789_WIDTH * 3u > frame_cap || (uint32_t)y + h > ST7789_HEIGHT) {
        return false;
    }
    const uint32_t start_us = time_us_32();
    // Phase A: invisible, no SPI. Compose in SRAM (the compositor stores bytes
    // one at a time; never straight into PSRAM), then one bulk copy per strip.
    for (uint16_t at = y; at < (uint16_t)(y + h); at = (uint16_t)(at + ST7789_STRIP666_ROWS)) {
        const uint16_t left = (uint16_t)(y + h - at);
        const uint16_t rows = left < ST7789_STRIP666_ROWS ? left : ST7789_STRIP666_ROWS;
        if (!fill_strip666(fill, ctx, at, rows, s_strip666[0], stats)) {
            return false; // panel untouched
        }
        const uint32_t t = time_us_32();
        memcpy(frame + (size_t)(at - y) * ST7789_WIDTH * 3u, s_strip666[0], (size_t)rows * ST7789_WIDTH * 3u);
        stats->store_us += time_us_32() - t;
    }
    // Phase B: the visible wipe, the unchanged streamed path fed from PSRAM.
    st7789_blit666_stats_t b;
    frame_src_t src = {frame, y};
    const bool ok = st7789_blit_rows666(y, h, frame_fill, &src, &b);
    stats->stream_us = b.total_us;
#ifdef PL_BLIT_CRC
    stats->crc = b.crc; // what was SENT
#endif
    stats->total_us = time_us_32() - start_us;
    return ok;
}
#endif


#ifdef PL_BLIT_CRC
uint32_t st7789_crc32_update(uint32_t crc, const uint8_t *p, size_t n) {
    static uint32_t table[256];
    static bool built;
    if (!built) {
        for (uint32_t i = 0; i < 256; i++) {
            uint32_t c = i;
            for (int k = 0; k < 8; k++) {
                c = (c & 1u) ? 0xEDB88320u ^ (c >> 1) : c >> 1;
            }
            table[i] = c;
        }
        built = true;
    }
    crc = ~crc;
    for (size_t i = 0; i < n; i++) {
        crc = table[(crc ^ p[i]) & 0xffu] ^ (crc >> 8);
    }
    return ~crc;
}
#endif

#ifdef PL_CORE1_COMPOSE
// ---- Core-1 compose job (bead pico-link-naq0) -----------------------------
//
// Ownership: core 0 writes the job fields, then publishes `posted` (dmb, sev).
// From then until it sees `done`, core 1 owns the job fields, the two strips
// and the DMA channel + SPI data register; core 0 touches only the SPI command
// path BEFORE it sets `go` (window, RAMWR) and CS after `done`. Core 1 never
// logs, never marks the watchdog, never touches flash; `fill` is contractually
// allocation-free. Everything core 1 runs here is __not_in_flash_func.
typedef enum { C1_IDLE, C1_COMPOSE0, C1_WAIT_GO, C1_COMPOSE_NEXT, C1_WAIT_DMA, C1_FINISH } c1_phase_t;

static struct {
    // core 0 -> core 1, stable once `posted`
    st7789_fill_rows666_fn fill;
    void *ctx;
    uint16_t y, end;
    dma_channel_config cfg;
    uint32_t post_us;
    // core 1 private while a job runs
    c1_phase_t phase;
    uint16_t next, send_rows, comp_rows;
    unsigned sending;
    // core 1 -> core 0, valid once `done`
    bool ok;
    uint32_t compose_us, wake_us;
#ifdef PL_CHASE
    bool chase;              // core 0 -> core 1: compose strips as the watermark releases them
    const uint16_t *fb;      // the framebuffer rows (audit only reads them)
    uint16_t last_wm;        // core 1: the watermark that admitted the strip being composed
#endif
#ifdef PL_BLIT_CRC
    uint32_t crc;
#endif
} s_c1;
static volatile bool s_c1_ready, s_c1_posted, s_c1_go, s_c1_done;
// Timeout protocol. A core-1 job that core 0 gives up on must never be resumed
// by a late core 1 (it would reconfigure the DMA channel and rewrite strips under
// core 0's fallback blit). Core 0 sets `abort`; core 1 checks it FIRST in every
// step, drops its job (phase IDLE, `posted` cleared) without touching the DMA or
// the strips, and sets `ack`. Core 0 uses the DMA channel and strips again only
// after it has seen `ack`. Until then (core 1 not stepping at all) frames are
// dropped, never blitted. `abort` is never cleared: after a timeout core 1
// compose is off until reboot, as before. A step is at most one strip (~1 ms).
static volatile bool s_c1_abort, s_c1_ack;
#ifdef PL_CHASE
// The watermark of the frame being chased (bead pico-link-0t5h): rows 0..wm are
// never written again this frame. Core 0 release-stores it, core 1 acquire-loads
// it before it reads any framebuffer row. A strip of rows at..at+n is composed
// only when wm >= at+n.
static volatile uint16_t s_c1_wm;
static inline bool __not_in_flash_func(c1_avail)(uint16_t at, uint16_t rows) {
    const uint16_t wm = __atomic_load_n(&s_c1_wm, __ATOMIC_ACQUIRE);
    s_c1.last_wm = wm;
    return wm >= (uint16_t)(at + rows);
}
#ifdef PL_CHASE_AUDIT
// Hash of every strip's SOURCE rows when core 1 takes it, rehashed by core 0
// after the render. A row released early and then written is a mismatch.
#define C1_AUDIT_MAX 40u
static struct {
    uint16_t at, rows;
    bool early;
    uint32_t hash;
} s_audit[C1_AUDIT_MAX];
static volatile uint32_t s_audit_n;
static st7789_chase_audit_t s_audit_totals;
static inline uint32_t __not_in_flash_func(c1_hash)(const uint16_t *rows_px, uint32_t px_count) {
    const uint32_t *w = (const uint32_t *)rows_px;
    uint32_t h = 2166136261u;
    for (uint32_t i = 0; i < px_count / 2u; i++) {
        h = (h ^ w[i]) * 16777619u;
    }
    return h;
}
#endif
#endif
#ifdef PL_CORE1_COMPOSE_SYNTH
// Debug: "C1STALL <ms>" makes core 1 stop stepping for <ms> after it picks up
// the next job (a core 1 that is away in an encoder block or wedged), to
// exercise the timeout/abort protocol above on hardware.
static volatile uint32_t s_dbg_stall_ms;
static volatile uint32_t s_dbg_stall_until_us;
static volatile bool s_dbg_stall_on;
void st7789_c1_debug_stall(uint32_t ms) {
    s_dbg_stall_ms = ms;
}
#endif

void st7789_c1_mark_ready(void) {
    s_c1.phase = C1_IDLE;
    s_c1_abort = false;
    s_c1_ack = false;
    __dmb();
    s_c1_ready = true;
}

static inline uint16_t c1_rows_at(uint16_t at) {
    const uint16_t left = (uint16_t)(s_c1.end - at);
    return left < ST7789_STRIP666_ROWS ? left : ST7789_STRIP666_ROWS;
}

// Composes rows `at..at+rows` into strip `idx`. Core 1 only.
static void __not_in_flash_func(c1_compose)(uint16_t at, uint16_t rows, unsigned idx) {
    const size_t want = (size_t)rows * ST7789_WIDTH * 3u;
#ifdef PL_CHASE_AUDIT
    if (s_c1.chase && s_audit_n < C1_AUDIT_MAX) {
        const uint32_t n = s_audit_n;
        s_audit[n].at = at;
        s_audit[n].rows = rows;
        s_audit[n].early = s_c1.last_wm < ST7789_HEIGHT;
        s_audit[n].hash = c1_hash(s_c1.fb + (size_t)at * ST7789_WIDTH, (uint32_t)rows * ST7789_WIDTH);
        s_audit_n = n + 1u;
    }
#endif
    const uint32_t t0 = time_us_32();
    const size_t got = s_c1.fill(s_c1.ctx, at, rows, s_strip666[idx], ST7789_STRIP666_BYTES);
    s_c1.compose_us += time_us_32() - t0;
    if (got != want) {
        for (size_t i = 0; i < want; i++) {
            s_strip666[idx][i] = 0;
        }
        s_c1.ok = false;
    }
#ifdef PL_BLIT_CRC
    else {
        s_c1.crc = st7789_crc32_update(s_c1.crc, s_strip666[idx], want);
    }
#endif
}

static inline void c1_send(unsigned idx, uint16_t rows) {
    dma_channel_configure(s_dma_chan, &s_c1.cfg, &spi_get_hw(s_spi)->dr, s_strip666[idx], (uint32_t)rows * ST7789_WIDTH * 3u, true);
}

bool __not_in_flash_func(st7789_c1_step)(void) {
#ifdef PL_CORE1_COMPOSE_SYNTH
    if (s_dbg_stall_on) {
        if ((int32_t)(s_dbg_stall_until_us - time_us_32()) > 0) {
            return false;
        }
        s_dbg_stall_on = false;
    }
#endif
    if (s_c1_abort) {
        // Core 0 gave up on the job: drop it untouched (DMA, strips) and say so.
        s_c1.phase = C1_IDLE;
        s_c1_posted = false;
        __dmb();
        s_c1_ack = true;
        __sev();
        return false;
    }
    switch (s_c1.phase) {
    case C1_IDLE:
        if (!s_c1_posted) {
            return false;
        }
        __dmb(); // acquire: the job fields core 0 wrote before `posted`
        s_c1_posted = false;
#ifdef PL_CORE1_COMPOSE_SYNTH
        if (s_dbg_stall_ms) {
            s_dbg_stall_until_us = time_us_32() + s_dbg_stall_ms * 1000u;
            s_dbg_stall_ms = 0;
            s_dbg_stall_on = true;
        }
#endif
        s_c1.wake_us = time_us_32() - s_c1.post_us;
        s_c1.compose_us = 0;
        s_c1.ok = true;
#ifdef PL_CHASE_AUDIT
        s_audit_n = 0;
#endif
#ifdef PL_BLIT_CRC
        s_c1.crc = 0;
#endif
        s_c1.phase = C1_COMPOSE0;
        return true;
    case C1_COMPOSE0:
#ifdef PL_CHASE
        if (s_c1.chase && !c1_avail(s_c1.y, c1_rows_at(s_c1.y))) {
            return false; // released rows are not there yet; core 0's release sends an event
        }
#endif
        s_c1.send_rows = c1_rows_at(s_c1.y);
        s_c1.sending = 0;
        c1_compose(s_c1.y, s_c1.send_rows, 0);
        s_c1.next = (uint16_t)(s_c1.y + s_c1.send_rows);
        s_c1.phase = C1_WAIT_GO;
        return true;
    case C1_WAIT_GO:
        if (!s_c1_go) {
            return true;
        }
        __dmb();
        c1_send(0, s_c1.send_rows);
        s_c1.phase = s_c1.next >= s_c1.end ? C1_FINISH : C1_COMPOSE_NEXT;
        return true;
    case C1_COMPOSE_NEXT:
#ifdef PL_CHASE
        if (s_c1.chase && !c1_avail(s_c1.next, c1_rows_at(s_c1.next))) {
            return false;
        }
#endif
        // The other strip: DMA is sending `sending`, which this does not touch.
        s_c1.comp_rows = c1_rows_at(s_c1.next);
        c1_compose(s_c1.next, s_c1.comp_rows, s_c1.sending ^ 1u);
        s_c1.phase = C1_WAIT_DMA;
        return true;
    case C1_WAIT_DMA:
        if (dma_channel_is_busy(s_dma_chan)) {
            return true;
        }
        s_c1.sending ^= 1u;
        s_c1.send_rows = s_c1.comp_rows;
        c1_send(s_c1.sending, s_c1.send_rows);
        s_c1.next = (uint16_t)(s_c1.next + s_c1.comp_rows);
        s_c1.phase = s_c1.next >= s_c1.end ? C1_FINISH : C1_COMPOSE_NEXT;
        return true;
    case C1_FINISH:
        if (dma_channel_is_busy(s_dma_chan) || spi_is_busy(s_spi)) {
            return true;
        }
        s_c1.phase = C1_IDLE;
        __dmb(); // release: the results above before `done`
        s_c1_done = true;
        __sev();
        return true;
    }
    return true;
}

// Core 0, after an abort: true once core 1 has acknowledged it, with the job
// state reset and the DMA channel stopped (once). False while core 1 may still
// touch the channel or the strips.
static bool c1_reclaim(void) {
    static bool reclaimed;
    if (!s_c1_ack) {
        return false;
    }
    if (!reclaimed) {
        __dmb();
        dma_channel_abort(s_dma_chan);
        s_c1_posted = false;
        s_c1_go = false;
        s_c1_done = false;
        reclaimed = true;
    }
    return true;
}

bool st7789_blit_rows666_core1(uint16_t y, uint16_t h, st7789_fill_rows666_fn fill, void *ctx, st7789_blit666_stats_t *stats) {
    if (!s_c1_ready) {
        if (s_c1_abort && !c1_reclaim()) {
            // Core 1 has not yet acknowledged the abort: it may still touch the
            // DMA channel and strips. Do not blit; drop the frame.
            *stats = (st7789_blit666_stats_t){0};
            return false;
        }
        return st7789_blit_rows666(y, h, fill, ctx, stats);
    }
    *stats = (st7789_blit666_stats_t){0};
    if (h == 0) {
        return true;
    }
    assert((uint32_t)y + h <= ST7789_HEIGHT);
    const uint32_t start_us = time_us_32();

    s_c1.fill = fill;
    s_c1.ctx = ctx;
    s_c1.y = y;
    s_c1.end = (uint16_t)(y + h);
    s_c1.cfg = dma_channel_get_default_config(s_dma_chan);
    channel_config_set_transfer_data_size(&s_c1.cfg, DMA_SIZE_8);
    channel_config_set_dreq(&s_c1.cfg, spi_get_dreq(s_spi, true));
    channel_config_set_read_increment(&s_c1.cfg, true);
    channel_config_set_write_increment(&s_c1.cfg, false);
    s_c1_go = false;
    s_c1_done = false;
    s_c1.post_us = time_us_32();
    __dmb(); // release: the job before `posted`
    s_c1_posted = true;
    __sev();

    // Core 1 composes the first strip meanwhile; this is the window setup.
    st7789_ensure_colmod(ST7789_COLMOD_666);
    st7789_set_window(0, y, ST7789_WIDTH - 1, (uint16_t)(s_c1.end - 1));
    cs_low();
    dc_low();
    uint8_t ramwr = ST7789_CMD_RAMWR;
    spi_write_blocking(s_spi, &ramwr, 1);
    dc_high();
    __dmb();
    s_c1_go = true;

    while (!s_c1_done) {
        pl_wdt_mark(PL_WDT_CP_BLIT_DMA_WAIT);
        if (time_us_32() - start_us > 500000u) {
            // Core 1 did not finish within 0.5 s (a normal job is ~35 ms): give
            // up on it for good rather than hang the superloop, say where it was.
            // Then hand the DMA channel back safely: see the timeout protocol at
            // `s_c1_abort`.
            s_c1_ready = false;
            s_c1_abort = true;
            __dmb();
            __sev();
            const uint32_t ack_start_us = time_us_32();
            while (!s_c1_ack && time_us_32() - ack_start_us < 50000u) {
                pl_wdt_mark(PL_WDT_CP_BLIT_DMA_WAIT);
                __wfe();
            }
            pl_log("c1: TIMEOUT phase=%u posted=%d go=%d done=%d y=%u end=%u next=%u send=%u comp=%u ack=%d\r\n",
                   (unsigned)s_c1.phase, (int)s_c1_posted, (int)s_c1_go, (int)s_c1_done, (unsigned)s_c1.y,
                   (unsigned)s_c1.end, (unsigned)s_c1.next, (unsigned)s_c1.send_rows, (unsigned)s_c1.comp_rows,
                   (int)s_c1_ack);
            c1_reclaim();
            cs_high();
            return false;
        }
        __wfe();
    }
    __dmb();
    cs_high();
    pl_wdt_mark(PL_WDT_CP_BLIT_EXIT);
    stats->compose_us = s_c1.compose_us;
    stats->wake_us = s_c1.wake_us;
#ifdef PL_BLIT_CRC
    stats->crc = s_c1.crc;
#endif
    stats->total_us = time_us_32() - start_us;
    return s_c1.ok;
}

#ifdef PL_CHASE
// ---- The chase (bead pico-link-0t5h) ---------------------------------------
// Core 0 renders while core 1 composes and sends the rows the render has
// released. Ownership: `st7789_chase_begin` (core 0, at the render's `open`)
// does the whole SPI command preamble itself, BEFORE posting: colour mode,
// window, RAMWR, then CS stays low with DC high while the render runs (SCK
// pauses are harmless, as between strips). From the post until `done`, core 0
// touches neither the SPI nor the DMA channel nor the strips; core 1 only
// DMAs strips. Core 0 ends it in `st7789_chase_finish`: wait for `done`, CS high.
bool st7789_chase_begin(uint16_t y, uint16_t h, st7789_fill_rows666_fn fill, void *ctx, const uint16_t *fb) {
    if (!s_c1_ready || h == 0 || (uint32_t)y + h > ST7789_HEIGHT) {
        return false;
    }
    s_c1.fill = fill;
    s_c1.ctx = ctx;
    s_c1.y = y;
    s_c1.end = (uint16_t)(y + h);
    s_c1.chase = true;
    s_c1.fb = fb;
    s_c1.cfg = dma_channel_get_default_config(s_dma_chan);
    channel_config_set_transfer_data_size(&s_c1.cfg, DMA_SIZE_8);
    channel_config_set_dreq(&s_c1.cfg, spi_get_dreq(s_spi, true));
    channel_config_set_read_increment(&s_c1.cfg, true);
    channel_config_set_write_increment(&s_c1.cfg, false);
    st7789_ensure_colmod(ST7789_COLMOD_666);
    st7789_set_window(0, y, ST7789_WIDTH - 1, (uint16_t)(s_c1.end - 1));
    cs_low();
    dc_low();
    uint8_t ramwr = ST7789_CMD_RAMWR;
    spi_write_blocking(s_spi, &ramwr, 1);
    dc_high();
    s_c1_done = false;
    s_c1_wm = 0;
    s_c1_go = true; // the window is already set; core 1 may send its first strip
    s_c1.post_us = time_us_32();
    __dmb();
    s_c1_posted = true;
    __sev();
    return true;
}

// Core 0, from the render's `release` callback: rows 0..y are final.
void st7789_chase_release(uint16_t y) {
    __atomic_store_n(&s_c1_wm, y, __ATOMIC_RELEASE);
    __sev();
}

bool st7789_chase_finish(st7789_blit666_stats_t *stats) {
    *stats = (st7789_blit666_stats_t){0};
    const uint32_t start_us = time_us_32();
    while (!s_c1_done) {
        pl_wdt_mark(PL_WDT_CP_BLIT_DMA_WAIT);
        if (time_us_32() - start_us > 500000u) {
            // The render has returned (watermark at the height); a normal tail is
            // a few ms. Give up as the serial core-1 path does (abort/ack).
            s_c1_ready = false;
            s_c1_abort = true;
            __dmb();
            __sev();
            const uint32_t ack_start_us = time_us_32();
            while (!s_c1_ack && time_us_32() - ack_start_us < 50000u) {
                pl_wdt_mark(PL_WDT_CP_BLIT_DMA_WAIT);
                __wfe();
            }
            pl_log("c1: CHASE TIMEOUT phase=%u y=%u end=%u next=%u wm=%u ack=%d\r\n", (unsigned)s_c1.phase,
                   (unsigned)s_c1.y, (unsigned)s_c1.end, (unsigned)s_c1.next, (unsigned)s_c1_wm, (int)s_c1_ack);
            c1_reclaim();
            s_c1.chase = false;
            cs_high();
            return false;
        }
        __wfe();
    }
    __dmb();
    cs_high();
    pl_wdt_mark(PL_WDT_CP_BLIT_EXIT);
    s_c1.chase = false;
    stats->compose_us = s_c1.compose_us;
    stats->wake_us = s_c1.wake_us;
    stats->total_us = time_us_32() - s_c1.post_us;
#ifdef PL_CHASE_AUDIT
    // Rehash every strip's source rows now the render is over.
    static uint32_t frame_no;
    frame_no++;
    for (uint32_t i = 0; i < s_audit_n; i++) {
        s_audit_totals.strips_total++;
        s_audit_totals.strips_early += s_audit[i].early ? 1u : 0u;
        const uint32_t h = c1_hash(s_c1.fb + (size_t)s_audit[i].at * ST7789_WIDTH, (uint32_t)s_audit[i].rows * ST7789_WIDTH);
        if (h != s_audit[i].hash) {
            if (s_audit_totals.mismatch++ == 0) {
                s_audit_totals.first_frame = frame_no;
                s_audit_totals.first_y = s_audit[i].at;
            }
        }
    }
    s_audit_totals.frames++;
#endif
    return s_c1.ok;
}

#ifdef PL_CHASE_AUDIT
void st7789_chase_audit_get(st7789_chase_audit_t *out) {
    *out = s_audit_totals;
}
#endif
#endif

#ifdef PL_CORE1_COMPOSE_SYNTH
static volatile uint32_t s_syn_block_us, s_syn_period_us, s_syn_epoch;
static volatile uint32_t s_syn_blocks, s_syn_late_max, s_syn_late_sum;

void st7789_c1_synth_set(uint32_t block_us, uint32_t period_us) {
    s_syn_block_us = 0;
    s_syn_period_us = 0;
    s_syn_blocks = s_syn_late_max = s_syn_late_sum = 0;
    s_syn_epoch++;
    __dmb();
    s_syn_block_us = block_us;
    s_syn_period_us = block_us ? period_us : 0;
    __sev();
}

void st7789_c1_synth_stats(uint32_t *blocks, uint32_t *late_max_us, uint32_t *late_sum_us) {
    *blocks = s_syn_blocks;
    *late_max_us = s_syn_late_max;
    *late_sum_us = s_syn_late_sum;
}

bool __not_in_flash_func(st7789_c1_synth_poll)(void) {
    static uint32_t due_us, seen_epoch;
    const uint32_t period = s_syn_period_us;
    if (period == 0) {
        return false;
    }
    const uint32_t now = time_us_32();
    if (seen_epoch != s_syn_epoch) {
        seen_epoch = s_syn_epoch;
        due_us = now + period;
        return true;
    }
    if ((int32_t)(now - due_us) < 0) {
        return true;
    }
    const uint32_t late = now - due_us;
    if (late > s_syn_late_max) {
        s_syn_late_max = late;
    }
    s_syn_late_sum += late;
    s_syn_blocks++;
    const uint32_t block = s_syn_block_us;
    while ((uint32_t)(time_us_32() - now) < block) {
    }
    due_us += period;
    if ((int32_t)(time_us_32() - due_us) > (int32_t)(4u * period)) {
        due_us = time_us_32();
    }
    return true;
}
#endif
#endif

void st7789_blit_framebuffer(spi_inst_t *spi, const uint16_t *px, uint32_t pixel_count) {
    (void)spi; // already stashed by st7789_init; see st7789_init_and_fill's
               // matching comment.
    // One-line wrapper over st7789_blit_rect (pico-link-7h5.7), DELIBERATELY,
    // so the full-frame path exercises the exact same window-setting code as
    // every future partial blit, on every single frame -- a window bug
    // cannot hide until the day a partial-rect blit (e.g. the OUT meter)
    // first draws. pixel_count is always ST7789_WIDTH * ST7789_HEIGHT for
    // this call; assert it rather than silently truncating/overrunning if a
    // caller ever passes something else.
    assert(pixel_count == (uint32_t)ST7789_WIDTH * (uint32_t)ST7789_HEIGHT);
    st7789_blit_rect(px, ST7789_WIDTH, 0, 0, ST7789_WIDTH, ST7789_HEIGHT);
}

void st7789_set_madctl(uint8_t madctl_param) {
    st7789_command(ST7789_CMD_MADCTL, &madctl_param, 1);
}

void st7789_set_caset_offset(uint16_t x0) {
    uint16_t x1 = x0 + (ST7789_WIDTH - 1);
    uint8_t caset_params[4] = {(uint8_t)(x0 >> 8), (uint8_t)(x0 & 0xff), (uint8_t)(x1 >> 8), (uint8_t)(x1 & 0xff)};
    st7789_command(ST7789_CMD_CASET, caset_params, sizeof(caset_params));
}

void st7789_reset_window(void) {
    st7789_set_window(0, 0, ST7789_WIDTH - 1, ST7789_HEIGHT - 1);
}

void st7789_diag_fill_window(uint16_t x0, uint16_t y0, uint16_t x1, uint16_t y1, uint16_t color) {
    st7789_ensure_colmod(ST7789_COLMOD_565);
    uint8_t caset_params[4] = {(uint8_t)(x0 >> 8), (uint8_t)(x0 & 0xff), (uint8_t)(x1 >> 8), (uint8_t)(x1 & 0xff)};
    st7789_command(ST7789_CMD_CASET, caset_params, sizeof(caset_params));
    uint8_t raset_params[4] = {(uint8_t)(y0 >> 8), (uint8_t)(y0 & 0xff), (uint8_t)(y1 >> 8), (uint8_t)(y1 & 0xff)};
    st7789_command(ST7789_CMD_RASET, raset_params, sizeof(raset_params));

    uint32_t count = (uint32_t)(x1 - x0 + 1) * (uint32_t)(y1 - y0 + 1);
    cs_low();
    dc_low();
    uint8_t ramwr = ST7789_CMD_RAMWR;
    spi_write_blocking(s_spi, &ramwr, 1);
    dc_high();
    uint8_t px[2] = {(uint8_t)(color >> 8), (uint8_t)(color & 0xff)};
    for (uint32_t i = 0; i < count; i++) {
        spi_write_blocking(s_spi, px, 2);
    }
    cs_high();
}

void st7789_set_backlight_permille(uint16_t permille) {
    // Clamp then skip-if-unchanged -- see st7789.h's doc comment for why
    // this is deliberately not DISPOFF/SLPIN (out of band from SPI1,
    // cannot race st7789_blit_framebuffer's DMA). Idempotent by
    // construction: safe to call every superloop iteration.
    if (permille > 1000u) {
        permille = 1000u;
    }
    if (permille == s_bl_last_permille) {
        return;
    }
    s_bl_last_permille = permille;
    // 0 stays off; a lit level is mapped above the board's minimum duty. A
    // level equal to the period is 100% duty.
    uint32_t duty = permille;
    if (duty != 0u) {
        duty = PL_BOARD_LCD_BL_MIN_DUTY_PERMILLE + duty * (1000u - PL_BOARD_LCD_BL_MIN_DUTY_PERMILLE) / 1000u;
    }
    pwm_set_chan_level(s_bl_pwm_slice, s_bl_pwm_chan, (uint16_t)(s_bl_period * duty / 1000u));
}
