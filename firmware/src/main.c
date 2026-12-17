// Pico Link firmware -- M1b: the C-first architecture proof.
//
// C-first: pico-sdk owns main() and runtime_init (see
// .planning/decisions/2026-08-27-c-first-pico-sdk-owns-main.md). This
// milestone links in ui-ffi, a no_std + alloc Rust staticlib, over the
// narrow extern "C" surface in the generated firmware/include/pico_link_ui.h
// (see CMakeLists.txt -- cbindgen regenerates it from ui-ffi/src/lib.rs on
// every build, so it can never hand-drift from the real FFI ABI), drives a
// Waveshare Pico-LCD-1.3 ST7789 panel (st7789.c/h), and polls the joystick +
// buttons (input.c/h).
//
// Deliberately does NOT poke CPACR or touch any coprocessor-access register:
// pico-sdk's runtime_init() is responsible for that now. If a NOCP
// UsageFault shows up here, that falsifies the C-first pivot's premise --
// stop and escalate, don't patch around it locally.

#include <stdint.h>
#include <stdio.h>

#include "btstack.h"
#include "hardware/gpio.h"
#include "hardware/spi.h"
#include "pico/stdlib.h"

#include "board.h"
#include "bt_transport.h"
#if !PL_BOARD_HAS_CYW43
#include "bt_transport_esp32.h"
#endif
#if PL_BOARD_HAS_STATUS_LED
#include "status_led.h"
#endif
#if PL_BOOTSEL_SAMPLER
#include "bootsel_button.h"
#endif

// btstack.h (above, via btstack_hid.h) and TinyUSB's class/hid/hid_device.h
// both declare a global `hid_report_type_t` enum with identical member
// names -- BTstack's is its own unrelated Classic-HID-host module, pulled
// in unconditionally by the btstack.h umbrella header. This collides only
// in a translation unit that includes BOTH headers, which as of enabling
// CFG_TUD_HID (bead pico-link-47z.1, USB HID consumer-control interface)
// is just this file. main.c calls no tud_hid_*() function -- that's
// usb_descriptors.c's job -- so locally force CFG_TUD_HID off before
// pulling in tusb.h here; tusb_config.h's own include guard
// (PICO_LINK_TUSB_CONFIG_H) means this override sticks for this TU only.
// Every other class knob (CDC, AUDIO) is untouched and still enabled here.
#include "tusb_config.h"
#undef CFG_TUD_HID
#define CFG_TUD_HID 0
#include "tusb.h"

#include "a2dp.h"
#include "art_band.h"
#include "codec_ldac.h"
#include "bt.h"
#if PL_BLE_CONTROL
#include "ble_control.h"
#endif
#include "dsp.h"
#include "psram.h"
#include "reboot.h"
#include "usb_np_itf.h"
#ifdef PL_PSRAM_TEST
#include "psram_test.h"
#endif
#ifdef PL_DEBUG_REMOTE
#include "debug_remote.h"
#endif
// Bead pico-link-9eq2.3.2: fault.h is included ONLY here (design sec 7.2)
// -- see that header's module doc for why the include graph stays
// one-directional (main.c -> fault.c -> {a2dp,usb_audio,pcm_ring}).
#include "fault.h"
#include "flash_clk.h"
#include "stage_dma.h"
// Bead pico-link-ycm2.7.1.1: independent host-clock-offset reference --
// see host_clock_ref.h's module doc.
#include "host_clock_ref.h"
#include "input.h"
#include "media_keys.h"
#include "ldac_bench.h"
#ifdef PL_DIAG_AAC_BENCH
#include "aac_bench.h"
#endif
#ifdef PL_DIAG_APTX_BENCH
#include "aptx_bench.h"
#endif
#include "panic_recorder.h"
#include "boot_health.h"
#include "pcm_ring.h"
#include "persist.h"
#include "pico_link_ui.h"
#include "pl_log_ring.h"
#include "pl_loop_prof.h"
#include "st7789.h"
#include "usb_audio.h"
#include "usb_class.h"
#include "usb_class_logic.h"
#include "usb_config_itf.h"
#include "usb_ep0_dbg.h"
#include "usb_presence.h"
#include "usb_pump.h"
#include "voice.h"
#include "voice_ui.h"
#include "volume.h"
#include "esp_updater.h"
#include "watchdog_sup.h"

// The one call in the Rust -> C direction (see pico_link_ui.h's doc comment
// on pl_ui_panic_hook): Rust hands us a panic message on the way to
// spinning forever, since it has no unwinder on this target and nothing
// else safe to do. Deliberately does NOT printf/pl_log here (bd
// pico-link-gap): the recorder's whole point is to survive a panic WITHOUT
// depending on the USB console, since USB is exactly what was observed dead
// alongside a panic on 2026-08-28 -- logging first would risk the
// documented stdio-mutex-deadlock-after-a-fault failure mode (worsened by
// bead pico-link-tfj's 0xC0-worker/pl_usb_mutex machinery, which a panic
// could leave held) before the record is even safely written.
// pl_panic_record_rust arms the watchdog, records to watchdog scratch + an
// uninitialized-RAM buffer, and reboots; the report is printed by
// pl_panic_report_and_clear() on the *next* boot instead.
void pl_ui_panic_hook(const uint8_t *msg, uintptr_t len) {
    pl_panic_record_rust(msg, len);
}

#define PANEL_WIDTH ST7789_WIDTH
#define PANEL_HEIGHT ST7789_HEIGHT

// RGB565, big-endian-agnostic constants (these are plain 16-bit values;
// st7789_init_and_fill sends them MSB-first itself).
#define COLOR_RED 0xF800
#define COLOR_GREEN 0x07E0
#define COLOR_BLUE 0x001F

static size_t ui_fill_rows666(void *ctx, uint16_t y, uint16_t rows, uint8_t *out, size_t cap) {
    return pl_ui_compose_rows666((const struct PlUi *)ctx, y, rows, out, cap);
}

#ifdef PL_CORE1_COMPOSE
// Runs on CORE 1 (bead pico-link-naq0): the free function, no PlUi, no allocator.
static size_t __not_in_flash_func(ui_fill_rows666_c1)(void *ctx, uint16_t y, uint16_t rows, uint8_t *out, size_t cap) {
    return pl_compose_rows666((const struct PlComposeFrame *)ctx, y, rows, out, cap);
}
#endif

#ifdef PL_CHASE
// Bead pico-link-0t5h: the chase. `open` runs on core 0 inside the render, with
// the frame's compose description; `release` publishes the watermark. Neither
// may call pl_ui_*. A frame is chased only when it is ONE full-width rect that
// the blit-time compositor owns (navigator frame, 666 panel, field): the rest
// are blitted after the render as before (design 2026-12-10-row-finality.md 7.5).
static struct PlComposeFrame s_chase_compose;
static bool s_chase_active;
static uint32_t s_chase_frames, s_chase_serial;

static void chase_open(void *ctx, const struct PlFrameOpen *f) {
    (void)ctx;
    s_chase_active = false;
    if (!f->has_compose || f->rect_count != 1 || f->rects[0].x != 0 || f->rects[0].w != PANEL_WIDTH ||
        f->px == NULL || f->stride != PANEL_WIDTH) {
        s_chase_serial++;
        return;
    }
    s_chase_compose = f->compose;
    s_chase_active = st7789_chase_begin(f->rects[0].y, f->rects[0].h, ui_fill_rows666_c1, &s_chase_compose, f->px);
    if (s_chase_active) {
        s_chase_frames++;
    } else {
        s_chase_serial++;
    }
}

static void chase_release(void *ctx, uint16_t y) {
    (void)ctx;
    if (s_chase_active) {
        st7789_chase_release(y);
    }
}
#endif

#ifdef PL_XFADE
// Bead pico-link-u4vc.9: the animated Cover transition. Frames are composed by
// core from two pre-composed covers in PSRAM and streamed like any other 666
// blit; see .planning/design/2026-12-13-cover-transition.md. Split (bead
// pico-link-8033) animates its art tile alone, through a column window.
static size_t ui_fill_xfade(void *ctx, uint16_t y, uint16_t rows, uint8_t *out, size_t cap) {
    return pl_ui_xfade_rows666((const struct PlUi *)ctx, y, rows, out, cap);
}
static bool s_xf_on;      // installed: PSRAM region handed to core
static bool s_xf_running; // a transition is between its first prepare and its end
static uint32_t s_xf_prep_us;
static uint64_t s_xf_t0_us; // frame-start time of frame 0
#ifdef PL_DEBUG_REMOTE
extern bool pl_stage_dma_stats(uint32_t *hits, uint32_t *misses); // Rust (ui-ffi)
extern void pl_stage_dma_set_enabled(bool on);                      // Rust (ui-ffi)
// Per-frame records of the running transition, printed after it ends.
typedef struct {
    uint32_t t_us, period_us, c_us, b_us, r_us, hit, miss;
} xf_rec_t;
#define XF_REC_MAX 64u
static xf_rec_t s_xf_rec[XF_REC_MAX];
static uint32_t s_xf_nrec, s_xf_seq;
static struct {
    uint32_t seq, frames, ms_us, prep_us, reason, sd, n, next;
    bool pending;
} s_xf_dump;
#ifdef PL_BLIT_CRC
static bool s_xf_want_crc;
static uint32_t s_xf_crc_frames, s_xf_crc_mism;
static struct PlXfadeWindow s_xf_win; // of the last transition frame

// Debug only: recomposes the frame just sent with the prefetch off (plain CPU
// copies) and compares it with the CRC of the bytes that went out.
static void xf_audit_frame(const struct PlUi *ui, uint32_t sent) {
    static uint8_t s_row[PANEL_WIDTH * 3u] __attribute__((aligned(4)));
    struct PlXfadeWindow win = {0};
    uint32_t crc = 0;
    bool full = pl_ui_xfade_window(ui, &win);
    pl_stage_dma_set_enabled(false);
    for (uint16_t y = win.y; y < win.y + win.h; y++) {
        const size_t got = pl_ui_xfade_rows666(ui, y, 1, s_row, sizeof s_row);
        full = full && got == win.w * 3u;
        crc = st7789_crc32_update(crc, s_row, got);
    }
    pl_stage_dma_set_enabled(true);
    s_xf_crc_frames++;
    s_xf_crc_mism += (full && crc == sent) ? 0u : 1u;
}

// The end frame of a Split transition against the normal compose's tile. The
// window of the last running frame is s_xf_win.
static void xf_check_tile_end(const struct PlUi *ui) {
    static uint8_t s_full[PANEL_WIDTH * 3u] __attribute__((aligned(4)));
    static uint8_t s_row[PANEL_WIDTH * 3u] __attribute__((aligned(4)));
    uint32_t crc = 0, xcrc = 0;
    bool full = true;
    for (uint16_t y = s_xf_win.y; y < s_xf_win.y + s_xf_win.h; y++) {
        full = full && pl_ui_compose_rows666(ui, y, 1, s_full, sizeof s_full) == sizeof s_full &&
               pl_ui_xfade_debug_final_rows666(ui, y, 1, s_row, sizeof s_row) == s_xf_win.w * 3u;
        crc = st7789_crc32_update(crc, s_full + s_xf_win.x * 3u, s_xf_win.w * 3u);
        xcrc = st7789_crc32_update(xcrc, s_row, s_xf_win.w * 3u);
    }
    pl_log("xff: n=%lu crc=%08lx xcrc=%08lx match=%d\r\n", (unsigned long)s_xf_seq, (unsigned long)crc,
           (unsigned long)xcrc, (int)(full && xcrc == crc));
}
#endif
#endif

// Called whenever the state may have left Running: logs the end once.
static void xf_check_end(const struct PlUi *ui) {
    if (!s_xf_running) {
        return;
    }
    struct PlXfadeInfo info = {0};
    pl_ui_xfade_info(ui, &info);
    if (info.phase == 2u) {
        return;
    }
    s_xf_running = false;
    const uint32_t dur_us = s_xf_t0_us != 0 ? (uint32_t)(time_us_64() - s_xf_t0_us) : 0u;
    static const char *const k_reason[] = {"None", "End", "Input", "View", "Power", "BlitFail", "PrepFail", "Toggle", "NewArt"};
    const char *reason = info.last_reason < 9u ? k_reason[info.last_reason] : "?";
    pl_log("ui: xfade end=%s frames=%u ms=%lu prep=%lu\r\n", reason, (unsigned)info.frames,
           (unsigned long)(dur_us / 1000u), (unsigned long)s_xf_prep_us);
#ifdef PL_DEBUG_REMOTE
    s_xf_dump.seq = s_xf_seq;
    s_xf_dump.frames = info.frames;
    s_xf_dump.ms_us = dur_us;
    s_xf_dump.prep_us = s_xf_prep_us;
    s_xf_dump.reason = info.last_reason;
    s_xf_dump.sd = 0;
    {
        uint32_t h = 0, m = 0;
        s_xf_dump.sd = pl_stage_dma_stats(&h, &m) ? 1u : 0u;
    }
    s_xf_dump.n = s_xf_nrec;
    s_xf_dump.next = 0;
    s_xf_dump.pending = true;
#ifdef PL_BLIT_CRC
    pl_log("xfc: n=%lu frames=%lu mism=%lu\r\n", (unsigned long)s_xf_seq, (unsigned long)s_xf_crc_frames,
           (unsigned long)s_xf_crc_mism);
    s_xf_crc_frames = s_xf_crc_mism = 0;
    s_xf_want_crc = info.last_reason == 1u; // the next full-panel normal frame is the end frame
#endif
#endif
}

#ifdef PL_DEBUG_REMOTE
// One or two lines per loop iteration: the log ring is small.
static void xf_dump_step(void) {
    if (!s_xf_dump.pending) {
        return;
    }
    for (int i = 0; i < 2 && s_xf_dump.next < s_xf_dump.n; i++, s_xf_dump.next++) {
        const xf_rec_t *r = &s_xf_rec[s_xf_dump.next];
        pl_log("xf: n=%lu k=%lu t=%lu per=%lu c=%lu b=%lu r=%lu hit=%lu miss=%lu\r\n", (unsigned long)s_xf_dump.seq,
               (unsigned long)s_xf_dump.next, (unsigned long)r->t_us, (unsigned long)r->period_us,
               (unsigned long)r->c_us, (unsigned long)r->b_us, (unsigned long)r->r_us, (unsigned long)r->hit,
               (unsigned long)r->miss);
    }
    if (s_xf_dump.next >= s_xf_dump.n) {
        pl_log("xfs: n=%lu frames=%lu ms=%lu prep=%lu reason=%lu sd=%lu\r\n", (unsigned long)s_xf_dump.seq,
               (unsigned long)s_xf_dump.frames, (unsigned long)(s_xf_dump.ms_us / 1000u),
               (unsigned long)s_xf_dump.prep_us, (unsigned long)s_xf_dump.reason, (unsigned long)s_xf_dump.sd);
        s_xf_dump.pending = false;
    }
}
#endif
#endif

// Sends the damaged band `y..y+h` of the frame just rendered: rows inside
// out->art_y..art_y+art_h composed as 18-bit, the rest from the framebuffer as
// 16-bit. Blocks until the panel has it all. No call may mutate `ui` meanwhile.
#ifdef PL_DEBUG_REMOTE
// Debug builds only (bead pico-link-737a): per-frame sums over the bands, read
// by the "rb:" line below.
static uint32_t s_m_c666_us, s_m_b666_us, s_m_rows666;
#ifdef PL_BUFFERED_FRAME
static uint32_t s_m_bf, s_m_bst_us, s_m_wr_us; // rb: bf / bst / wr
#endif
#ifdef PL_BLIT_CRC
// Per-frame fold of the CRC of what was sent, and (core-1 compose builds) of
// what core 0's own compose path produces for the same strips.
static uint32_t s_m_crc, s_m_ref_crc, s_m_wake_us;
static uint32_t s_a_jobs, s_a_mism, s_a_first_mism_y;
#endif
static bool s_m_bench_frame; // true only while an RBENCH frame is being rendered
#ifdef PL_STAGING_PROBE
#include "stgprobe.h"
#endif
#ifdef PL_STAGE_PROFILE
extern void pl_stage_dma_prof(uint32_t *out, bool reset); // Rust (ui-ffi, feature stage-profile)
#endif
#ifdef PL_ART_PROFILE
// Bead pico-link-0f36: sub-phase timers inside core (see core/src/prof.rs).
extern void pl_prof_install(uint32_t (*clock_us)(void));
extern size_t pl_prof_take(uint32_t *out, size_t cap);
static uint32_t pl_prof_clock_us(void) {
    return time_us_32();
}
#endif
#endif

static void ui_blit_band(const struct PlUi *ui, const struct PlRenderOut *out, uint16_t y, uint16_t h) {
    const pl_art_band_t band = pl_art_band_split(y, h, out->art_y, out->art_h, PANEL_HEIGHT);
    const uint32_t start_us = time_us_32();
    if (band.above.h != 0) {
        st7789_blit_rect(out->px, PANEL_WIDTH, 0, band.above.y, PANEL_WIDTH, band.above.h);
    }
    if (!PL_BOARD_LCD_ART666 || band.art.h == 0) {
        // A band wholly under the art rows is all `below`. The constant lets
        // the linker drop the 18-bit path and strips.
        if (band.below.h != 0) {
            st7789_blit_rect(out->px, PANEL_WIDTH, 0, band.below.y, PANEL_WIDTH, band.below.h);
        }
        return;
    }
    st7789_blit666_stats_t stats;
#ifdef PL_BUFFERED_FRAME
    // ju78 J3: buffer only candidate frames (core flag), whole panel, PSRAM up,
    // and only while compose is not wire-bound (last candidate's compose > 1.25x
    // wire; the first candidate buffers). Anything else streams, unchanged.
    static uint32_t s_cand_compose_us = UINT32_MAX;
    bool buffered = false;
    uint8_t *const bframe = pl_psram_region(PL_PSRAM_FRAME666);
    // pq40: runtime gate from Settings > Debug > Buffered frame (RAM-only, default Off).
    const bool is_cand = pl_ui_debug_buffered(ui) && (out->flags & PL_RENDER_FLAG_BUFFER_CANDIDATE) != 0u && y == 0 && h == PANEL_HEIGHT &&
                         band.art.y == 0 && band.art.h == PANEL_HEIGHT && bframe != NULL && pl_psram_ok();
    bool ok = false;
    if (is_cand) {
        const uint32_t wire_us = st7789_wire_us((uint32_t)PANEL_WIDTH * PANEL_HEIGHT * 3u);
        if (s_cand_compose_us == UINT32_MAX || s_cand_compose_us > wire_us + wire_us / 4u) {
            ok = st7789_blit_rows666_buffered(band.art.y, band.art.h, ui_fill_rows666, (void *)ui, bframe,
                                              PL_PSRAM_FRAME666_SIZE, &stats);
            buffered = ok;
        }
    }
    if (!buffered) {
        ok = st7789_blit_rows666(band.art.y, band.art.h, ui_fill_rows666, (void *)ui, &stats);
    }
    if (is_cand) {
        s_cand_compose_us = stats.compose_us;
    }
#elif defined(PL_CORE1_COMPOSE)
    struct PlComposeFrame compose_frame;
    const bool ok = pl_ui_compose_frame(ui, &compose_frame)
                        ? st7789_blit_rows666_core1(band.art.y, band.art.h, ui_fill_rows666_c1, &compose_frame, &stats)
                        : st7789_blit_rows666(band.art.y, band.art.h, ui_fill_rows666, (void *)ui, &stats);
#else
    const bool ok = st7789_blit_rows666(band.art.y, band.art.h, ui_fill_rows666, (void *)ui, &stats);
#endif
#ifdef PL_BLIT_CRC
    s_m_crc = (s_m_crc * 16777619u) ^ stats.crc;
#ifdef PL_CORE1_COMPOSE
    {
        // Audit: the same strips through core 0's own path (pl_ui_compose_rows666,
        // whole-framebuffer slice), CRC'd the same way.
        static uint8_t s_ref_strip[ST7789_STRIP666_BYTES] __attribute__((aligned(4)));
        uint32_t ref = 0;
        for (uint16_t at = band.art.y; at < band.art.y + band.art.h; at = (uint16_t)(at + ST7789_STRIP666_ROWS)) {
            uint16_t n = (uint16_t)(band.art.y + band.art.h - at);
            n = n < ST7789_STRIP666_ROWS ? n : ST7789_STRIP666_ROWS;
            const size_t got = ui_fill_rows666((void *)ui, at, n, s_ref_strip, sizeof s_ref_strip);
            ref = st7789_crc32_update(ref, s_ref_strip, got);
        }
        s_m_ref_crc = (s_m_ref_crc * 16777619u) ^ ref;
        s_m_wake_us = stats.wake_us;
        s_a_jobs++;
        if (ref != stats.crc) {
            if (s_a_mism++ == 0) {
                s_a_first_mism_y = band.art.y;
            }
        }
    }
#endif
#endif
    if (band.below.h != 0) {
        st7789_blit_rect(out->px, PANEL_WIDTH, 0, band.below.y, PANEL_WIDTH, band.below.h);
    }

#ifdef PL_DEBUG_REMOTE
    s_m_c666_us += stats.compose_us;
    s_m_b666_us += stats.total_us;
    s_m_rows666 += band.art.h;
#ifdef PL_BUFFERED_FRAME
    if (buffered) {
        s_m_bf = 1;
        s_m_bst_us += stats.store_us;
        s_m_wr_us += stats.stream_us;
    }
#endif
    if (ok && s_m_bench_frame) {
        return; // bench frames only: the "rb:" line replaces this log
    }
#endif

    // For the hardware blit-time measurements. Large blits are rare events and
    // each is logged; the 1 Hz progress band is held to one line a second.
    static uint32_t s_last_log_us;
    static uint32_t s_unlogged;
    const uint32_t now_us = time_us_32();
    if (!ok || band.art.h >= 64 || now_us - s_last_log_us >= 1000000u) {
        pl_log("ui: art666 y=%u h=%u compose=%luus blit=%luus frame=%luus rows=%u skipped=%lu%s\r\n",
               (unsigned)band.art.y, (unsigned)band.art.h, (unsigned long)stats.compose_us,
               (unsigned long)stats.total_us, (unsigned long)(now_us - start_us), (unsigned)h,
               (unsigned long)s_unlogged, ok ? "" : " COMPOSE-FAIL");
        s_last_log_us = now_us;
        s_unlogged = 0;
    } else {
        s_unlogged++;
    }
}

// C-owned arena for the Rust allocator, sized per board in board.h. File scope
// so the ESP32 updater personality (esp_updater.c) can use the same memory.
static uint8_t s_ui_heap[PL_BOARD_UI_HEAP_BYTES] __attribute__((aligned(8)));
_Static_assert(PL_BOARD_UI_HEAP_BYTES >= (uint32_t)PL_BOARD_LCD_WIDTH * PL_BOARD_LCD_HEIGHT * 2u + PL_UI_HEAP_NONFB_MIN,
               "board.h UI heap arena smaller than framebuffer + PL_UI_HEAP_NONFB_MIN");

// Bead pico-link-53wk.3: core mirrors the COMMITTED USB audio class only to put
// it into a backup image (key 9). Push it once at boot and again whenever a
// trial commits; 0 = not pushed yet. Classes 1..=2. The 96 kHz toggle rides the status
// event (`hires`, the GET_INFO usb_hires byte); there is no separate load event.
static void push_usb_class_if_changed(struct PlUi *ui) {
    static uint8_t s_pushed;
    static uint8_t s_pushed_status[7];
    pl_usb_class_status_t st;
    pl_usb_class_status(&st);
    if (st.committed != s_pushed && pl_uc_class_valid(st.committed)) {
        // valid = the classes this image runs (1 and 2): a backup never names a class it cannot run.
        s_pushed = st.committed;
        struct PlEvent event = {
            .version = PL_EVENT_ABI_VERSION,
            .tag = PL_EVENT_TAG_USB_CLASS_LOADED,
            .payload = {.usb_class = {.class_id = st.committed}},
        };
        pl_ui_push_event(ui, event);
    }
    // Bead pico-link-53wk.5: the whole state for the Settings row and the
    // one-shot "went back" notice. Only on change (the snapshot is a short
    // interrupt-disabled copy); the first call always pushes.
    static bool s_status_pushed;
    const uint8_t cur[7] = {st.active, st.committed, st.trial, st.last_result, (uint8_t)PL_UC_MODES_SUPPORTED, st.last_trial, st.hires};
    if (s_status_pushed && memcmp(cur, s_pushed_status, sizeof cur) == 0) {
        return;
    }
    s_status_pushed = true;
    memcpy(s_pushed_status, cur, sizeof cur);
    struct PlEvent status = {
        .version = PL_EVENT_ABI_VERSION,
        .tag = PL_EVENT_TAG_USB_CLASS_STATUS,
        .payload = {.usb_class_status = {.active = cur[0], .committed = cur[1], .trial = cur[2], .last_result = cur[3], .modes_supported = cur[4], .last_trial = cur[5], .hires = cur[6]}},
    };
    pl_ui_push_event(ui, status);
}

#if PL_BLE_CONTROL
// Bead pico-link-l838.4: mirror the allow window and bonded phones into core
// (HOST_OP 28/29 gating, the library phones tail, the button action). The first
// push also tells core this build has BLE control; a build without it never
// pushes, so core hides the ops and the tail.
static void push_phones_if_changed(struct PlUi *ui) {
    static uint32_t s_gen;
    pl_ble_phones_t ph;
    uint32_t gen = pl_ble_control_phones(&ph);
    if (gen == 0 || gen == s_gen) {
        return;
    }
    s_gen = gen;
    struct PlEvent event = {.version = PL_EVENT_ABI_VERSION, .tag = PL_EVENT_TAG_PHONES_CHANGED};
    event.payload.phones.window_open = ph.window_open ? 1 : 0;
    event.payload.phones.confirm_gen = ph.confirm_gen;
    event.payload.phones.count = ph.count;
    for (uint8_t i = 0; i < ph.count && i < 4; i++) {
        event.payload.phones.phones[i].slot = ph.phones[i].slot;
        event.payload.phones.phones[i].flags = ph.phones[i].flags;
        event.payload.phones.phones[i].id_tail[0] = ph.phones[i].id_tail[0];
        event.payload.phones.phones[i].id_tail[1] = ph.phones[i].id_tail[1];
    }
    pl_ui_push_event(ui, event);
}
#endif

int main(void) {
    // Bead pico-link-okx (F4): THE literal first statement of main() --
    // snapshots watchdog_hw->reason/scratch[] before anything else in this
    // firmware (including pl_log_ring_init() right below) can run and
    // possibly disturb them. See watchdog_sup.h's doc comment on this call.
    pl_wdt_capture_boot_reason();

    // Bead pico-link-okx (F1): zero the console byte ring before ANYTHING
    // else -- pl_log()/pl_log_locked() push into it unconditionally, and
    // nothing downstream of this line may call either before it has run.
    // Bead pico-link-okx (F3b): "zero" is no longer quite right -- see this
    // function's own doc comment in pl_log_ring.h. A warm reset now KEEPS
    // whatever backlog didn't get drained before the reset happened.
    pl_log_ring_init();

    // Bead pico-link-zj1c.14: ESP32 updater mode is a separate boot
    // personality, chosen before PSRAM, audio, BTstack and the ESP32 EN pulse
    // (pl_bt_transport_early below) so none of them touch the coprocessor. The
    // flag is consumed here: the next boot is normal firmware unless the web
    // asks again or an interrupted ESP32 write left its in-progress record set
    // (bead pico-link-zj1c.19; B at boot escapes). See esp_updater.h.
    {
        const pl_esp_boot_t esp_boot = pl_esp_updater_boot_decision();
        if (esp_boot != PL_ESP_BOOT_NORMAL) {
            pl_esp_updater_main(s_ui_heap, sizeof s_ui_heap, esp_boot); // never returns
        }
    }

    // Bead pico-link-okx (F3b): note the recovery explicitly, as the VERY
    // FIRST thing pushed into the ring this boot -- pl_log() is safe to call
    // this early (it only pushes bytes into the ring, see its own doc
    // comment; no USB/stdio init required). Because the ring is strictly
    // FIFO, this line (and therefore every byte still queued from the
    // previous boot) is guaranteed to drain BEFORE the "=== pico_link
    // firmware boot ===" banner a few lines down, giving a reader a clear
    // marker for where the surviving backlog ends and this boot begins.
    if (pl_log_ring_recovered_backlog()) {
        pl_log("log-ring: recovered %lu unread byte(s) from the previous session (warm reset)\r\n",
               (unsigned long)pl_log_ring_recovered_backlog_bytes());
    }

#ifndef PL_DIAG_SKIP_BT
    pl_bt_transport_early();
#endif

    // Bead pico-link-24wp.9: PSRAM bring-up. MUST be here: nothing else is
    // running yet (no USB/radio IRQs, core1 not launched, no flash writes)
    // and QMI direct mode briefly disables XIP. Failure just disables art.
    // See psram.h / .planning/design/2026-12-06-psram-bringup.md D3.
#if PL_BOARD_HAS_PSRAM
    pl_psram_init();
    pl_psram_log_boot_result();
#endif
    // After PSRAM: the JEDEC read also exercises the SDK's M1 save/restore.
    pl_flash_clk_boot_log();

    // M3: this project now owns TinyUSB's init/task loop (see
    // CMakeLists.txt linking `tinyusb_device`, and tusb_config.h/
    // usb_descriptors.c/.h's module docs). stdio_init_all() below still
    // wires up the CDC console through pico_stdio_usb's stdio_usb.c, but
    // that code now ASSERTS tud_inited() rather than calling tusb_init()
    // itself -- so this call has to come first, and tud_task() has to be
    // pumped by this file's superloop from here on (pico_stdio_usb's own
    // background low-priority-IRQ tud_task() driver is compiled out once
    // LIB_TINYUSB_DEVICE is set).
    tusb_rhport_init_t dev_init = {
        .role = TUSB_ROLE_DEVICE,
        .speed = TUSB_SPEED_AUTO,
    };
    // Bead pico-link-53wk.2: the USB audio class is fixed before tusb_init()
    // (usb_class.h). That needs the settings store, so open it here -- TLV
    // instance only, no BTstack HCI state (persist.h, pl_persist_open); the
    // link-key DB and the record loads stay in pl_persist_init() under
    // pl_bt_init(). Reads PL:S:12, applies the migration pin and the trial
    // rules, and may write the record (single core, radio not started).
    pl_persist_open();
    bool uac_trial_boot = false;
    // Bead pico-link-f1rf.10: the previous boot's uptime/class record, read
    // BEFORE the class decision (the panic record has no uptime and is only
    // reported later). True = a committed Hi-res class crashed early twice.
    const bool uac_crash_revert = pl_boot_health_begin();
    bool uac_hires = false;
    const uint8_t uac_class = pl_persist_usb_class_boot(&uac_trial_boot, uac_crash_revert, &uac_hires);
    // Bead pico-link-f1rf.9/.4/.16.8: pick the PCM ring rate/capacity from the resolved
    // (class, 96 kHz) pair before USB and the UI start: 96 kHz (64 KiB logical)
    // when 96 kHz is offered, else 48 kHz (32 KiB), where the ring behaves exactly
    // as before. INTERIM BRIDGE (until H2, f1rf.16.3): the only 96 kHz descriptor
    // set is the one-rate UAC2 one, so (UAC2, on) maps to PL_UAC2_HIRES and
    // (UAC1, on) stays plain 48 kHz UAC1 (stored and reported, not offered).
    // The toggle is false without PL_HIRES_USB.
    const pl_uac_mode_t uac_mode = uac_class == PL_UC_CLASS_UAC1 ? PL_UAC1 : (uac_hires ? PL_UAC2_HIRES : PL_UAC2);
    pl_usb_uac_mode_init(uac_mode);
    // bit 7 = 96 kHz offered (usb_class_logic.h pl_uc_run_byte): what the NEXT boot's
    // crash rule reads; recorded from what the descriptors really offer.
    pl_boot_health_set_class(pl_uc_run_byte(pl_usb_class_id(), pl_usb_hires_offered()));
    (void)pl_pcm_set_rate_hz(pl_usb_uac_rate_hz());
    pl_usb_audio_rate_init(pl_pcm_rate_hz()); // f1rf.16.2: the runtime ring-rate switch starts from the boot rate
    pl_usb_class_trial_begin(uac_trial_boot);
    tusb_init(BOARD_TUD_RHPORT, &dev_init);

    // Bead pico-link-yw8j.5 (temporary instrument): second shared handler on
    // USBCTRL_IRQ, after the DCD's, recording EP0 buffer-control state per USB
    // IRQ. Compiled out unless PL_NP_E0_TIMING.
    pl_ep0_dbg_init();

    // Bead pico-link-okx (D12): turns on the RP2350's SOF hardware
    // interrupt via TinyUSB's public SOF_CONSUMER_USER path (this build's
    // AUDIO_FEEDBACK_METHOD_DISABLED means nothing else requests it -- see
    // usb_pump.c's tud_sof_cb doc comment for the full chain, verified by
    // reading pico-sdk 2.1.1's usbd.c/audio_device.c/dcd_rp2040.c). Needed
    // for the s_sof_isr_count instrument; not needed by anything else in
    // this firmware. (This used to say sof_phase_hist -- bead pico-link-wbq
    // deleted that histogram as a structurally dead instrument, but the SOF
    // callback is still needed, now for pico-link-2ap's ISO-OUT
    // discriminator. Corrected under pico-link-8er.) Must run after tusb_init() (usbd_sof_enable asserts
    // the stack is initialized).
    //
    // Bead pico-link-1av: this call ALONE does not survive enumeration --
    // usbd.c's configuration_reset() (called on the first real
    // SET_CONFIGURATION, and on every subsequent bus reset) tu_varclr()s
    // the whole _usbd_dev struct, wiping the sof_consumer bit this sets.
    // Kept here anyway so s_sof_isr_count has data even before the
    // first enumeration; usb_pump.c's tud_mount_cb() override is the call
    // that actually keeps it armed post-enumeration -- see that function's
    // doc comment for the full chain.
    tud_sof_cb_enable(true);

    // Bead pico-link-tfj: brings up pl_usb_mutex and the 1ms-timer/0xC0-IRQ
    // worker that services tud_task() from here on. This firmware no
    // longer calls tud_task() from the superloop at all (see below).
    pl_usb_pump_init();

    stdio_init_all();

    // Give a host-side terminal a moment to attach after CDC enumerates,
    // so the boot banner below isn't lost before anyone is listening.
    sleep_ms(1500);

    pl_log("\r\n=== pico_link firmware boot ===\r\n");
    pl_log("board: " PL_BOARD_NAME "\r\n");
    pl_log("pico-sdk owns main(); ui-ffi (Rust core) linked in over FFI.\r\n");

    // Bead pico-link-ufh: classify *why* the board booted (power-on vs. an
    // unattributed hardware watchdog expiry vs. a deliberate
    // watchdog_reboot). Bead pico-link-okx (F4): the register read this
    // used to do live now happened at the top of this function via
    // pl_wdt_capture_boot_reason() -- this call only formats that snapshot,
    // so it is no longer racing pl_wdt_arm()'s scratch[4] stamp. Kept here
    // (before pl_panic_report_and_clear(), below) purely for boot-log
    // ordering: it peeks the ALREADY-CAPTURED scratch[0] value to avoid
    // double-reporting a supervised WDT trip that pl_panic_report_and_clear()
    // is about to print in full.
    pl_wdt_report_boot_reason();

    // bd pico-link-gap: report (and clear) a panic record left by the
    // reboot that just happened, if there is one. Placed here -- after the
    // CDC attach-grace sleep above, before anything else that could itself
    // panic -- so the report has the best chance of a listener actually
    // being attached, and so it isn't lost underneath later boot output.
    // Also handles the pico-link-ufh watchdog-trip breadcrumb (PL_PANIC_MAGIC_WDT).
    pl_panic_report_and_clear();

    // Panel bring-up itself is proven on real hardware as of M1b (bd
    // pico-link-cz0.2). An earlier version of this M2 session's main.c
    // dropped the RGB staging fills entirely, on the mistaken assumption
    // they were purely a bring-up diagnostic -- they are NOT. st7789_init()
    // only brings up the GPIO/SPI peripheral; the actual panel bring-up
    // (hardware reset, SLPOUT, COLMOD, MADCTL, INVON, the initial CASET/
    // RASET address window (now set via st7789_set_window on every blit,
    // not once -- see st7789_blit_rect, pico-link-7h5.7), DISPON, and
    // turning the backlight on) all lives inside
    // st7789_init_and_fill -- see st7789.c. Dropping that call left the
    // panel held in reset with the backlight off: st7789_blit_framebuffer
    // was still dutifully DMA'ing pixels, just into a panel that was never
    // taken out of reset. This cost a real debugging detour during M2's
    // Bluetooth bring-up (bd pico-link-cz0.3) before the camera+CDC
    // evidence pointed back here, not at BT at all. One fill call, no hold
    // sleep -- the multi-second colour-hold loop is still gone (a real
    // simplification, not the bug), just not the fill itself.
#if PL_BOARD_HAS_DISPLAY
    st7789_init(spi1);
    pl_log("st7789_init OK (SPI1, DC=%d CS=%d SCK=%d MOSI=%d RST=%d BL=%d, %d Hz)\r\n",
           ST7789_PIN_DC, ST7789_PIN_CS, ST7789_PIN_SCK, ST7789_PIN_MOSI, ST7789_PIN_RST, ST7789_PIN_BL,
           ST7789_INIT_BAUDRATE_HZ);
    st7789_init_and_fill(spi1, 0x0000); // black -- the Rust UI's first render replaces this immediately
    pl_log("st7789_init_and_fill OK -- panel out of reset, backlight on\r\n");
#else
    pl_log("headless board: no display, buttons or PSRAM\r\n");
#endif

#ifdef PL_DIAG_COLOR_TEST
    // Reusable diagnostic (off by default -- enable with a real CMake
    // option, `cmake -B build -DPL_DIAG_COLOR_TEST=ON`, see
    // firmware/CMakeLists.txt; NOT via CMAKE_C_FLAGS, which replaces
    // rather than appends to the pico-sdk toolchain file's seeded
    // -mcpu/-march flags -- pico-link-ukk): an exposure-immune
    // relative colour test, first run for pico-link-14l. Top half of the
    // panel in the theme BACKGROUND constant (core/src/render/theme.rs:47,
    // Rgb565::new(1,4,4) -> raw 0x0884), bottom half in pure white 0xFFFF,
    // one photograph, compare the two halves to each other WITHIN that
    // frame -- absolute webcam RGB swings with auto white balance between
    // captures, but two patches in one frame are directly comparable. Halts
    // here (never reaches BT/the Rust UI) so the pattern stays on screen for
    // the camera. Result banked on pico-link-14l: BACKGROUND photographed as
    // a clearly saturated blue (sampled ~RGB(128,183,243), channel spread
    // ~115) against the white half's near-neutral ~RGB(207,214,221),
    // channel spread ~14 -- BACKGROUND is nowhere near white, so colour is
    // not washed out/inverted to white on this panel.
    static uint16_t s_color_test_buf[PANEL_WIDTH * PANEL_HEIGHT];
    for (int y = 0; y < PANEL_HEIGHT; y++) {
        uint16_t color = (y < PANEL_HEIGHT / 2) ? 0x0884 : 0xFFFF;
        for (int x = 0; x < PANEL_WIDTH; x++) {
            s_color_test_buf[y * PANEL_WIDTH + x] = color;
        }
    }
    st7789_blit_framebuffer(spi1, s_color_test_buf, PANEL_WIDTH * PANEL_HEIGHT);
    pl_log("PL_DIAG_COLOR_TEST: blitted half-BACKGROUND(0x0884)/half-WHITE(0xFFFF) -- halting\r\n");
    while (true) {
        tight_loop_contents();
    }
#endif

#ifdef PL_DIAG_MADCTL_TEST
    // Reusable diagnostic (off by default -- enable with a real CMake
    // option, `cmake -B build -DPL_DIAG_MADCTL_TEST=ON`, see
    // firmware/CMakeLists.txt; NOT via CMAKE_C_FLAGS -- pico-link-ukk).
    // Diagnostic for pico-link-zzq: the merged 0xA0 "rotation" fix (bd
    // pico-link-g7o) actually MIRRORS the panel, and both the earlier 0x60
    // and 0xA0 attempts were judged by rotating a blurry photo until text
    // read upright -- a broken measurement, since mirrored and 180-rotated
    // text look identical in a low-res frame. This cycles all four pure-
    // rotation MADCTL candidates and renders an ASYMMETRIC CORNER PATTERN
    // for each, so a single photo per candidate settles rotation vs.
    // mirroring unambiguously by which corner holds which colour -- no
    // text, no photo-rotating, no correlating against a timestamp.
    //
    // Software framebuffer layout (fixed, independent of MADCTL -- MADCTL
    // only changes how the panel maps this raster onto physical pixels):
    //   top-left    (x<120,y<120): RED,   with N small black dots encoding
    //                              the candidate index (N = 1..4) so the
    //                              candidate is readable from the RED
    //                              corner alone, wherever that corner ends
    //                              up physically.
    //   top-right   (x>=120,y<120): GREEN
    //   bottom-left (x<120,y>=120): BLUE
    //   bottom-right(x>=120,y>=120): WHITE
    // A true rotation permutes the four corners cyclically (or by 180) and
    // preserves each corner's own content orientation-invariant identity
    // (still a solid colour block, dots still legible in the RED one). A
    // mirror instead swaps two ADJACENT corners while leaving the other
    // pair fixed on one axis -- e.g. RED and GREEN trade places but BLUE
    // and WHITE do not (or vice versa) -- which is the tell.
    static const uint8_t s_madctl_candidates[4] = {0x00, 0x60, 0xA0, 0xC0};
    static uint16_t s_madctl_test_buf[PANEL_WIDTH * PANEL_HEIGHT];
    // Bead pico-link-okx (F2b): converted from printf to pl_log for
    // consistency with the rest of this firmware's console output --
    // low-priority (this is a diagnostic-only build path), done to keep
    // this the last raw printf() call site.
    pl_log("PL_DIAG_MADCTL_TEST: cycling MADCTL 0x00/0x60/0xA0/0xC0, ~5s each, corner pattern\r\n");
    while (true) {
        for (int idx = 0; idx < 4; idx++) {
            uint8_t madctl = s_madctl_candidates[idx];
            st7789_set_madctl(madctl);
            // Reissue CASET/RASET after every MADCTL change -- see
            // st7789_reset_window's doc comment. Testing the hypothesis that
            // the sliver artifact seen on the MY-set candidates (0xA0, 0xC0)
            // is a stale address-counter state from changing scan direction
            // without reissuing the window, not a GRAM offset that needs
            // compensating (an x-offset sweep at 0/20/40/60/80 did not clean
            // it up -- see bead comments).
            st7789_reset_window();

            for (int y = 0; y < PANEL_HEIGHT; y++) {
                for (int x = 0; x < PANEL_WIDTH; x++) {
                    uint16_t color;
                    if (x < PANEL_WIDTH / 2 && y < PANEL_HEIGHT / 2) {
                        color = COLOR_RED;
                    } else if (x >= PANEL_WIDTH / 2 && y < PANEL_HEIGHT / 2) {
                        color = COLOR_GREEN;
                    } else if (x < PANEL_WIDTH / 2 && y >= PANEL_HEIGHT / 2) {
                        color = COLOR_BLUE;
                    } else {
                        color = 0xFFFF; // white
                    }
                    s_madctl_test_buf[y * PANEL_WIDTH + x] = color;
                }
            }
            // Stamp (idx+1) black dots inside the RED quadrant, well clear
            // of its edges, 12px squares on a 20px pitch starting at (20,20).
            for (int dot = 0; dot <= idx; dot++) {
                int ox = 20 + dot * 20;
                int oy = 20;
                for (int dy = 0; dy < 12; dy++) {
                    for (int dx = 0; dx < 12; dx++) {
                        s_madctl_test_buf[(oy + dy) * PANEL_WIDTH + (ox + dx)] = 0x0000;
                    }
                }
            }

            st7789_blit_framebuffer(spi1, s_madctl_test_buf, PANEL_WIDTH * PANEL_HEIGHT);
            pl_log("PL_DIAG_MADCTL_TEST: candidate %d/4 -- MADCTL=0x%02X, %d dot(s) in RED corner\r\n",
                   idx + 1, madctl, idx + 1);

            sleep_ms(5000);
        }
    }
#endif

#ifdef PL_DIAG_WINDOW_TEST
    // Reusable diagnostic (off by default -- enable with a real CMake
    // option, `cmake -B build -DPL_DIAG_WINDOW_TEST=ON`, see
    // firmware/CMakeLists.txt; NOT via CMAKE_C_FLAGS -- pico-link-ukk).
    // pico-link-7h5.1 (M-1, blocking hardware measurement for the
    // damage-rect design, .planning/design/2026-09-06-damage-rect-render-
    // and-partial-blit.md section 7.3): MADCTL is 0x60 (MV set), so
    // CASET/RASET may address the PANEL's axes, not the framebuffer's --
    // a framebuffer row band is not necessarily a RASET range. This paints
    // ONE off-centre, NON-SQUARE band via an EXPLICIT raw CASET/RASET pair
    // (st7789_diag_fill_window, bypassing the once-at-init window entirely)
    // and halts so it can be photographed. A centred square would prove
    // almost nothing; this rect is deliberately off-centre on both axes
    // and non-square so an axis swap, a mirror, or an offset are all
    // visually distinguishable in one photo.
    //
    // Intended framebuffer rect (raw values issued to CASET/RASET, NO
    // MADCTL/axis correction applied -- that correction is the unknown
    // this diagnostic measures): x in [160,209] (50px wide), y in [15,154]
    // (140px tall) -- right-of-centre, upper-biased, tall-narrow. Rest of
    // the panel is a contrasting dark navy so the band's edges are sharp.
    const uint16_t band_x0 = 160, band_x1 = 209; // 50px wide
    const uint16_t band_y0 = 15, band_y1 = 154;  // 140px tall
    pl_log("PL_DIAG_WINDOW_TEST: full-panel fill 0x0010 (dark navy) via raw window [0,239]x[0,239]\r\n");
    st7789_diag_fill_window(0, 0, PANEL_WIDTH - 1, PANEL_HEIGHT - 1, 0x0010);
    pl_log("PL_DIAG_WINDOW_TEST: band fill 0xFFFF (white) via raw window "
           "CASET=[%u,%u] RASET=[%u,%u] (framebuffer-rect intent: x0=%u w=%u y0=%u h=%u)\r\n",
           band_x0, band_x1, band_y0, band_y1, band_x0, (unsigned)(band_x1 - band_x0 + 1), band_y0,
           (unsigned)(band_y1 - band_y0 + 1));
    st7789_diag_fill_window(band_x0, band_y0, band_x1, band_y1, 0xFFFF);
    pl_log("PL_DIAG_WINDOW_TEST: halted for photograph\r\n");
    while (true) {
        tight_loop_contents();
    }
#endif

#ifdef PL_DIAG_LDAC_BENCH
    // Reusable diagnostic (off by default -- enable with a real CMake
    // option, `cmake -B build -DPL_DIAG_LDAC_BENCH=ON`, see
    // firmware/CMakeLists.txt; NOT via CMAKE_C_FLAGS, which replaces
    // rather than appends to the pico-sdk toolchain file's seeded
    // -mcpu/-march flags -- pico-link-ukk), bead pico-link-cz0.5.4
    // (LDAC L0). Pure CPU/heap measurement: no display, no BT, no A2DP --
    // runs before pl_ui_create()/cyw43_arch_init() below so nothing else is
    // competing for CPU or heap during the measurement. Deliberately does
    // NOT halt afterward (unlike PL_DIAG_COLOR_TEST/PL_DIAG_MADCTL_TEST
    // above) -- falls through into the normal boot flow so
    // pl_debug_remote_poll() keeps servicing the main loop and a `BOOTSEL`
    // CDC command still works for the NEXT reflash. A halted board cannot
    // respond to CDC BOOTSEL (debug_remote only polls from a live main
    // loop -- see debug_remote.h), which cost a physical BOOTSEL press
    // once already during this bead's own measurement.
    pl_ldac_bench_run();
    pl_log("PL_DIAG_LDAC_BENCH: done, continuing normal boot\r\n");
#endif

#ifdef PL_DIAG_APTX_BENCH
    pl_aptx_bench_run();
#endif

    // --- The Rust UI ---
#ifdef PL_DIAG_AAC_BENCH
    pl_aac_bench_run(s_ui_heap, sizeof s_ui_heap);
#endif
    struct PlUi *ui = pl_ui_create(PANEL_WIDTH, PANEL_HEIGHT, s_ui_heap, sizeof s_ui_heap);
#ifdef PL_BUFFERED_FRAME
    pl_ui_set_debug_buffered_available(ui, true); // no-op on NULL; enables Settings > Debug
#endif
    if (ui == NULL) {
        // The panic record was already cleared above (pl_panic_report_and_clear),
        // so rebooting would loop forever. Serviced halt instead: red panel,
        // keep draining the log so this message is readable, keep USB up
        // (tud_task runs on the worker IRQ) so BOOTSEL reflash still works.
        if (PL_BOARD_HAS_DISPLAY) {
            st7789_diag_fill_window(0, 0, PANEL_WIDTH - 1, PANEL_HEIGHT - 1, 0xF800);
        }
        PlHeapStats hs = {0};
        pl_ui_heap_stats(&hs);
        pl_log("pl_ui_create FAILED (arena=%lu bytes passed, need >= %lu) -- halting, log still serviced\r\n",
               (unsigned long)sizeof s_ui_heap,
               (unsigned long)((uint32_t)PANEL_WIDTH * PANEL_HEIGHT * 2u + PL_UI_HEAP_NONFB_MIN));
        while (true) {
            pl_log_ring_drain();
            sleep_ms(10);
        }
    }
    pl_log("pl_ui_create OK (heap arena %lu bytes)\r\n", (unsigned long)sizeof s_ui_heap);
    pl_log("pcm ring: %lu Hz, %lu B\r\n", (unsigned long)pl_pcm_rate_hz(), (unsigned long)pl_pcm_capacity_bytes());
    // With the capability, art frames leave key pixels in the framebuffer and
    // those rows are composed at blit time (ui_blit_band). Without it core
    // composes the art into the framebuffer itself.
    bool art666_on = PL_BOARD_LCD_ART666;
    pl_ui_set_panel_caps(ui, art666_on ? PL_PANEL_CAP_ART666 : 0u);
    pl_log("ui: panel art666=%d\r\n", (int)art666_on);
    if (art666_on) {
        // Bead pico-link-u4vc.3: prefetch the next art row by DMA (Rgb888 666 path only).
        (void)pl_stage_dma_init();
    }
#ifdef PL_XFADE
    {
        uint8_t *xf = pl_psram_region(PL_PSRAM_XFADE);
        s_xf_on = art666_on && xf != NULL && pl_psram_ok() && pl_ui_xfade_install(ui, xf, PL_PSRAM_XFADE_SIZE);
        pl_log("ui: xfade %s\r\n", s_xf_on ? "available" : "off");
    }
#endif
    // No joystick means no Left/Right: core edits value rows with the knob.
    pl_ui_set_input_caps(ui, PL_BOARD_HAS_DPAD ? 0u : PL_INPUT_CAP_KNOB_ONLY);

#if PL_BOARD_HAS_BUTTONS
    pl_link_input_init();
    pl_log("pl_link_input_init OK\r\n");
#endif

    // T2 of the media-keys epic (pico-link-47z.2) -- the USB HID
    // consumer-control ring/drain/safety-timeout. No AVRCP wiring yet
    // (T3, pico-link-47z.3): the only producer today is debug_remote.c's
    // "MEDIA ..." console commands. See media_keys.h's module doc.
    pl_media_keys_init();
    pl_log("pl_media_keys_init OK\r\n");

    // Bead pico-link-4v2.2 (VT2 of the volume-sync epic pico-link-4v2):
    // the canonical volume state/loop-rule/circuit-breaker module. No
    // real producer wired yet (T3/T4) -- only debug_remote.c's "VOL SET"
    // console command drives it today, via pl_volume_debug_set(). See
    // volume.h's module doc.
    pl_volume_init();
    pl_log("pl_volume_init OK\r\n");

    // --- M2: bring the radio up ---
    //
    // cyw43_arch_init() claims the SPI/PIO/DMA resources the bead's banked
    // hardware evidence already proved work (read32_swapped round-trip),
    // then pl_bt_init() registers BTstack's packet handler and asks for
    // HCI_POWER_ON -- see bt.c's module doc for why this is expected to
    // succeed where three earlier Rust-first sessions could not.
    //
    // Deliberately core0-only, matching USBPods' own working reference
    // (read from a scratch clone outside this repo -- its core1 is
    // launched for nothing BTstack/cyw43-related; core1 never runs there
    // either) rather than inventing a different core split, per this
    // bead's 15-minute precondition.
#ifndef PL_DIAG_SKIP_BT
    if (!pl_bt_transport_init()) {
        while (true) {
            tight_loop_contents();
        }
    }

    pl_bt_init(ui);

    // Bead pico-link-qivj.5 (S11): push the PL:S:0 boot snapshot into core,
    // if one was persisted -- thread context, before the superloop, same
    // context a2dp.c's own direct pl_ui_push_event calls use. No-op (core
    // keeps its own default) if pl_persist_boot_display_settings() returns
    // false -- see that function's doc comment for every reason it can.
    {
        uint8_t boot_display_mode;
        uint16_t boot_display_timeout_s;
        uint8_t boot_saver_bright;
        uint8_t boot_saver_connected;
        uint8_t boot_saver_speed;
        if (pl_persist_boot_display_settings(
                &boot_display_mode, &boot_display_timeout_s, &boot_saver_bright, &boot_saver_connected, &boot_saver_speed
            )) {
            struct PlEvent event = {
                .version = PL_EVENT_ABI_VERSION,
                .tag = PL_EVENT_TAG_DISPLAY_SETTINGS_LOADED,
                .payload = {.display_settings =
                                {.mode = boot_display_mode,
                                 .timeout_s = boot_display_timeout_s,
                                 .saver_bright = boot_saver_bright,
                                 .saver_connected = boot_saver_connected,
                                 .saver_speed = boot_saver_speed}},
            };
            pl_ui_push_event(ui, event);
        }
    }

    // Bead pico-link-8pp1.4 (S3): push the PL:S:1 boot snapshot into core
    // (for a future Settings row/picker, S4) AND apply it live to the
    // resync trim -- UNLIKE the display-settings block above, core has no
    // run loop of its own that touches a2dp.c, so C must apply this one
    // itself (see core/src/audio.rs's module doc). No-op apply (a2dp.c
    // keeps its compiled-in default, Low) if pl_persist_boot_cushion_
    // policy() returns false -- see that function's doc comment for every
    // reason it can.
    {
        uint8_t boot_cushion_policy;
        if (pl_persist_boot_cushion_policy(&boot_cushion_policy)) {
            pl_a2dp_set_cushion_policy(boot_cushion_policy);
            struct PlEvent event = {
                .version = PL_EVENT_ABI_VERSION,
                .tag = PL_EVENT_TAG_CUSHION_POLICY_LOADED,
                .payload = {.cushion_policy = {.policy = boot_cushion_policy}},
            };
            pl_ui_push_event(ui, event);
        }
    }

    // Bead pico-link-d42g.3 (F3), design `.planning/design/2026-09-25-
    // adaptive-floor.md` sec 2/4: push the PL:S:2 boot snapshot into core
    // (for a future Settings row/picker, F4) AND apply it live to the LDAC
    // encoder -- same "core has no run loop of its own" reasoning as the
    // PL:S:1 block above. No-op apply (codec_ldac.c keeps its compiled-in
    // default, rung 4 = 330 kbps) if pl_persist_boot_abr_floor() returns
    // false -- see that function's doc comment for every reason it can.
    {
        uint8_t boot_abr_floor;
        if (pl_persist_boot_abr_floor(&boot_abr_floor)) {
            pl_codec_ldac_set_floor(boot_abr_floor);
            struct PlEvent event = {
                .version = PL_EVENT_ABI_VERSION,
                .tag = PL_EVENT_TAG_ABR_FLOOR_LOADED,
                .payload = {.abr_floor = {.floor = boot_abr_floor}},
            };
            pl_ui_push_event(ui, event);
        }
    }

    // Bead pico-link-3eic: push the PL:S:5 brightness into core. No record
    // (including every pre-existing install) leaves core's 100%.
    {
        uint8_t boot_brightness;
        if (pl_persist_boot_brightness(&boot_brightness)) {
            struct PlEvent event = {
                .version = PL_EVENT_ABI_VERSION,
                .tag = PL_EVENT_TAG_SCREEN_BRIGHTNESS_LOADED,
                .payload = {.screen_brightness = {.percent = boot_brightness}},
            };
            pl_ui_push_event(ui, event);
        }
    }

    // Bead pico-link-0o7o: push the PL:S:10 audio-warnings flag into core.
    // Nothing is pushed while Off, core's default.
    {
        uint8_t boot_audio_warnings;
        if (pl_persist_boot_audio_warnings(&boot_audio_warnings)) {
            struct PlEvent event = {
                .version = PL_EVENT_ABI_VERSION,
                .tag = PL_EVENT_TAG_AUDIO_WARNINGS_LOADED,
                .payload = {.audio_warnings = {.on = boot_audio_warnings}},
            };
            pl_ui_push_event(ui, event);
        }
    }

    // Bead pico-link-dag6.6: apply the PL:S:13 hide-USB-audio flag (the policy's
    // runtime switch) and push it into core for the row and the backup. Nothing is
    // pushed while Off, core's default.
    {
        uint8_t boot_usb_hide;
        if (pl_persist_boot_usb_hide(&boot_usb_hide)) {
            pl_usb_hide_set_enabled(true);
            struct PlEvent event = {
                .version = PL_EVENT_ABI_VERSION,
                .tag = PL_EVENT_TAG_USB_HIDE_LOADED,
                .payload = {.usb_hide = {.on = boot_usb_hide}},
            };
            pl_ui_push_event(ui, event);
        }
    }

    // Bead pico-link-l838.22.4: push the PL:S:14 phone-control flag into core. Only
    // while Off: On is core's default. (C applied it to BLE in pl_ble_control_init.)
    {
        uint8_t boot_phone_control;
        if (pl_persist_boot_phone_control(&boot_phone_control)) {
            struct PlEvent event = {
                .version = PL_EVENT_ABI_VERSION,
                .tag = PL_EVENT_TAG_PHONE_CONTROL_LOADED,
                .payload = {.phone_control = {.on = boot_phone_control}},
            };
            pl_ui_push_event(ui, event);
        }
    }

    // Bead pico-link-g40i.4: push the PL:S:11 button map into core. No record
    // leaves core's defaults. All boards: a restored backup carries it.
    {
        uint8_t map[3];
        if (pl_persist_boot_button_map(map)) {
            struct PlEvent event = {
                .version = PL_EVENT_ABI_VERSION,
                .tag = PL_EVENT_TAG_BUTTON_MAP_LOADED,
                .payload = {.button_map = {.single = map[0], .double_press = map[1], .hold = map[2]}},
            };
            pl_ui_push_event(ui, event);
        }
    }

    // Bead pico-link-53wk.3: tell core the committed USB audio class (backup
    // key 9). Pushed again from the superloop when a trial commits.
    push_usb_class_if_changed(ui);

    // Bead pico-link-24wp.23: push the PL:S:4 NOW PLAYING settings byte into
    // core -- persist-only, nothing to apply on the C side. No-op (core keeps
    // its defaults) if pl_persist_boot_np_settings() returns false.
    {
        uint8_t boot_np_settings;
        uint8_t boot_np_view_percent;
        uint8_t boot_np_level_meter;
        uint8_t boot_np_status_bar;
        if (pl_persist_boot_np_settings(&boot_np_settings, &boot_np_view_percent, &boot_np_level_meter, &boot_np_status_bar)) {
            struct PlEvent event = {
                .version = PL_EVENT_ABI_VERSION,
                .tag = PL_EVENT_TAG_NOW_PLAYING_SETTINGS_LOADED,
                .payload = {.now_playing_settings = {.packed = boot_np_settings,
                                                     .view_percent = boot_np_view_percent,
                                                     .level_meter = boot_np_level_meter,
                                                     .status_bar = boot_np_status_bar}},
            };
            pl_ui_push_event(ui, event);
            pl_np_itf_note_settings(boot_np_settings);
        }
    }

#ifdef PL_ENCODER_ON_CORE1
    // Bead pico-link-nli.4 (G3, epic pico-link-nli): launch core1 into the
    // LDAC encoder loop, after cyw43/BTstack init per design sec 8 -- core1
    // runs forever from here on (design sec 4.2, no corresponding stop
    // call). PL_STACK_SIZE/PICO_CORE1_STACK_SIZE are both already sized for
    // this (CMakeLists.txt, G1's own doc comment there).
    // Bead pico-link-0zr: pl_a2dp_launch_core1() itself asserts (halts,
    // unconditionally, matching persist.c's collision-check precedent) that
    // its .bss-resident core1 stack does not overlap core0's real stack
    // range -- see a2dp.c's doc comment on that stack array for why.
    pl_a2dp_launch_core1();
    pl_log("pl_a2dp_launch_core1 OK -- LDAC encoder running on core1\r\n");
#endif
#else
    pl_log("PL_DIAG_SKIP_BT set -- skipping BT transport init/pl_bt_init\r\n");
#endif

    // Bead pico-link-ufh: arm the hardware watchdog + software supervisor.
    // Deliberately OUTSIDE the PL_DIAG_SKIP_BT guard above, so diag builds
    // are also armed -- and deliberately AFTER pl_wdt_report_boot_reason()/
    // pl_panic_report_and_clear() above, since arming stamps scratch[4] and
    // would destroy the evidence those two functions read. Boot
    // (tusb_init -> cyw43_arch_init -> pl_bt_init) stays deliberately
    // unprotected -- arming late is what keeps main.c's halt-forever
    // diagnostic paths above this line usable. See the design doc's
    // "Consequences" section.
    pl_wdt_arm();

    // Superloop on core0 only (M1b design, unchanged by M2). Every
    // iteration: poll debounced input edges, forward to Rust, tick,
    // render, blit, print per-frame timing, then poll one queued
    // Bluetooth command -- all still plain C driving the same FFI surface,
    // no new threading model. BTstack's own work happens in the cyw43
    // background IRQ (pico_cyw43_arch_threadsafe_background, linked in
    // CMakeLists.txt), not in this loop.
    //
    // Bead pico-link-tfj: tud_task()/pl_usb_audio_task() are NO LONGER
    // called here. The isochronous OUT endpoint is only re-armed from
    // inside tud_task() (audio_device.c's audiod_xfer_cb), on a ~1ms
    // deadline the render+blit+BT-poll loop below cannot meet (it was
    // ~55ms at the time this was diagnosed) -- see usb_pump.h's module
    // doc. pl_usb_pump_init() (called above, before stdio_init_all())
    // already installed a 1ms-timer-driven, 0xC0-priority IRQ worker that
    // services both.
    PlIntent intents[8];
    uint64_t audio_report_start_us = time_us_64();
    uint32_t audio_report_start_bytes = pl_usb_audio_pcm_bytes_total();
    // ~60Hz budget, matching the emulator's frame budget and the loop's
    // former sleep_ms(16) pace -- but now a DEADLINE measured from
    // frame_start_us rather than an unconditional sleep, since the loop
    // body itself (blit alone: 38.6ms as of pico-link-14l) can already
    // exceed it. Bead pico-link-tfj: the old unconditional sleep_ms(16)
    // added a flat 16ms on top of a body that was already the dominant
    // cost, for no reason -- it never actually paced anything to 60Hz.
    const uint64_t frame_budget_us = 16000;
    // Bead pico-link-l60 (C): hardware-independent BOOTSEL escape hatch --
    // hold X+Y to force BOOTSEL regardless of whether picotool's software
    // reset path (usb_reset.c) works, so a bad flash never costs more than
    // one physical replug ever again. Read raw GPIOs directly rather than
    // going through pl_link_input_poll: that path is deliberately
    // press-EDGE-only (see input.h's module doc) and cannot express a
    // hold. Pull-ups are configured by pl_link_input_init() (called
    // above), so 0 == pressed. Two simultaneous buttons is not a UI
    // gesture, so this cannot collide with navigation, and it runs in
    // thread context, not the 0xC0 IRQ worker.
    //
    // 60 loop iterations is NOT ~1s of wall-clock hold time here, despite
    // the frame_budget_us above being 16000 -- that budget is a target,
    // not a measured pace, and this file's own pico-link-tfj comments note
    // the loop body (blit alone) measures ~38.6ms, well over budget most
    // iterations. At that real pace 60 iterations is closer to 2-3s. The
    // counter is left at 60 anyway (a slightly-longer-than-a-second hold
    // is exactly what you want from an escape hatch -- it must not fire on
    // an accidental two-button bump), but a hold that "hasn't triggered
    // yet" at the 1s mark is expected, not evidence the hatch is broken.
    uint32_t xy_held_frames = 0;
    const uint32_t xy_held_frames_for_reset = 60; // ~2-3s at this loop's real (not budgeted) pace -- see comment above

    // Bead pico-link-p1r: previous iteration's frame_start_us, used below
    // to compute PL_LOOP_PHASE_TOTAL as the wall-clock gap between
    // successive top-of-loop timestamps -- the true per-iteration period
    // this bead's 6.14 Hz drain-rate measurement corresponds to. 0 means
    // "no prior iteration yet", so the very first iteration records
    // nothing.
    uint64_t prev_frame_start_us = 0;

    // Bead pico-link-vxc: the last wall-clock time a blit actually
    // happened, for the PL_FORCED_REPAINT_MS backstop below. 0 means "no
    // blit yet" -- with `now - 0` always >= any positive
    // PL_FORCED_REPAINT_MS, this makes the very first iteration force a
    // paint, harmlessly redundant with App::new's dirty:true (core/src/
    // app.rs) but correct even if that ever changed.
    uint64_t last_blit_us = 0;
    // Bead pico-link-8uzg: edge-triggered console diagnostics for the idle
    // view / backlight / now-playing lease. All state lives here in the
    // main loop (never IRQ context); lines are short and self-contained
    // because the console lags and is not line-atomic. UINT32_MAX / 0xFFFF
    // force one log of the initial value.
    uint32_t ui_prev_idle_status = UINT32_MAX;
    uint16_t ui_prev_backlight = 0xFFFF;
    bool ui_log_next_blit = false;

    while (true) {
        pl_wdt_mark(PL_WDT_CP_LOOP_TOP);
        pl_boot_health_tick();
        uint64_t frame_start_us = time_us_64();
        if (prev_frame_start_us != 0) {
            pl_loop_prof_record(PL_LOOP_PHASE_TOTAL, frame_start_us - prev_frame_start_us);
        }
        prev_frame_start_us = frame_start_us;

        // Gated on buttons: pl_link_input_init never ran without them, so
        // both pins would read low and reset into BOOTSEL.
        if (PL_BOARD_HAS_BUTTONS && gpio_get(PL_INPUT_PIN_X) == 0 && gpio_get(PL_INPUT_PIN_Y) == 0) {
            xy_held_frames++;
            if (xy_held_frames >= xy_held_frames_for_reset) {
                pl_reboot_request(PL_REBOOT_TO_BOOTSEL); // pl_reboot_service below does it
            }
        } else {
            xy_held_frames = 0;
        }

        pl_wdt_mark(PL_WDT_CP_INPUT_POLL);
        uint64_t input_start_us = time_us_64();
        size_t n = PL_BOARD_HAS_BUTTONS ? pl_link_input_poll(intents, 8) : 0;
        if (n > 0) {
            pl_ui_input(ui, intents, n);
        }
        bool up_held = false, down_held = false;
        if (PL_BOARD_HAS_BUTTONS) {
            pl_link_input_vertical_held(&up_held, &down_held);
        }
        pl_ui_set_vertical_held(ui, up_held, down_held);
        // Bead pico-link-p1r: attribute the input-poll phase. Does not
        // include the X+Y BOOTSEL-hold GPIO reads above -- two gpio_get()
        // calls, cheap enough to not need separate attribution.
        pl_loop_prof_record(PL_LOOP_PHASE_INPUT, time_us_64() - input_start_us);
#ifdef PL_DEBUG_REMOTE
        // Bead pico-link-cd3: debug-only NavIntent injection over the CDC
        // console, feeding the SAME pl_ui_input call the GPIO scan above
        // does. Main-loop/thread-context only, same as pl_link_input_poll
        // -- see debug_remote.h's module doc for why that matters.
        pl_wdt_mark(PL_WDT_CP_DEBUG_REMOTE);
        uint64_t debug_remote_start_us = time_us_64();
        PlIntent debug_intents[4];
        size_t debug_n = pl_debug_remote_poll(ui, debug_intents, 4);
        if (debug_n > 0) {
            pl_ui_input(ui, debug_intents, debug_n);
        }
        // Bead pico-link-p1r.
        pl_loop_prof_record(PL_LOOP_PHASE_DEBUG_REMOTE, time_us_64() - debug_remote_start_us);
#endif
        // Bead pico-link-ryw.12.5: drains at most one pending USB preset
        // import per iteration. Thread-context only, unconditional --
        // NOT gated on PL_DEBUG_REMOTE, unlike the block above: this
        // transport exists in release builds. See usb_config_itf.h.
        pl_config_itf_poll(ui);
        // Bead pico-link-24wp.19: iface-7 now-playing ring drain + status publish.
        // Thread context, before anything else handles iface-7 data.
        pl_np_itf_poll(ui);
#ifdef PL_PSRAM_TEST
        pl_psram_test_poll(); // bead pico-link-24wp.9, bring-up test hook only
#endif
        // Bead pico-link-jyhk.21: drains at most one pending HOST_OP per
        // iteration (shares the mailbox pl_config_itf_poll above drains
        // IMPORT_PRESET from -- each call only acts on its own request
        // kind) and, unconditionally every iteration, ends an idle host
        // preview lease. Same unconditional/release-build placement as
        // pl_config_itf_poll just above. Measured under
        // PL_LOOP_PHASE_EQ_MGMT, same phase the GET_LIBRARY poll further
        // down (right before the telemetry step, design section 3:
        // "Generation runs ... BEFORE the telemetry step") records its own
        // cost into.
        uint64_t eq_mgmt_start_us = time_us_64();
        pl_config_itf_poll_host_op(ui);
        pl_config_itf_poll_esp_updater_entry();
#if !PL_BOARD_HAS_CYW43
        pl_esp_version_poll(); // l9py.2: ends the ESP32 boot-log capture; no-op once done
#endif
        pl_config_itf_poll_preview_lease(ui);
        pl_loop_prof_record(PL_LOOP_PHASE_EQ_MGMT, time_us_64() - eq_mgmt_start_us);
        // T2 of the media-keys epic (pico-link-47z.2): drains
        // media_keys.c's own ring and runs its 600ms safety-release
        // check. NOT gated behind PL_DEBUG_REMOTE -- T3's AVRCP handler
        // will push into the same ring unconditionally, so the drain must
        // always run regardless of whether the debug console is built in.
        pl_media_keys_drain(frame_start_us);
        // Bead pico-link-4v2.2 (VT2): drains volume.c's host/sink inbound
        // latches and applies the loop rule. NOT gated behind
        // PL_DEBUG_REMOTE for the same reason as pl_media_keys_drain
        // above -- T3/T4's real USB/AVRCP producers will latch into this
        // independent of the debug console; only the "VOL SET" producer
        // is debug-only today.
        pl_volume_service(frame_start_us);
        // T4 (pico-link-4v2.4), design sec 6 mechanism M1: the outbound
        // half of direction B (headphones -> host). volume.c's loop rule
        // (run just above) sets this latch on ANY accepted change --
        // host-origin or sink-origin alike, design sec 3's outbound
        // latches are keyed on "canonical changed", not on which peer
        // caused it. Pushing a host-origin echo back at the host is
        // harmless (it is already on-grid, rule (a) absorbs it on the
        // host's own next SET if any). Both calls MUST happen under
        // pl_usb_mutex -- see pl_usb_audio_send_fu_status_interrupt's own
        // doc comment (usb_audio.c) for why a caller that does not already
        // hold it gets a silent accepted=false, not an error.
        int16_t fu_cur;
        if (pl_volume_take_fu_report(&fu_cur)) {
            bool sent = false;
            if (pl_usb_lock_try()) {
                pl_usb_audio_fu_set_volume(0, fu_cur);
                sent = pl_usb_audio_send_fu_status_interrupt();
                pl_usb_unlock();
            }
            // A busy lock or a status interrupt still in flight (a spinning
            // knob) is retried next frame, so the host gets the final level.
            // With no host there is nobody to tell.
            if (!sent && tud_ready()) {
                pl_volume_retry_fu_report();
            }
        }
#ifndef PL_DIAG_SKIP_BT
        // Drains events the BTstack packet handler queued from IRQ context
        // (pico-link-6o2) and makes the real pl_ui_push_event calls here, in
        // thread context, before this frame ticks/renders -- so a device
        // discovered or a link-state change is visible in the same frame
        // it arrived, not one frame late.
        pl_wdt_mark(PL_WDT_CP_BT_DRAIN);
        uint64_t bt_drain_start_us = time_us_64();
        pl_bt_drain_events(ui);
        // Bead pico-link-p1r.
        pl_loop_prof_record(PL_LOOP_PHASE_BT_DRAIN, time_us_64() - bt_drain_start_us);
#endif
        pl_wdt_mark(PL_WDT_CP_UI_TICK);
        uint64_t ui_tick_start_us = time_us_64();
        pl_ui_tick(ui, frame_start_us);
        // Bead pico-link-p1r.
        pl_loop_prof_record(PL_LOOP_PHASE_UI_TICK, time_us_64() - ui_tick_start_us);

        // Bead pico-link-nli.5 (G4): the OUT-meter's seqlock read. Must
        // stay AFTER pl_ui_tick above, not before -- pl_ui_tick is what
        // advances the clock a fresh LevelsChanged is stamped with
        // (received_at), so reading here means the sample is timestamped
        // in the same iteration that will render it. See a2dp.h's doc
        // comment on pl_a2dp_poll_levels for the staleness bug this
        // ordering closes at the root.
#ifndef PL_DIAG_SKIP_BT
        pl_a2dp_poll_levels(ui);
        pl_voice_ui_poll(ui, frame_start_us);
        // Bead pico-link-7jol.5: same cadence/ordering rationale as
        // pl_a2dp_poll_levels above, but this event carries no clock-
        // dependent field, so placement relative to it doesn't matter --
        // kept adjacent purely because both are "poll a live a2dp.c
        // reading, push if changed" calls.
        pl_a2dp_poll_ldac_bitrate(ui);
        pl_a2dp_poll_stream_status(ui);
        // Bead pico-link-ryw.5, design sec 3.2: pull the active DSP
        // program (core computes it from the connected device's assigned
        // preset) and submit it to core1's engine only when it changed;
        // pl_dsp_service() then runs UNCONDITIONALLY every iteration
        // regardless of this call's result, to retry a still-unacked
        // previous publish (see dsp.h's pl_dsp_service doc comment) --
        // same "poll a live reading, act if changed" shape as
        // pl_a2dp_poll_ldac_bitrate above, kept adjacent for that reason.
        PlDspProgram dsp_program;
        if (pl_ui_take_dsp_program(ui, pl_a2dp_codec_rate_hz(), &dsp_program)) {
            pl_dsp_submit(&dsp_program);
        }
        pl_dsp_service();
        // Mic boost: independent of the playback program (and of its bypass).
        float mic_gain;
        if (pl_ui_take_mic_gain(ui, &mic_gain)) {
            pl_voice_set_mic_gain(mic_gain);
        }
#endif

        // Bead pico-link-jyhk.4, ADA DESIGN comment on pico-link-jyhk.1
        // section 3: "the snapshot carries this iteration's levels and
        // bitrate" -- so this call sits right after pl_dsp_service above
        // (which is itself right after the a2dp/ldac polls), before the
        // display-power/dirty gate below. Internally gated (poll-recency
        // + a min generation interval), so an unattached web page costs
        // this one no-op check, nothing more.
        // Bead pico-link-jyhk.21, design section 3: "Generation runs ...
        // BEFORE the telemetry step so page 0 carries the fresh rev." Same
        // PL_LOOP_PHASE_EQ_MGMT phase as the HOST_OP/preview-lease block
        // above (pl_loop_prof.h's own comment names this call as living
        // "further down").
        uint64_t library_start_us = time_us_64();
        pl_config_itf_poll_library(ui);
        pl_config_itf_poll_radio(ui);
        pl_loop_prof_record(PL_LOOP_PHASE_EQ_MGMT, time_us_64() - library_start_us);

        uint64_t telemetry_start_us = time_us_64();
        pl_config_itf_poll_telemetry(ui);
        pl_loop_prof_record(PL_LOOP_PHASE_TELEMETRY, time_us_64() - telemetry_start_us);

        // Idle-screensaver seam (pico-link-i3e, extended by pico-link-
        // qivj.2 with a Dim level): a LEVEL, read once per iteration right
        // after pl_ui_tick and applied idempotently to the backlight PWM
        // -- see pl_ui_display_power's doc comment and
        // .planning/design/2026-09-01-idle-policy-across-the-ffi-seam.md.
        // No blit_wait to preserve here (pico-link-3uq's split is not
        // merged -- st7789_blit_framebuffer below is still one blocking
        // call, not a start/wait pair), so the gate is simply: skip
        // render+blit while blanked. If 3uq lands first, its unconditional
        // blit_wait for the PREVIOUS frame's DMA must stay ABOVE this
        // gate -- see the design doc's §3.3 ordering rule.
        //
        // display_on means "render+blit allowed", which stays true at Dim
        // (the meter and fault strip must keep drawing, just dimmer) --
        // only Off skips rendering. The backlight itself always tracks
        // core's requested permille exactly, independent of display_on.
        // Headless: never render or blit. Core still ticks, so the model,
        // commands and persistence behave as on a screen board.
        bool display_on = PL_BOARD_HAS_DISPLAY && pl_ui_display_power(ui) != PL_DISPLAY_POWER_OFF;
        uint16_t backlight_permille = pl_ui_backlight_permille(ui);
        if (PL_BOARD_HAS_DISPLAY) {
            st7789_set_backlight_permille(backlight_permille);
        }
        {
            // pl_ui_idle_status: bits 0-1 tier, bit 2 lease, bits 3-4 playback.
            static const char *const k_tier[] = {"Active", "Screensaver", "View", "Asleep"};
            static const char *const k_pb[] = {"none", "playing", "paused", "?"};
            uint32_t st = pl_ui_idle_status(ui);
            if (st != ui_prev_idle_status) {
                if (ui_prev_idle_status == UINT32_MAX || (st & 3u) != (ui_prev_idle_status & 3u)) {
                    ui_log_next_blit = true;
                }
                if (ui_prev_idle_status == UINT32_MAX || (st & 3u) != (ui_prev_idle_status & 3u) ||
                    ((st >> 3) & 3u) != ((ui_prev_idle_status >> 3) & 3u)) {
                    pl_log("ui: tier=%s np=%s lease=%u\r\n", k_tier[st & 3u], k_pb[(st >> 3) & 3u], (unsigned)((st >> 2) & 1u));
                }
                if (ui_prev_idle_status != UINT32_MAX && ((st >> 2) & 1u) != ((ui_prev_idle_status >> 2) & 1u)) {
                    pl_log("ui: np lease %s\r\n", ((st >> 2) & 1u) ? "acquired" : "expired");
                }
                ui_prev_idle_status = st;
            }
            if (backlight_permille != ui_prev_backlight) {
                pl_log("ui: backlight=%u\r\n", (unsigned)backlight_permille);
                ui_prev_backlight = backlight_permille;
            }
        }

        // Bead pico-link-vxc: the dirty gate. `pl_ui_dirty` is read AFTER
        // pl_ui_tick (above), since tick is what turns a due
        // Widget::redraw_after into a dirty flag -- reading it before the
        // tick would delay every time-driven repaint by one frame.
        // PL_FORCED_REPAINT_MS is the backstop for panel-side corruption
        // the dirty flag cannot see (see the CMakeLists.txt option's own
        // comment and .planning/design/2026-09-02-dirty-gate-across-the-
        // ffi-seam.md §5); 0 disables it.
#ifdef PL_DEBUG_REMOTE
        // RBENCH (bead pico-link-737a): force the next n frames to repaint whole.
        const bool m_force = pl_debug_rbench_take();
        // Bead pico-link-h8zz: RBLOG logs the rb: line of REAL frames without
        // forcing a repaint (b=2), so partial frames can be measured.
        const bool m_bench = m_force || pl_debug_rblog_enabled();
        s_m_bench_frame = m_bench;
        if (m_force) {
            pl_ui_debug_mark_dirty(ui);
        }
#endif
#ifdef PL_XFADE
        // Before needs_paint: the step that ends a transition marks the UI
        // dirty, so the final normal frame paints in this same iteration.
        bool xf_due = false;
        if (s_xf_on) {
            const uint64_t xf_now_us = time_us_64();
            xf_due = pl_ui_xfade_step(ui, xf_now_us);
            if (xf_due && s_xf_t0_us == 0) {
                s_xf_t0_us = frame_start_us;
            }
            xf_check_end(ui);
        }
#endif
        uint64_t dirty_gate_now_us = time_us_64();
        bool forced_repaint_due =
            PL_FORCED_REPAINT_MS != 0 && (dirty_gate_now_us - last_blit_us) >= (uint64_t)PL_FORCED_REPAINT_MS * 1000;
        bool needs_paint = pl_ui_dirty(ui) || forced_repaint_due;

        // Declared at this scope (not inside the `if (display_on &&
        // needs_paint)` block below) because the frame_report_phase print
        // further down references them unconditionally -- defaulted to
        // frame_start_us so a skipped frame's report reads as zero
        // render/blit time rather than undefined.
        uint64_t render_start_us = frame_start_us;
        uint64_t render_end_us = frame_start_us;
        uint64_t blit_end_us = frame_start_us;
        // Whether this iteration actually issued a blit -- used below to
        // gate the PL_LOOP_PHASE_BLIT sample the same way the px != NULL
        // check used to (pico-link-vxc), now that "did we blit" is a
        // quantisation decision rather than just a null-pointer check.
        bool blit_happened = false;
        // The dirty gate sits INSIDE the display-power gate, never beside
        // it (`display_on && needs_paint`, in that order): while blanked
        // we must skip render regardless of dirty, and critically must NOT
        // call pl_ui_render_ex, because that would clear the dirty flag for
        // a frame nobody saw. This is the identical contract core's own
        // Runner::step already encodes (run.rs) -- see the design doc's
        // §3.3 for the full ordering rationale, including why this
        // composes with pico-link-3uq's (unmerged) blit_wait/blit_start
        // split without needing any change there.
#ifdef PL_XFADE
        const bool paint_now = needs_paint || xf_due;
#else
        const bool paint_now = needs_paint;
#endif
        if (display_on && paint_now) {
            // Bead pico-link-7h5.8: pl_ui_render_ex/PlRenderOut replace
            // pl_ui_render's bare px/px_len pair so the frame's damage rect
            // crosses the FFI seam too -- see design doc
            // .planning/design/2026-09-06-damage-rect-render-and-partial-
            // blit.md §6/§7. pl_ui_render itself is untouched and stays
            // live until pico-link-7h5.10 retires it.
            struct PlRenderOut render_out = {0};
#ifdef PL_DEBUG_REMOTE
            s_m_c666_us = 0;
            s_m_b666_us = 0;
#ifdef PL_BUFFERED_FRAME
            s_m_bf = s_m_bst_us = s_m_wr_us = 0;
#endif
            s_m_rows666 = 0;
#ifdef PL_ART_PROFILE
            {
                static bool s_prof_up;
                uint32_t discard[8];
                if (!s_prof_up) {
                    pl_prof_install(pl_prof_clock_us);
                    s_prof_up = true;
                }
                (void)pl_prof_take(discard, 8); // drop whatever ran between frames
            }
#endif
#ifdef PL_BLIT_CRC
            s_m_crc = 0;
            s_m_ref_crc = 0;
#endif
#ifdef PL_STAGE_PROFILE
            {
                uint32_t discard[9];
                pl_stage_dma_prof(discard, true); // bead pico-link-u4vc.7: per-frame counters restart
            }
#endif
#ifdef PL_STAGING_PROBE
            pl_stgprobe_frame_begin();
#endif
#endif
            render_start_us = time_us_64();
            pl_wdt_mark(PL_WDT_CP_UI_RENDER);
#ifdef PL_CHASE
            {
                static const struct PlRowSink chase_sink = {.ctx = NULL, .open = chase_open, .release = chase_release};
                s_chase_active = false;
                pl_ui_render_chase(ui, &render_out, &chase_sink);
            }
#else
            // A transition frame with a clean UI renders nothing.
            if (needs_paint) {
                pl_ui_render_ex(ui, &render_out);
            }
#endif
            render_end_us = time_us_64();
            // Bead pico-link-p1r.
            if (needs_paint) {
                pl_loop_prof_record(PL_LOOP_PHASE_UI_RENDER, render_end_us - render_start_us);
            }
#ifdef PL_CHASE
            // A chased frame: core 1 has been sending released rows during the
            // render; wait for the tail. Nothing here may mutate `ui` before it.
            bool chased = false;
            if (s_chase_active) {
                st7789_blit666_stats_t chase_stats;
                s_chase_active = false;
                const bool chase_ok = st7789_chase_finish(&chase_stats);
                chased = true;
#ifdef PL_DEBUG_REMOTE
                s_m_c666_us += chase_stats.compose_us;
                s_m_b666_us += chase_stats.total_us;
                s_m_rows666 += render_out.rect_count ? render_out.rects[0].h : 0u;
#endif
                if (!chase_ok) {
                    pl_log("ui: chase frame lost\r\n");
                }
            }
#endif

#ifdef PL_DEBUG_REMOTE
            if (needs_paint) {
                pl_debug_ui_record(&render_out, pl_ui_idle_status(ui) & 3u);
            }
#endif
            const uint16_t *px = render_out.px;
            bool px_len_ok =
                px != NULL && render_out.px_len == (uintptr_t)PANEL_WIDTH * (uintptr_t)PANEL_HEIGHT;
#ifdef PL_XFADE
            if (s_xf_on) {
                xf_check_end(ui); // a render can end a transition
                if (needs_paint && (render_out.flags & PL_RENDER_FLAG_XFADE_START) != 0u) {
                    const uint32_t prep_start_us = time_us_32();
                    if (pl_ui_xfade_prepare(ui)) {
                        // Do not blit: frame 0 comes next iteration.
                        s_xf_prep_us = time_us_32() - prep_start_us;
                        s_xf_running = true;
                        s_xf_t0_us = 0;
#ifdef PL_DEBUG_REMOTE
                        s_xf_nrec = 0;
                        s_xf_seq++;
#endif
                        struct PlXfadeWindow win = {0};
                        // Split (window narrower than the panel): the rest of
                        // this frame (text, field) goes out now, the old cover
                        // still in the tile (p = 0). The clock starts at the
                        // first window frame, not before this repaint: started
                        // here, that frame opened a third of the way through.
                        if (!(pl_ui_xfade_window(ui, &win) && win.w < PANEL_WIDTH)) {
                            px_len_ok = false;
                        }
                        xf_due = false;
                    }
                } else {
                    xf_due = xf_due && pl_ui_xfade_due(ui);
                    struct PlXfadeWindow win = {0};
                    xf_due = xf_due && pl_ui_xfade_window(ui, &win);
                    const bool xf_tile = xf_due && win.w < PANEL_WIDTH;
                    // Split damage goes down the normal path below, composed
                    // with the transition's tile; if it covers the whole tile
                    // there is nothing left for the window blit.
                    for (uint16_t i = 0; xf_tile && px_len_ok && i < render_out.rect_count; i++) {
                        const struct PlDamageRect *r = &render_out.rects[i];
                        xf_due = xf_due && !(r->y <= win.y && r->y + r->h >= win.y + win.h);
                    }
                    if (xf_due) {
                        st7789_blit666_stats_t st;
#ifdef PL_DEBUG_REMOTE
                        uint32_t h0 = 0, m0 = 0, h1 = 0, m1 = 0;
                        (void)pl_stage_dma_stats(&h0, &m0);
#endif
                        pl_stage_dma_set_stream(true);
                        st7789_set_rows666_ramp(true);
                        const bool xf_ok = st7789_blit_window666(win.x, win.w, win.y, win.h, ui_fill_xfade, ui, &st);
                        st7789_set_rows666_ramp(false);
                        pl_stage_dma_quiesce();
                        pl_stage_dma_set_stream(false);
                        if (!xf_ok) {
                            pl_ui_xfade_cancel(ui);
                            xf_check_end(ui);
                        }
#ifdef PL_DEBUG_REMOTE
                        (void)pl_stage_dma_stats(&h1, &m1);
                        if (s_xf_nrec < XF_REC_MAX) {
                            static uint64_t s_prev_start_us;
                            struct PlXfadeInfo info = {0};
                            pl_ui_xfade_info(ui, &info);
                            s_xf_rec[s_xf_nrec] = (xf_rec_t){
                                .t_us = info.elapsed_us,
                                .period_us = s_xf_nrec == 0 ? 0u : (uint32_t)(frame_start_us - s_prev_start_us),
                                .c_us = st.compose_us,
                                .b_us = st.total_us,
                                .r_us = needs_paint ? (uint32_t)(render_end_us - render_start_us) : 0u,
                                .hit = h1 - h0,
                                .miss = m1 - m0,
                            };
                            s_xf_nrec++;
                            s_prev_start_us = frame_start_us;
                        }
#endif
#if defined(PL_DEBUG_REMOTE) && defined(PL_BLIT_CRC)
                        xf_audit_frame(ui, st.crc);
#endif
#if defined(PL_DEBUG_REMOTE) && defined(PL_BLIT_CRC)
                        s_xf_win = win;
#endif
                        // A full-panel transition frame covers any damage of this render.
                        px_len_ok = px_len_ok && xf_tile;
                        blit_happened = true;
                    }
                }
            }
#endif

#ifdef PL_CHASE
            if (chased) {
                blit_happened = true;
            } else
#endif
            if (px_len_ok) {
                if (render_out.version != PL_RENDER_ABI_VERSION && art666_on) {
                    // The framebuffer may hold art key pixels that only a
                    // matching `art_y`/`art_h` could resolve. Drop the
                    // capability (marks the UI dirty) and skip this frame;
                    // the next one is complete in the framebuffer.
                    art666_on = false;
                    pl_ui_set_panel_caps(ui, 0u);
#ifdef PL_XFADE
                    s_xf_on = false;
#endif
                    pl_log("ui: render abi %lu != %lu, art666 off\r\n", (unsigned long)render_out.version,
                           (unsigned long)PL_RENDER_ABI_VERSION);
                } else if (render_out.version != PL_RENDER_ABI_VERSION) {
                    // ABI mismatch: degrade to slow-and-correct, never
                    // fast-and-wrong (design doc §6) -- blit the whole
                    // frame rather than trust a `rects` shape this build
                    // was not compiled to read.
                    if (ui_log_next_blit) {
                        ui_log_next_blit = false;
                        pl_log("ui: blit1 full bytes=%lu\r\n", (unsigned long)render_out.px_len * 2ul);
                    }
                    st7789_blit_framebuffer(spi1, px, (uint32_t)render_out.px_len);
                    blit_happened = true;
                } else if (render_out.rect_count == 0) {
                    // Nothing to paint this frame (design doc §6) -- do
                    // not blit at all, not even an empty rect. Reachable
                    // only if pl_ui_dirty was stale; the dirty gate above
                    // is the primary mechanism, this is the belt.
                } else {
                    // Phase 1 (pico-link-7h5.8/.7): quantise core's true
                    // damage rect to a full-width row band -- x=0,
                    // w=PANEL_WIDTH, keeping the reported y/h -- so the
                    // source pixels stay contiguous (fb + y*stride, count
                    // h*stride) and st7789_blit_rect's phase-1 assert
                    // (x==0 && w==stride) holds. Column clipping is
                    // pico-link-7h5.11. Core sends rect_count (<= 4) bands that
                    // share no rows; each is blitted in turn.
                    //
                    // ui_tick()/pl_ui_render_ex() must not be called again
                    // until this DMA completes (ui_blit_band blocks
                    // until it does) -- Rust can never write while DMA
                    // reads, per the M1b design's no-tearing, no-double-
                    // buffering contract.
                    const bool log_blit = ui_log_next_blit;
                    ui_log_next_blit = false;
                    for (uint16_t i = 0; i < render_out.rect_count; i++) {
                        const struct PlDamageRect *rect = &render_out.rects[i];
                        if (log_blit) {
                            const pl_art_band_t band = pl_art_band_split(rect->y, rect->h, render_out.art_y,
                                                                         render_out.art_h, PANEL_HEIGHT);
                            pl_log("ui: blit1 y=%u h=%u bytes=%lu\r\n", (unsigned)rect->y, (unsigned)rect->h,
                                   (unsigned long)(2u * rect->h + band.art.h) * (unsigned long)PANEL_WIDTH);
                        }
                        ui_blit_band(ui, &render_out, rect->y, rect->h);
                    }
                    blit_happened = true;
                }
            }
            if (blit_happened) {
                last_blit_us = time_us_64();
            }
            blit_end_us = time_us_64();
#ifdef PL_XFADE
            // The frame is on the panel: pre-composing the cover for the next
            // transition is invisible here.
            if (s_xf_on && needs_paint && (render_out.flags & PL_RENDER_FLAG_XFADE_PREP) != 0u) {
                (void)pl_ui_xfade_prepare(ui);
            }
#if defined(PL_DEBUG_REMOTE) && defined(PL_BLIT_CRC)
            if (s_xf_want_crc && blit_happened && s_xf_win.w < PANEL_WIDTH) {
                xf_check_tile_end(ui);
                s_xf_want_crc = false;
            }
            if (s_xf_want_crc && blit_happened && render_out.rect_count == 1 && render_out.rects[0].y == 0 &&
                render_out.rects[0].h == PANEL_HEIGHT) {
                // Debug only: compare what was sent with the transition's end frame.
                static uint8_t s_row[PANEL_WIDTH * 3u] __attribute__((aligned(4)));
                uint32_t xcrc = 0;
                bool full = true;
                for (uint16_t y = 0; y < PANEL_HEIGHT; y++) {
                    const size_t got = pl_ui_xfade_debug_final_rows666(ui, y, 1, s_row, sizeof s_row);
                    full = full && got == sizeof s_row;
                    xcrc = st7789_crc32_update(xcrc, s_row, got);
                }
                pl_log("xff: n=%lu crc=%08lx xcrc=%08lx match=%d\r\n", (unsigned long)s_xf_seq, (unsigned long)s_m_crc,
                       (unsigned long)xcrc, (int)(full && xcrc == s_m_crc));
                s_xf_want_crc = false;
            }
#endif
#endif
#if defined(PL_DEBUG_REMOTE) && defined(PL_STAGING_PROBE)
            pl_stgprobe_frame_end();
#endif
            // Bead pico-link-p1r: the pico-link-3uq blit-split candidate --
            // measured here as one blocking call, matching pico-link-14l's
            // 38.6ms figure (full-frame baseline; pico-link-7h5.8 makes
            // this a partial blit on most frames). Only recorded on the
            // frame that actually blits -- a skipped frame did not call
            // st7789_blit_rect/st7789_blit_framebuffer at all, so recording
            // render_end..blit_end unconditionally would falsely attribute
            // ~0us "blit" samples to frames that skipped it.
            if (blit_happened) {
                pl_loop_prof_record(PL_LOOP_PHASE_BLIT, blit_end_us - render_end_us);
            }
#ifdef PL_DEBUG_REMOTE
            {
                // Debug builds only (bead pico-link-737a): one line per RBENCH frame,
                // nothing otherwise (the console ring is small).
                static uint32_t s_m_seq;
                if (m_bench) {
                uint32_t m_rows = 0;
                if (render_out.rects != NULL) {
                    for (uint16_t i = 0; i < render_out.rect_count; i++) {
                        m_rows += render_out.rects[i].h;
                    }
                }
                char m_title[20];
                size_t m_tn = pl_ui_debug_title(ui, (uint8_t *)m_title, sizeof m_title - 1);
                m_title[m_tn] = '\0';
                for (size_t i = 0; i < m_tn; i++) {
                    if (m_title[i] == ' ') {
                        m_title[i] = '_';
                    }
                }
#ifdef PL_STAGE_PROFILE
                uint32_t m_sd[9];
                pl_stage_dma_prof(m_sd, false);
#endif
                uint32_t m_as_last = 0, m_as_min = 0, m_as_max = 0;
                pl_ui_debug_saver_interval(ui, &m_as_last, &m_as_min, &m_as_max);
                pl_log("rb: n=%lu b=%u r=%lu rows=%lu rc=%u c666=%lu b666=%lu r666=%lu blit=%lu tier=%lu a666=%u t=%s as=%lu/%lu/%lu"
#ifdef PL_BUFFERED_FRAME
                       " bf=%lu bst=%lu wr=%lu"
#endif
#ifdef PL_STAGE_PROFILE
                       " sdp=%lu/%lu/%lu/%lu/%lu/%lu/%lu/%lu/%lu"
#endif
#ifdef PL_BLIT_CRC
                       " crc=%08lx"
#endif
                       "\r\n",
                       (unsigned long)++s_m_seq, m_force ? 1u : 2u, (unsigned long)(render_end_us - render_start_us),
                       (unsigned long)m_rows, (unsigned)render_out.rect_count, (unsigned long)s_m_c666_us,
                       (unsigned long)s_m_b666_us, (unsigned long)s_m_rows666, (unsigned long)(blit_end_us - render_end_us),
                       (unsigned long)(pl_ui_idle_status(ui) & 3u), (unsigned)art666_on, m_title,
                       (unsigned long)m_as_last, (unsigned long)m_as_min, (unsigned long)m_as_max
#ifdef PL_BUFFERED_FRAME
                       , (unsigned long)s_m_bf, (unsigned long)s_m_bst_us, (unsigned long)s_m_wr_us
#endif
#ifdef PL_STAGE_PROFILE
                       , (unsigned long)m_sd[0], (unsigned long)m_sd[1], (unsigned long)m_sd[2], (unsigned long)m_sd[3],
                       (unsigned long)m_sd[4], (unsigned long)m_sd[5], (unsigned long)m_sd[6], (unsigned long)m_sd[7],
                       (unsigned long)m_sd[8]
#endif
#ifdef PL_BLIT_CRC
                       , (unsigned long)s_m_crc
#endif
                       );
#ifdef PL_ART_PROFILE
                {
                    // Only frames that rebuilt the cover (a fresh art commit).
                    // ub = update_backdrop, cov = cover (field), bm = block_means
                    // inside cov, th = thumbnail, draw = render minus ub, k = keys_to_art666
                    // summed, st = the PSRAM bulk copies inside k, pk = k - st (pack/dither),
                    // ex = expand666 over the art rect summed. k/st/ex are compose-side.
                    uint32_t p[8] = {0};
                    (void)pl_prof_take(p, 8);
                    if (p[1] != 0) {
                        const uint32_t r_us = (uint32_t)(render_end_us - render_start_us);
                        pl_log("ab: n=%lu r=%lu ub=%lu cov=%lu bm=%lu th=%lu draw=%lu k=%lu st=%lu pk=%lu ex=%lu c666=%lu\r\n",
                               (unsigned long)s_m_seq, (unsigned long)r_us, (unsigned long)p[0], (unsigned long)p[1],
                               (unsigned long)p[2], (unsigned long)p[3], (unsigned long)(r_us - p[0]), (unsigned long)p[4],
                               (unsigned long)p[5], (unsigned long)(p[4] - p[5]), (unsigned long)p[6],
                               (unsigned long)s_m_c666_us);
                    }
                }
#endif
#ifdef PL_CHASE_AUDIT
                {
                    st7789_chase_audit_t au;
                    st7789_chase_audit_get(&au);
                    pl_log("ch: n=%lu frames=%lu serial=%lu strips=%lu early=%lu mism=%lu first_frame=%lu first_y=%lu\r\n",
                           (unsigned long)s_m_seq, (unsigned long)s_chase_frames, (unsigned long)s_chase_serial,
                           (unsigned long)au.strips_total, (unsigned long)au.strips_early, (unsigned long)au.mismatch,
                           (unsigned long)au.first_frame, (unsigned long)au.first_y);
                }
#endif
#if defined(PL_CORE1_COMPOSE_SYNTH) && !defined(PL_BLIT_CRC)
                {
                    uint32_t syn_blocks, syn_late_max, syn_late_sum;
                    st7789_c1_synth_stats(&syn_blocks, &syn_late_max, &syn_late_sum);
                    pl_log("syn: n=%lu blocks=%lu late_max=%lu late_sum=%lu\r\n", (unsigned long)s_m_seq,
                           (unsigned long)syn_blocks, (unsigned long)syn_late_max, (unsigned long)syn_late_sum);
                }
#endif
#ifdef PL_BLIT_CRC
                {
                    uint32_t syn_blocks = 0, syn_late_max = 0, syn_late_sum = 0;
#ifdef PL_CORE1_COMPOSE_SYNTH
                    st7789_c1_synth_stats(&syn_blocks, &syn_late_max, &syn_late_sum);
#endif
                    pl_log("c1: n=%lu wake=%lu crc=%08lx ref=%08lx jobs=%lu mism=%lu first_y=%lu syn=%lu/%lu/%lu\r\n",
                           (unsigned long)s_m_seq, (unsigned long)s_m_wake_us, (unsigned long)s_m_crc,
                           (unsigned long)s_m_ref_crc, (unsigned long)s_a_jobs, (unsigned long)s_a_mism,
                           (unsigned long)s_a_first_mism_y, (unsigned long)syn_blocks, (unsigned long)syn_late_max,
                           (unsigned long)syn_late_sum);
                }
#endif
                }
            }
#endif
        }
#if defined(PL_XFADE) && defined(PL_DEBUG_REMOTE)
        xf_dump_step();
#endif
        // While blanked (display_on == false) or clean (needs_paint ==
        // false): render+blit are skipped entirely. The blanked case is
        // pico-link-i3e's acceptance criterion -- this is what makes the
        // blank actually take effect on the panel. The clean case is this
        // bead (pico-link-vxc) -- the ~38.6ms blit (pico-link-14l) is paid
        // only when something could actually have changed, per
        // .planning/design/2026-09-02-dirty-gate-across-the-ffi-seam.md.
        // `App::dirty()` is untouched by either half of this gate (same
        // contract as core's own Runner::step), so the next real wake or
        // state change still renders immediately.

#ifndef PL_DIAG_SKIP_BT
        pl_wdt_mark(PL_WDT_CP_BT_POLL_CMDS);
        uint64_t bt_poll_cmds_start_us = time_us_64();
        pl_bt_poll_commands(ui);
        // Bead pico-link-p1r.
        pl_loop_prof_record(PL_LOOP_PHASE_BT_POLL_CMDS, time_us_64() - bt_poll_cmds_start_us);

        // Bead pico-link-cz0.6 (M5 persistence): the ONLY place a real flash
        // write happens -- thread context, every iteration, cheap when
        // nothing is pending (see persist.h's module doc for the full
        // streaming/settle/rate-limit gate).
        pl_persist_service();
#endif
        pl_usb_class_service((uint32_t)(time_us_64() / 1000u));
        pl_a2dp_rate_service(); // f1rf.16.2: apply a latched host sample-rate change (ring flush + converter switch)
        push_usb_class_if_changed(ui);
#if PL_BLE_CONTROL
        push_phones_if_changed(ui);
#endif
        pl_flash_clk_poll();
#if PL_BOOTSEL_SAMPLER
        pl_bootsel_button_service(ui, frame_start_us);
#endif
#if PL_BOARD_HAS_STATUS_LED && !defined(PL_DIAG_SKIP_BT)
        pl_status_led_service(frame_start_us, pl_ui_led_base(ui), pl_ui_take_led_cue(ui));
#endif
        pl_wdt_mark(PL_WDT_CP_REPORT);

        // M3 acceptance evidence: a MEASURED byte rate, not just "it
        // enumerated". Report once a second while actually streaming --
        // sample_rate * channels * bytes/sample is the expected rate;
        // printing the measured one alongside lets a human (or the
        // verification loop) compare them directly.
        uint64_t now_us = time_us_64();
        // Bead pico-link-p1r: attribute the ~1Hz audio-report block. Timed
        // whether or not it actually fires this iteration -- the common
        // case (no fire) should land in the smallest bucket and cost the
        // histogram nothing but a bucket increment.
        uint64_t audio_report_phase_start_us = now_us;
        if (now_us - audio_report_start_us >= 1000000) {
            uint32_t bytes_now = pl_usb_audio_pcm_bytes_total();
            uint32_t delta_bytes = bytes_now - audio_report_start_bytes;
            uint64_t delta_us = now_us - audio_report_start_us;
            if (pl_usb_audio_streaming()) {
                pl_log(
                    "usb-audio: streaming rate=%luHz ch=2 bits=16 measured=%lu B/s (%lu bytes / %llums)\r\n",
                    (unsigned long)pl_usb_audio_sample_rate(),
                    (unsigned long)((uint64_t)delta_bytes * 1000000ULL / delta_us),
                    (unsigned long)delta_bytes,
                    (unsigned long long)(delta_us / 1000)
                );
            } else {
                pl_log("usb-audio: idle (alt 0 / not streaming), total=%lu bytes\r\n", (unsigned long)bytes_now);
            }
            audio_report_start_us = now_us;
            audio_report_start_bytes = bytes_now;

            // Rust UI heap, 1 Hz check, printed only when the peak moved.
            static uint32_t s_heap_peak_logged = UINT32_MAX;
            PlHeapStats hs;
            pl_ui_heap_stats(&hs);
            if (hs.peak_bytes != s_heap_peak_logged) {
                s_heap_peak_logged = hs.peak_bytes;
                pl_log("heap: arena=%lu used=%lu peak=%lu nonfb_peak=%ld fails=%lu\r\n",
                       (unsigned long)hs.arena_bytes, (unsigned long)hs.used_bytes, (unsigned long)hs.peak_bytes,
                       (long)hs.peak_bytes - (long)((uint32_t)PANEL_WIDTH * PANEL_HEIGHT * 2u),
                       (unsigned long)hs.fail_count);
            }
        }
        pl_loop_prof_record(PL_LOOP_PHASE_AUDIO_REPORT, time_us_64() - audio_report_phase_start_us);

        static uint32_t frame_count = 0;
        frame_count++;
        // Rate-limit the per-frame print to once a second (at a ~few-ms
        // frame time this is still hundreds of frames between prints) so
        // the CDC console stays readable rather than flooded -- the bead
        // asks for "CDC prints per-frame render and blit timing", which
        // this satisfies by printing exactly that breakdown, just not on
        // literally every single frame.
        pl_wdt_mark(PL_WDT_CP_REPORT_FRAME);
        uint64_t frame_report_phase_start_us = time_us_64();
        if (frame_count % 60 == 1) {
            pl_log(
                "frame %lu: render=%lluus blit=%lluus total=%lluus\r\n",
                (unsigned long)frame_count,
                (unsigned long long)(render_end_us - render_start_us),
                (unsigned long long)(blit_end_us - render_end_us),
                (unsigned long long)(blit_end_us - frame_start_us)
            );
        }
        // Bead pico-link-p1r.
        pl_loop_prof_record(PL_LOOP_PHASE_FRAME_REPORT, time_us_64() - frame_report_phase_start_us);

        // Bead pico-link-okx (D11): ONE shared ~1s report clock for both
        // pl_usb_pump_report and pl_a2dp_report, replacing their two
        // previously-independent rate-limit clocks -- see
        // pl_usb_pump_report's doc comment (usb_pump.h) for why an
        // unsynchronized pair of ~1.02s windows isn't good enough for this
        // bead's cross-report rate comparisons (sof_isr/s vs packets/s vs
        // enc_frames_total/s).
        static uint64_t s_last_shared_report_us = 0;
        uint64_t shared_now_us = time_us_64();
        // Bead pico-link-p1r: attribute the 1Hz shared-report block
        // (pl_usb_pump_report + pl_a2dp_report + pl_a2dp_publish_counters).
        // Deliberately excludes pl_loop_prof_publish_next() itself (called
        // below, after this block) -- this module's own publish cost is
        // not part of what it is measuring.
        uint64_t shared_report_phase_start_us = shared_now_us;
        if (s_last_shared_report_us == 0 || shared_now_us - s_last_shared_report_us >= 1000000) {
            uint32_t shared_report_dt_us =
                s_last_shared_report_us != 0 ? (uint32_t)(shared_now_us - s_last_shared_report_us) : 0;
            s_last_shared_report_us = shared_now_us;

            // Bead pico-link-tfj instrumentation, extended by pico-link-okx
            // -- see usb_pump.h's doc comment on pl_usb_pump_report.
            pl_wdt_mark(PL_WDT_CP_REPORT_SHARED);
            pl_usb_pump_report(shared_report_dt_us);

            // Bead pico-link-9eq2.3.2, design sec 5.1/7.1: the fault
            // evaluator runs at this SAME 1Hz thread-context point, BEFORE
            // pl_a2dp_report below -- it is drain_servo.c's pl_drain_servo_
            // fill_min()'s sole caller (design sec 5.6.5, renamed by bead
            // pico-link-ycm2.7.1) and must read it before pl_a2dp_report
            // needs the cached result.
            pl_fault_evaluate(ui, shared_now_us);

            // Bead pico-link-ycm2.7.1.1: poll the independent host-clock
            // reference at this SAME 1Hz point, BEFORE pl_a2dp_report --
            // it internally gates itself to a coarser ~10s window (see
            // host_clock_ref.c), and pl_a2dp_report below reads its cached
            // ppm via pl_host_clock_ref_ppm() on the same line as
            // servo_ppm/servo_learned_ppm so the two instruments are
            // directly comparable. Passes the SOF edge's OWN (count,
            // timestamp) pair, not shared_now_us -- host_clock_ref.c must
            // measure elapsed time between two real SOF edges, not
            // between two arbitrary thread-poll instants (see its module
            // doc for why that distinction is the whole fix).
            uint32_t host_clock_sof_count;
            uint64_t host_clock_sof_time_us;
            pl_usb_pump_sof_snapshot(&host_clock_sof_count, &host_clock_sof_time_us);
            pl_host_clock_ref_poll(host_clock_sof_time_us, host_clock_sof_count);

            // M4 S1 (bead pico-link-cz0.5.2), design sec 7 -- the a2dp:
            // report line. Thread context only (pl_a2dp_report does no
            // BTstack calls, only pl_log + plain counter reads).
            //
            // Bead pico-link-9eq2.3.2: fill_min is now sourced from
            // pl_fault_last_fill_min() (fault.c's cache of this window's
            // ONE pl_drain_servo_fill_min() read), not a second direct call
            // -- see pl_a2dp_report's own doc comment (a2dp.h) for why.
            pl_a2dp_report(shared_report_dt_us, pl_fault_last_fill_min());

            // Bead pico-link-auh, section 1: the non-starvable slot-0
            // ("ctr") snapshot -- same 1Hz point, does not replace the
            // verbose a2dp: lines above.
            pl_a2dp_publish_counters();

            // Bead pico-link-p1r: one phase's p50/p95/p99/max/count into
            // pl_prio slot 3, round-robin -- same 1Hz cadence as the rest
            // of this block. See pl_loop_prof.h's module doc.
            pl_loop_prof_publish_next();
        }
        pl_loop_prof_record(PL_LOOP_PHASE_SHARED_REPORT, time_us_64() - shared_report_phase_start_us);

        // Bead pico-link-okx (F1): drains whatever pl_log()/pl_log_locked()
        // queued this iteration to the actual console -- THREAD CONTEXT
        // ONLY, never an IRQ or the 0xC0 worker (see pl_log_ring.h's module
        // doc). Called every iteration, not rate-limited, so the ring stays
        // close to empty between report bursts.
#ifdef PL_DIAG_APTX_BENCH
        pl_aptx_bench_report();
#endif
#ifdef PL_DIAG_AAC_BENCH
        pl_aac_bench_report();
#endif
        pl_wdt_mark(PL_WDT_CP_LOG_DRAIN);
        uint64_t log_drain_start_us = time_us_64();
        pl_log_ring_drain();
        // Bead pico-link-p1r.
        pl_loop_prof_record(PL_LOOP_PHASE_LOG_DRAIN, time_us_64() - log_drain_start_us);

        // Bead pico-link-ufh: THE feed site -- exactly one call, from
        // thread context, in the superloop. Must never be fed from a timer
        // or IRQ (see watchdog_sup.h's module doc for why). Placed after
        // pl_a2dp_report() and before the pacing sleep below, per the
        // design doc's "Where the feed lives" section.
        pl_wdt_mark(PL_WDT_CP_WDT_SERVICE);
        uint64_t wdt_service_start_us = time_us_64();
        pl_reboot_service(); // bead pico-link-g40i.5
        pl_usb_presence_service(); // bead pico-link-dag6.1: swap the USB personality (debug-forced until dag6.3)
        pl_wdt_service();
        pl_wdt_report();
        // Bead pico-link-p1r.
        pl_loop_prof_record(PL_LOOP_PHASE_WDT_SERVICE, time_us_64() - wdt_service_start_us);

        // Bead pico-link-tfj: replaced the old unconditional sleep_ms(16)
        // with a deadline measured from frame_start_us -- the body above
        // (blit alone: 38.6ms as of pico-link-14l) already exceeds the
        // budget most of the time, so this sleeps only the remainder (zero,
        // in practice) rather than always adding a further flat 16ms.
        uint64_t frame_elapsed_us = time_us_64() - frame_start_us;
        // Bead pico-link-p1r: 0 whenever the body already exceeds
        // frame_budget_us (the expected case under load, per the comment
        // above), which is itself a useful data point -- a p50 of 0 here
        // confirms the sleep is not where the missing time goes.
        uint32_t sleep_phase_us = 0;
        if (frame_elapsed_us < frame_budget_us) {
            sleep_phase_us = (uint32_t)(frame_budget_us - frame_elapsed_us);
            // Bead pico-link-24wp.28: drains art chunks while it waits.
#if PL_BOOTSEL_SAMPLER
            pl_bootsel_button_wait(ui, frame_start_us + frame_budget_us);
#else
            pl_np_itf_idle_wait(ui, frame_start_us + frame_budget_us);
#endif
        }
        pl_loop_prof_record(PL_LOOP_PHASE_SLEEP, sleep_phase_us);
    }

    return 0;
}
