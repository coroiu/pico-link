// Host test for src/voice_logic.h (bead pico-link-1q4u.10).
// cc -std=c11 -Wall -Wextra -I firmware/src firmware/tests/test_voice_logic.c -o /tmp/t && /tmp/t
#include <stdio.h>
#include <stdlib.h>

#include "voice_logic.h"

static int g_checks;
#define CHECK(c) do { g_checks++; if (!(c)) { printf("FAIL line %d: %s\n", __LINE__, #c); exit(1); } } while (0)
#define IS(s, d) CHECK(u.state == PL_VUI_##s && u.detail == (d))

int main(void) {
    pl_voice_status_t st = {.state = PL_VOICE_OFF, .available = true};
    pl_voice_ui_state_t u = pl_voice_ui_map(st, false);
    IS(OFF, 0);

    st.available = false;
    u = pl_voice_ui_map(st, false);
    IS(UNAVAILABLE, PL_VUI_NO_HEADSET);
    u = pl_voice_ui_map(st, true);
    IS(UNAVAILABLE, PL_VUI_NO_HFP);
    // A lost link is never reported as a failure.
    st.error = PL_VOICE_ERR_REMOTE;
    st.live = true;
    u = pl_voice_ui_map(st, false);
    IS(UNAVAILABLE, PL_VUI_NO_HEADSET);
    st.available = true;
    u = pl_voice_ui_map(st, false);
    IS(FAILED, PL_VUI_LINK_DROPPED);
    st.error = PL_VOICE_ERR_LINK_LOST;
    u = pl_voice_ui_map(st, false);
    IS(OFF, 0);

    st.live = false;
    st.error = PL_VOICE_ERR_REMOTE;
    u = pl_voice_ui_map(st, false);
    IS(FAILED, PL_VUI_DID_NOT_START);
    st.error = PL_VOICE_ERR_AUDIO_LINK;
    u = pl_voice_ui_map(st, false);
    IS(FAILED, PL_VUI_DID_NOT_START);

    st.state = PL_VOICE_STARTING;
    u = pl_voice_ui_map(st, false);
    IS(STARTING, 0);
    st.state = PL_VOICE_STOPPING;
    u = pl_voice_ui_map(st, false);
    IS(STOPPING, 0);
    st.state = PL_VOICE_ON;
    st.codec = PL_HFP_AUDIO_CODEC_MSBC;
    u = pl_voice_ui_map(st, false);
    IS(ON, PL_VUI_MSBC);
    st.codec = PL_HFP_AUDIO_CODEC_CVSD;
    u = pl_voice_ui_map(st, false);
    IS(ON, PL_VUI_CVSD);

    printf("OK test_voice_logic: %d checks\n", g_checks);
    return 0;
}
