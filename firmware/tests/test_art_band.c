// Host test for firmware/src/art_band.h.
//   cc -std=c11 -Wall -Wextra -Werror -Ifirmware/src firmware/tests/test_art_band.c -o /tmp/test_art_band && /tmp/test_art_band
#include <assert.h>
#include <stdio.h>
#include <string.h>

#include "art_band.h"

// Every damaged row goes out exactly once, in 18-bit exactly when it is an art
// row.
static void check(uint32_t y, uint32_t h, uint32_t art_y, uint32_t art_h) {
    const uint32_t panel = 240;
    pl_art_band_t b = pl_art_band_split(y, h, art_y, art_h, panel);
    const pl_row_span_t spans[3] = {b.above, b.art, b.below};
    unsigned sent[240], as666[240];
    memset(sent, 0, sizeof sent);
    memset(as666, 0, sizeof as666);
    for (int i = 0; i < 3; i++) {
        for (uint32_t r = spans[i].y; r < (uint32_t)spans[i].y + spans[i].h; r++) {
            assert(r < panel);
            sent[r]++;
            as666[r] += i == 1;
        }
    }
    for (uint32_t r = 0; r < panel; r++) {
        const unsigned damaged = r >= y && r < y + h;
        const unsigned art = r >= art_y && r < art_y + art_h;
        assert(sent[r] == damaged);
        assert(as666[r] == (damaged && art));
    }
}

int main(void) {
    // Damage and art start/end rows around every boundary of the Split tile
    // (12..172), Cover (0..240) and no art.
    const uint32_t edges[] = {0, 1, 11, 12, 13, 100, 171, 172, 173, 207, 230, 239, 240};
    const uint32_t arts[][2] = {{0, 0}, {12, 160}, {0, 240}, {100, 0}, {239, 1}};
    const size_t n = sizeof edges / sizeof edges[0];
    for (size_t a = 0; a < sizeof arts / sizeof arts[0]; a++) {
        for (size_t i = 0; i < n; i++) {
            for (size_t j = i; j < n; j++) {
                check(edges[i], edges[j] - edges[i], arts[a][0], arts[a][1]);
            }
        }
    }
    puts("test_art_band: OK");
    return 0;
}
