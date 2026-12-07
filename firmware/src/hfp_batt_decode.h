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

// Earbud-pair rule if a source ever reports separate values: show the
// LOWEST known one (the one that dies first); 0xFF = absent/case = ignored.
static inline uint8_t pl_hfp_batt_lowest(uint8_t a, uint8_t b) {
    if (a == PL_BATT_UNKNOWN) return b;
    if (b == PL_BATT_UNKNOWN) return a;
    return a < b ? a : b;
}

#endif
