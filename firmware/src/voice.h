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
#include <stdint.h>

#include "board.h"
#include "hfp_audio.h" // pl_hfp_audio_codec_t

typedef enum {
    PL_VOICE_OFF,
    PL_VOICE_STARTING, // suspending A2DP / opening SCO
    PL_VOICE_ON,
    PL_VOICE_STOPPING,
} pl_voice_state_t;

// Why voice mode is not on, after a start that did not succeed or last.
typedef enum {
    PL_VOICE_ERR_NONE,
    PL_VOICE_ERR_UNSUPPORTED, // board has no SCO
    PL_VOICE_ERR_NO_HEADSET,  // no HFP service level connection
    PL_VOICE_ERR_BUSY,        // the SCO link is in use
    PL_VOICE_ERR_A2DP,        // A2DP did not suspend
    PL_VOICE_ERR_AUDIO_LINK,  // headset or controller refused, or timed out
    PL_VOICE_ERR_REMOTE,      // headset closed the audio link
    PL_VOICE_ERR_LINK_LOST,   // headset disconnected
} pl_voice_error_t;

typedef struct {
    pl_voice_state_t state;
    pl_hfp_audio_codec_t codec; // valid in ON
    pl_voice_error_t error;     // valid in OFF; cleared by the next start
    bool available;             // a start can be tried
} pl_voice_status_t;

#if PL_BOARD_HAS_CYW43

static inline void pl_voice_start(bool allow_wideband) {
    (void)allow_wideband;
}
static inline void pl_voice_stop(void) {
}
static inline pl_voice_status_t pl_voice_status(void) {
    return (pl_voice_status_t){PL_VOICE_OFF, PL_HFP_AUDIO_CODEC_NONE, PL_VOICE_ERR_UNSUPPORTED, false};
}
static inline bool pl_voice_active(void) {
    return false;
}

#else

// `allow_wideband` false forces CVSD.
void pl_voice_start(bool allow_wideband);
void pl_voice_stop(void);
pl_voice_status_t pl_voice_status(void);
// True from STARTING to STOPPING: voice owns the PCM ring and the volume.
bool pl_voice_active(void);

// --- plumbing; BTstack run-loop context ---
void pl_voice_init(void); // before HCI power-on
// Consumes volume.c's outbound latch into HFP while active. True = AVRCP must
// not be touched.
bool pl_voice_volume_service(void);
// AT+VGS from the headset.
void pl_voice_hfp_speaker_gain(uint8_t gain);

#endif

#endif
