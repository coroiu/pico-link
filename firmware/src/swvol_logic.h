// Software volume for sinks without AVRCP absolute volume (bead
// pico-link-31ej, design .planning/design/2026-12-14-software-volume.md).
// Pure and host-testable (tests/test_swvol.c): the mode machine, the probe
// rules and the gain curve. The glue is in a2dp.c, the PCM kernel in dsp.c.
//
// Safety invariant: (sink gain) x (dongle gain) never exceeds the gain the
// user asked for. So the dongle attenuates until the sink has ACCEPTED a
// SET_ABSOLUTE_VOLUME, and the only way to unity is that verdict.
#ifndef PICO_LINK_SWVOL_LOGIC_H
#define PICO_LINK_SWVOL_LOGIC_H

#include <stdbool.h>
#include <stdint.h>
#include <string.h>

#define PL_SWVOL_UNITY 65536u
// Gain of level 1, and the floor a rising ramp starts from.
#define PL_SWVOL_Q16_LEVEL1 227u
// Slew: one 0.39 dB level step per block, as a Q16 fraction (10^(0.3906/20) - 1).
#define PL_SWVOL_SLEW_Q16 3015u
// Used until anything has set the volume (-12.1 dB).
#define PL_SWVOL_DEFAULT_LEVEL 96u
// Highest level probed at a sink whose own level is unknown.
#define PL_SWVOL_PROBE_CAP 64u
#define PL_SWVOL_PROBE_WAIT_US (1000ull * 1000ull)
#define PL_SWVOL_NO_AVRCP_US (5000ull * 1000ull)
// One headphone volume button press, in displayed percent points.
#define PL_VOLUME_STEP_PERCENT 6

// round(65536 * 10^(dB/20)), dB = (L - 127) * 100 / 256 (the UAC2 RANGE the
// host is told about); level 0 is mute.
static const uint32_t PL_SWVOL_Q16[128] = {
    0, 227, 237, 248, 259, 271, 284, 297,
    311, 325, 340, 356, 372, 389, 407, 426,
    445, 466, 487, 509, 533, 557, 583, 610,
    638, 667, 698, 730, 764, 799, 836, 874,
    914, 956, 1000, 1046, 1094, 1145, 1197, 1252,
    1310, 1370, 1433, 1499, 1568, 1640, 1716, 1795,
    1877, 1964, 2054, 2148, 2247, 2351, 2459, 2572,
    2690, 2814, 2943, 3079, 3220, 3368, 3523, 3685,
    3855, 4032, 4218, 4412, 4615, 4827, 5049, 5281,
    5524, 5778, 6044, 6322, 6613, 6917, 7235, 7568,
    7916, 8280, 8661, 9060, 9476, 9912, 10368, 10845,
    11344, 11866, 12411, 12982, 13580, 14204, 14858, 15541,
    16256, 17004, 17786, 18604, 19460, 20355, 21291, 22270,
    23295, 24366, 25487, 26660, 27886, 29169, 30510, 31914,
    33382, 34917, 36524, 38204, 39961, 41799, 43722, 45733,
    47837, 50037, 52339, 54746, 57265, 59899, 62654, 65536,
};

typedef enum {
    PL_SWVOL_UNKNOWN = 0, // no verdict yet: the dongle attenuates
    PL_SWVOL_ABS,         // the sink holds the volume: unity
    PL_SWVOL_SW,          // the dongle holds it, until disconnect
} pl_swvol_mode_t;

typedef struct {
    pl_swvol_mode_t mode;
    bool avrcp_up; // AVRCP to the A2DP peer, while A2DP is up
    uint64_t avrcp_since_us;
    bool stream_open;
    uint64_t stream_open_us;
    bool held_valid; // a sink-reported level not yet believed
    uint8_t held;
    uint64_t next_probe_us;
} pl_swvol_t;

// The sink's level as far as it is known: its last report, or the last SET it
// accepted. Kept apart from pl_swvol_t because it belongs to the AVRCP
// connection, not the A2DP session, and BTstack reports the initial volume only
// once per connection. Forget it when AVRCP connects or disconnects.
typedef struct {
    bool valid;
    uint8_t level;
    uint8_t addr[6];
} pl_swvol_report_t;

static inline void pl_swvol_report_note(pl_swvol_report_t *r, const uint8_t *addr, uint8_t level) {
    r->valid = true;
    r->level = level;
    memcpy(r->addr, addr, 6);
}

static inline void pl_swvol_report_forget(pl_swvol_report_t *r) {
    r->valid = false;
}

// Call when AVRCP to `peer` comes up for a session with no verdict.
static inline void pl_swvol_recall(pl_swvol_t *s, const pl_swvol_report_t *r, const uint8_t *peer) {
    if (s->mode == PL_SWVOL_UNKNOWN && r->valid && memcmp(r->addr, peer, 6) == 0) {
        s->held_valid = true;
        s->held = r->level;
    }
}

// A2DP disconnect, device switch or a new session.
static inline void pl_swvol_reset(pl_swvol_t *s) {
    *s = (pl_swvol_t){0};
}

static inline void pl_swvol_stream_open(pl_swvol_t *s, uint64_t now_us) {
    if (!s->stream_open) {
        s->stream_open = true;
        s->stream_open_us = now_us;
    }
}

// Call periodically. `avrcp` is "AVRCP is connected to the A2DP peer" and must
// be false when A2DP is down.
static inline void pl_swvol_tick(pl_swvol_t *s, bool a2dp_up, bool avrcp, uint64_t now_us) {
    if (avrcp && !s->avrcp_up) {
        s->avrcp_up = true;
        s->avrcp_since_us = now_us;
    } else if (!avrcp && s->avrcp_up) {
        s->avrcp_up = false;
        s->held_valid = false;
        if (a2dp_up) {
            s->mode = PL_SWVOL_SW; // released under a live A2DP session
        }
    }
    if (s->mode == PL_SWVOL_UNKNOWN && a2dp_up && !s->avrcp_up && s->stream_open &&
        now_us - s->stream_open_us >= PL_SWVOL_NO_AVRCP_US) {
        s->mode = PL_SWVOL_SW;
    }
}

// The sink reported its volume. True: apply it to the canonical level now.
// Before the verdict it is only remembered, and in SW mode it is ignored, so a
// report can never raise the dongle's gain.
static inline bool pl_swvol_sink_report(pl_swvol_t *s, uint8_t level) {
    if (s->mode == PL_SWVOL_ABS) {
        return true;
    }
    if (s->mode == PL_SWVOL_UNKNOWN) {
        s->held_valid = true;
        s->held = level;
    }
    return false;
}

static inline bool pl_swvol_probe_due(const pl_swvol_t *s, uint64_t now_us) {
    return s->mode == PL_SWVOL_UNKNOWN && s->avrcp_up && now_us >= s->next_probe_us &&
           (s->held_valid || now_us - s->avrcp_since_us >= PL_SWVOL_PROBE_WAIT_US);
}

typedef struct {
    uint8_t level;
    bool set_canonical_first; // lower the canonical level, which sends it
} pl_swvol_probe_t;

static inline pl_swvol_probe_t pl_swvol_probe(pl_swvol_t *s, uint8_t effective, bool is_set, uint64_t now_us) {
    s->next_probe_us = now_us + PL_SWVOL_PROBE_WAIT_US;
    if (s->held_valid) {
        return (pl_swvol_probe_t){s->held, false}; // the sink's own level: no audible change
    }
    uint8_t level = effective < PL_SWVOL_PROBE_CAP ? effective : PL_SWVOL_PROBE_CAP;
    return (pl_swvol_probe_t){level, !is_set || level < effective};
}

// A SET is about to go out. A different value supersedes the sink's report.
static inline void pl_swvol_sending(pl_swvol_t *s, pl_swvol_report_t *r, uint8_t level) {
    if (r->valid && level != r->level) {
        r->valid = false; // the sink may hold either now
    }
    if (s->held_valid && level != s->held) {
        s->held_valid = false;
    }
}

typedef enum {
    PL_SWVOL_DO_NOTHING = 0,
    PL_SWVOL_ADOPT_HELD, // entered ABS: apply s->held to the canonical level
    PL_SWVOL_RESEND,     // the sink holds more than was asked: send the canonical level
} pl_swvol_action_t;

// The sink answered a SET of `sent`. `accepted` / `refused` are the response
// ctype (ACCEPTED; REJECTED or NOT_IMPLEMENTED); neither means no verdict.
// `change_pending`: a newer canonical level has not been sent yet.
static inline pl_swvol_action_t pl_swvol_response(
    pl_swvol_t *s, bool accepted, bool refused, uint8_t sent, uint8_t effective, bool change_pending
) {
    if (s->mode != PL_SWVOL_UNKNOWN) {
        return PL_SWVOL_DO_NOTHING;
    }
    if (refused) {
        s->mode = PL_SWVOL_SW;
        s->held_valid = false;
        return PL_SWVOL_DO_NOTHING;
    }
    if (!accepted || change_pending) {
        return PL_SWVOL_DO_NOTHING; // the next SET decides
    }
    if (s->held_valid && sent == s->held) {
        s->held_valid = false;
        s->mode = PL_SWVOL_ABS;
        return PL_SWVOL_ADOPT_HELD;
    }
    s->held_valid = false;
    if (sent <= effective) {
        s->mode = PL_SWVOL_ABS;
        return PL_SWVOL_DO_NOTHING;
    }
    return PL_SWVOL_RESEND;
}

// The SET (and its retries) went unanswered.
static inline void pl_swvol_gave_up(pl_swvol_t *s) {
    if (s->mode == PL_SWVOL_UNKNOWN) {
        s->mode = PL_SWVOL_SW;
        s->held_valid = false;
    }
}

static inline uint8_t pl_swvol_effective_level(uint8_t level, bool is_set) {
    return is_set ? level : (uint8_t)PL_SWVOL_DEFAULT_LEVEL;
}

// The gain the dongle applies outside ABS mode.
static inline uint32_t pl_swvol_target_q16(uint8_t level, bool is_set, bool muted) {
    uint8_t effective = pl_swvol_effective_level(level, is_set);
    return muted ? 0u : PL_SWVOL_Q16[effective > 127u ? 127u : effective];
}

static inline uint32_t pl_swvol_gain_q16(pl_swvol_mode_t mode, uint32_t sw_target_q16) {
    return mode == PL_SWVOL_ABS ? PL_SWVOL_UNITY : sw_target_q16;
}

#endif // PICO_LINK_SWVOL_LOGIC_H
