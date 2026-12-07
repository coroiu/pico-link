// TEMPORARY panel tuning diagnostic (pico-link-kpmh), not for merge. See
// lcd_debug.h.

#include "lcd_debug.h"

#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "st7789.h"
#include "usb_pump.h"

#define W ST7789_WIDTH
#define H ST7789_HEIGHT

#define QUEUE_N 24
#define PARAMS_MAX 24

typedef enum { OP_REG, OP_PAT, OP_RESET } op_kind_t;
typedef struct {
    uint8_t kind, cmd, len, data[PARAMS_MAX];
} op_t;

static op_t s_queue[QUEUE_N];
static unsigned s_queued;
static int s_pattern; // 0 = off
static bool s_repaint;
static uint16_t s_bl_active = 1000;
static int s_bl_forced = -1;

// --- parsing ---------------------------------------------------------------

static bool queue_op(const op_t *op) {
    if (s_queued >= QUEUE_N) {
        pl_log("lcd-debug: queue full\r\n");
        return false;
    }
    s_queue[s_queued++] = *op;
    return true;
}

static void parse_reg(const char *p) {
    op_t op = {.kind = OP_REG};
    unsigned n = 0;
    for (;;) {
        while (*p == ' ') {
            p++;
        }
        if (*p == '\0') {
            break;
        }
        char *end;
        unsigned long v = strtoul(p, &end, 16);
        if (end == p || v > 0xff || (*end != ' ' && *end != '\0') || n > PARAMS_MAX) {
            pl_log("lcd-debug: bad LCDREG\r\n");
            return;
        }
        if (n == 0) {
            op.cmd = (uint8_t)v;
        } else {
            op.data[n - 1] = (uint8_t)v;
        }
        n++;
        p = end;
    }
    if (n == 0) {
        pl_log("lcd-debug: bad LCDREG\r\n");
        return;
    }
    // PROMEN/NVMSET/PROMACT program the controller's one-time NVM.
    if (op.cmd == 0xfa || op.cmd == 0xfc || op.cmd == 0xfe) {
        pl_log("lcd-debug: refused, %02x programs NVM\r\n", op.cmd);
        return;
    }
    op.len = (uint8_t)(n - 1);
    queue_op(&op);
}

bool pl_lcd_debug_line(const char *line) {
    if (strncmp(line, "LCDREG ", 7) == 0) {
        parse_reg(line + 7);
        return true;
    }
    if (strncmp(line, "LCDPAT ", 7) == 0) {
        const char *a = line + 7;
        op_t op = {.kind = OP_PAT};
        if (strcmp(a, "OFF") == 0) {
            op.cmd = 0;
        } else if (a[0] >= '1' && a[0] <= '4' && a[1] == '\0') {
            op.cmd = (uint8_t)(a[0] - '0');
        } else {
            pl_log("lcd-debug: LCDPAT 1..4|OFF\r\n");
            return true;
        }
        queue_op(&op);
        return true;
    }
    if (strcmp(line, "LCDRESET") == 0) {
        op_t op = {.kind = OP_RESET};
        queue_op(&op);
        return true;
    }
    if (strncmp(line, "LCDBL ", 6) == 0) {
        long v = strtol(line + 6, NULL, 10);
        s_bl_forced = (v >= 0 && v <= 1000) ? (int)v : -1;
        pl_log("lcd-debug: pattern backlight=%d\r\n", s_bl_forced);
        return true;
    }
    return false;
}

// --- drawing: one scanline at a time ---------------------------------------

static uint16_t s_line[W];
static int s_y; // row being composed

static uint16_t rgb(unsigned r, unsigned g, unsigned b) { // plain truncation
    return (uint16_t)(((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3));
}

static void rect(int x, int y, int w, int h, uint16_t c) {
    if (s_y < y || s_y >= y + h) {
        return;
    }
    for (int i = x < 0 ? 0 : x; i < x + w && i < W; i++) {
        s_line[i] = c;
    }
}

// 3x5 font, rows top to bottom, bit 2 = left column.
static const struct {
    char c;
    uint8_t row[5];
} FONT[] = {
    {'0', {7, 5, 5, 5, 7}}, {'1', {2, 6, 2, 2, 7}}, {'2', {7, 1, 7, 4, 7}}, {'3', {7, 1, 7, 1, 7}},
    {'4', {5, 5, 7, 1, 1}}, {'5', {7, 4, 7, 1, 7}}, {'6', {7, 4, 7, 5, 7}}, {'7', {7, 1, 1, 1, 1}},
    {'8', {7, 5, 7, 5, 7}}, {'9', {7, 5, 7, 1, 7}}, {'A', {2, 5, 7, 5, 5}}, {'B', {6, 5, 6, 5, 6}},
    {'C', {3, 4, 4, 4, 3}}, {'D', {6, 5, 5, 5, 6}}, {'E', {7, 4, 6, 4, 7}}, {'F', {7, 4, 6, 4, 4}},
    {'G', {3, 4, 5, 5, 3}}, {'H', {5, 5, 7, 5, 5}}, {'I', {7, 2, 2, 2, 7}}, {'K', {5, 5, 6, 5, 5}}, {'L', {4, 4, 4, 4, 7}},
    {'M', {5, 7, 7, 5, 5}}, {'N', {5, 7, 7, 7, 5}}, {'R', {6, 5, 6, 5, 5}}, {'S', {3, 4, 2, 1, 6}},
    {'T', {7, 2, 2, 2, 2}}, {'U', {5, 5, 5, 5, 7}}, {'W', {5, 5, 7, 7, 5}}, {'Y', {5, 5, 2, 2, 2}},
};

static void text(int x, int y, int scale, uint16_t fg, const char *s) {
    if (s_y < y || s_y >= y + 5 * scale) {
        return;
    }
    int row = (s_y - y) / scale;
    for (; *s != '\0'; s++, x += 4 * scale) {
        for (size_t i = 0; i < sizeof(FONT) / sizeof(FONT[0]); i++) {
            if (FONT[i].c != *s) {
                continue;
            }
            for (int col = 0; col < 3; col++) {
                if (FONT[i].row[row] & (4 >> col)) {
                    rect(x + col * scale, s_y, scale, 1, fg);
                }
            }
        }
    }
}

static void number(int x, int y, uint16_t fg, int v) {
    char buf[8];
    snprintf(buf, sizeof buf, "%d", v);
    text(x, y, 1, fg, buf);
}

#define WHITE 0xffffu
#define BLACK 0x0000u
#define MIDGREY rgb(128, 128, 128)

// 1: 16 and 64 step grey ramps, near-black and near-white patches. Labels are
// 8-bit source values (16-step, patches) and step numbers (64-step).
static void draw_grey(void) {
    rect(0, s_y, W, 1, rgb(64, 64, 64));
    text(2, 2, 2, WHITE, "GREY 16");
    for (int i = 0; i < 16; i++) {
        unsigned v = (unsigned)i * 17u;
        rect(i * W / 16, 14, (i + 1) * W / 16 - i * W / 16, 44, rgb(v, v, v));
        number(i * W / 16 + 2, 60, WHITE, (int)v);
    }
    text(2, 68, 2, WHITE, "GREY 64");
    for (int i = 0; i < 64; i++) {
        uint16_t c = (uint16_t)(((i >> 1) << 11) | (i << 5) | (i >> 1));
        rect(i * W / 64, 80, (i + 1) * W / 64 - i * W / 64, 40, c);
        if (i % 8 == 0 || i == 63) {
            number(i == 63 ? W - 8 : i * W / 64, 122, WHITE, i);
        }
    }
    static const uint8_t dark[8] = {0, 8, 16, 24, 32, 40, 48, 64};
    static const uint8_t light[8] = {255, 247, 239, 231, 223, 215, 207, 191};
    rect(0, 132, W, 52, BLACK);
    rect(0, 186, W, H - 186, WHITE);
    for (int i = 0; i < 8; i++) {
        int x = i * W / 8 + 6;
        rect(x, 140, W / 8 - 12, 30, rgb(dark[i], dark[i], dark[i]));
        number(x, 174, MIDGREY, dark[i]);
        rect(x, 194, W / 8 - 12, 30, rgb(light[i], light[i], light[i]));
        number(x, 228, MIDGREY, light[i]);
    }
}

// 2: smooth ramps, black to full: R G B C M Y W and two mixed colours.
static void draw_colour(void) {
    static const struct {
        const char *name;
        uint8_t r, g, b;
    } ramps[] = {
        {"R", 255, 0, 0},       {"G", 0, 255, 0},     {"B", 0, 0, 255},
        {"C", 0, 255, 255},     {"M", 255, 0, 255},   {"Y", 255, 255, 0},
        {"W", 255, 255, 255},   {"SK", 235, 180, 150}, {"SL", 120, 150, 190},
    };
    const int n = (int)(sizeof(ramps) / sizeof(ramps[0]));
    const int bh = H / n;
    rect(0, s_y, W, 1, BLACK);
    for (int k = 0; k < n; k++) {
        if (s_y < k * bh || s_y >= (k + 1) * bh - 2) {
            continue;
        }
        for (int x = 20; x < W; x++) {
            unsigned t = (unsigned)(x - 20) * 255u / (unsigned)(W - 21);
            s_line[x] = rgb(ramps[k].r * t / 255u, ramps[k].g * t / 255u, ramps[k].b * t / 255u);
        }
        text(2, k * bh + 7, 2, WHITE, ramps[k].name);
    }
}

// 3: identical source, left plain truncation, right Floyd-Steinberg as in
// helper/src/imaging.rs (linear-light diffusion, rounding in sRGB).
#define HALF (W / 2)
#define FS_TOP 14
#define FS_H (H - FS_TOP)

static void fs_source(int x, int y, uint8_t out[3]) {
    if (y < 110) { // smooth gradient
        out[0] = (uint8_t)(x * 255 / (HALF - 1));
        out[1] = (uint8_t)(y * 255 / 109);
        out[2] = 128;
    } else if (y < 180) { // flat low-saturation colour
        out[0] = 110;
        out[1] = 100;
        out[2] = 92;
    } else { // dark grey gradient, where quantisation shows most
        out[0] = out[1] = out[2] = (uint8_t)(x * 72 / (HALF - 1));
    }
}

static float srgb_to_lin(float v) { return v <= 0.040450f ? v / 12.92f : powf((v + 0.055f) / 1.055f, 2.4f); }

static float lin_to_srgb(float v) {
    v = v < 0.0f ? 0.0f : (v > 1.0f ? 1.0f : v);
    return v <= 0.0031308f ? v * 12.92f : 1.055f * powf(v, 1.0f / 2.4f) - 0.055f;
}

static float s_lut[256];
static float s_fs_cur[HALF][3];
static float s_fs_next[HALF][3];

static void fs_load(float (*row)[3], int y) {
    for (int x = 0; x < HALF; x++) {
        uint8_t src[3];
        fs_source(x, y, src);
        for (int c = 0; c < 3; c++) {
            row[x][c] = s_lut[src[c]];
        }
    }
}

// Rows must be requested in order, starting at 0.
static void fs_row(int y, uint16_t *out) {
    static const float levels[3] = {31.0f, 63.0f, 31.0f};
    if (y == 0) {
        for (int i = 0; i < 256; i++) {
            s_lut[i] = srgb_to_lin((float)i / 255.0f);
        }
        fs_load(s_fs_cur, 0);
    }
    bool has_next = y + 1 < FS_H;
    if (has_next) {
        fs_load(s_fs_next, y + 1);
    }
    for (int x = 0; x < HALF; x++) {
        unsigned q[3];
        float err[3];
        for (int c = 0; c < 3; c++) {
            float px = s_fs_cur[x][c];
            float qi = roundf(lin_to_srgb(px) * levels[c]);
            qi = qi < 0.0f ? 0.0f : (qi > levels[c] ? levels[c] : qi);
            q[c] = (unsigned)qi;
            float clamped = px < 0.0f ? 0.0f : (px > 1.0f ? 1.0f : px);
            err[c] = clamped - srgb_to_lin(qi / levels[c]);
        }
        out[x] = (uint16_t)((q[0] << 11) | (q[1] << 5) | q[2]);
        for (int c = 0; c < 3; c++) {
            if (x + 1 < HALF) {
                s_fs_cur[x + 1][c] += err[c] * (7.0f / 16.0f);
            }
            if (has_next) {
                if (x > 0) {
                    s_fs_next[x - 1][c] += err[c] * (3.0f / 16.0f);
                }
                s_fs_next[x][c] += err[c] * (5.0f / 16.0f);
                if (x + 1 < HALF) {
                    s_fs_next[x + 1][c] += err[c] * (1.0f / 16.0f);
                }
            }
        }
    }
    if (has_next) {
        memcpy(s_fs_cur, s_fs_next, sizeof s_fs_cur);
    }
}

static void draw_dither(void) {
    if (s_y < FS_TOP) {
        rect(0, s_y, W, 1, BLACK);
        text(4, 2, 2, WHITE, "TRUNC");
        text(HALF + 4, 2, 2, WHITE, "FS DITHER");
        return;
    }
    int y = s_y - FS_TOP;
    for (int x = 0; x < HALF; x++) {
        uint8_t src[3];
        fs_source(x, y, src);
        s_line[x] = rgb(src[0], src[1], src[2]);
    }
    fs_row(y, &s_line[HALF]);
    s_line[HALF] = WHITE; // divider
}

// 4: primary bars, solid black/white halves, small patches for contrast.
static void draw_bars(void) {
    static const uint16_t bars[8] = {0xffff, 0xffe0, 0x07ff, 0x07e0, 0xf81f, 0xf800, 0x001f, 0x0000};
    static const char *const names[8] = {"W", "Y", "C", "G", "M", "R", "B", "K"};
    for (int i = 0; i < 8; i++) {
        rect(i * W / 8, 0, W / 8, 100, bars[i]);
        text(i * W / 8 + 4, 88, 2, i == 7 || i == 6 ? WHITE : BLACK, names[i]);
    }
    rect(0, 100, W / 2, H - 100, BLACK);
    rect(W / 2, 100, W - W / 2, H - 100, WHITE);
    rect(W / 4 - 25, 145, 50, 50, WHITE);
    rect(W * 3 / 4 - 25, 145, 50, 50, BLACK);
}

static void draw_pattern(int which) {
    for (s_y = 0; s_y < H; s_y++) {
        switch (which) {
        case 1:
            draw_grey();
            break;
        case 2:
            draw_colour();
            break;
        case 3:
            draw_dither();
            break;
        default:
            draw_bars();
            break;
        }
        st7789_debug_row((uint16_t)s_y, s_line);
    }
}

// --- service ---------------------------------------------------------------

void pl_lcd_debug_service(void) {
    for (unsigned i = 0; i < s_queued; i++) {
        const op_t *op = &s_queue[i];
        switch (op->kind) {
        case OP_REG:
            st7789_debug_command(op->cmd, op->data, op->len);
            pl_log("lcd-debug: reg %02x len=%u ok\r\n", op->cmd, op->len);
            break;
        case OP_PAT:
            s_pattern = op->cmd;
            if (s_pattern != 0) {
                s_repaint = false;
                draw_pattern(s_pattern);
            } else {
                s_repaint = true;
            }
            pl_log("lcd-debug: pattern %d\r\n", s_pattern);
            break;
        default:
            st7789_init_and_fill(NULL, 0x0000);
            if (s_pattern != 0) {
                draw_pattern(s_pattern);
            } else {
                s_repaint = true;
            }
            pl_log("lcd-debug: vendor init restored\r\n");
            break;
        }
    }
    s_queued = 0;
}

bool pl_lcd_debug_pattern_active(void) { return s_pattern != 0; }

uint16_t pl_lcd_debug_backlight(uint16_t ui_permille, bool ui_active) {
    if (ui_active && ui_permille != 0) {
        s_bl_active = ui_permille;
    }
    if (s_pattern == 0) {
        return ui_permille;
    }
    return s_bl_forced >= 0 ? (uint16_t)s_bl_forced : s_bl_active;
}

bool pl_lcd_debug_needs_repaint(void) { return s_repaint; }
void pl_lcd_debug_repainted(void) { s_repaint = false; }
