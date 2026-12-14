// GPIO input polling + debounce for the Waveshare Pico-LCD-1.3's 5-way
// joystick + 4 buttons, mapped to pl_intent_t (see pico_link_ui.h).
//
// Boundary rule (M1b design): debounce is C's job; anything the emulator
// must be able to reproduce headlessly (auto-repeat, held-direction
// acceleration) stays in Rust core instead, which is why this module only
// emits discrete press-edge events, plus the debounced level of Up/Down for
// core to time repeats against.
//
// Pull-UPS, not pull-downs: RP2350 erratum E9 affects pull-downs on GPIO
// inputs (see CLAUDE.md).
#ifndef PICO_LINK_INPUT_H
#define PICO_LINK_INPUT_H

#include <stdbool.h>
#include <stddef.h>

#include "board.h"
#include "pico_link_ui.h"

// Pin numbers come from board.h. The custom board (PICO_BOARD=pico_link_hw)
// has no joystick: its encoder push takes the joystick press's place
// (Select) and the UP/DOWN/LEFT/RIGHT/PRESS names do not exist there.
#if PL_BOARD_HAS_DPAD
// Joystick.
#define PL_INPUT_PIN_UP PL_BOARD_INPUT_PIN_UP
#define PL_INPUT_PIN_DOWN PL_BOARD_INPUT_PIN_DOWN
#define PL_INPUT_PIN_LEFT PL_BOARD_INPUT_PIN_LEFT
#define PL_INPUT_PIN_RIGHT PL_BOARD_INPUT_PIN_RIGHT
#define PL_INPUT_PIN_PRESS PL_BOARD_INPUT_PIN_PRESS
#else
// Rotary encoder push switch and quadrature channels (rotation emits
// knob intents, one per detent).
#define PL_INPUT_PIN_ENC_SW PL_BOARD_INPUT_PIN_ENC_SW
#define PL_INPUT_PIN_ENC_A PL_BOARD_INPUT_PIN_ENC_A
#define PL_INPUT_PIN_ENC_B PL_BOARD_INPUT_PIN_ENC_B
#endif
// Buttons A/B/X/Y.
#define PL_INPUT_PIN_A PL_BOARD_INPUT_PIN_A
#define PL_INPUT_PIN_B PL_BOARD_INPUT_PIN_B
#define PL_INPUT_PIN_X PL_BOARD_INPUT_PIN_X
#define PL_INPUT_PIN_Y PL_BOARD_INPUT_PIN_Y

// Configures all input GPIOs (9 on the default board, 5 on the custom one)
// as inputs with internal pull-ups and starts a pico-sdk repeating timer that samples and debounces them every ~1ms in
// hardware IRQ context, independent of the caller's own loop rate (see
// pico-link-5am -- sampling used to be driven from the superloop, which
// meant the debounce needed ~8x the *render* frame time to register a
// press). The IRQ callback never touches Rust; it only pushes debounced
// press-edge events into an internal ring buffer for pl_link_input_poll to
// drain.
void pl_link_input_init(void);

// Drains already-debounced press-edge events queued by the background
// timer -- does no sampling itself, so it is cheap and safe (and intended)
// to call every superloop iteration regardless of the loop's own rate.
// Writes at most `max` newly edge-triggered press events into `out` (one
// entry per pin that debounced from released to pressed) and returns how
// many were written -- 0 most calls, since presses are comparatively rare
// events. If the internal ring buffer overflows (the superloop hasn't
// drained fast enough for a burst of presses), the oldest-unseen events
// already queued are preserved and the newest overflowing ones are dropped
// with a diagnostic counter bumped internally -- see input.c.
size_t pl_link_input_poll(PlIntent *out, size_t max);

// The debounced level of the joystick's Up and Down, for pl_ui_set_vertical_held.
// Both false on a board without a d-pad.
void pl_link_input_vertical_held(bool *up, bool *down);

#endif // PICO_LINK_INPUT_H
