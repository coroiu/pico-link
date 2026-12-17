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
// (wIndex low byte), 0 for any other endpoint (stall). `speaker_hz` is the
// speaker's current rate (usb_audio.c: 48000 until the host selects another, and
// only ever 48000 or 96000), so with the 96 kHz setting on a GET_CUR answers the
// rate the host picked.
static inline uint32_t pl_uac1_ep_rate_cur(uint8_t ep_addr, uint32_t speaker_hz) {
    switch (ep_addr) {
        case PL_UAC_SPEAKER_EP: return speaker_hz;
        case PL_UAC_MIC_EP: return PL_UAC_MIC_SAMPLE_RATE;
        default: return 0;
    }
}

static inline uint32_t pl_uac1_ep_rate(uint8_t ep_addr) {
    return pl_uac1_ep_rate_cur(ep_addr, PL_UAC_SAMPLE_RATE);
}

// UAC1 endpoint SET_CUR of SAMPLING_FREQ_CONTROL (selector 0x01): 3 bytes,
// little endian. Parses the rate; false when the request is not that shape.
static inline bool pl_uac1_ep_freq_parse(uint8_t bRequest, uint8_t selector, uint16_t wLength,
                                         uint8_t const *data, uint32_t *hz_out) {
    if (bRequest != 0x01 || selector != 0x01 || wLength != 3) {
        return false;
    }
    *hz_out = (uint32_t)data[0] | ((uint32_t)data[1] << 8) | ((uint32_t)data[2] << 16);
    return true;
}

// Accept only the rate that endpoint runs at (the mic, and the speaker without
// the 96 kHz setting).
static inline bool pl_uac1_ep_freq_set_ok(uint8_t bRequest, uint8_t selector, uint16_t wLength,
                                          uint8_t const *data, uint32_t expected_hz) {
    uint32_t hz;
    return expected_hz != 0 && pl_uac1_ep_freq_parse(bRequest, selector, wLength, data, &hz) && hz == expected_hz;
}

// Bead pico-link-f1rf.16.3 (H2): what a host's speaker rate SET (UAC2 clock SET_CUR,
// UAC1 speaker endpoint SET_CUR) does. With 96 kHz offered the rates on offer are
// 48000 and 96000: both are accepted and latched into the ring-rate switch
// (usb_audio.c pl_usb_audio_host_rate_changed), anything else STALLs. Without it
// UAC1 accepts only 48000 (its one declared rate, as before) and UAC2 keeps its
// pre-96 behaviour of accepting whatever the host sends, but nothing is latched
// there: the ring never leaves 48 kHz when 96 kHz was not offered.
typedef enum {
    PL_UAC_RATE_STALL = 0,
    PL_UAC_RATE_ACCEPT,       // answer success, do not touch the ring
    PL_UAC_RATE_ACCEPT_LATCH, // answer success and latch the new rate
} pl_uac_rate_act_t;

static inline pl_uac_rate_act_t pl_uac_speaker_rate_set(bool hires_offered, bool uac1, uint32_t hz) {
    if (hires_offered) {
        return (hz == 48000u || hz == 96000u) ? PL_UAC_RATE_ACCEPT_LATCH : PL_UAC_RATE_STALL;
    }
    if (uac1) {
        return hz == PL_UAC_SAMPLE_RATE ? PL_UAC_RATE_ACCEPT : PL_UAC_RATE_STALL;
    }
    return PL_UAC_RATE_ACCEPT;
}

// rate_mismatch diagnostic: an ISO OUT packet whose size says the other rate than
// the ring is at (an adaptive packet is 192/196 B at 48 kHz and 384/388 B at 96 kHz;
// 288 B is the midpoint, 44.1 kHz's 176/180 B stay below it). Not counted while a
// rate switch is pending. Counts a host that streams 96 kHz into a 48 kHz ring or
// the reverse, e.g. one that moved the rate without a SET we saw.
static inline bool pl_uac_packet_rate_mismatch(uint32_t n_bytes, uint32_t ring_hz) {
    const bool looks_96 = n_bytes > 288u;
    return n_bytes != 0u && (ring_hz >= 96000u ? !looks_96 : looks_96);
}

#endif // PICO_LINK_UAC_REQ_LOGIC_H
