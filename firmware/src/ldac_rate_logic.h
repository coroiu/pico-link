// Bead pico-link-f1rf.3 (design .planning/design/2026-12-15-ldac-96khz.md
// sec 2): the pure sample-rate maths behind codec_ldac.c, header only so a
// host test can include the real code (same convention as ldac_cap.h).
//
// The LDAC trap at 96 kHz: one LDAC TRANSPORT frame is 256 samples (libldac's
// ga_framesmpls_ldac / LDAC_2FSLSU), but ldacBT_encode() still consumes
// LDACBT_ENC_LSU (128) per CALL. So at 96 kHz there are 750 calls/s and every
// second call completes a frame. a2dp.c counts CALLS (frames_per_packet x
// pcm_frames_per_encoded_frame is a PCM sample count), so anything libldac
// reports in transport frames must be multiplied by pl_ldac_calls_per_frame()
// before it is handed to a2dp.c, or the priming cushion halves.
#ifndef PL_LDAC_RATE_LOGIC_H
#define PL_LDAC_RATE_LOGIC_H

#include <stdint.h>

// ldacBT.h's LDACBT_ENC_LSU (checked against it by a _Static_assert in
// codec_ldac.c): the PCM chunk, per channel, every ldacBT_encode() call eats.
#define PL_LDAC_ENC_LSU 128u
// libldac's own 2 x LSU frame length at 96 kHz (LDAC_2FSLSU).
#define PL_LDAC_FRAME_SAMPLES_96K 256u

#define PL_LDAC_FS_48K_HZ 48000u
#define PL_LDAC_FS_96K_HZ 96000u

// Byte 6 of the LDAC codec information (sampling-frequency bitmap) ->
// the one rate it names, or 0 when it names none or more than one.
// 0x10 = 48 kHz, 0x04 = 96 kHz (ldacBT.h LDACBT_SAMPLING_FREQ_*).
static inline uint32_t pl_ldac_fs_from_cfg_byte(uint8_t freq_byte) {
    return freq_byte == 0x10u ? PL_LDAC_FS_48K_HZ : (freq_byte == 0x04u ? PL_LDAC_FS_96K_HZ : 0u);
}

// PCM samples (per channel) in one LDAC transport frame at `fs_hz`.
static inline uint32_t pl_ldac_frame_samples(uint32_t fs_hz) {
    return fs_hz == PL_LDAC_FS_96K_HZ ? PL_LDAC_FRAME_SAMPLES_96K : PL_LDAC_ENC_LSU;
}

// ldacBT_encode() calls per transport frame: 1 at 48 kHz, 2 at 96 kHz.
static inline uint32_t pl_ldac_calls_per_frame(uint32_t fs_hz) {
    return pl_ldac_frame_samples(fs_hz) / PL_LDAC_ENC_LSU;
}

// Encoded bytes in one transport frame (before libldac's 3-byte per-frame
// header). Rate-INVARIANT: kbps*1000/8 bytes/s x frame_samples/fs seconds,
// and frame_samples/fs is 1/375 s at both rates (128/48000 = 256/96000), so
// this is kbps*1000/3000 either way -- the radio load of LDAC 990 is the same
// at 96 kHz. Kept as a function of kbps alone on purpose.
static inline uint32_t pl_ldac_bytes_per_frame(uint32_t kbps) {
    return (kbps * 1000u) / 3000u;
}

// The a2dp.c-facing "frames per packet" hint (pl_codec_frame_info_t::
// self_packetising_frames_per_packet): how many ldacBT_encode() CALLS fill
// one packet of `tx_size` payload bytes at `kbps`, clamped to libldac's own
// packing range of 2..15 TRANSPORT frames, then expressed in calls.
static inline uint32_t pl_ldac_encode_calls_per_packet(uint32_t kbps, uint32_t fs_hz, uint32_t tx_size) {
    uint32_t bytes_per_frame = pl_ldac_bytes_per_frame(kbps);
    uint32_t raw = bytes_per_frame > 0 ? tx_size / bytes_per_frame : tx_size;
    uint32_t frames = raw < 2u ? 2u : (raw > 15u ? 15u : raw);
    return frames * pl_ldac_calls_per_frame(fs_hz);
}


// Bead pico-link-f1rf.6: does the sink's LDAC capability blob advertise 96 kHz
// (byte 6 bit 0x04)? Read from the sink's own capabilities, so it is true in
// every USB mode (a Standard user sees it before switching to Hi-res).
static inline int pl_ldac_remote_has_96k(const uint8_t *remote_info, uint8_t remote_len) {
    return remote_info != 0 && remote_len >= 7u && (remote_info[6] & 0x04u) != 0u;
}

// Bead pico-link-f1rf.16.2 (design 2026-12-17-hires-as-setting.md sec 3): the rate
// rule is "what this boot OFFERS the host", not "what the ring runs at right
// now". The ring starts at 48 kHz every boot and follows the host at runtime, so
// reading it at SEP registration would never advertise 96 kHz. The offered max
// rate is 96000 when the 96 kHz setting is on this boot (pl_usb_hires_offered()),
// else 48000. The codec rate is then fixed for the connection and the host rate
// only moves the converter in front of it (rate_path_logic.h).
static inline uint32_t pl_ldac_offered_max_rate_hz(int hires_offered) {
    return hires_offered ? PL_LDAC_FS_96K_HZ : PL_LDAC_FS_48K_HZ;
}

// Which sampling-frequency byte to configure an LDAC sink with (0 = refuse).
// `remote_byte6` is the sink's capability bitmap, `max_rate_hz` the offered max
// rate (above).
//  - offering 96 kHz and the sink has 0x04: 96 kHz LDAC. The host may then play
//    48 kHz (interp48) or 96 kHz (direct).
//  - otherwise the sink must offer 0x10: 48 kHz LDAC (through the decimator
//    when the host plays 96 kHz).
// Not offering 96 kHz never selects it, so 48 kHz-only builds are byte-identical
// to the pre-f1rf.5 "remote_byte6 & 0x10" test.
static inline uint8_t pl_ldac_select_fs_byte(uint32_t max_rate_hz, uint8_t remote_byte6) {
    if (max_rate_hz == PL_LDAC_FS_96K_HZ && (remote_byte6 & 0x04u) != 0u) {
        return 0x04u;
    }
    return (remote_byte6 & 0x10u) != 0u ? 0x10u : 0u;
}

// Local capability byte 6 to advertise: 96 kHz only when this boot offers it.
static inline uint8_t pl_ldac_local_caps_byte6(uint32_t max_rate_hz) {
    return max_rate_hz == PL_LDAC_FS_96K_HZ ? (uint8_t)(0x10u | 0x04u) : 0x10u;
}

// A configured LDAC rate is usable when every host rate this boot offers can feed
// it: the same rate, 48 kHz codec from a 96 kHz host (decimator), or 96 kHz codec
// from a 48 kHz host (interpolator, only when 96 kHz is offered at all).
static inline int pl_ldac_fs_usable(uint32_t max_rate_hz, uint32_t fs_hz) {
    return fs_hz != 0u && (fs_hz == max_rate_hz || (max_rate_hz == PL_LDAC_FS_96K_HZ && fs_hz == PL_LDAC_FS_48K_HZ));
}

#endif
