// Pico Link firmware -- the aptX codec table row (design
// .planning/design/2026-12-08-more-codecs.md sec 2.2, bead pico-link-2tc2.7).
// 48 kHz stereo only, matching UAC2. Fixed 384 kbps, no RTP header, no media
// payload header.
#ifndef PICO_LINK_CODEC_APTX_H
#define PICO_LINK_CODEC_APTX_H

#include "codec_table.h"

extern pl_codec_t pl_codec_aptx;

#endif // PICO_LINK_CODEC_APTX_H
