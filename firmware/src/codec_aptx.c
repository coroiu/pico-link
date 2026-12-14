// Pico Link firmware -- the aptX codec table row. See codec_aptx.h. Encoder:
// vendor/aptx (AOSP, Apache-2.0), SRAM-resident. PCM feed and codeword packing
// follow AOSP's a2dp_vendor_aptx_encoder.cc.
#include "codec_aptx.h"

#include <string.h>

#include "classic/avdtp.h"

#include "aptXbtenc.h"

#define APTX_BLOCK_FRAMES 112
#define APTX_BLOCK_BYTES 112
// 6 blocks: one 2-DH5 baseband packet at 48 kHz (AOSP).
#define APTX_MAX_PAYLOAD_BYTES 672
#define APTX_STATE_BYTES 4588
#define APTX_INFO_LEN 7
#define APTX_FREQ_48000 0x10u
#define APTX_CHANNELS_STEREO 0x02u

// Vendor ID 0x0000004F, codec ID 0x0001, then sampling frequency | channel
// mode. We offer one choice, so the configuration is the same 7 bytes.
static const uint8_t s_aptx_info[APTX_INFO_LEN] = {
    0x4F, 0x00, 0x00, 0x00, 0x01, 0x00, APTX_FREQ_48000 | APTX_CHANNELS_STEREO,
};
static uint8_t s_aptx_configuration[APTX_INFO_LEN];

static uint8_t s_aptx_state[APTX_STATE_BYTES] __attribute__((aligned(8)));

static uint8_t pl_codec_aptx_select_config(const uint8_t *remote_info, uint8_t remote_len, const uint8_t **out_cfg) {
    if (remote_len < APTX_INFO_LEN || memcmp(remote_info, s_aptx_info, APTX_INFO_LEN - 1) != 0) {
        return 0;
    }
    uint8_t modes = remote_info[APTX_INFO_LEN - 1];
    if (!(modes & APTX_FREQ_48000) || !(modes & APTX_CHANNELS_STEREO)) {
        return 0;
    }
    *out_cfg = s_aptx_info;
    return APTX_INFO_LEN;
}

static bool pl_codec_aptx_init(
    void *state, const uint8_t *configuration, uint8_t configuration_len, pl_codec_format_t *out_format,
    pl_codec_frame_info_t *out_frame
) {
    if (configuration_len < APTX_INFO_LEN || memcmp(configuration, s_aptx_info, APTX_INFO_LEN) != 0) {
        return false;
    }
    if (SizeofAptxbtenc() > APTX_STATE_BYTES || aptxbtenc_init(state, 0) != 0) {
        return false;
    }

    out_format->sample_rate_hz = 48000;
    out_format->channels = 2;
    out_format->bits_per_sample = 16;

    out_frame->pcm_frames_per_encoded_frame = APTX_BLOCK_FRAMES;
    out_frame->encoded_frame_bytes = APTX_BLOCK_BYTES;
    out_frame->header_bytes = 0;
    out_frame->rtp_header = false;
    out_frame->max_payload_bytes = APTX_MAX_PAYLOAD_BYTES;
    out_frame->self_packetising_frames_per_packet = 0;
    out_frame->max_self_packet_bytes = 0;
    out_frame->nominal_bitrate_bps = 384000;
    // Live max 1640 us on hardware, plus margin (design sec 2.5b).
    out_frame->worst_case_encode_us = 1700;
    return true;
}

// No allocation, no logging, no blocking (codec_table.h's encode contract).
static pl_codec_encode_result_t pl_codec_aptx_encode(void *state, const int16_t *pcm, uint8_t *out, uint16_t out_cap) {
    if (out_cap < APTX_BLOCK_BYTES) {
        return (pl_codec_encode_result_t){.ok = false};
    }
    for (int f = 0; f < APTX_BLOCK_FRAMES; f += 4) {
        uint32_t left[4], right[4];
        uint16_t code[2];
        for (int i = 0; i < 4; i++) {
            left[i] = (uint16_t)pcm[(f + i) * 2 + 0];
            right[i] = (uint16_t)pcm[(f + i) * 2 + 1];
        }
        aptxbtenc_encodestereo(state, left, right, code);
        for (int c = 0; c < 2; c++) {
            *out++ = (uint8_t)(code[c] >> 8);
            *out++ = (uint8_t)code[c];
        }
    }
    return (pl_codec_encode_result_t){
        .ok = true, .bytes_written = APTX_BLOCK_BYTES, .frames_emitted = 1, .payload_complete = false};
}

static void pl_codec_aptx_deinit(void *state) {
    (void)state; // static state, re-initialised by the next init()
}

pl_codec_t pl_codec_aptx = {
    .display_name = "aptX",
    .avdtp_codec_type = AVDTP_CODEC_NON_A2DP,
    .vendor_id = 0x0000004F,
    .vendor_codec_id = 0x0001,
    .codec_id = PL_CODEC_ID_APTX,

    .preference = 2,
    .capabilities = s_aptx_info,
    .capabilities_len = sizeof(s_aptx_info),
    .configuration = s_aptx_configuration,
    .configuration_len = sizeof(s_aptx_configuration),
    .select_config = pl_codec_aptx_select_config,

    .local_seid = 0,

    .init = pl_codec_aptx_init,
    .encode = pl_codec_aptx_encode,
    .deinit = pl_codec_aptx_deinit,
    .state = s_aptx_state,
};
