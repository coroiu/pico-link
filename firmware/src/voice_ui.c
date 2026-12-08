// See voice_ui.h. Polling voice.c's status keeps the screen right whoever
// changed it (B button, console, headset button, link loss).
#include "hfp_batt.h"
#include "voice.h"
#include "voice_ui.h"

#define MIC_LEVEL_INTERVAL_US 50000u // well inside core's staleness window

_Static_assert(PL_VUI_UNAVAILABLE == PL_VOICE_STATE_UNAVAILABLE && PL_VUI_OFF == PL_VOICE_STATE_OFF &&
                   PL_VUI_STARTING == PL_VOICE_STATE_STARTING && PL_VUI_ON == PL_VOICE_STATE_ON &&
                   PL_VUI_STOPPING == PL_VOICE_STATE_STOPPING && PL_VUI_FAILED == PL_VOICE_STATE_FAILED,
               "voice state wire values");
_Static_assert(PL_VUI_NO_HFP == PL_VOICE_UNAVAILABLE_HEADSET &&
                   PL_VUI_NO_HEADSET == PL_VOICE_UNAVAILABLE_NO_HEADSET && PL_VUI_MSBC == PL_VOICE_CODEC_MSBC &&
                   PL_VUI_CVSD == PL_VOICE_CODEC_CVSD && PL_VUI_DID_NOT_START == PL_VOICE_FAILURE_DID_NOT_START &&
                   PL_VUI_LINK_DROPPED == PL_VOICE_FAILURE_LINK_DROPPED,
               "voice detail wire values");

static bool s_connected;
static bool s_resend = true;
static pl_voice_ui_state_t s_sent;
static uint64_t s_level_us;
static bool s_announced;

static void send_state(struct PlUi *ui, pl_voice_ui_state_t state) {
    struct PlEvent event = {
        .version = PL_EVENT_ABI_VERSION,
        .tag = PL_EVENT_TAG_VOICE_STATE_CHANGED,
        .payload = {.voice_state = {.state = state.state, .detail = state.detail}},
    };
    pl_ui_push_event(ui, event);
}

void pl_voice_ui_command(bool on) {
    if (on) {
        pl_voice_start(true);
    } else {
        pl_voice_stop();
    }
    // The UI has already moved to Starting/Stopping: answer even if nothing
    // changed on this side (e.g. a retry that failed again at once).
    s_resend = true;
}

void pl_voice_ui_link_state(bool connected) {
    s_connected = connected;
    s_resend = true; // the UI resets voice on any other link state
    pl_voice_set_link(connected);
}

void pl_voice_ui_poll(struct PlUi *ui, uint64_t now_us) {
    if (!s_connected) {
        // Tell the UI once that this board has voice, so the mic boost row is
        // there before any headset connects.
        if (!s_announced) {
            s_announced = true;
            send_state(ui, (pl_voice_ui_state_t){.state = PL_VUI_UNAVAILABLE, .detail = PL_VUI_NO_HEADSET});
        }
        return;
    }
    s_announced = true;
    pl_voice_ui_state_t now = pl_voice_ui_map(pl_voice_status(), pl_hfp_batt_headset_lacks_hfp());
    if (s_resend || now.state != s_sent.state || now.detail != s_sent.detail) {
        s_resend = false;
        s_sent = now;
        send_state(ui, now);
    }
    uint8_t peak;
    bool limiting;
    if (now.state == PL_VUI_ON && now_us - s_level_us >= MIC_LEVEL_INTERVAL_US && pl_voice_take_mic_peak(&peak, &limiting)) {
        s_level_us = now_us;
        struct PlEvent event = {
            .version = PL_EVENT_ABI_VERSION,
            .tag = PL_EVENT_TAG_MIC_LEVEL_CHANGED,
            .payload = {.mic_level = {.peak = peak, .limiting = limiting}},
        };
        pl_ui_push_event(ui, event);
    }
}
