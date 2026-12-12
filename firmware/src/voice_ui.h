// Glue between voice.c and the UI (core): commands in, VoiceStateChanged and
// MicLevelChanged out. Thread context (superloop) only. Boards without SCO
// never report, so the UI never offers voice there.
#ifndef PL_VOICE_UI_H
#define PL_VOICE_UI_H

#include <stdbool.h>
#include <stdint.h>

#include "board.h"
#include "pico_link_ui.h"

#if !PL_BOARD_HAS_VOICE

static inline void pl_voice_ui_command(bool on) {
    (void)on;
}
static inline void pl_voice_ui_link_state(bool connected) {
    (void)connected;
}
static inline void pl_voice_ui_poll(struct PlUi *ui, uint64_t now_us) {
    (void)ui;
    (void)now_us;
}

#else

void pl_voice_ui_command(bool on);
// Every link state event as it is handed to the UI, in order.
void pl_voice_ui_link_state(bool connected);
// After pl_ui_tick, so a mic level is stamped with this frame's clock.
void pl_voice_ui_poll(struct PlUi *ui, uint64_t now_us);

#endif

#endif
