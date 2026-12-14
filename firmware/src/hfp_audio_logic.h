// Pure decisions behind hfp_audio.c (HD voice step 6) -- no BTstack, so
// firmware/tests/test_hfp_audio_logic.c can run them on the host.
#ifndef PL_HFP_AUDIO_LOGIC_H
#define PL_HFP_AUDIO_LOGIC_H

#include <stdbool.h>

#include "hfp_audio.h"

typedef enum {
    PL_HFP_AUDIO_EV_OPEN,
    PL_HFP_AUDIO_EV_CLOSE,
    PL_HFP_AUDIO_EV_UP,       // (e)SCO established, ours or not
    PL_HFP_AUDIO_EV_FAILED,   // establish refused / sync connection failed
    PL_HFP_AUDIO_EV_RELEASED, // (e)SCO gone
    PL_HFP_AUDIO_EV_SLC_DOWN,
    PL_HFP_AUDIO_EV_TIMEOUT,  // OPENING or CLOSING took too long
} pl_hfp_audio_ev_t;

typedef enum {
    PL_HFP_AUDIO_ACT_NONE,
    PL_HFP_AUDIO_ACT_ESTABLISH,
    PL_HFP_AUDIO_ACT_ABORT,    // stop a codec negotiation before it opens SCO
    PL_HFP_AUDIO_ACT_RELEASE,  // ask HFP to release the (e)SCO link
    PL_HFP_AUDIO_ACT_DROP_SCO, // HFP cannot any more: disconnect the handle
} pl_hfp_audio_act_t;

typedef struct {
    pl_hfp_audio_state_t state;
    pl_hfp_audio_reason_t reason; // why the last move to OFF happened
    bool want;                    // open() since the last close()/failure
    bool quiet;                   // refusing headset audio: client not told
} pl_hfp_audio_machine_t;

static inline pl_hfp_audio_act_t pl_hfp_audio_off(pl_hfp_audio_machine_t *m, pl_hfp_audio_reason_t why,
                                                   pl_hfp_audio_act_t act) {
    m->state = PL_HFP_AUDIO_OFF;
    m->reason = why;
    return act;
}

// `setup_in_flight`: the Setup_Synchronous_Connection command is out, so the
// link can no longer be aborted, only released once it is up.
static inline pl_hfp_audio_act_t pl_hfp_audio_step(pl_hfp_audio_machine_t *m, pl_hfp_audio_ev_t ev,
                                                    bool setup_in_flight) {
    if (ev == PL_HFP_AUDIO_EV_OPEN) {
        m->want = true;
        m->quiet = false;
    } else if (ev == PL_HFP_AUDIO_EV_CLOSE || ev == PL_HFP_AUDIO_EV_SLC_DOWN) {
        m->want = false;
    }
    switch (m->state) {
        case PL_HFP_AUDIO_OFF:
            if (ev == PL_HFP_AUDIO_EV_OPEN) {
                m->state = PL_HFP_AUDIO_OPENING;
                m->reason = PL_HFP_AUDIO_REASON_NONE;
                return PL_HFP_AUDIO_ACT_ESTABLISH;
            }
            if (ev == PL_HFP_AUDIO_EV_UP) { // headset-initiated, or too late
                m->state = PL_HFP_AUDIO_CLOSING;
                m->quiet = true;
                return PL_HFP_AUDIO_ACT_RELEASE;
            }
            break;
        case PL_HFP_AUDIO_OPENING:
            switch (ev) {
                case PL_HFP_AUDIO_EV_CLOSE:
                    if (setup_in_flight) {
                        m->state = PL_HFP_AUDIO_CLOSING;
                        break;
                    }
                    return pl_hfp_audio_off(m, PL_HFP_AUDIO_REASON_CLOSED, PL_HFP_AUDIO_ACT_ABORT);
                case PL_HFP_AUDIO_EV_UP:
                    m->state = PL_HFP_AUDIO_ON;
                    break;
                case PL_HFP_AUDIO_EV_FAILED:
                    m->want = false;
                    return pl_hfp_audio_off(m, PL_HFP_AUDIO_REASON_FAILED, PL_HFP_AUDIO_ACT_ABORT);
                case PL_HFP_AUDIO_EV_TIMEOUT:
                    m->want = false;
                    return pl_hfp_audio_off(m, PL_HFP_AUDIO_REASON_TIMEOUT, PL_HFP_AUDIO_ACT_ABORT);
                case PL_HFP_AUDIO_EV_RELEASED:
                    m->want = false;
                    return pl_hfp_audio_off(m, PL_HFP_AUDIO_REASON_REMOTE, PL_HFP_AUDIO_ACT_NONE);
                case PL_HFP_AUDIO_EV_SLC_DOWN:
                    return pl_hfp_audio_off(m, PL_HFP_AUDIO_REASON_LINK_LOST, PL_HFP_AUDIO_ACT_ABORT);
                default:
                    break;
            }
            break;
        case PL_HFP_AUDIO_ON:
            switch (ev) {
                case PL_HFP_AUDIO_EV_CLOSE:
                    m->state = PL_HFP_AUDIO_CLOSING;
                    return PL_HFP_AUDIO_ACT_RELEASE;
                case PL_HFP_AUDIO_EV_RELEASED:
                    m->want = false;
                    return pl_hfp_audio_off(m, PL_HFP_AUDIO_REASON_REMOTE, PL_HFP_AUDIO_ACT_NONE);
                case PL_HFP_AUDIO_EV_SLC_DOWN:
                    return pl_hfp_audio_off(m, PL_HFP_AUDIO_REASON_LINK_LOST, PL_HFP_AUDIO_ACT_DROP_SCO);
                default:
                    break;
            }
            break;
        case PL_HFP_AUDIO_CLOSING:
            switch (ev) {
                case PL_HFP_AUDIO_EV_UP: // closed while it was still coming up
                    return PL_HFP_AUDIO_ACT_RELEASE;
                case PL_HFP_AUDIO_EV_RELEASED:
                case PL_HFP_AUDIO_EV_FAILED:
                    // `want` survives: open() during CLOSING reopens.
                    return pl_hfp_audio_off(m, PL_HFP_AUDIO_REASON_CLOSED, PL_HFP_AUDIO_ACT_NONE);
                case PL_HFP_AUDIO_EV_TIMEOUT:
                    m->want = false;
                    return pl_hfp_audio_off(m, PL_HFP_AUDIO_REASON_TIMEOUT, PL_HFP_AUDIO_ACT_DROP_SCO);
                case PL_HFP_AUDIO_EV_SLC_DOWN:
                    return pl_hfp_audio_off(m, PL_HFP_AUDIO_REASON_LINK_LOST, PL_HFP_AUDIO_ACT_DROP_SCO);
                default:
                    break;
            }
            break;
    }
    return PL_HFP_AUDIO_ACT_NONE;
}

// Inbound classic connection requests, with 2 HCI connection slots (one ACL +
// one SCO). A second ACL is refused, as the one-slot pool used to do. A SCO
// request is only let through to a headset we have an HFP link with (BTstack
// then accepts it and hfp_audio.c releases it again).
static inline bool pl_hfp_audio_inbound_allowed(bool paired, bool link_is_acl, bool other_acl_exists,
                                                bool hfp_link_to_peer) {
    if (!paired) {
        return false;
    }
    return link_is_acl ? !other_acl_exists : hfp_link_to_peer;
}

#endif
