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

#endif
