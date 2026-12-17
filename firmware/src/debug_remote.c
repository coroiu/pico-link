#include "debug_remote.h"
#include "usb_presence.h"

#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "pico/stdio.h"
#include "pico/stdlib.h"

// Bead pico-link-fhf: a2dp.h (below, for pl_a2dp_debug_skip_media_ticks)
// pulls in btstack.h, which collides with tusb.h's class/hid/hid_device.h
// in any TU that includes both (identical `hid_report_type_t` enum member
// names) -- see main.c's own doc comment on this exact conflict, first hit
// there when CFG_TUD_HID was enabled (bead pico-link-47z.1). Same fix:
// this TU calls no tud_hid_*() function directly (media keys go through
// media_keys.c, which has its own TU with the real config), so force
// CFG_TUD_HID off locally before pulling in tusb.h here.
#include "tusb_config.h"
#undef CFG_TUD_HID
#define CFG_TUD_HID 0
#include "tusb.h"

#include "a2dp.h"
#include "hardware/sync.h" // save_and_disable_interrupts (RATESW)
#include "bt.h"
#if PL_BLE_CONTROL
#include "ble_control.h"
#endif
#include "codec_ldac.h"
#include "dsp.h"
#include "media_keys.h"
#include "pl_prio.h"
#include "board.h"
#include "bt_transport.h"
#include "reboot.h"
#include "stack_guard.h"
#include "usb_class.h"
#include "usb_class_logic.h"
#if PL_BOOTSEL_SAMPLER
#include "bootsel_button.h"
#endif
#ifdef PL_CORE1_COMPOSE_SYNTH
#include "st7789.h"
#endif
#if PL_BOARD_HAS_VOICE
#ifdef PL_HFP_LOOPBACK
#include "hfp_loopback.h"
#endif
#include "voice.h"
#endif
#ifdef PL_PSRAM_TEST
#include "psram_test.h"
#endif
#ifdef PL_STAGING_PROBE
#include "stgprobe.h"
#endif
#include "stage_dma.h"
#include "usb_audio.h"
#include "usb_pump.h"
#include "volume.h"
#include "bt_transport_esp32.h"
#include "hardware/adc.h"
#include "hardware/clocks.h"
#include "hardware/vreg.h"

// Bead pico-link-ryw.11: the longest valid line used to be "NAV JUMP
// -32768" (15 chars), so 32 was comfortable headroom. An "EQ <Equalizer
// APO Filter line>" command is much longer -- e.g. "EQ Filter 8:  ON  PK
// Fc 9250 Hz  Gain -4.7 dB  BW Oct 0.413" is ~60 chars -- so this is
// raised to 96, still a small static buffer, with headroom past the
// longest line the XM3 preset (or any similarly-sized Equalizer APO
// document) actually needs.
#define PL_DEBUG_REMOTE_LINE_MAX 96
// Bounds how many raw bytes a single pl_debug_remote_poll() call drains
// from the CDC RX side, so a runaway or garbled host stream can never stall
// the main loop for one iteration -- generous relative to the longest valid
// line and to how much a host script would plausibly queue between polls
// at this loop's frame rate.
#define PL_DEBUG_REMOTE_MAX_BYTES_PER_POLL 256

// Bead pico-link-iu5o: clocks, VREG, die temperature and the baud arithmetic
// for the sysclk experiment. Read-only; safe at any clock.
static void log_sysinfo(void) {
    adc_init();
    adc_set_temp_sensor_enabled(true);
    adc_select_input(ADC_TEMPERATURE_CHANNEL_NUM);
    uint32_t raw = 0;
    for (int i = 0; i < 16; i++) raw += adc_read();
    raw /= 16;
    adc_set_temp_sensor_enabled(false);
    const float v = (float)raw * 3.3f / 4096.0f;
    const float t = 27.0f - (v - 0.706f) / 0.001721f;
    const uint32_t peri = clock_get_hz(clk_peri);
    uint32_t div = (8u * peri) / (uint32_t)PL_ESP32_HCI_BAUD;
    uint32_t ibrd = div >> 7, fbrd = ((div & 0x7fu) + 1u) / 2u;
    const uint32_t uart_actual = (4u * peri) / (64u * ibrd + fbrd);
    pl_log("sysinfo: sys=%lu peri=%lu usb=%lu vreg_enum=%u temp_raw=%lu temp_c_x10=%ld uart_hci_actual=%lu\r\n",
           (unsigned long)clock_get_hz(clk_sys), (unsigned long)peri, (unsigned long)clock_get_hz(clk_usb),
           (unsigned)vreg_get_voltage(), (unsigned long)raw, (long)(t * 10.0f), (unsigned long)uart_actual);
}

static char s_line[PL_DEBUG_REMOTE_LINE_MAX];
static size_t s_line_len;

// Parses one already-NUL-terminated, newline-stripped command line into
// *out. Returns true if it recognized a command, false otherwise -- a
// false return is never fatal, just logged by the caller.
static bool parse_line(const char *line, PlIntent *out) {
    if (strcmp(line, "NAV UP") == 0) {
        out->tag = PL_INTENT_TAG_UP;
        out->jump_by = 0;
        return true;
    }
    if (strcmp(line, "NAV DOWN") == 0) {
        out->tag = PL_INTENT_TAG_DOWN;
        out->jump_by = 0;
        return true;
    }
    if (strcmp(line, "NAV LEFT") == 0) {
        out->tag = PL_INTENT_TAG_LEFT;
        out->jump_by = 0;
        return true;
    }
    if (strcmp(line, "NAV RIGHT") == 0) {
        out->tag = PL_INTENT_TAG_RIGHT;
        out->jump_by = 0;
        return true;
    }
    if (strcmp(line, "NAV SELECT") == 0) {
        out->tag = PL_INTENT_TAG_SELECT;
        out->jump_by = 0;
        return true;
    }
    if (strcmp(line, "NAV BACK") == 0) {
        out->tag = PL_INTENT_TAG_BACK;
        out->jump_by = 0;
        return true;
    }
    if (strcmp(line, "NAV X") == 0) {
        out->tag = PL_INTENT_TAG_SHORTCUT_X;
        out->jump_by = 0;
        return true;
    }
    if (strcmp(line, "NAV Y") == 0) {
        out->tag = PL_INTENT_TAG_SHORTCUT_Y;
        out->jump_by = 0;
        return true;
    }
    if (strcmp(line, "NAV CW") == 0 || strcmp(line, "NAV CCW") == 0) {
        out->tag = line[5] == 'W' ? PL_INTENT_TAG_KNOB_CW : PL_INTENT_TAG_KNOB_CCW;
        out->jump_by = 0;
        return true;
    }
    if (strncmp(line, "NAV JUMP ", 9) == 0) {
        long v = strtol(line + 9, NULL, 10);
        out->tag = PL_INTENT_TAG_JUMP_BY;
        out->jump_by = (int16_t)v;
        return true;
    }
    return false;
}

// Returns the hex value of one ASCII hex digit, or -1 if `c` isn't one.
static int hex_nibble(char c) {
    if (c >= '0' && c <= '9') {
        return c - '0';
    }
    if (c >= 'a' && c <= 'f') {
        return c - 'a' + 10;
    }
    if (c >= 'A' && c <= 'F') {
        return c - 'A' + 10;
    }
    return -1;
}

// Bead pico-link-g48: parses "CONNECT <addr>" where <addr> is exactly 6
// bytes of hex, optionally ':'-or-'-'-separated (e.g. "AABBCCDDEEFF" or
// "AA:BB:CC:DD:EE:FF") -- anything else (wrong byte count, non-hex
// characters, extra separators) is rejected outright rather than guessed
// at. The address itself never touches static/global storage beyond this
// one out-parameter -- it is host-supplied per call, never a constant in
// this codebase (see bt.h's doc comment on pl_bt_debug_connect).
static bool parse_connect_addr(const char *line, uint8_t addr[6]) {
    if (strncmp(line, "CONNECT ", 8) != 0) {
        return false;
    }
    const char *p = line + 8;
    size_t byte_idx = 0;
    while (*p != '\0' && byte_idx < 6) {
        if (*p == ':' || *p == '-') {
            p++;
            continue;
        }
        int hi = hex_nibble(*p);
        if (hi < 0) {
            return false;
        }
        p++;
        int lo = hex_nibble(*p);
        if (lo < 0) {
            return false;
        }
        p++;
        addr[byte_idx++] = (uint8_t)((hi << 4) | lo);
    }
    return byte_idx == 6 && *p == '\0';
}

// Bead pico-link-fhf, test A: parses "SKIPTICKS <K>" where <K> is a
// non-negative decimal integer -- anything else (missing argument,
// non-digit characters, empty digit string) is rejected outright, same
// discipline as parse_connect_addr above. *out_ticks is only written on a
// true return.
//
// Clamped to PL_DEBUG_SKIP_TICKS_MAX (code review, 2026-09-07, non-
// blocking): the injection test only ever needs K=10 (~113ms of skipped
// drain at the real ~11.3ms tick cadence); an unbounded K typed at the CDC
// console -- or a garbled/malicious one -- could otherwise idle the drain
// for minutes, well past PL_WDT_MEDIA's stall deadline, on a debug-only
// path with no other guard. The accumulate-then-clamp order (rather than
// rejecting outright) matches this file's "never fatal, never wedges"
// contract for malformed input -- an oversized K still does SOMETHING
// bounded rather than nothing.
#define PL_DEBUG_SKIP_TICKS_MAX 1000u
// Bead pico-link-chc3, code review 2026-09-27, testability follow-up:
// parses "CANCELCONNECT <N>" where <N> is a decimal seq (0..65535,
// typically one a debug CONNECT just logged, from a2dp.h's PL_A2DP_DEBUG_
// SEQ_MIN..=PL_A2DP_DEBUG_SEQ_MAX range) -- same rejection discipline as
// parse_connect_addr/parse_skip_ticks (malformed input is rejected
// outright, not guessed at). Deliberately does NOT accept a value that
// overflows uint16_t; a decimal literal >65535 is rejected rather than
// silently truncated, since a wrong (truncated) seq could accidentally
// collide with a live session and cancel the wrong one.
static bool parse_cancel_connect_seq(const char *line, uint16_t *out_seq) {
    if (strncmp(line, "CANCELCONNECT ", 14) != 0) {
        return false;
    }
    const char *p = line + 14;
    if (*p == '\0') {
        return false;
    }
    uint32_t value = 0;
    for (; *p != '\0'; p++) {
        if (*p < '0' || *p > '9') {
            return false;
        }
        value = value * 10u + (uint32_t)(*p - '0');
        if (value > 0xFFFFu) {
            return false;
        }
    }
    *out_seq = (uint16_t)value;
    return true;
}

static bool parse_skip_ticks(const char *line, uint32_t *out_ticks) {
    if (strncmp(line, "SKIPTICKS ", 10) != 0) {
        return false;
    }
    const char *p = line + 10;
    if (*p == '\0') {
        return false;
    }
    // Saturating parse: once `value` reaches the clamp, stop advancing it
    // (and pin it there) rather than let further digits keep multiplying --
    // that would wrap a uint32_t on a long-enough digit string and could
    // land back BELOW the clamp by chance, defeating the point of it.
    uint32_t value = 0;
    for (; *p != '\0'; p++) {
        if (*p < '0' || *p > '9') {
            return false;
        }
        if (value < PL_DEBUG_SKIP_TICKS_MAX) {
            value = value * 10u + (uint32_t)(*p - '0');
            if (value > PL_DEBUG_SKIP_TICKS_MAX) {
                value = PL_DEBUG_SKIP_TICKS_MAX;
            }
        }
    }
    *out_ticks = value;
    return true;
}

// Bead pico-link-4v2.1 (VT1): formats the feature unit's current state
// (per-channel volume/mute plus the SET/GET call counters) into ONE line
// and publishes it through pl_prio.h's slot 4 -- see that header's slot-4
// doc comment for why this does not use pl_log(). CFG_TUD_AUDIO_FUNC_1_N_
// CHANNELS_RX is 2 (tusb_config.h) -> 3 channels (master + L + R), so the
// whole snapshot fits comfortably inside one PL_PRIO_SLOT_LEN=128 slot.
// Thread context only (pl_prio_publish()'s own contract) -- this is only
// ever called from pl_debug_remote_poll(), itself thread-context-only.
static void log_vol_snapshot(void) {
    uint8_t n_ch = pl_usb_audio_fu_channel_count();
    int16_t v0 = n_ch > 0 ? pl_usb_audio_fu_volume(0) : 0;
    int8_t m0 = n_ch > 0 ? pl_usb_audio_fu_mute(0) : 0;
    int16_t v1 = n_ch > 1 ? pl_usb_audio_fu_volume(1) : 0;
    int8_t m1 = n_ch > 1 ? pl_usb_audio_fu_mute(1) : 0;
    int16_t v2 = n_ch > 2 ? pl_usb_audio_fu_volume(2) : 0;
    int8_t m2 = n_ch > 2 ? pl_usb_audio_fu_mute(2) : 0;
    pl_prio_publish(
        4,
        "vol c0 v=%d m=%d c1 v=%d m=%d c2 v=%d m=%d set=%lu get=%lu",
        (int)v0,
        (int)m0,
        (int)v1,
        (int)m1,
        (int)v2,
        (int)m2,
        (unsigned long)pl_usb_audio_fu_set_calls(),
        (unsigned long)pl_usb_audio_fu_get_calls()
    );
}

// Bead pico-link-ryw.11: logs one pl_ui_debug_eq_command() result. `verb`
// is the command word being acknowledged ("EQ BEGIN", "EQ END", "EQ OFF",
// or "EQ line") -- kept separate from the raw line text so a rejected
// line's exact content (which may be long) only appears once, from the
// caller's own pl_log() of s_line.
static void log_eq_result(const char *verb, PlEqCommandResult result) {
    if (result.code == 0) {
        pl_log("debug-remote: %s -> ok\r\n", verb);
    } else {
        pl_log("debug-remote: %s -> error code=%ld line=%lu\r\n", verb, (long)result.code, (unsigned long)result.line);
    }
}

// Bead pico-link-ryw.11: logs the currently active debug EQ override's
// band count/preamp via pl_ui_debug_eq_status(), or "inactive" if none.
static void log_eq_status(struct PlUi *ui) {
    uint8_t band_count = 0;
    float preamp_db = 0.0f;
    if (pl_ui_debug_eq_status(ui, &band_count, &preamp_db)) {
        pl_log("debug-remote: EQ STATUS -> active bands=%u preamp=%.2fdB\r\n", (unsigned)band_count, (double)preamp_db);
    } else {
        pl_log("debug-remote: EQ STATUS -> inactive\r\n");
    }
}

// Bead pico-link-8uzg: last UI_DUMP_N rendered frames (rect_count, rects[0],
// idle tier), written by the main loop only, read by "UI DUMP" in the same
// thread context -- no locking needed.
#define UI_DUMP_N 8
static struct {
    uint32_t seq;
    uint8_t rect_count;
    uint8_t tier;
    uint16_t x, y, w, h;
} s_ui_ring[UI_DUMP_N];
static uint32_t s_ui_ring_seq;

static uint32_t s_rbench_remaining;

static bool s_rblog;
bool pl_debug_rblog_enabled(void) {
    return s_rblog;
}
bool pl_debug_rbench_take(void) {
    if (s_rbench_remaining == 0) {
        return false;
    }
    s_rbench_remaining--;
    return true;
}

void pl_debug_ui_record(const struct PlRenderOut *out, uint32_t tier) {
    uint32_t i = s_ui_ring_seq % UI_DUMP_N;
    s_ui_ring[i].seq = ++s_ui_ring_seq;
    s_ui_ring[i].rect_count = (uint8_t)out->rect_count;
    s_ui_ring[i].tier = (uint8_t)tier;
    bool have = out->rect_count > 0 && out->rects != NULL;
    s_ui_ring[i].x = have ? out->rects[0].x : 0;
    s_ui_ring[i].y = have ? out->rects[0].y : 0;
    s_ui_ring[i].w = have ? out->rects[0].w : 0;
    s_ui_ring[i].h = have ? out->rects[0].h : 0;
}

static void log_ui_dump(struct PlUi *ui) {
    static const char *const k_tier[] = {"Active", "Screensaver", "View", "Asleep"};
    uint32_t st = pl_ui_idle_status(ui);
    pl_log("ui: dump tier=%s lease=%u frames=%lu\r\n", k_tier[st & 3u], (unsigned)((st >> 2) & 1u), (unsigned long)s_ui_ring_seq);
    uint32_t n = s_ui_ring_seq < UI_DUMP_N ? s_ui_ring_seq : UI_DUMP_N;
    for (uint32_t k = 0; k < n; k++) {
        uint32_t idx = (s_ui_ring_seq - n + k) % UI_DUMP_N;
        pl_log("ui: f%lu rc=%u r0=%u,%u,%u,%u t=%s\r\n", (unsigned long)s_ui_ring[idx].seq, (unsigned)s_ui_ring[idx].rect_count,
               (unsigned)s_ui_ring[idx].x, (unsigned)s_ui_ring[idx].y, (unsigned)s_ui_ring[idx].w, (unsigned)s_ui_ring[idx].h,
               k_tier[s_ui_ring[idx].tier & 3u]);
    }
}

size_t pl_debug_remote_poll(struct PlUi *ui, PlIntent *out, size_t max) {
    size_t emitted = 0;

    // Bead pico-link-4v2.1 (VT1) "VOL WATCH": independent of whatever CDC
    // bytes are or aren't available below, republish the slot-4 snapshot
    // every time fu_set_calls() has advanced since the last check -- i.e.
    // once per FU SET macOS actually sends, at this poll's cadence (once
    // per superloop iteration, unconditional -- does not need
    // pl_usb_lock_try(), pl_prio_publish() touches only its own module's
    // memory). A burst of SETs faster than one superloop iteration apart
    // coalesces to the latest value in the burst, same latch semantics as
    // every other coalescing point in this firmware (pl_prio.h's own
    // module doc) -- acceptable for a step-grid measurement, since T1's
    // question is what values arrive, not their exact arrival timing.
    static uint32_t s_last_fu_set_calls;
    if (pl_usb_audio_watch_enabled()) {
        uint32_t calls = pl_usb_audio_fu_set_calls();
        if (calls != s_last_fu_set_calls) {
            s_last_fu_set_calls = calls;
            log_vol_snapshot();
        }
    }

    // Bead pico-link-okx (F2b): getchar_timeout_us(0) went through
    // pico_stdio_usb's stdio_usb_in_chars(), which calls tud_task() from
    // THREAD context under stdio_usb_mutex -- a second re-entrancy hole
    // alongside the one F2 closed for the log drain (tud_task() is not
    // reentrant, and the 0xC0 worker in usb_pump.c also calls it, under a
    // DIFFERENT mutex -- see this bead's design comment, Ada, 2026-08-30).
    // Read the CDC RX FIFO directly instead, under the same
    // pl_usb_lock_try() seam pl_log_ring_drain() uses (usb_pump.h):
    // non-blocking, no tud_task() call from here, and if the 0xC0 worker
    // holds the lock this whole poll is skipped -- the next call, a frame
    // or so later, tries again. Held for the WHOLE poll (not per byte):
    // tud_cdc_read() never blocks internally, so one lock/unlock pair per
    // superloop iteration is strictly less contention than re-acquiring it
    // up to PL_DEBUG_REMOTE_MAX_BYTES_PER_POLL times.
    if (!pl_usb_lock_try()) {
        return 0;
    }
    if (!tud_ready()) {
        pl_usb_unlock();
        return 0;
    }

    for (int budget = 0; budget < PL_DEBUG_REMOTE_MAX_BYTES_PER_POLL; budget++) {
        uint8_t byte;
        int c = (tud_cdc_read(&byte, 1) == 1) ? (int)byte : PICO_ERROR_TIMEOUT;
        if (c == PICO_ERROR_TIMEOUT) {
            break; // caught up -- nothing more waiting right now
        }
        if (c == '\r') {
            continue; // tolerate CRLF line endings from the host
        }
        if (c == '\n') {
            if (s_line_len > 0) {
                s_line[s_line_len] = '\0';
                uint8_t connect_addr[6];
                uint32_t skip_ticks;
                uint16_t cancel_seq;
                if (strcmp(s_line, "BOOTSEL") == 0) {
                    // Bead pico-link-vu4: routes around pico-link-d74 (the
                    // vendor CONTROL transfer on interface 4 that STALLs on
                    // a healthy board). This is CDC BULK data instead --
                    // a different endpoint and code path, same structural
                    // reason tools/usb-console/cdc_reader.py's direct-USB
                    // read works where the tty and control paths don't.
                    // The reset happens up to ~0.5 s later, from the
                    // superloop, after the links are dropped (reboot.h).
                    // "rebooted on purpose" vs "vanished/crashed" shows here.
                    pl_log("debug-remote: BOOTSEL\r\n");
                    pl_reboot_request(PL_REBOOT_TO_BOOTSEL);
                } else if (strncmp(s_line, "UAC SET ", 8) == 0) {
                    // Bead pico-link-53wk.2: start a class trial (1 or 2) and
                    // reboot once it is on flash -- the same path the web op
                    // and Settings will use.
                    const char *arg = s_line + 8;
                    const uint8_t cls = (uint8_t)(arg[0] - '0');
                    if (arg[1] == '\0' && pl_uc_class_valid(cls) && pl_usb_class_request_switch(cls)) {
                        pl_log("debug-remote: UAC SET %u accepted\r\n", (unsigned)cls);
                    } else {
                        pl_log("debug-remote: UAC SET %s ignored (bad class or already there)\r\n", arg);
                    }
                } else if (strncmp(s_line, "UAC HIRES ", 10) == 0) {
                    // Bead pico-link-f1rf.16.8: start a trial of the 96 kHz toggle (0 or 1).
                    const char *arg = s_line + 10;
                    if ((arg[0] == '0' || arg[0] == '1') && arg[1] == '\0' && pl_usb_class_request_hires(arg[0] == '1')) {
                        pl_log("debug-remote: UAC HIRES %s accepted\r\n", arg);
                    } else {
                        pl_log("debug-remote: UAC HIRES %s ignored (bad value, already there, or no PL_HIRES_USB)\r\n", arg);
                    }
                } else if (strcmp(s_line, "UAC STATUS") == 0) {
                    pl_usb_class_status_t st;
                    pl_usb_class_status(&st);
                    pl_log("debug-remote: UAC active=%u committed=%u trial=%u attempts=%u result=%u trial_boot=%u hires=0x%02x\r\n", (unsigned)st.active,
                           (unsigned)st.committed, (unsigned)st.trial, (unsigned)st.trial_attempts, (unsigned)st.last_result,
                           (unsigned)st.trial_boot, (unsigned)st.hires);
                } else if (strcmp(s_line, "REBOOT") == 0) {
                    pl_log("debug-remote: REBOOT\r\n");
                    pl_reboot_request(PL_REBOOT_TO_FLASH);
                } else if (strcmp(s_line, "PANIC") == 0) {
                    // Bead pico-link-g40i.5 V2: exercise the crash path.
                    panic("debug-remote PANIC");
#ifdef PL_XFADE
                } else if (strncmp(s_line, "XFADE ", 6) == 0) {
                    // Bead pico-link-u4vc.9: cover transition state; 0|1 overrides it (A/B).
                    const char *arg = s_line + 6;
                    if (strcmp(arg, "1") == 0 || strcmp(arg, "0") == 0) {
                        pl_ui_debug_set_xfade(ui, arg[0] == '1');
                    }
                    struct PlXfadeInfo xi = {0};
                    pl_ui_xfade_info(ui, &xi);
                    pl_log("debug-remote: XFADE on=%d phase=%u cur=%u reason=%u frames=%u elapsed=%lu\r\n",
                           (int)pl_ui_debug_xfade(ui), (unsigned)xi.phase, (unsigned)xi.cur_slot,
                           (unsigned)xi.last_reason, (unsigned)xi.frames, (unsigned long)xi.elapsed_us);
                    (void)pl_stage_dma_command("?");
#endif
                } else if (strncmp(s_line, "STAGEDMA ", 9) == 0) {
                    // Bead pico-link-u4vc.3: A/B switch + counters for the art-row prefetch.
                    pl_log("debug-remote: %s -> %s\r\n", s_line, pl_stage_dma_command(s_line + 9) ? "ok" : "unrecognized");
#ifdef PL_STAGING_PROBE
                } else if (strncmp(s_line, "STGPROBE ", 9) == 0) {
                    // Bead pico-link-u4vc.2: the probe's own command (mode / ROT / OFF).
                    pl_log("debug-remote: %s -> %s\r\n", s_line, pl_stgprobe_command(s_line + 9) ? "ok" : "unrecognized");
#endif
#ifdef PL_PSRAM_TEST
                } else if (strncmp(s_line, "PSRAM ", 6) == 0) {
                    // Bead pico-link-24wp.9: staged only; runs from the
                    // superloop (pl_psram_test_poll), not under the USB lock.
                    pl_log("debug-remote: %s -> %s\r\n", s_line,
                           pl_psram_test_request(s_line + 6) ? "staged" : "busy");
#endif
#if PL_BOARD_HAS_VOICE
#ifdef PL_HFP_LOOPBACK
                } else if (strncmp(s_line, "SCO ", 4) == 0) {
                    pl_log("debug-remote: %s -> %s\r\n", s_line,
                           pl_hfp_loopback_command(s_line + 4) ? "staged" : "unrecognized");
#endif
                } else if (strcmp(s_line, "SCOFORCERESET") == 0) {
                    int fr = pl_bt_transport_debug_force_reset();
                    pl_log("debug-remote: SCOFORCERESET -> %s\r\n",
                           fr == 0 ? "done" : (fr == -1 ? "refused (SCO not off)" : "unsupported"));
                } else if (strncmp(s_line, "VOICE ", 6) == 0) {
                    const char *arg = s_line + 6;
                    bool known = true;
                    if (strcmp(arg, "ON") == 0) {
                        pl_voice_start(true);
                    } else if (strcmp(arg, "ON CVSD") == 0) {
                        pl_voice_start(false);
                    } else if (strcmp(arg, "OFF") == 0) {
                        pl_voice_stop();
                    } else {
                        known = false;
                    }
                    pl_log("debug-remote: %s -> %s\r\n", s_line, known ? "staged" : "unrecognized");
                } else if (strncmp(s_line, "MIC BOOST ", 10) == 0) {
                    const char *arg = s_line + 10;
                    char *end;
                    long db = strtol(arg, &end, 10);
                    if (strcmp(arg, "AUTO") == 0) {
                        pl_voice_debug_force_mic_gain(0.0f);
                        pl_log("debug-remote: MIC BOOST AUTO -> UI's value\r\n");
                    } else if (end != arg && *end == '\0' && db >= 0 && db <= 18) {
                        // 0 must be exactly 1.0f: the bit-exact path.
                        pl_voice_debug_force_mic_gain(db == 0 ? 1.0f : powf(10.0f, (float)db / 20.0f));
                        pl_log("debug-remote: MIC BOOST %ld -> forced\r\n", db);
                    } else {
                        pl_log("debug-remote: MIC BOOST requires 0..18 or AUTO\r\n");
                    }
#endif
                } else if (parse_skip_ticks(s_line, &skip_ticks)) {
                    // Bead pico-link-fhf, test A: one-shot injection, not
                    // a NavIntent -- dispatched directly to a2dp.c's
                    // debug counter, same "direct dispatch, not through
                    // `out`" pattern as CONNECT below.
                    pl_log("debug-remote: SKIPTICKS %lu -> dispatched\r\n", (unsigned long)skip_ticks);
                    pl_a2dp_debug_skip_media_ticks(skip_ticks);
                } else if (parse_connect_addr(s_line, connect_addr)) {
                    // Not a NavIntent -- dispatched directly to bt.c
                    // rather than going through `out`/pl_ui_input, since
                    // there is no discovered DeviceEntry backing it (see
                    // bt.h's pl_bt_debug_connect doc comment). Still
                    // thread-context-only, called from this same
                    // main-loop poll.
                    pl_log("debug-remote: CONNECT %s -> dispatched\r\n", s_line + 8);
                    pl_bt_debug_connect(connect_addr);
                } else if (strcmp(s_line, "SCAN") == 0) {
                    pl_log("debug-remote: SCAN -> dispatched\r\n");
                    pl_bt_debug_scan();
                } else if (strcmp(s_line, "DISCONNECT") == 0) {
                    // Bead pico-link-nb6: mirrors the CONNECT branch above --
                    // no discovered DeviceEntry involved, so this bypasses
                    // out/pl_ui_input and dispatches straight to bt.c.
                    // No address needed (there is only ever one connection).
                    pl_log("debug-remote: DISCONNECT -> dispatched\r\n");
                    pl_bt_debug_disconnect();
                } else if (parse_cancel_connect_seq(s_line, &cancel_seq)) {
                    // Bead pico-link-chc3, code review 2026-09-27,
                    // testability follow-up: "CANCELCONNECT <seq>" targets
                    // an explicit seq (typically one a prior debug CONNECT
                    // logged) instead of PL_SEQ_ANY -- see bt.h's
                    // pl_bt_debug_cancel_connect_seq doc comment for why
                    // (H4: a stale cancel against an already-live session
                    // needs a real seq to be testable at all). Checked
                    // before the plain "CANCELCONNECT" strcmp below so a
                    // seq argument is never swallowed by it.
                    pl_log("debug-remote: CANCELCONNECT %u -> dispatched\r\n", (unsigned)cancel_seq);
                    pl_bt_debug_cancel_connect_seq(cancel_seq);
                } else if (strcmp(s_line, "CANCELCONNECT") == 0) {
                    // Bead pico-link-chc3, testability follow-up: injects
                    // Command::CancelConnect the same way core's wizard
                    // does on NAV BACK during Connecting/NotResponding --
                    // see bt.h's pl_bt_debug_cancel_connect doc comment for
                    // why CONNECT + NAV BACK alone can't reach this (the
                    // debug CONNECT path never puts the wizard on screen).
                    // No address, same convention as DISCONNECT above.
                    pl_log("debug-remote: CANCELCONNECT -> dispatched\r\n");
                    pl_bt_debug_cancel_connect();
                } else if (strcmp(s_line, "MIC STATUS") == 0 || strcmp(s_line, "MIC OFF") == 0 ||
                           strncmp(s_line, "MIC TONE", 8) == 0) {
                    // Bead pico-link-1q4u.5: "MIC TONE [hz]" proves the USB
                    // mic end to end without any Bluetooth. The answer goes
                    // through slot 4 so log congestion cannot drop it.
                    if (strcmp(s_line, "MIC OFF") == 0) {
                        pl_usb_mic_set_test_tone(0);
                    } else if (strncmp(s_line, "MIC TONE", 8) == 0) {
                        long hz = (s_line[8] == ' ') ? strtol(s_line + 9, NULL, 10) : 1000;
                        if (hz < 100 || hz > 7000) {
                            hz = 1000;
                        }
                        pl_usb_mic_set_test_tone((uint32_t)hz);
                        pl_log("debug-remote: MIC TONE %ld -> on\r\n", hz);
                    }
                    PlUsbMicStats mic;
                    pl_usb_mic_stats(&mic);
                    pl_prio_publish(
                        4,
                        "mic open=%d mute=%d fg=%lu fs=%lu opens=%lu frames=%lu under=%lu trim=%lu drop=%lu "
                        "S=%lu A=%lu U=%lu ur=%lu ux=%lu e5=%lu e50=%lu g50=%lu u1=%lu",
                        (int)mic.open,
                        (int)mic.muted, (unsigned long)mic.fu_get, (unsigned long)mic.fu_set,
                        (unsigned long)mic.opens, (unsigned long)mic.frames,
                        (unsigned long)mic.underruns, (unsigned long)mic.trimmed, (unsigned long)mic.dropped,
                        (unsigned long)mic.cum_sof, (unsigned long)mic.cum_miss_avail,
                        (unsigned long)mic.cum_miss_unavail, (unsigned long)mic.unarmed_runs,
                        (unsigned long)mic.unarmed_max, (unsigned long)mic.unarmed_at_le5,
                        (unsigned long)mic.unarmed_at_le50, (unsigned long)mic.unarmed_at_gt50,
                        (unsigned long)mic.unarmed_first
                    );
                    // Bead pico-link-1q4u.11: the delivery half, on its own
                    // slot so neither line can push the other out. Read it as
                    // sof_open - got = frames the host polled for and did not
                    // get; miss_unavail is the half that is OUR fault.
                    pl_prio_publish(
                        5,
                        "micd sof=%lu ma=%lu mu=%lu l1=%lu l2=%lu gx=%lu p17=%lu fs=%lu "
                        "uf=%lu un=%lu ug=%lu il=%lu af=%lu",
                        (unsigned long)mic.sof_open,
                        (unsigned long)mic.sof_miss_avail, (unsigned long)mic.sof_miss_unavail,
                        (unsigned long)mic.gap_late, (unsigned long)mic.gap_late2,
                        (unsigned long)mic.gap_max_us, (unsigned long)mic.pkt17,
                        (unsigned long)mic.fast_skips, (unsigned long)mic.unarmed_with_fs,
                        (unsigned long)mic.unarmed_no_fs, (unsigned long)mic.unarmed_gap_us,
                        (unsigned long)mic.isr_loads, (unsigned long)mic.arm_fail
                    );
                } else if (strcmp(s_line, "MEDIA PLAYPAUSE") == 0) {
                    // Bead pico-link-47z.2 (T2): exercises the USB HID half
                    // of media keys with NO Bluetooth/AVRCP involved -- see
                    // media_keys.h's module doc. Mirrors CONNECT/DISCONNECT
                    // above: dispatched directly, not a NavIntent, so it
                    // bypasses out/pl_ui_input entirely.
                    pl_log("debug-remote: MEDIA PLAYPAUSE -> dispatched\r\n");
                    pl_media_keys_push_tap(PL_MEDIA_KEY_USAGE_PLAY_PAUSE);
                } else if (strcmp(s_line, "MEDIA NEXT") == 0) {
                    pl_log("debug-remote: MEDIA NEXT -> dispatched\r\n");
                    pl_media_keys_push_tap(PL_MEDIA_KEY_USAGE_SCAN_NEXT);
                } else if (strcmp(s_line, "MEDIA PREV") == 0) {
                    pl_log("debug-remote: MEDIA PREV -> dispatched\r\n");
                    pl_media_keys_push_tap(PL_MEDIA_KEY_USAGE_SCAN_PREV);
                } else if (strcmp(s_line, "VOL GET") == 0) {
                    // Bead pico-link-4v2.1 (VT1): dumps the feature unit's
                    // stored state and call counters -- answers "did macOS
                    // ever write our feature unit, and what does it hold
                    // now", per design doc sec 9 (T1) question (i).
                    //
                    // Published via pl_prio.h's slot 4, NOT pl_log() --
                    // this file's own MEDIA/CONNECT/etc acknowledgements
                    // above use pl_log() and can be silently dropped under
                    // this firmware's background log-ring congestion (see
                    // pl_prio.h's slot-4 doc comment); a one-shot
                    // measurement command like this one must not be lost
                    // to that.
                    pl_log("debug-remote: VOL GET -> dispatched\r\n");
                    log_vol_snapshot();
                } else if (strcmp(s_line, "VOL WATCH") == 0) {
                    // Toggle. While on, pl_debug_remote_poll()'s own
                    // per-iteration check below (thread context, same as
                    // this handler) republishes the slot-4 snapshot every
                    // time pl_usb_audio_fu_set_calls() changes -- i.e.
                    // every FU SET macOS sends -- answering question (ii),
                    // the actual step grid macOS uses, not what the RANGE
                    // descriptor invites. Polled rather than logged
                    // straight from feature_unit_set_request()'s 0xC0 IRQ
                    // for the same reliability reason as VOL GET above,
                    // and because pl_prio_publish() is thread-context-only
                    // by its own contract (pl_prio.h).
                    bool now_on = !pl_usb_audio_watch_enabled();
                    pl_usb_audio_set_watch(now_on);
                    pl_log("debug-remote: VOL WATCH -> %s\r\n", now_on ? "ON" : "OFF");
                } else if (strncmp(s_line, "VOL SET", 7) == 0) {
                    // Bead pico-link-4v2.2 (VT2): drives volume.c's
                    // canonical value through the console, exercising the
                    // loop rule and circuit breaker (design sec 4) without
                    // any real USB/AVRCP producer wired yet. Applies and
                    // LOGS what it would emit to each peer via pl_prio.h's
                    // slot 4 -- it does not actually emit anything, since
                    // nothing reads volume.c's outbound latches until
                    // T3/T4. See volume.h's pl_volume_debug_set() doc
                    // comment.
                    const char *arg = s_line + 7;
                    long n = (*arg == ' ') ? strtol(arg + 1, NULL, 10) : -1;
                    if (n < 0 || n > 127) {
                        pl_log("debug-remote: VOL SET requires 0..127, got \"%s\"\r\n", s_line + 8);
                    } else {
                        pl_log("debug-remote: VOL SET %ld -> dispatched\r\n", n);
                        pl_volume_debug_set((uint8_t)n, time_us_64());
                    }
                } else if (strncmp(s_line, "VOL FUSET", 9) == 0) {
                    // Bead pico-link-rmp (VT4a.1): unlike "VOL SET" above
                    // (which drives volume.c's canonical AVRCP-domain
                    // value and does not touch the feature unit at all --
                    // nothing reads its outbound latches pre-T3/T4), this
                    // OVERWRITES fu_volume[0] (master channel) directly --
                    // simulates the device itself deciding a new volume,
                    // which is what VT4/AVRCP will eventually do. Takes
                    // the same 0..127 AVRCP-domain input as "VOL SET" and
                    // maps it through the bijection declared in
                    // feature_unit_get_request's GET_RANGE (bMin=-12700,
                    // bRes=100): raw = n*100 - 12700. Does NOT notify the
                    // host -- pair with "VOL INT" to do that, so the two
                    // steps can be measured independently.
                    const char *arg = s_line + 9;
                    long n = (*arg == ' ') ? strtol(arg + 1, NULL, 10) : -1;
                    if (n < 0 || n > 127) {
                        pl_log("debug-remote: VOL FUSET requires 0..127, got \"%s\"\r\n", s_line + 10);
                    } else {
                        int16_t raw = (int16_t)(n * 100 - 12700);
                        pl_usb_audio_fu_set_volume(0, raw);
                        pl_log("debug-remote: VOL FUSET %ld -> fu_volume[0]=%d\r\n", n, (int)raw);
                    }
                } else if (strcmp(s_line, "VOL INT") == 0) {
                    // Bead pico-link-2ue (VT4a): sends ONE UAC2
                    // feature-unit-volume-changed status packet on the AC
                    // interrupt endpoint (design doc sec 6, mechanism M1)
                    // and reports whether TinyUSB accepted/confirmed the
                    // send. Whether macOS's OWN slider then moves, or it
                    // follows up with a GET (pl_usb_audio_fu_get_calls()),
                    // is observed externally (AppleScript/afplay + a "VOL
                    // GET" afterward) -- this command only proves the
                    // packet left the device.
                    // Published via pl_prio.h's slot 4 (reusing log_vol_snapshot's
                    // slot -- both are one-shot VOL-family measurement commands
                    // from this same locked context, never concurrent), NOT
                    // pl_log(), for the same reliability reason as VOL GET/WATCH
                    // above: this result must survive this firmware's
                    // background log-ring congestion.
                    bool accepted = pl_usb_audio_send_fu_status_interrupt();
                    pl_prio_publish(
                        4,
                        "vol-int accepted=%d sent=%lu done=%lu",
                        (int)accepted,
                        (unsigned long)pl_usb_audio_int_sent(),
                        (unsigned long)pl_usb_audio_int_done()
                    );
                } else if (strncmp(s_line, "VOL HOSTUP", 10) == 0 || strncmp(s_line, "VOL HOSTDOWN", 12) == 0) {
                    // Bead pico-link-4v2.1 (VT1): pushes n HID Consumer
                    // Volume Increment/Decrement taps through the
                    // already-proven media_keys.c ring -- answers question
                    // (iii)/(iv), whether mechanism M2 moves macOS's own
                    // slider and whether macOS then writes our FU back in
                    // response (design doc sec 6, sec 9 T1).
                    bool up = (strncmp(s_line, "VOL HOSTUP", 10) == 0);
                    const char *arg = s_line + (up ? 10 : 12);
                    long n = (*arg == ' ') ? strtol(arg + 1, NULL, 10) : 1;
                    if (n < 1) {
                        n = 1;
                    }
                    if (n > 100) {
                        n = 100; // guard against a typo flooding the HID ring
                    }
                    pl_log("debug-remote: VOL %s %ld -> dispatched\r\n", up ? "HOSTUP" : "HOSTDOWN", n);
                    uint16_t usage = up ? PL_MEDIA_KEY_USAGE_VOLUME_INCREMENT : PL_MEDIA_KEY_USAGE_VOLUME_DECREMENT;
                    for (long i = 0; i < n; i++) {
                        pl_media_keys_push_tap(usage);
                    }
                } else if (strncmp(s_line, "VOLEV ", 6) == 0) {
                    // Bead pico-link-h8zz (T6 measurement): pushes one
                    // Event::VolumeChanged{level, muted, source} straight onto
                    // the UI ring -- the exact event the real sources emit --
                    // without touching canonical volume state or the peers.
                    // usage: VOLEV <level 0..127> <muted 0|1> <source 0|1|2>
                    char *end = NULL;
                    long lvl = strtol(s_line + 6, &end, 10);
                    long mut = strtol(end, &end, 10);
                    long src = strtol(end, &end, 10);
                    if (lvl < 0 || lvl > 127 || src < 0 || src > 2) {
                        pl_log("debug-remote: VOLEV usage: <0..127> <0|1> <0..2>\r\n");
                    } else {
                        pl_bt_push_volume_changed((uint8_t)lvl, mut != 0, (uint8_t)src);
                        pl_log("debug-remote: VOLEV %ld %ld %ld\r\n", lvl, mut, src);
                    }
                } else if (strncmp(s_line, "SAVER ", 6) == 0) {
                    // Bead pico-link-sube.9 (Aurora S5): pushes a
                    // DisplaySettingsLoaded event onto the UI ring (live only,
                    // NOT persisted) so the saver can be exercised without the
                    // Settings pages. usage: SAVER <disconnected 1..3> <timeout_s>
                    // <bright 0|10..100> <connected 1..3> [speed 0..3, default 0 =
                    // Normal; 1 Slow, 2 Fast, 3 Faster]
                    char *end = NULL;
                    long mode = strtol(s_line + 6, &end, 10);
                    long secs = strtol(end, &end, 10);
                    long bright = strtol(end, &end, 10);
                    long connected = strtol(end, &end, 10);
                    long speed = strtol(end, &end, 10); // absent -> 0 (Normal)
                    if (mode < 1 || mode > 3 || secs < 0 || secs > 65535 || bright < 0 || bright > 100 || connected < 1 || connected > 3 ||
                        speed < 0 || speed > 3) {
                        pl_log("debug-remote: SAVER usage: <disconnected 1..3> <timeout_s> <bright 0|10..100> <connected 1..3> [speed 0..3]\r\n");
                    } else {
                        struct PlEvent event = {
                            .version = PL_EVENT_ABI_VERSION,
                            .tag = PL_EVENT_TAG_DISPLAY_SETTINGS_LOADED,
                            .payload = {.display_settings =
                                            {.mode = (uint8_t)mode,
                                             .timeout_s = (uint16_t)secs,
                                             .saver_bright = (uint8_t)bright,
                                             .saver_connected = (uint8_t)connected,
                                             .saver_speed = (uint8_t)speed}},
                        };
                        pl_ui_push_event(ui, event);
                        pl_log("debug-remote: SAVER %ld %ld %ld %ld %ld\r\n", mode, secs, bright, connected, speed);
                    }
                } else if (strcmp(s_line, "TRIM POLICY GET") == 0) {
                    // Bead pico-link-8pp1.1, design sec 5: the round needs
                    // to confirm which policy is live before/after a
                    // switch, without waiting for the next 1Hz report line.
                    uint32_t hold_ms;
                    uint32_t hard_band_ms;
                    pl_a2dp_debug_trim_policy(&hold_ms, &hard_band_ms);
                    pl_log(
                        "debug-remote: TRIM POLICY GET -> hold_ms=%lu hard_band_ms=%lu\r\n", (unsigned long)hold_ms,
                        (unsigned long)hard_band_ms
                    );
                } else if (strcmp(s_line, "TRIM POLICY LOW") == 0) {
                    // Design sec 3/5's "Low latency" preset -- bit-identical
                    // to pre-8pp1.1 behaviour (hold 0, hard 15ms), the same
                    // values pl_a2dp_debug_set_trim_policy defaults to.
                    pl_a2dp_debug_set_trim_policy(0, 15);
                    pl_log("debug-remote: TRIM POLICY LOW -> hold_ms=0 hard_band_ms=15\r\n");
                } else if (strcmp(s_line, "TRIM POLICY STABLE") == 0) {
                    // Design sec 3/5's "Stable" preset -- hold 3s, hard
                    // 70ms (capped by the 32KB ring's headroom, see the
                    // design doc's own arithmetic).
                    pl_a2dp_debug_set_trim_policy(3000, 70);
                    pl_log("debug-remote: TRIM POLICY STABLE -> hold_ms=3000 hard_band_ms=70\r\n");
                } else if (strncmp(s_line, "TRIM POLICY ", 12) == 0) {
                    // Raw override: "TRIM POLICY <hold_ms> <hard_band_ms>"
                    // -- lets S2's round dial in values the two named
                    // presets above don't cover, without a reflash.
                    char *end1 = NULL;
                    long hold_ms = strtol(s_line + 12, &end1, 10);
                    bool hold_ok = end1 != s_line + 12;
                    char *end2 = NULL;
                    long hard_band_ms = hold_ok ? strtol(end1, &end2, 10) : 0;
                    bool hard_ok = hold_ok && end2 != end1;
                    if (!hold_ok || !hard_ok || hold_ms < 0 || hard_band_ms < 0) {
                        pl_log("debug-remote: TRIM POLICY requires \"<hold_ms> <hard_band_ms>\", got \"%s\"\r\n", s_line + 12);
                    } else {
                        pl_a2dp_debug_set_trim_policy((uint32_t)hold_ms, (uint32_t)hard_band_ms);
                        uint32_t applied_hold_ms;
                        uint32_t applied_hard_band_ms;
                        pl_a2dp_debug_trim_policy(&applied_hold_ms, &applied_hard_band_ms);
                        pl_log(
                            "debug-remote: TRIM POLICY %ld %ld -> hold_ms=%lu hard_band_ms=%lu (clamped)\r\n", hold_ms,
                            hard_band_ms, (unsigned long)applied_hold_ms, (unsigned long)applied_hard_band_ms
                        );
                    }
                } else if (strncmp(s_line, "ABR FLOOR", 9) == 0) {
                    // Bead pico-link-d42g (design .planning/design/
                    // 2026-09-25-adaptive-floor.md sec 4): drives the SAME
                    // wire encoding SET_ABR_FLOOR/PL:S:2 use (0/unset and
                    // 1 both mean 330kbps, 2 = 246kbps, 3 = 198kbps, other
                    // = 330kbps) straight into codec_ldac.c's live floor --
                    // no persistence, no FFI round-trip, so F2's by-ear
                    // round can retune mid-stream without a reflash.
                    const char *arg = s_line + 9;
                    long n = (*arg == ' ') ? strtol(arg + 1, NULL, 10) : -1;
                    if (n < 0 || n > 3) {
                        pl_log("debug-remote: ABR FLOOR requires 0..3, got \"%s\"\r\n", s_line + 10);
                    } else {
                        pl_codec_ldac_set_floor((uint8_t)n);
                        pl_log(
                            "debug-remote: ABR FLOOR %ld -> floor_rung=%ld\r\n", n, (long)pl_codec_ldac_floor_rung()
                        );
                    }
                } else if (strncmp(s_line, "LDAC RUNG", 9) == 0) {
                    // Bead pico-link-d42g, design sec "Debug": a debug PIN
                    // to any rung 0..8 (not just the three named EQMIDs
                    // pl_codec_ldac_pin_now's persisted-quality path
                    // reaches) -- lets the by-ear round hear 246/198
                    // directly, without having to manufacture real queue
                    // congestion to walk ABR down there. Goes through the
                    // same live-apply path as a manual quality pin:
                    // s_ldac_adaptive false, target = n, walked one step
                    // per fill() call.
                    const char *arg = s_line + 9;
                    long n = (*arg == ' ') ? strtol(arg + 1, NULL, 10) : -1;
                    if (n < 0 || n > PL_LDAC_ADAPTIVE_LADDER_RUNGS - 1) {
                        pl_log(
                            "debug-remote: LDAC RUNG requires 0..%d, got \"%s\"\r\n", PL_LDAC_ADAPTIVE_LADDER_RUNGS - 1,
                            s_line + 10
                        );
                    } else {
                        pl_codec_ldac_debug_pin_rung((int32_t)n);
                        pl_log("debug-remote: LDAC RUNG %ld -> requested\r\n", n);
                    }
                } else if (strncmp(s_line, "DSPPROG", 7) == 0) {
                    // Bead pico-link-ryw.1, design sec 1.4: the debug-only
                    // canned DSP program loader (ryw.2's M0-M3 hardware
                    // gate uses this before any UI exists). Dispatched
                    // straight to dsp.c's pl_dsp_debug_load_program(),
                    // same "direct dispatch, not through `out`" pattern as
                    // ABR FLOOR/LDAC RUNG above.
                    const char *arg = s_line + 7;
                    long n = (*arg == ' ') ? strtol(arg + 1, NULL, 10) : -1;
                    if (n < 0 || !pl_dsp_debug_load_program((int)n)) {
                        pl_log("debug-remote: DSPPROG requires 0..3, got \"%s\"\r\n", s_line + 8);
                    } else {
                        pl_log("debug-remote: DSPPROG %ld -> loaded\r\n", n);
                    }
                } else if (strcmp(s_line, "EQ BEGIN") == 0) {
                    // Bead pico-link-ryw.11: dispatched straight to Rust's
                    // session state, same "direct dispatch, not through
                    // `out`" pattern as DSPPROG/ABR FLOOR above.
                    log_eq_result("EQ BEGIN", pl_ui_debug_eq_command(ui, "BEGIN", 5));
                } else if (strcmp(s_line, "EQ END") == 0) {
                    PlEqCommandResult result = pl_ui_debug_eq_command(ui, "END", 3);
                    log_eq_result("EQ END", result);
                    if (result.code == 0) {
                        // Confirms the override actually took, with the
                        // band count/preamp it was built with -- not just
                        // that the command itself returned success.
                        log_eq_status(ui);
                    }
                } else if (strcmp(s_line, "EQ OFF") == 0) {
                    log_eq_result("EQ OFF", pl_ui_debug_eq_command(ui, "OFF", 3));
#ifdef PL_CORE1_COMPOSE_SYNTH
                } else if (strncmp(s_line, "C1SYN ", 6) == 0) {
                    // "C1SYN <block_us> <period_us>": synthetic encoder stand-in on
                    // core 1 (bead pico-link-naq0). "C1SYN 0 0" turns it off.
                    char *end = NULL;
                    const unsigned long b = strtoul(s_line + 6, &end, 10);
                    const unsigned long p = strtoul(end, NULL, 10);
                    st7789_c1_synth_set((uint32_t)b, (uint32_t)p);
                    pl_log("debug-remote: C1SYN block=%lu period=%lu\r\n", b, p);
                } else if (strncmp(s_line, "C1STALL ", 8) == 0) {
                    const unsigned long ms = strtoul(s_line + 8, NULL, 10);
                    st7789_c1_debug_stall((uint32_t)ms);
                    pl_log("debug-remote: C1STALL %lu ms armed\r\n", ms);
#endif
#if PL_BOOTSEL_SAMPLER
                } else if (strncmp(s_line, "BTNRATE ", 8) == 0) {
                    const long hz = strtol(s_line + 8, NULL, 10);
                    pl_bootsel_button_set_rate(hz > 0 ? (uint32_t)hz : 0u);
                } else if (strcmp(s_line, "BTNSTAT") == 0) {
                    pl_bootsel_button_log_stats();
#endif
                } else if (strcmp(s_line, "USBSWAP") == 0 || strncmp(s_line, "USBSWAP ", 8) == 0) {
                    // Bead pico-link-dag6.1: force the USB personality
                    // (hidden = no sound card) without any policy -- the
                    // dag6.2 host gate's lever. "USBSWAP 1" hides, "USBSWAP 0"
                    // presents, "USBSWAP" only reports. Runs from the superloop.
                    bool accepted = false;
                    if (s_line[7] == ' ') {
                        pl_usb_presence_policy_suspend(true); // else the policy undoes the force
                        accepted = pl_usb_presence_request(strtol(s_line + 8, NULL, 10) != 0);
                    }
                    pl_log("debug-remote: USBSWAP hidden=%d swapping=%d swaps=%u accepted=%d\r\n",
                           (int)pl_usb_presence_hidden(), (int)pl_usb_presence_swapping(),
                           pl_usb_presence_swap_count(), (int)accepted);
                } else if (strcmp(s_line, "RATESW") == 0 || strncmp(s_line, "RATESW ", 7) == 0) {
                    // Bead pico-link-f1rf.16.2 (H1): "RATESW 48" / "RATESW 96" injects a host
                    // sample-rate change through the same latch the USB control callback uses
                    // (usb_audio.c pl_usb_audio_host_rate_changed); the superloop then runs the
                    // real ring flush + converter switch + re-prime. "RATESW" alone reads the
                    // counters. NOTE: the host's actual stream does not change, so the audio is
                    // at the wrong speed after an injected switch; this is a lever for the path
                    // table, the gap and the counters, not for listening.
                    bool accepted = false;
                    if (s_line[6] == ' ') {
                        const long v = strtol(s_line + 7, NULL, 10);
                        const uint32_t hz = v == 48 ? 48000u : (v == 96 ? 96000u : (uint32_t)v);
                        const uint32_t irq = save_and_disable_interrupts(); // the latch has one writer: the USB IRQ
                        accepted = pl_usb_audio_host_rate_changed(hz);
                        restore_interrupts(irq);
                    }
                    pl_a2dp_rate_log(accepted ? "RATESW-injected" : "RATESW");
                } else if (strcmp(s_line, "USBHIDE") == 0 || strncmp(s_line, "USBHIDE ", 8) == 0) {
                    // Bead pico-link-dag6.4: toggle the hide-when-no-headphones
                    // setting (and resume the policy after a USBSWAP force).
                    if (s_line[7] == ' ') {
                        pl_usb_hide_set_enabled(strtol(s_line + 8, NULL, 10) != 0);
                    }
                    pl_log("debug-remote: USBHIDE enabled=%d hidden=%d swaps=%u link=%d\r\n",
                           (int)pl_usb_hide_enabled(), (int)pl_usb_presence_hidden(),
                           pl_usb_presence_swap_count(), (int)pl_bt_link_connected());
#if PL_BLE_CONTROL
                } else if (strncmp(s_line, "BLEPRM ", 7) == 0) {
                    // pico-link-br0j.1: "BLEPRM itv_min itv_max lat timeout" (1.25 ms, 1.25 ms,
                    // events, 10 ms) pins the LE connection-parameter request; "BLEPRM 0 0 0 0" clears it.
                    char *e1 = NULL, *e2 = NULL, *e3 = NULL, *e4 = NULL;
                    const unsigned long lo = strtoul(s_line + 7, &e1, 10);
                    const unsigned long hi = strtoul(e1, &e2, 10);
                    const unsigned long lat = strtoul(e2, &e3, 10);
                    const unsigned long to = strtoul(e3, &e4, 10);
                    if (e4 != e3 && lo <= 3200 && hi <= 3200 && lat <= 499 && to <= 3200) {
                        pl_ble_control_debug_params((uint16_t)lo, (uint16_t)hi, (uint16_t)lat, (uint16_t)to);
                        pl_log("debug-remote: BLEPRM %lu %lu %lu %lu\r\n", lo, hi, lat, to);
                    } else {
                        pl_log("debug-remote: BLEPRM needs itv_min itv_max lat timeout\r\n");
                    }
                } else if (strcmp(s_line, "BLESTAT") == 0) {
                    pl_ble_control_debug_stat();
                } else if (strcmp(s_line, "BLEBONDS") == 0) {
                    pl_ble_control_debug_bonds();
                } else if (strncmp(s_line, "BLEFORGET ", 10) == 0) {
                    // "BLEFORGET <idx|all>": remove LE bond(s); applied within ~250 ms.
                    if (strcmp(s_line + 10, "all") == 0) {
                        pl_ble_control_request_forget(0xFFu);
                        pl_log("debug-remote: BLEFORGET all\r\n");
                    } else {
                        const long idx = strtol(s_line + 10, NULL, 10);
                        if (idx >= 0 && idx < 31 && s_line[10] >= '0' && s_line[10] <= '9') {
                            pl_ble_control_request_forget((uint8_t)idx);
                            pl_log("debug-remote: BLEFORGET %ld\r\n", idx);
                        } else {
                            pl_log("debug-remote: BLEFORGET needs <idx|all>\r\n");
                        }
                    }
#endif
                } else if (strncmp(s_line, "RBLOG ", 6) == 0) {
                    s_rblog = strtol(s_line + 6, NULL, 10) != 0;
                    pl_log("debug-remote: RBLOG %d\r\n", (int)s_rblog);
                } else if (strncmp(s_line, "STKTEST ", 8) == 0) {
                    // pico-link-fl24.4: "STKTEST 0|1" recurses on core 0 / core 1 until MSPLIM
                    // faults. Expect one reboot and a "stack overflow core N" panic record.
                    const long core = strtol(s_line + 8, NULL, 10);
                    if (core == 0 || core == 1) {
                        pl_log("debug-remote: STKTEST core %ld -- recursing until the stack guard faults\r\n", core);
                        pl_stktest_start((uint32_t)core);
                    } else {
                        pl_log("debug-remote: STKTEST needs 0 or 1\r\n");
                    }
                } else if (strcmp(s_line, "SYSINFO") == 0) {
                    log_sysinfo();
                    pl_bt_transport_log_boot_state();
                } else if (strncmp(s_line, "RBENCH ", 7) == 0) {
                    long n = strtol(s_line + 7, NULL, 10);
                    s_rbench_remaining = (n > 0 && n <= 1000) ? (uint32_t)n : 0;
                    pl_log("debug-remote: RBENCH %lu\r\n", (unsigned long)s_rbench_remaining);
                } else if (strcmp(s_line, "UI DUMP") == 0) {
                    log_ui_dump(ui);
                } else if (strcmp(s_line, "EQ STATUS") == 0) {
                    log_eq_status(ui);
                } else if (strncmp(s_line, "EQ ", 3) == 0) {
                    // Anything else after "EQ " is one Equalizer APO text
                    // line (a "Preamp: ..." or "Filter N: ..." line),
                    // fed to the in-progress session. Must come AFTER the
                    // exact BEGIN/END/OFF/STATUS matches above, since
                    // those also start with "EQ ".
                    const char *line_text = s_line + 3;
                    log_eq_result("EQ line", pl_ui_debug_eq_command(ui, line_text, strlen(line_text)));
                } else if (emitted < max) {
                    PlIntent intent;
                    if (parse_line(s_line, &intent)) {
                        out[emitted++] = intent;
                        pl_log("debug-remote: %s -> injected\r\n", s_line);
                    } else {
                        pl_log("debug-remote: unrecognized line: \"%s\"\r\n", s_line);
                    }
                } else {
                    // `max` intents already queued this call -- drop the
                    // rest of the line rather than overflow `out`. The
                    // next poll() call will pick up whatever the host
                    // sends after this point; nothing here is lost from
                    // the CDC buffer itself, only from this call's batch.
                    pl_log("debug-remote: dropped \"%s\" -- out buffer full this poll\r\n", s_line);
                }
                s_line_len = 0;
            }
            continue;
        }
        if (s_line_len + 1 < PL_DEBUG_REMOTE_LINE_MAX) {
            s_line[s_line_len++] = (char)c;
        } else {
            // Overlong line -- drop what's buffered and resync on the next
            // newline rather than overflowing s_line.
            pl_log("debug-remote: line too long, discarding and resyncing\r\n");
            s_line_len = 0;
        }
    }
    pl_usb_unlock();
    return emitted;
}
