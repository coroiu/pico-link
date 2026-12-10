#ifndef PICO_LINK_CENSUS_H
#define PICO_LINK_CENSUS_H
// Bead pico-link-rkjz: render census. A SysTick PC sampler on core 0 (debug
// builds only: PL_RENDER_CENSUS, needs PL_DEBUG_REMOTE). Measurement only; the
// render code is not touched. Samples PC + a conservative scan of the stack for
// return-address candidates, tagged with the time since the render started.
#include <stdbool.h>
#include <stdint.h>

void census_init(void);            // core 0, once: programs SysTick (10 kHz) but sampling stays gated
void census_frame_begin(void);     // core 0, just before the render: sampling on, t0 = now
void census_frame_end(void);       // core 0, just after the render: sampling off
void census_clear(void);
void census_tick(bool on);         // "CENSUS TICK 0|1": SysTick off for clean timing runs           // "CENSUS CLR"
void census_request_dump(void);    // "CENSUS DUMP"
void census_poll(void);            // core 0 main loop: paced dump, one line per call at most
#endif
