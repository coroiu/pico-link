// Pico Link firmware -- the aptX HD codec table row (design
// .planning/design/2026-12-08-more-codecs.md sec 2.3, bead pico-link-2tc2.8).
// 48 kHz stereo only, matching UAC2. Fixed 576 kbps, RTP header, no media
// payload header.
#ifndef PICO_LINK_CODEC_APTX_HD_H
#define PICO_LINK_CODEC_APTX_HD_H

#include "codec_table.h"

extern pl_codec_t pl_codec_aptx_hd;

#endif // PICO_LINK_CODEC_APTX_HD_H
