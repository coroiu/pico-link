// Pico Link firmware -- the USB audio class request decisions that differ
// between UAC2 (default) and UAC1 (usb_class.h). Header-only and free of
// TinyUSB so it is host-tested (firmware/tests/test_uac_req_logic.c).
//
// Both versions use the same Feature Unit selectors and value units (signed
// 1/256 dB volume, 1-byte mute); only the request codes differ.
#ifndef PICO_LINK_UAC_REQ_LOGIC_H
#define PICO_LINK_UAC_REQ_LOGIC_H

#include <stdbool.h>
#include <stdint.h>

// Volume range in 1/256 dB, shared by UAC2 RANGE and UAC1 MIN/MAX/RES so the
// two cannot drift. 127 steps: a bijection with AVRCP's 0..127 (volume.c).
#define PL_UAC_VOLUME_MIN (-12700)
#define PL_UAC_VOLUME_MAX 0
#define PL_UAC_VOLUME_RES 100

// The one sample rate on offer per streaming endpoint (UAC1 endpoint sampling
// frequency control): speaker OUT and microphone IN. usb_descriptors.c and
// usb_audio.c static-assert these against the descriptor's own constants.
#define PL_UAC_SAMPLE_RATE 48000u
#define PL_UAC_MIC_SAMPLE_RATE 16000u
#define PL_UAC_SPEAKER_EP 0x01
#define PL_UAC_MIC_EP 0x86

typedef enum {
    PL_UAC_OP_UNSUPPORTED = 0,
    PL_UAC_OP_GET_CUR,
    PL_UAC_OP_GET_RANGE, // UAC2 only
    PL_UAC_OP_GET_MIN,   // UAC1 only
    PL_UAC_OP_GET_MAX,   // UAC1 only
    PL_UAC_OP_GET_RES,   // UAC1 only
    PL_UAC_OP_SET_CUR,
} pl_uac_op_t;

static inline pl_uac_op_t pl_uac_classify(bool uac1, bool dir_in, uint8_t bRequest) {
    if (!dir_in) {
        // SET_CUR is 0x01 in both (UAC2's CUR).
        return bRequest == 0x01 ? PL_UAC_OP_SET_CUR : PL_UAC_OP_UNSUPPORTED;
    }
    if (uac1) {
        switch (bRequest) {
            case 0x81: return PL_UAC_OP_GET_CUR;
            case 0x82: return PL_UAC_OP_GET_MIN;
            case 0x83: return PL_UAC_OP_GET_MAX;
            case 0x84: return PL_UAC_OP_GET_RES;
            default:   return PL_UAC_OP_UNSUPPORTED;
        }
    }
    switch (bRequest) {
        case 0x01: return PL_UAC_OP_GET_CUR;
        case 0x02: return PL_UAC_OP_GET_RANGE;
        default:   return PL_UAC_OP_UNSUPPORTED;
    }
}

// Whether the Feature Unit has controls on channel `ch` (0 = master) of a
// function with `n_channels` logical channels. The UAC1 descriptor declares
// master controls only; the UAC2 one declares every channel.
static inline bool pl_uac_fu_channel_ok(bool uac1, uint8_t ch, uint8_t n_channels) {
    return uac1 ? ch == 0 : ch <= n_channels;
}

// The answer to a Feature Unit volume read that returns one 2-byte value: CUR,
// and UAC1's MIN, MAX and RES. False for every other op (UAC2's RANGE is a
// different shape). Shared by the speaker and the microphone.
static inline bool pl_uac_fu_volume_value(pl_uac_op_t op, int16_t cur, int16_t min, int16_t max,
                                          int16_t res, int16_t *out) {
    switch (op) {
        case PL_UAC_OP_GET_CUR: *out = cur; return true;
        case PL_UAC_OP_GET_MIN: *out = min; return true;
        case PL_UAC_OP_GET_MAX: *out = max; return true;
        case PL_UAC_OP_GET_RES: *out = res; return true;
        default: return false;
    }
}

// The sample rate of the streaming endpoint a UAC1 request is addressed to
// (wIndex low byte), 0 for any other endpoint (stall).
static inline uint32_t pl_uac1_ep_rate(uint8_t ep_addr) {
    switch (ep_addr) {
        case PL_UAC_SPEAKER_EP: return PL_UAC_SAMPLE_RATE;
        case PL_UAC_MIC_EP: return PL_UAC_MIC_SAMPLE_RATE;
        default: return 0;
    }
}

// UAC1 endpoint SET_CUR of SAMPLING_FREQ_CONTROL (selector 0x01): 3 bytes,
// little endian. The descriptor declares no such control, so a conforming host
// never sends it; accept only the rate that endpoint runs at.
static inline bool pl_uac1_ep_freq_set_ok(uint8_t bRequest, uint8_t selector, uint16_t wLength,
                                          uint8_t const *data, uint32_t expected_hz) {
    if (bRequest != 0x01 || selector != 0x01 || wLength != 3 || expected_hz == 0) {
        return false;
    }
    uint32_t hz = (uint32_t)data[0] | ((uint32_t)data[1] << 8) | ((uint32_t)data[2] << 16);
    return hz == expected_hz;
}

#endif // PICO_LINK_UAC_REQ_LOGIC_H
