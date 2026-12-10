// Bead pico-link-rkjz: render census PC sampler. See census.h.
#include "census.h"

#include "hardware/clocks.h"
#include "hardware/structs/systick.h"
#include "pico/stdlib.h"

#include <stdio.h>
#include "usb_pump.h"

#define CENSUS_N 1500u
#define CENSUS_CALLERS 4u
#define CENSUS_SCAN_WORDS 96u
// Detuned from 10 kHz so the sampler does not phase-lock with 1 kHz timers.
#define CENSUS_HZ 10007u

typedef struct {
    uint32_t pc;
    uint32_t c[CENSUS_CALLERS];
    uint16_t t_us; // since census_frame_begin
    uint8_t frame;
} census_sample_t;

static census_sample_t s_s[CENSUS_N];
static volatile uint32_t s_n;
static volatile uint32_t s_dropped;
static volatile bool s_on;
static volatile uint32_t s_t0;
static volatile uint8_t s_frame;
static volatile uint32_t s_ticks_on; // samples taken while on, including dropped

static volatile bool s_dump;
static uint32_t s_dump_i;
static uint32_t s_dump_last_us;

// Called from the SysTick handler with the exception frame: r0 r1 r2 r3 r12 lr pc xpsr.
void __not_in_flash_func(census_sample)(const uint32_t *frame) {
    if (!s_on) {
        return;
    }
    s_ticks_on++;
    const uint32_t n = s_n;
    if (n >= CENSUS_N) {
        s_dropped++;
        return;
    }
    census_sample_t *s = &s_s[n];
    s->pc = frame[6];
    uint32_t found = 0;
    s->c[0] = s->c[1] = s->c[2] = s->c[3] = 0;
    // frame[5] is LR: the immediate caller if the interrupted function is a leaf.
    s->c[found++] = frame[5];
    const uint32_t *sp = frame + 8;
    for (uint32_t i = 0; i < CENSUS_SCAN_WORDS && found < CENSUS_CALLERS; i++) {
        const uint32_t w = sp[i];
        // Return addresses into flash text: 0x10xxxxxx, Thumb bit set.
        if ((w & 1u) && w >= 0x10000000u && w < 0x11000000u) {
            s->c[found++] = w;
        }
    }
    const uint32_t dt = time_us_32() - s_t0;
    s->t_us = dt > 0xFFFFu ? 0xFFFFu : (uint16_t)dt;
    s->frame = s_frame;
    s_n = n + 1u;
}

void __attribute__((naked)) __not_in_flash_func(isr_systick)(void) {
    __asm volatile("tst lr, #4\n"
                   "ite eq\n"
                   "mrseq r0, msp\n"
                   "mrsne r0, psp\n"
                   "b census_sample\n");
}

void census_init(void) {
    systick_hw->rvr = (clock_get_hz(clk_sys) / CENSUS_HZ) - 1u;
    systick_hw->cvr = 0;
    systick_hw->csr = 0x7u; // enable, tickint, processor clock
}

void census_frame_begin(void) {
    s_frame++;
    s_t0 = time_us_32();
    s_on = true;
}

void census_frame_end(void) {
    s_on = false;
}

void census_tick(bool on) {
    systick_hw->csr = on ? 0x7u : 0u;
}

void census_clear(void) {
    s_on = false;
    s_n = 0;
    s_dropped = 0;
    s_ticks_on = 0;
    s_frame = 0;
    s_dump = false;
}

void census_request_dump(void) {
    s_dump = true;
    s_dump_i = 0;
    s_dump_last_us = 0;
    pl_log("cs: begin n=%lu dropped=%lu hz=%u max=%u\r\n", (unsigned long)s_n, (unsigned long)s_dropped, CENSUS_HZ,
           (unsigned)CENSUS_N);
}

void census_poll(void) {
    if (!s_dump) {
        return;
    }
    const uint32_t now = time_us_32();
    if (now - s_dump_last_us < 6000u) {
        return;
    }
    s_dump_last_us = now;
    if (s_dump_i >= s_n) {
        pl_log("cs: end n=%lu\r\n", (unsigned long)s_n);
        s_dump = false;
        return;
    }
    // 3 samples per line: i:f:t:pc:c0:c1:c2:c3
    char line[260];
    int len = 0;
    for (uint32_t k = 0; k < 3u && s_dump_i < s_n; k++, s_dump_i++) {
        const census_sample_t *s = &s_s[s_dump_i];
        len += snprintf(line + len, sizeof line - (size_t)len, "%s%lu:%u:%x:%lx:%lx:%lx:%lx:%lx", k ? " " : "",
                        (unsigned long)s_dump_i, (unsigned)s->frame, (unsigned)s->t_us, (unsigned long)s->pc,
                        (unsigned long)s->c[0], (unsigned long)s->c[1], (unsigned long)s->c[2], (unsigned long)s->c[3]);
    }
    pl_log("cs: %s\r\n", line);
}
