// When to send, and re-send, AVRCP SET_ABSOLUTE_VOLUME; host-testable
// (tests/test_avrcp_volume_logic.c). One command is in flight at a time. A SET
// that times out, or that BTstack refuses, is retried a bounded number of
// times. A newer desired value always replaces the old one and restarts the
// budget; a volume change reported by the headphones ends the retries. Retries
// never go through volume.c, so they do not look like a new change there.
#ifndef PICO_LINK_AVRCP_VOLUME_LOGIC_H
#define PICO_LINK_AVRCP_VOLUME_LOGIC_H

#include <stdbool.h>
#include <stdint.h>

#define PL_AVRCP_VOLUME_SET_TIMEOUT_US (1500ull * 1000ull)
#define PL_AVRCP_VOLUME_MAX_RETRIES 3u

typedef enum {
    PL_AVRCP_VOL_IDLE = 0,
    PL_AVRCP_VOL_IN_FLIGHT, // sent, awaiting the response
    PL_AVRCP_VOL_REFUSED,   // not sent, waiting to try again
} pl_avrcp_vol_state_t;

typedef struct {
    pl_avrcp_vol_state_t state;
    uint8_t level; // newest desired value taken from volume.c
    uint8_t retries;
    bool sink_changed;
    uint64_t deadline_us;
} pl_avrcp_vol_t;

typedef enum {
    PL_AVRCP_VOL_NOTHING = 0,
    PL_AVRCP_VOL_SEND,   // send s->level, then call pl_avrcp_vol_sent
    PL_AVRCP_VOL_GIVE_UP, // s->level was never confirmed and will not be re-sent
} pl_avrcp_vol_action_t;

static inline void pl_avrcp_vol_reset(pl_avrcp_vol_t *s) {
    *s = (pl_avrcp_vol_t){0};
}

// While true, leave volume.c's latch alone so newer values coalesce there.
static inline bool pl_avrcp_vol_busy(const pl_avrcp_vol_t *s, uint64_t now_us) {
    return s->state == PL_AVRCP_VOL_IN_FLIGHT && now_us < s->deadline_us;
}

// Call only when not busy. `has_new` / `new_level` come from volume.c's latch.
static inline pl_avrcp_vol_action_t pl_avrcp_vol_next(pl_avrcp_vol_t *s, bool has_new, uint8_t new_level, uint64_t now_us) {
    if (has_new) {
        pl_avrcp_vol_reset(s);
        s->level = new_level;
        return PL_AVRCP_VOL_SEND;
    }
    if (s->state == PL_AVRCP_VOL_IDLE) {
        return PL_AVRCP_VOL_NOTHING;
    }
    if (s->sink_changed || (now_us >= s->deadline_us && s->retries >= PL_AVRCP_VOLUME_MAX_RETRIES)) {
        s->state = PL_AVRCP_VOL_IDLE;
        return PL_AVRCP_VOL_GIVE_UP;
    }
    if (now_us < s->deadline_us) {
        return PL_AVRCP_VOL_NOTHING;
    }
    s->retries++;
    return PL_AVRCP_VOL_SEND;
}

static inline void pl_avrcp_vol_sent(pl_avrcp_vol_t *s, bool accepted, uint64_t now_us) {
    s->state = accepted ? PL_AVRCP_VOL_IN_FLIGHT : PL_AVRCP_VOL_REFUSED;
    s->deadline_us = now_us + PL_AVRCP_VOLUME_SET_TIMEOUT_US;
}

// AVRCP response ctypes (BTstack's avrcp_command_type_t).
#define PL_AVRCP_CTYPE_NOT_IMPLEMENTED 0x08u
#define PL_AVRCP_CTYPE_ACCEPTED 0x09u
#define PL_AVRCP_CTYPE_REJECTED 0x0Au

typedef enum {
    PL_AVRCP_VOL_RSP_OTHER = 0, // no verdict: interim, or nothing in flight
    PL_AVRCP_VOL_RSP_ACCEPTED,
    PL_AVRCP_VOL_RSP_REFUSED,
} pl_avrcp_vol_response_t;

static inline pl_avrcp_vol_response_t pl_avrcp_vol_response(pl_avrcp_vol_t *s, uint8_t ctype) {
    pl_avrcp_vol_response_t verdict;
    if (ctype == PL_AVRCP_CTYPE_ACCEPTED) {
        verdict = PL_AVRCP_VOL_RSP_ACCEPTED;
    } else if (ctype == PL_AVRCP_CTYPE_REJECTED || ctype == PL_AVRCP_CTYPE_NOT_IMPLEMENTED) {
        verdict = PL_AVRCP_VOL_RSP_REFUSED; // the sink answered: re-sending will not help
    } else {
        return PL_AVRCP_VOL_RSP_OTHER;
    }
    // Only an answer to the SET in flight is a verdict: otherwise s->level may
    // be a value the sink has never seen.
    if (s->state != PL_AVRCP_VOL_IN_FLIGHT) {
        verdict = PL_AVRCP_VOL_RSP_OTHER;
    }
    // A late response must not discard a newer value that was never sent.
    if (s->state == PL_AVRCP_VOL_IN_FLIGHT || s->retries > 0) {
        s->state = PL_AVRCP_VOL_IDLE;
    }
    return verdict;
}

// The headphones changed their own volume: never re-send over it.
static inline void pl_avrcp_vol_sink_changed(pl_avrcp_vol_t *s) {
    if (s->state != PL_AVRCP_VOL_IDLE) {
        s->sink_changed = true;
    }
}

#endif // PICO_LINK_AVRCP_VOLUME_LOGIC_H
