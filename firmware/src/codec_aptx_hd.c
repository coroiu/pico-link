// Pico Link firmware -- the aptX HD codec table row. See codec_aptx_hd.h.
// Encoder: vendor/aptx (AOSP, Apache-2.0), SRAM-resident. Capability bytes, PCM
// feed and codeword packing follow AOSP's a2dp_vendor_aptx_hd{,_encoder}.cc.
#include "codec_aptx_hd.h"

#include <string.h>

#include "classic/avdtp.h"

#include "aptXHDbtenc.h"

#define APTX_HD_BLOCK_FRAMES 108
#define APTX_HD_BLOCK_BYTES 162
// 4 blocks: AOSP's 648 B packet at 48 kHz, one 2-DH5 baseband packet.
#define APTX_HD_MAX_PAYLOAD_BYTES 648
#define APTX_HD_STATE_BYTES 4840
#define APTX_HD_INFO_LEN 11
#define APTX_HD_MODES_OFFSET 6
#define APTX_HD_FREQ_48000 0x10u
#define APTX_HD_CHANNELS_STEREO 0x02u

// Vendor ID 0x000000D7, codec ID 0x0024, sampling frequency | channel mode,
// then four reserved zero bytes. We offer one choice, so the configuration is
// the same 11 bytes.
static const uint8_t s_aptx_hd_info[APTX_HD_INFO_LEN] = {
    0xD7, 0x00, 0x00, 0x00, 0x24, 0x00, APTX_HD_FREQ_48000 | APTX_HD_CHANNELS_STEREO,
    0x00, 0x00, 0x00, 0x00,
};
static uint8_t s_aptx_hd_configuration[APTX_HD_INFO_LEN];

static uint8_t s_aptx_hd_state[APTX_HD_STATE_BYTES] __attribute__((aligned(8)));

static uint8_t pl_codec_aptx_hd_select_config(
    const uint8_t *remote_info, uint8_t remote_len, const uint8_t **out_cfg
) {
    if (remote_len < APTX_HD_INFO_LEN || memcmp(remote_info, s_aptx_hd_info, APTX_HD_MODES_OFFSET) != 0) {
        return 0;
    }
    uint8_t modes = remote_info[APTX_HD_MODES_OFFSET];
    if (!(modes & APTX_HD_FREQ_48000) || !(modes & APTX_HD_CHANNELS_STEREO)) {
        return 0;
    }
    *out_cfg = s_aptx_hd_info;
    return APTX_HD_INFO_LEN;
}

static bool pl_codec_aptx_hd_init(
    void *state, const uint8_t *configuration, uint8_t configuration_len, pl_codec_format_t *out_format,
    pl_codec_frame_info_t *out_frame
) {
    // The reserved bytes are the remote's to echo; only identity and mode matter.
    if (configuration_len < APTX_HD_INFO_LEN ||
        memcmp(configuration, s_aptx_hd_info, APTX_HD_MODES_OFFSET + 1) != 0) {
        return false;
    }
    if (SizeofAptxhdbtenc() > APTX_HD_STATE_BYTES || aptxhdbtenc_init(state, 0) != 0) {
        return false;
    }

    out_format->sample_rate_hz = 48000;
    out_format->channels = 2;
    out_format->bits_per_sample = 16;

    out_frame->pcm_frames_per_encoded_frame = APTX_HD_BLOCK_FRAMES;
    out_frame->encoded_frame_bytes = APTX_HD_BLOCK_BYTES;
    out_frame->header_bytes = 0;
    out_frame->rtp_header = true;
    out_frame->max_payload_bytes = APTX_HD_MAX_PAYLOAD_BYTES;
    out_frame->self_packetising_frames_per_packet = 0;
    out_frame->max_self_packet_bytes = 0;
    out_frame->nominal_bitrate_bps = 576000;
    // Design sec 2.5b.
    out_frame->worst_case_encode_us = 1700;
    return true;
}

// No allocation, no logging, no blocking (codec_table.h's encode contract).
static pl_codec_encode_result_t pl_codec_aptx_hd_encode(
    void *state, const int16_t *pcm, uint8_t *out, uint16_t out_cap
) {
    if (out_cap < APTX_HD_BLOCK_BYTES) {
        return (pl_codec_encode_result_t){.ok = false};
    }
    for (int f = 0; f < APTX_HD_BLOCK_FRAMES; f += 4) {
        int32_t left[4], right[4];
        uint32_t code[2];
        for (int i = 0; i < 4; i++) {
            // 16-bit samples placed in the encoder's 24-bit input.
            left[i] = (int32_t)pcm[(f + i) * 2 + 0] * 256;
            right[i] = (int32_t)pcm[(f + i) * 2 + 1] * 256;
        }
        aptxhdbtenc_encodestereo(state, left, right, code);
        for (int c = 0; c < 2; c++) {
            *out++ = (uint8_t)(code[c] >> 16);
            *out++ = (uint8_t)(code[c] >> 8);
            *out++ = (uint8_t)code[c];
        }
    }
    return (pl_codec_encode_result_t){
        .ok = true, .bytes_written = APTX_HD_BLOCK_BYTES, .frames_emitted = 1, .payload_complete = false};
}

static void pl_codec_aptx_hd_deinit(void *state) {
    (void)state; // static state, re-initialised by the next init()
}

pl_codec_t pl_codec_aptx_hd = {
    .display_name = "aptX HD",
    .avdtp_codec_type = AVDTP_CODEC_NON_A2DP,
    .vendor_id = 0x000000D7,
    .vendor_codec_id = 0x0024,
    .codec_id = PL_CODEC_ID_APTX_HD,

    .preference = 1,
    .capabilities = s_aptx_hd_info,
    .capabilities_len = sizeof(s_aptx_hd_info),
    .configuration = s_aptx_hd_configuration,
    .configuration_len = sizeof(s_aptx_hd_configuration),
    .select_config = pl_codec_aptx_hd_select_config,

    .local_seid = 0,

    .init = pl_codec_aptx_hd_init,
    .encode = pl_codec_aptx_hd_encode,
    .deinit = pl_codec_aptx_hd_deinit,
    .state = s_aptx_hd_state,
};
