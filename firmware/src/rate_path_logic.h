// Bead pico-link-f1rf.5: pure selection logic for the ring-rate vs codec-rate
// relationship, header only so a host test can include the real code.
//
// The PCM ring runs at the USB stream rate (48 kHz, or 96 kHz in Hi-res).
// The codec runs at what the sink was configured for. The only supported
// pairs are equal rates, and 96 kHz ring -> 48 kHz codec through the half-band
// decimator (decim96.h). Anything else (e.g. a 44.1 kHz SBC config) has no
// converter and must stay a loud warning, never a silent wrong-speed stream.
#ifndef PL_RATE_PATH_LOGIC_H
#define PL_RATE_PATH_LOGIC_H

#include <stdint.h>

typedef enum {
    PL_RATE_PATH_UNSUPPORTED = 0, // no converter exists for this pair
    PL_RATE_PATH_DIRECT = 1,      // ring frames feed the encoder 1:1
    PL_RATE_PATH_DECIM_96_48 = 2, // 2 ring frames -> 1 codec frame via decim96
} pl_rate_path_t;

static inline pl_rate_path_t pl_rate_path(uint32_t ring_hz, uint32_t codec_hz) {
    if (ring_hz == 0u || codec_hz == 0u) {
        return PL_RATE_PATH_UNSUPPORTED;
    }
    if (ring_hz == codec_hz) {
        return PL_RATE_PATH_DIRECT;
    }
    if (ring_hz == 96000u && codec_hz == 48000u) {
        return PL_RATE_PATH_DECIM_96_48;
    }
    return PL_RATE_PATH_UNSUPPORTED;
}

// Ring frames the fill loop must read to produce `codec_frames` codec frames.
static inline uint32_t pl_rate_path_ring_frames(pl_rate_path_t p, uint32_t codec_frames) {
    return p == PL_RATE_PATH_DECIM_96_48 ? 2u * codec_frames : codec_frames;
}

#endif
