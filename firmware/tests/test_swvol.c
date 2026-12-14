// Host test for software volume (bead pico-link-31ej): swvol_logic.h, the
// gain kernel in the real dsp.c, and a randomised safety property over the
// real volume.c, avrcp_volume_logic.h and dsp.c with a model sink.
// Build + run (from the repo root):
//   mkdir -p /tmp/hostinc/hardware /tmp/hostinc/pico
//   printf 'static inline void __dmb(void) { __sync_synchronize(); }\nstatic inline unsigned save_and_disable_interrupts(void) { return 0; }\nstatic inline void restore_interrupts(unsigned s) { (void)s; }\n' > /tmp/hostinc/hardware/sync.h
//   printf '#define __not_in_flash_func(f) f\n' > /tmp/hostinc/pico/platform.h
//   : > /tmp/hostinc/pico.h
//   printf 'static inline unsigned int __get_FPSCR(void) { return 0; }\nstatic inline void __set_FPSCR(unsigned int v) { (void)v; }\n' > /tmp/hostinc/RP2350.h
//   cc -std=c11 -Wall -Wextra -I firmware/src -I /tmp/hostinc firmware/tests/test_swvol.c firmware/src/dsp.c -lm \
//      -o /tmp/test_swvol && /tmp/test_swvol
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

// volume.c is compiled into this file; its two platform headers are replaced.
#define PL_BT_H
#define PICO_LINK_USB_PUMP_H
static inline void pl_bt_push_volume_changed(uint8_t l, _Bool m, uint8_t s) { (void)l; (void)m; (void)s; }
static inline void pl_log(const char *fmt, ...) { (void)fmt; }
#include <stdbool.h>
#include <stdint.h>
#include "volume.c"

#include "avrcp_volume_logic.h"
#include "dsp.h"
#include "swvol_logic.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)

#define BLOCK 128
#define SEC 1000000ull

// ------------------------------------------------------------------ table
static void test_table(void) {
    CHECK(PL_SWVOL_Q16[0] == 0);
    CHECK(PL_SWVOL_Q16[127] == PL_SWVOL_UNITY);
    CHECK(PL_SWVOL_Q16[1] == PL_SWVOL_Q16_LEVEL1);
    for (int l = 1; l < 128; l++) {
        double want = round(65536.0 * pow(10.0, (l - 127) * 100.0 / 256.0 / 20.0));
        CHECK(fabs((double)PL_SWVOL_Q16[l] - want) <= 1.0);
        CHECK(PL_SWVOL_Q16[l] > PL_SWVOL_Q16[l - 1]);
    }
    CHECK(pl_swvol_target_q16(0, false, false) == PL_SWVOL_Q16[PL_SWVOL_DEFAULT_LEVEL]);
    CHECK(pl_swvol_target_q16(0, true, false) == 0);
    CHECK(pl_swvol_target_q16(127, true, false) == PL_SWVOL_UNITY);
    CHECK(pl_swvol_target_q16(127, true, true) == 0);
    CHECK(pl_swvol_gain_q16(PL_SWVOL_ABS, 5) == PL_SWVOL_UNITY);
    CHECK(pl_swvol_gain_q16(PL_SWVOL_UNKNOWN, 5) == 5);
    CHECK(pl_swvol_gain_q16(PL_SWVOL_SW, 5) == 5);
}

// ------------------------------------------------------------------ kernel
static void fill(int16_t *p, int16_t v) {
    for (int i = 0; i < BLOCK * 2; i++) p[i] = v;
}

static void test_kernel(void) {
    int16_t b[BLOCK * 2], orig[BLOCK * 2];

    // Unity is bit-exact.
    pl_dsp_rt_reset_state();
    for (int i = 0; i < BLOCK * 2; i++) b[i] = orig[i] = (int16_t)(i * 521 - 32768);
    b[0] = orig[0] = -32768;
    b[1] = orig[1] = 32767;
    pl_dsp_rt_apply_volume(b, BLOCK, PL_SWVOL_UNITY);
    CHECK(memcmp(b, orig, sizeof(b)) == 0);

    // First block after a reset takes the target at once, both directions.
    pl_dsp_rt_reset_state();
    fill(b, 20000);
    pl_dsp_rt_apply_volume(b, BLOCK, 32768);
    CHECK(b[0] == 10000 && b[BLOCK * 2 - 1] == 10000 && pl_dsp_volume_gain_q16() == 32768);

    // No overflow at full-scale negative; round to nearest, symmetric off ties.
    fill(b, -32768);
    pl_dsp_rt_apply_volume(b, BLOCK, 32768);
    CHECK(b[0] == -16384);
    pl_dsp_rt_reset_state();
    for (int s = -32767; s <= 32767; s += 97) {
        uint32_t g = PL_SWVOL_Q16[100];
        fill(b, (int16_t)s);
        pl_dsp_rt_apply_volume(b, BLOCK, g);
        CHECK(b[0] == (int16_t)lround((double)s * g / 65536.0));
        int16_t pos = b[0];
        fill(b, (int16_t)-s);
        pl_dsp_rt_apply_volume(b, BLOCK, g);
        CHECK(b[0] == -pos);
    }

    // A decrease lands within one block, ramping continuously into it.
    pl_dsp_rt_reset_state();
    fill(b, 30000);
    pl_dsp_rt_apply_volume(b, BLOCK, PL_SWVOL_UNITY);
    fill(b, 30000);
    pl_dsp_rt_apply_volume(b, BLOCK, PL_SWVOL_Q16[1]);
    CHECK(pl_dsp_volume_gain_q16() == PL_SWVOL_Q16[1]);
    CHECK(b[0] < 30000 && b[0] > 29500);
    for (int i = 1; i < BLOCK; i++) CHECK(b[2 * i] <= b[2 * (i - 1)]);
    CHECK(abs(b[BLOCK * 2 - 1] - (int)lround(30000.0 * PL_SWVOL_Q16[1] / 65536.0)) <= 1);

    // An increase is slew-limited: at most one level step a block, ~340 ms
    // from mute to unity, continuous across blocks.
    pl_dsp_rt_reset_state();
    fill(b, 0);
    pl_dsp_rt_apply_volume(b, BLOCK, 0);
    int blocks = 0, last = 0;
    uint32_t prev = 0;
    while (pl_dsp_volume_gain_q16() < PL_SWVOL_UNITY) {
        fill(b, 30000);
        pl_dsp_rt_apply_volume(b, BLOCK, PL_SWVOL_UNITY);
        uint32_t now = pl_dsp_volume_gain_q16();
        if (prev >= PL_SWVOL_Q16_LEVEL1) CHECK(now <= prev * 1.0461 + 1);
        else CHECK(now <= PL_SWVOL_Q16_LEVEL1);
        CHECK(b[0] >= last && b[0] - last <= 40);
        last = b[BLOCK * 2 - 2];
        prev = now;
        CHECK(++blocks < 200);
    }
    CHECK(blocks >= 120 && blocks <= 135);
}

// ------------------------------------------------------------------ mode machine
static pl_swvol_t connected(uint64_t now) {
    pl_swvol_t s;
    pl_swvol_reset(&s);
    pl_swvol_stream_open(&s, now);
    pl_swvol_tick(&s, true, true, now);
    return s;
}

static void test_modes(void) {
    pl_swvol_t s = connected(0);
    CHECK(s.mode == PL_SWVOL_UNKNOWN);
    // Probe waits for the sink's report or 1 s.
    CHECK(!pl_swvol_probe_due(&s, SEC - 1));
    CHECK(pl_swvol_probe_due(&s, SEC));
    pl_swvol_probe_t p = pl_swvol_probe(&s, 100, true, SEC);
    CHECK(p.level == PL_SWVOL_PROBE_CAP && p.set_canonical_first);
    CHECK(!pl_swvol_probe_due(&s, SEC + 1));
    s = connected(0);
    p = pl_swvol_probe(&s, 40, true, SEC);
    CHECK(p.level == 40 && !p.set_canonical_first);
    p = pl_swvol_probe(&s, PL_SWVOL_DEFAULT_LEVEL, false, SEC);
    CHECK(p.level == PL_SWVOL_PROBE_CAP && p.set_canonical_first);
    s = connected(0);
    CHECK(!pl_swvol_sink_report(&s, 110)); // held, not applied
    CHECK(pl_swvol_probe_due(&s, 1));
    p = pl_swvol_probe(&s, 40, true, 1);
    CHECK(p.level == 110 && !p.set_canonical_first);

    // Only ACCEPTED leads to ABS; no verdict or a pending change does not.
    CHECK(pl_swvol_response(&s, false, false, 110, 40, false) == PL_SWVOL_DO_NOTHING && s.mode == PL_SWVOL_UNKNOWN);
    CHECK(pl_swvol_response(&s, true, false, 110, 40, true) == PL_SWVOL_DO_NOTHING && s.mode == PL_SWVOL_UNKNOWN);
    CHECK(pl_swvol_response(&s, true, false, 110, 40, false) == PL_SWVOL_ADOPT_HELD && s.mode == PL_SWVOL_ABS);
    // A late refusal or a give-up changes nothing in ABS.
    CHECK(pl_swvol_response(&s, false, true, 40, 40, false) == PL_SWVOL_DO_NOTHING && s.mode == PL_SWVOL_ABS);
    pl_swvol_gave_up(&s);
    CHECK(s.mode == PL_SWVOL_ABS && pl_swvol_sink_report(&s, 3));

    // Accepting more than was asked is not enough.
    s = connected(0);
    CHECK(pl_swvol_response(&s, true, false, 90, 40, false) == PL_SWVOL_RESEND && s.mode == PL_SWVOL_UNKNOWN);
    CHECK(pl_swvol_response(&s, true, false, 40, 40, false) == PL_SWVOL_DO_NOTHING && s.mode == PL_SWVOL_ABS);
    // A newer SET supersedes the report.
    s = connected(0);
    (void)pl_swvol_sink_report(&s, 110);
    pl_swvol_report_t r = {0};
    pl_swvol_sending(&s, &r, 30);
    CHECK(!s.held_valid);

    // Refused (REJECTED / NOT_IMPLEMENTED), unanswered, no AVRCP, released: SW.
    s = connected(0);
    (void)pl_swvol_response(&s, false, true, 40, 40, false);
    CHECK(s.mode == PL_SWVOL_SW);
    // SW is sticky.
    CHECK(pl_swvol_response(&s, true, false, 40, 40, false) == PL_SWVOL_DO_NOTHING && s.mode == PL_SWVOL_SW);
    CHECK(!pl_swvol_sink_report(&s, 127) && !s.held_valid && !pl_swvol_probe_due(&s, 100 * SEC));
    pl_swvol_reset(&s);
    CHECK(s.mode == PL_SWVOL_UNKNOWN);

    s = connected(0);
    pl_swvol_gave_up(&s);
    CHECK(s.mode == PL_SWVOL_SW);

    pl_swvol_reset(&s);
    pl_swvol_tick(&s, true, false, 0);
    CHECK(s.mode == PL_SWVOL_UNKNOWN); // no stream yet
    pl_swvol_stream_open(&s, SEC);
    pl_swvol_tick(&s, true, false, 6 * SEC - 1);
    CHECK(s.mode == PL_SWVOL_UNKNOWN);
    pl_swvol_tick(&s, true, false, 6 * SEC);
    CHECK(s.mode == PL_SWVOL_SW);

    s = connected(0);
    pl_swvol_tick(&s, true, false, 1);
    CHECK(s.mode == PL_SWVOL_SW);
    s = connected(0);
    (void)pl_swvol_response(&s, true, false, 40, 40, false);
    pl_swvol_tick(&s, true, false, 1);
    CHECK(s.mode == PL_SWVOL_SW); // ABS, then released under A2DP
    s = connected(0);
    pl_swvol_tick(&s, false, false, 1);
    CHECK(s.mode == PL_SWVOL_UNKNOWN); // released with A2DP gone

    // Unset level.
    CHECK(pl_swvol_effective_level(0, false) == PL_SWVOL_DEFAULT_LEVEL);
    CHECK(pl_swvol_effective_level(0, true) == 0);
}

// ------------------------------------------------------------------ safety property
// The glue of a2dp.c, around the real modules.
typedef enum { SINK_ABS, SINK_REJECTS, SINK_NOT_IMPL, SINK_SILENT, SINK_KINDS } sink_kind_t;

typedef struct {
    sink_kind_t kind;
    int level; // gain the sink applies; -1: unity
    bool avrcp;
    bool in_flight;
    uint8_t in_flight_level;
} sink_t;

static struct {
    pl_swvol_t sw;
    pl_avrcp_vol_t av;
    uint32_t target;
    int set_req;
    bool a2dp_up;
    uint64_t now;
    pl_swvol_report_t report;
    sink_t sink;
    bool report_queued;  // a sink report volume.c has not drained
    int published_level; // effective level behind `target`, -1: muted
    bool fu_mute;
    int user_level;               // the latest request volume.c has drained
    int pending_host, pending_sink; // requests not drained yet, -1: none
} w;

static double gain_of(int level) { return level < 0 ? 0.0 : PL_SWVOL_Q16[level] / 65536.0; }

static const uint8_t PEER[6] = {1, 2, 3, 4, 5, 6};

static void world_init(void) {
    memset(&w, 0, sizeof(w));
    pl_volume_init();
    w.now = 10 * SEC;
    w.user_level = PL_SWVOL_DEFAULT_LEVEL;
    w.pending_host = w.pending_sink = -1;
}

static void host_set(int level) {
    pl_volume_notify_host_raw((int16_t)(level * 100 - 12700));
    w.pending_host = level;
}

static void heartbeat(void) {
    bool was_up = w.sw.avrcp_up;
    pl_swvol_tick(&w.sw, w.a2dp_up, w.a2dp_up && w.sink.avrcp, w.now);
    if (!was_up && w.sw.avrcp_up) pl_swvol_recall(&w.sw, &w.report, PEER);
    if (w.sw.mode == PL_SWVOL_SW) {
        (void)pl_volume_take_avrcp_desired(NULL);
        pl_avrcp_vol_reset(&w.av);
        return;
    }
    if (pl_avrcp_vol_busy(&w.av, w.now)) return;
    uint8_t level = 0;
    bool has_new = pl_volume_take_avrcp_desired(&level);
    if (!has_new && w.av.state == PL_AVRCP_VOL_IDLE && pl_swvol_probe_due(&w.sw, w.now)) {
        pl_swvol_probe_t p =
            pl_swvol_probe(&w.sw, pl_swvol_effective_level(pl_volume_level(), pl_volume_is_set()), pl_volume_is_set(), w.now);
        if (p.set_canonical_first) {
            w.set_req = p.level + 1;
            return;
        }
        has_new = true;
        level = p.level;
    }
    if (has_new) pl_swvol_sending(&w.sw, &w.report, level);
    pl_avrcp_vol_action_t a = pl_avrcp_vol_next(&w.av, has_new, level, w.now);
    if (a == PL_AVRCP_VOL_GIVE_UP) pl_swvol_gave_up(&w.sw);
    if (a != PL_AVRCP_VOL_SEND) return;
    if (!w.sink.avrcp) {
        pl_avrcp_vol_reset(&w.av);
        return;
    }
    w.sink.in_flight = true;
    w.sink.in_flight_level = w.av.level;
    pl_avrcp_vol_sent(&w.av, true, w.now);
}

static void superloop(void) {
    pl_volume_service(w.now);
    w.report_queued = false;
    // The latest request wins; volume.c drains the host first, then the sink.
    if (w.pending_host >= 0) w.user_level = w.pending_host;
    if (w.pending_sink >= 0) w.user_level = w.pending_sink;
    w.pending_host = w.pending_sink = -1;
    pl_volume_set_sink_holds_volume(w.sw.mode == PL_SWVOL_ABS);
    if (w.set_req) {
        pl_volume_device_lower_to((uint8_t)(w.set_req - 1), w.now);
        w.set_req = 0;
    }
    if (w.sw.mode == PL_SWVOL_SW && !pl_volume_is_set()) {
        pl_volume_device_lower_to(PL_SWVOL_DEFAULT_LEVEL, w.now);
    }
    // Nothing the dongle does on its own goes above the latest request.
    if (w.sw.mode != PL_SWVOL_ABS) {
        CHECK(pl_swvol_effective_level(pl_volume_level(), pl_volume_is_set()) <= w.user_level);
    }
    bool muted = pl_volume_muted() || w.fu_mute;
    w.target = pl_swvol_target_q16(pl_volume_level(), pl_volume_is_set(), muted);
    w.published_level = muted ? -1 : pl_swvol_effective_level(pl_volume_level(), pl_volume_is_set());
}

static void sink_reports(uint8_t level) {
    pl_swvol_report_note(&w.report, PEER, level);
    if (pl_swvol_sink_report(&w.sw, level)) {
        pl_avrcp_vol_sink_changed(&w.av);
        pl_volume_notify_sink(level);
        w.pending_sink = level;
        w.report_queued = true;
    }
}

static void respond(bool lost) {
    if (!w.sink.in_flight || !w.sink.avrcp) return;
    w.sink.in_flight = false;
    if (w.sink.kind == SINK_SILENT) return;
    uint8_t ctype = w.sink.kind == SINK_ABS       ? PL_AVRCP_CTYPE_ACCEPTED
                    : w.sink.kind == SINK_REJECTS ? PL_AVRCP_CTYPE_REJECTED
                                                  : PL_AVRCP_CTYPE_NOT_IMPLEMENTED;
    if (w.sink.kind == SINK_ABS) w.sink.level = w.sink.in_flight_level;
    if (lost) return;
    uint8_t sent = w.av.level;
    pl_avrcp_vol_response_t v = pl_avrcp_vol_response(&w.av, ctype);
    if (v == PL_AVRCP_VOL_RSP_ACCEPTED) pl_swvol_report_note(&w.report, PEER, sent);
    if (!w.sw.avrcp_up) return;
    bool was_abs = w.sw.mode == PL_SWVOL_ABS;
    pl_swvol_action_t todo = pl_swvol_response(
        &w.sw, v == PL_AVRCP_VOL_RSP_ACCEPTED, v == PL_AVRCP_VOL_RSP_REFUSED, sent,
        pl_swvol_effective_level(pl_volume_level(), pl_volume_is_set()), pl_volume_change_pending() || w.set_req != 0
    );
    // Going to unity: the sink holds no more than asked, unless it is its
    // own level being adopted.
    if (!was_abs && w.sw.mode == PL_SWVOL_ABS && todo != PL_SWVOL_ADOPT_HELD) {
        CHECK(w.sink.level <= pl_swvol_effective_level(pl_volume_level(), pl_volume_is_set()));
    }
    if (todo == PL_SWVOL_ADOPT_HELD) {
        pl_volume_notify_sink(w.sw.held); // headphones win at connect, as before
        w.pending_sink = w.sw.held;
        w.report_queued = true;
    } else if (todo == PL_SWVOL_RESEND) {
        pl_volume_mark_avrcp();
    }
}

static void avrcp_connect(void) {
    w.sink.avrcp = true;
    pl_swvol_report_forget(&w.report);
    // An interim report of any value, from any kind of sink.
    if (rand() % 2) sink_reports((uint8_t)(w.sink.kind == SINK_ABS && w.sink.level >= 0 ? w.sink.level : rand() % 128));
}

static void a2dp_connect(void) {
    w.a2dp_up = true;
    memset(&w.sink, 0, sizeof(w.sink));
    w.sink.kind = (sink_kind_t)(rand() % SINK_KINDS);
    w.sink.level = w.sink.kind == SINK_ABS ? rand() % 128 : -1;
    pl_swvol_report_forget(&w.report);
    // AVRCP may come up before the A2DP session reset, or after it.
    bool early = rand() % 4 == 0;
    if (early) avrcp_connect();
    pl_swvol_reset(&w.sw);
    pl_avrcp_vol_reset(&w.av);
    pl_swvol_stream_open(&w.sw, w.now);
    pl_dsp_rt_reset_state();
    if (!early && rand() % 3) avrcp_connect();
}

static double g_prev_allowed;
static int g_abs_blocks, g_sw_blocks;

// One audio block through the real kernel; checks what comes out of the sink.
static void audio_block(void) {
    if (!w.a2dp_up) return;
    int16_t b[BLOCK * 2];
    fill(b, 32767);
    pl_dsp_rt_apply_volume(b, BLOCK, pl_swvol_gain_q16(w.sw.mode, w.target));
    int peak = 0;
    for (int i = 0; i < BLOCK * 2; i++) peak = b[i] > peak ? b[i] : peak;
    double sink = w.sink.level < 0 ? 1.0 : gain_of(w.sink.level);
    double allowed = gain_of(w.published_level);
    if (w.sw.mode != PL_SWVOL_ABS) {
        // A decrease ramps down across one block, from what was allowed before.
        double bound = allowed > g_prev_allowed ? allowed : g_prev_allowed;
        CHECK(peak * sink <= 32767.0 * bound + 1.0);
        CHECK(pl_dsp_volume_gain_q16() / 65536.0 * sink <= allowed + 1.0 / 65536);
        g_prev_allowed = allowed;
        g_sw_blocks++;
    } else {
        // Delegated: once nothing is on the way, the sink holds no more than asked.
        bool settled = w.sink.avrcp && !w.report_queued && !pl_volume_change_pending() && w.av.state == PL_AVRCP_VOL_IDLE && !w.set_req;
        if (settled) CHECK(w.sink.level <= pl_volume_level());
        g_prev_allowed = 1.0; // an ABS->SW ramp starts from unity: the sink alone bounds it
        g_abs_blocks++;
    }
    // A sink that cannot hold the volume can never raise it.
    if (w.sink.kind != SINK_ABS) CHECK(pl_volume_level() <= w.user_level);
}

static void test_property(void) {
    for (unsigned seed = 1; seed <= 4000; seed++) {
        srand(seed);
        world_init();
        bool unset_start = rand() % 3 == 0;
        g_prev_allowed = 0;
        if (!unset_start) {
            host_set(rand() % 128);
        }
        superloop();
        a2dp_connect();
        g_prev_allowed = gain_of(w.published_level);
        for (int step = 0; step < 600; step++) {
            w.now += (uint64_t)(rand() % 200000);
            switch (rand() % 18) {
                case 0: host_set(rand() % 128); break; // host slider
                case 1: w.fu_mute = rand() % 4 == 0; break;
                case 2: if (rand() % 8 == 0) { a2dp_connect(); g_prev_allowed = gain_of(w.published_level); } break;
                case 3:
                    if (rand() % 6 == 0) {
                        if (w.sink.avrcp) { w.sink.avrcp = false; w.sink.in_flight = false; pl_avrcp_vol_reset(&w.av); }
                        else if (w.a2dp_up) avrcp_connect();
                    }
                    break;
                case 4: case 5: case 6: respond(rand() % 10 == 0); break;
                case 7:
                    // The headphones' own buttons, or garbage from a sink without them.
                    if (w.sink.avrcp && w.a2dp_up && rand() % 3 == 0) {
                        uint8_t l = (uint8_t)(rand() % 128);
                        if (w.sink.kind != SINK_ABS) sink_reports(l);
                        else if (w.sw.mode == PL_SWVOL_ABS) {
                            w.sink.level = l;
                            sink_reports(l);
                        }
                    }
                    break;
                case 8:
                    if (rand() % 20 == 0) { w.a2dp_up = false; w.sink.avrcp = false; pl_swvol_reset(&w.sw); }
                    break;
                case 16: { // the knob
                    if (rand() % 3) break;
                    uint8_t before = pl_volume_level();
                    pl_volume_device_step(rand() % 2 ? 6 : -6, w.now);
                    if (pl_volume_level() != before) w.user_level = pl_volume_level();
                    break;
                }
                case 17: { // a call volume report, as voice.c passes it on
                    if (rand() % 3) break;
                    uint8_t l = (uint8_t)(rand() % 128);
                    if (w.sw.mode == PL_SWVOL_ABS) {
                        pl_volume_notify_sink(l);
                        w.pending_sink = l;
                        w.sink.level = l; // the headset's one volume
                        w.report_queued = true;
                    } else {
                        pl_volume_notify_sink_lower_only(l);
                    }
                    break;
                }
                default: break;
            }
            if (rand() % 3) heartbeat();
            if (rand() % 3) superloop();
            audio_block();
        }
        // Liveness: with everything answering, a connected session gets a verdict.
        if (w.a2dp_up) {
            for (int i = 0; i < 300; i++) {
                w.now += 100000;
                heartbeat();
                superloop();
                respond(false);
                audio_block();
            }
            CHECK(w.sw.mode != PL_SWVOL_UNKNOWN);
            if (w.sink.kind != SINK_ABS) CHECK(w.sw.mode == PL_SWVOL_SW);
        }
    }
    CHECK(g_abs_blocks > 10000 && g_sw_blocks > 10000);
    printf("property: %d abs blocks, %d attenuated blocks\n", g_abs_blocks, g_sw_blocks);
}

// ------------------------------------------------------------------ regressions
// A session with `kind` of sink, AVRCP not yet connected.
static void quiet_session(sink_kind_t kind) {
    w.a2dp_up = true;
    w.sink = (sink_t){.kind = kind, .level = kind == SINK_ABS ? 100 : -1};
    pl_swvol_reset(&w.sw);
    pl_avrcp_vol_reset(&w.av);
    pl_swvol_stream_open(&w.sw, w.now);
    pl_dsp_rt_reset_state();
}

static void test_queued_probe_never_raises(void) {
    world_init();
    host_set(100);
    superloop();
    quiet_session(SINK_REJECTS);
    heartbeat();
    (void)pl_volume_take_avrcp_desired(NULL);
    pl_avrcp_vol_reset(&w.av);
    w.sink.avrcp = true;
    heartbeat();
    w.now += 2 * SEC;
    heartbeat();
    CHECK(w.set_req == PL_SWVOL_PROBE_CAP + 1);
    host_set(10); // the user drags down before the superloop sees the probe
    superloop();
    CHECK(pl_volume_level() == 10 && w.target == PL_SWVOL_Q16[10]);

    // The same when the host change has not been drained yet.
    pl_volume_notify_host_raw((int16_t)(5 * 100 - 12700));
    pl_volume_device_lower_to(8, w.now);
    CHECK(pl_volume_level() == 10);
    pl_volume_service(w.now);
    CHECK(pl_volume_level() == 5);
}

static void test_sw_entry_sets_unset_level(void) {
    world_init();
    superloop();
    quiet_session(SINK_REJECTS);
    w.sink.avrcp = true;
    sink_reports(80);
    heartbeat();
    respond(false);
    superloop();
    CHECK(w.sw.mode == PL_SWVOL_SW);
    CHECK(pl_volume_is_set() && pl_volume_level() == PL_SWVOL_DEFAULT_LEVEL);
    CHECK(w.target == PL_SWVOL_Q16[PL_SWVOL_DEFAULT_LEVEL]);
    pl_volume_device_step(-6, w.now); // one step down is one step, not mute
    superloop();
    CHECK(pl_volume_level() > 80 && pl_volume_level() < PL_SWVOL_DEFAULT_LEVEL);
    CHECK(w.target == PL_SWVOL_Q16[pl_volume_level()]);
}

static void test_report_survives_session_reset(void) {
    world_init();
    host_set(20);
    superloop();
    (void)pl_volume_take_avrcp_desired(NULL); // taken long before this connect
    w.sink = (sink_t){.kind = SINK_ABS, .level = 100};
    sink_reports(100); // AVRCP connected and reported before the A2DP session
    pl_swvol_reset(&w.sw);
    w.a2dp_up = true;
    w.sink.avrcp = true;
    pl_swvol_stream_open(&w.sw, w.now);
    heartbeat(); // probes with the sink's own level, not the cap
    CHECK(w.sw.held_valid && w.sw.held == 100);
    CHECK(w.sink.in_flight && w.sink.in_flight_level == 100 && !w.set_req);

    // Another peer's report is not this sink's.
    pl_swvol_t s = connected(0);
    pl_swvol_report_t r = {0};
    const uint8_t other[6] = {9, 9, 9, 9, 9, 9};
    pl_swvol_report_note(&r, other, 100);
    pl_swvol_recall(&s, &r, PEER);
    CHECK(!s.held_valid);
    pl_swvol_report_note(&r, PEER, 100);
    pl_swvol_report_forget(&r);
    pl_swvol_recall(&s, &r, PEER);
    CHECK(!s.held_valid);
    // A SET of another level makes the sink's level uncertain.
    pl_swvol_report_note(&r, PEER, 100);
    pl_swvol_sending(&s, &r, 30);
    CHECK(!r.valid);
}

static void test_stale_response_is_no_verdict(void) {
    world_init();
    host_set(20);
    superloop();
    quiet_session(SINK_ABS);
    w.sink.avrcp = true;
    pl_swvol_tick(&w.sw, true, true, w.now);
    (void)pl_volume_take_avrcp_desired(NULL);
    pl_avrcp_vol_reset(&w.av);
    w.sink.in_flight = true; // an ACCEPTED for a SET we no longer track
    respond(false);
    CHECK(w.sw.mode == PL_SWVOL_UNKNOWN);
}

static void test_call_volume_never_raises(void) {
    world_init();
    host_set(20);
    pl_volume_service(w.now);
    pl_volume_notify_sink_lower_only(127);
    pl_volume_service(w.now);
    CHECK(pl_volume_level() == 20);
    pl_volume_notify_sink_lower_only(12);
    pl_volume_service(w.now);
    CHECK(pl_volume_level() == 12);
    // Judged against the level when drained, not when reported.
    pl_volume_notify_sink_lower_only(10);
    host_set(3);
    pl_volume_service(w.now);
    CHECK(pl_volume_level() == 3);
}

int main(void) {
    test_queued_probe_never_raises();
    test_sw_entry_sets_unset_level();
    test_report_survives_session_reset();
    test_stale_response_is_no_verdict();
    test_call_volume_never_raises();
    test_table();
    test_kernel();
    test_modes();
    test_property();
    printf("PASS: %d checks\n", g_checks);
    return 0;
}
