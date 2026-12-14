// Splits a damaged row band at the art rows, so rows inside go out through the
// 18-bit compositor and rows outside go out from the RGB565 framebuffer.
// Pure; host-tested by firmware/tests/test_art_band.c.
#ifndef PICO_LINK_ART_BAND_H
#define PICO_LINK_ART_BAND_H

#include <stdint.h>

typedef struct {
    uint16_t y;
    uint16_t h; // 0 = nothing to send
} pl_row_span_t;

typedef struct {
    pl_row_span_t above; // 16-bit
    pl_row_span_t art;   // 18-bit
    pl_row_span_t below; // 16-bit
} pl_art_band_t;

static inline pl_row_span_t pl_row_span(uint32_t y0, uint32_t y1) {
    pl_row_span_t s = {0, 0};
    if (y1 > y0) {
        s.y = (uint16_t)y0;
        s.h = (uint16_t)(y1 - y0);
    }
    return s;
}

// `y`/`h` is the damage band, `art_y`/`art_h` the rows needing compose
// (art_h 0 = none: everything lands in `above`). Everything is clipped to
// `panel_h`.
static inline pl_art_band_t pl_art_band_split(uint32_t y, uint32_t h, uint32_t art_y, uint32_t art_h, uint32_t panel_h) {
    uint32_t y1 = y + h < panel_h ? y + h : panel_h;
    uint32_t a0 = art_h != 0 && art_y < panel_h ? art_y : panel_h;
    uint32_t a1 = art_h != 0 && art_y + art_h < panel_h ? art_y + art_h : panel_h;
    pl_art_band_t band;
    band.above = pl_row_span(y, y1 < a0 ? y1 : a0);
    band.art = pl_row_span(y > a0 ? y : a0, y1 < a1 ? y1 : a1);
    band.below = pl_row_span(y > a1 ? y : a1, y1);
    return band;
}

#endif // PICO_LINK_ART_BAND_H
