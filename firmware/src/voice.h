// HD voice mode (design .planning/design/2026-12-07-hd-voice.md sec 3): holds
// A2DP suspended, runs the headset's SCO link, feeds the headset mic to the USB
// mic and the host's playback (downmixed) to the headset, and routes volume to
// HFP meanwhile. This is the API for the UI; start/stop only record intent and
// return, so any core 0 context may call them. Poll pl_voice_status().
//
// Boards without SCO (CYW43) get inert stubs, so callers need no #ifdef.
#ifndef PL_VOICE_H
#define PL_VOICE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "board.h"
#include "voice_logic.h" // status types

#if !PL_BOARD_HAS_VOICE

static inline void pl_voice_start(bool allow_wideband) {
    (void)allow_wideband;
}
static inline void pl_voice_stop(void) {
}
static inline pl_voice_status_t pl_voice_status(void) {
    return (pl_voice_status_t){PL_VOICE_OFF, PL_HFP_AUDIO_CODEC_NONE, PL_VOICE_ERR_UNSUPPORTED, false, false};
}
static inline bool pl_voice_active(void) {
    return false;
}
static inline void pl_voice_set_mic_gain(float gain) {
    (void)gain;
}

#else

// `allow_wideband` false forces CVSD.
void pl_voice_start(bool allow_wideband);
void pl_voice_stop(void);
pl_voice_status_t pl_voice_status(void);
// True from STARTING to STOPPING: voice owns the PCM ring and the volume.
bool pl_voice_active(void);
// Microphone boost, linear; exactly 1.0f is Off. From pl_ui_take_mic_gain.
void pl_voice_set_mic_gain(float gain);
// Debug remote: a non-zero gain (>= 1) replaces the UI's until 0 releases it.
void pl_voice_debug_force_mic_gain(float gain);

// --- plumbing; BTstack run-loop context ---
void pl_voice_init(void); // before HCI power-on
// Consumes volume.c's outbound latch into HFP while active. True = AVRCP must
// not be touched.
bool pl_voice_volume_service(void);
// AT+VGS from the headset.
void pl_voice_hfp_speaker_gain(uint8_t gain);
// Whether the UI shows a connected link. Voice only runs while it does: losing
// it stops voice, and voice never resumes by itself.
void pl_voice_set_link(bool connected);
// The headset's call / play-pause button: ends voice mode, never starts it.
// True if the press was consumed.
bool pl_voice_call_button(void);
// Any AT line from the headset.
void pl_voice_hfp_at_line(const char *line);
// Headset mic peak since the last call (after boost), 0..255, and whether the
// limiter is holding the boost well down. False if no audio arrived.
bool pl_voice_take_mic_peak(uint8_t *peak, bool *limiting);

#endif

#endif
