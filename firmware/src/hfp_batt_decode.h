// Pure decoding of headset battery reports (bead pico-link-6cd0.7, design
// .planning/design/2026-12-07-headphone-battery.md). Header-only so the host
// test (tests/test_hfp_batt_decode.c) needs no BTstack.
#ifndef PL_HFP_BATT_DECODE_H
#define PL_HFP_BATT_DECODE_H

#include <stdint.h>

#define PL_BATT_UNKNOWN 0xFFu
#define PL_HFP_HF_INDICATOR_BATTERY 0x0002u

// AT+BIEV=<uuid>,<value>: only the battery indicator (uuid 2), 0..100.
// Anything else (other uuid, value > 100) is "not a battery report".
static inline uint8_t pl_hfp_batt_decode_biev(uint16_t uuid, uint8_t value) {
    if (uuid != PL_HFP_HF_INDICATOR_BATTERY || value > 100u) {
        return PL_BATT_UNKNOWN;
    }
    return value;
}

// Apple AT+IPHONEACCEV battery key: 0..9 (9 = full) -> 10..100 percent
// (the AirPods/iOS convention). Out of range -> not a report.
static inline uint8_t pl_hfp_batt_decode_apple(uint8_t level) {
    if (level > 9u) {
        return PL_BATT_UNKNOWN;
    }
    return (uint8_t)((level + 1u) * 10u);
}

// Locate the raw level byte in an HFP_SUBEVENT_APPLE_BATTERY_LEVEL event.
//
// BTstack 1.6.2 hfp_ag_emit_apple_accessory_state() (classic/hfp_ag.c:911)
// emits a 4-byte event -- [HCI_EVENT_HFP_META, len=2, subevent, level] -- with
// NO acl_handle field, while the generated accessor
// hfp_subevent_apple_battery_level_get_battery_level() (btstack_event.h:7909)
// reads event[5], i.e. two bytes PAST the end of the emitted event. Using the
// documented accessor therefore yields uninitialised stack, which is why a real
// AT+IPHONEACCEV=1,1,0 from the headset decoded to a junk level and was
// discarded as out-of-range instead of becoming 10%.
//
// Decode via the event's own HCI parameter-length byte so this keeps working if
// BTstack is later fixed to emit the documented 6-byte layout.
#define PL_HFP_APPLE_LEVEL_ABSENT 0xFFFFu
static inline uint16_t pl_hfp_batt_apple_event_level(const uint8_t *packet, uint16_t size) {
    if (packet == 0 || size < 4u) return PL_HFP_APPLE_LEVEL_ABSENT;
    if (packet[1] == 2u) return packet[3];  // BTstack 1.6.2: no acl_handle
    if (size >= 6u) return packet[5];       // documented layout
    return PL_HFP_APPLE_LEVEL_ABSENT;
}

// Earbud-pair rule if a source ever reports separate values: show the
// LOWEST known one (the one that dies first); 0xFF = absent/case = ignored.
static inline uint8_t pl_hfp_batt_lowest(uint8_t a, uint8_t b) {
    if (a == PL_BATT_UNKNOWN) return b;
    if (b == PL_BATT_UNKNOWN) return a;
    return a < b ? a : b;
}

// True iff an "AT+IPHONEACCEV=n,k1,v1,k2,v2..." line carries the battery key
// (key 1). BTstack keeps the last battery level across lines, so a line with
// only the docked key (key 2) would otherwise re-emit a stale level.
static inline int pl_hfp_batt_line_has_apple_battery(const char *line) {
    static const char tag[] = "AT+IPHONEACCEV=";
    const char *p = line;
    for (unsigned i = 0; i < sizeof(tag) - 1; i++) {
        if (*p++ != tag[i]) return 0;
    }
    unsigned n = 0;
    while (*p >= '0' && *p <= '9') n = n * 10u + (unsigned)(*p++ - '0');
    for (unsigned i = 0; i < n; i++) {
        if (*p++ != ',') return 0;
        if (p[0] == '1' && (p[1] == ',' || p[1] == '\0')) return 1;
        while (*p && *p != ',') p++; // key
        if (*p++ != ',') return 0;
        while (*p && *p != ',') p++; // value
    }
    return 0;
}

// Bounded retry policy for opening the SLC while the previous device's HFP
// connection is still tearing down (MAX_NR_HFP_CONNECTIONS 1).
#define PL_HFP_OPEN_MAX_TRIES 3u
static inline int pl_hfp_batt_may_retry(unsigned tries_used) { return tries_used < PL_HFP_OPEN_MAX_TRIES; }

// Async SLC-result failure -> what to do next. `tries_used` is the count
// BEFORE this failure; the caller increments it. SDP_SERVICE_NOT_FOUND
// ("headset has no HFP") never retries; a2dp down never retries.
typedef enum { PL_HFP_SLC_FAIL_GIVE_UP, PL_HFP_SLC_FAIL_RETRY } pl_hfp_slc_fail_t;
static inline pl_hfp_slc_fail_t pl_hfp_batt_slc_fail_action(int no_hfp, int a2dp_up, unsigned tries_used) {
    if (no_hfp || !a2dp_up) return PL_HFP_SLC_FAIL_GIVE_UP;
    return pl_hfp_batt_may_retry(tries_used + 1u) ? PL_HFP_SLC_FAIL_RETRY : PL_HFP_SLC_FAIL_GIVE_UP;
}

// hfp_audio.c: SCO link_type 0x00 = legacy SCO (unsupported by the cyw43 patch,
// drop it); 0x02 = eSCO (60 B) is carried.
static inline int pl_hfp_sco_link_is_legacy(uint8_t link_type) { return link_type == 0x00u; }

// Tearing down an AG connection we no longer want (bead pico-link-6cd0.8).
// Phase of the BTstack context found for the unwanted address.
typedef enum {
    PL_HFP_PHASE_GONE,    // no context
    PL_HFP_PHASE_SDP,     // no RFCOMM channel requested yet
    PL_HFP_PHASE_OPENING, // RFCOMM channel being opened
    PL_HFP_PHASE_OPEN,    // RFCOMM open (SLC complete or not)
} pl_hfp_phase_t;
typedef enum {
    PL_HFP_REAP_DONE,  // nothing of ours is left
    PL_HFP_REAP_WAIT,  // cannot touch it yet; poll again
    PL_HFP_REAP_DROP,  // free the context directly
    PL_HFP_REAP_CLOSE, // close its RFCOMM channel; poll until gone
} pl_hfp_reap_t;

// `issued` = a close was already sent for channel `issued_cid`; a context that
// no longer matches it is a NEW connection and must be left alone.
static inline pl_hfp_reap_t pl_hfp_batt_reap_action(
    pl_hfp_phase_t phase, int issued, uint16_t issued_cid, uint16_t cid
) {
    if (phase == PL_HFP_PHASE_GONE) return PL_HFP_REAP_DONE;
    if (issued && (phase != PL_HFP_PHASE_OPEN || cid != issued_cid)) return PL_HFP_REAP_DONE;
    if (phase == PL_HFP_PHASE_SDP) return PL_HFP_REAP_DROP;
    // BTstack asserts / strands the context if it is freed or released here.
    if (phase == PL_HFP_PHASE_OPENING) return PL_HFP_REAP_WAIT;
    return PL_HFP_REAP_CLOSE;
}

#endif
