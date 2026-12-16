// Bead pico-link-dag6.4: see usb_presence_env.h.
#include "a2dp.h"
#include "bt.h"
#include "pcm_ring.h"
#include "usb_presence_env.h"
#include "voice.h"

bool pl_usb_presence_env_link_connected(void) {
    return pl_bt_link_connected();
}

bool pl_usb_presence_env_voice_active(void) {
    return pl_voice_active();
}

bool pl_usb_presence_env_a2dp_idle(void) {
    return pl_a2dp_session_idle();
}

void pl_usb_presence_env_flush_pcm(void) {
    // pl_pcm_reset() is consumer-side (tail) only. Caller holds the USB lock, so the
    // producer (the 0xC0 worker) is excluded; the only other party is the A2DP
    // consumer, idle exactly when no A2DP session exists. With a session live the
    // stream's own flush points own the ring, so leave it.
    if (pl_a2dp_session_idle()) {
        (void)pl_pcm_reset();
    }
}
