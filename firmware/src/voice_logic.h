// Voice status types and the pure mapping onto the UI's voice state -- no pico
// or BTstack headers, so firmware/tests/test_voice_logic.c runs it on the host.
#ifndef PL_VOICE_LOGIC_H
#define PL_VOICE_LOGIC_H

#include <stdbool.h>
#include <stdint.h>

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
    bool live;                  // the latest session reached ON
} pl_voice_status_t;

// PlVoiceStatePayload's bytes (ui-ffi); voice_ui.c asserts they match.
enum { PL_VUI_UNAVAILABLE, PL_VUI_OFF, PL_VUI_STARTING, PL_VUI_ON, PL_VUI_STOPPING, PL_VUI_FAILED };
enum { PL_VUI_NO_HFP = 2, PL_VUI_NO_HEADSET = 3 };
enum { PL_VUI_MSBC, PL_VUI_CVSD };
enum { PL_VUI_DID_NOT_START, PL_VUI_LINK_DROPPED };

typedef struct {
    uint8_t state, detail;
} pl_voice_ui_state_t;

// Only meaningful while the UI's link state is Connected. `no_hfp`: the headset
// has no HFP service at all.
static inline pl_voice_ui_state_t pl_voice_ui_map(pl_voice_status_t st, bool no_hfp) {
    switch (st.state) {
        case PL_VOICE_STARTING:
            return (pl_voice_ui_state_t){PL_VUI_STARTING, 0};
        case PL_VOICE_ON:
            return (pl_voice_ui_state_t){PL_VUI_ON,
                                         st.codec == PL_HFP_AUDIO_CODEC_MSBC ? PL_VUI_MSBC : PL_VUI_CVSD};
        case PL_VOICE_STOPPING:
            return (pl_voice_ui_state_t){PL_VUI_STOPPING, 0};
        case PL_VOICE_OFF:
            break;
    }
    if (!st.available) {
        return (pl_voice_ui_state_t){PL_VUI_UNAVAILABLE, no_hfp ? PL_VUI_NO_HFP : PL_VUI_NO_HEADSET};
    }
    // A disconnect is not a fault.
    if (st.error == PL_VOICE_ERR_NONE || st.error == PL_VOICE_ERR_LINK_LOST) {
        return (pl_voice_ui_state_t){PL_VUI_OFF, 0};
    }
    return (pl_voice_ui_state_t){PL_VUI_FAILED, st.live ? PL_VUI_LINK_DROPPED : PL_VUI_DID_NOT_START};
}

#endif
