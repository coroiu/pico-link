// CYW43 transport: cyw43_arch_init() builds the async_context BTstack runs in
// and the CYW43 HCI transport. Moved verbatim out of main.c (pico-link-6r79.1).
#include "bt_transport.h"

#include "pico/cyw43_arch.h"
#include "pico/time.h"

#include "board.h"
#include "usb_pump.h"

void pl_bt_transport_early(void) {}

bool pl_bt_transport_init(void) {
    if (cyw43_arch_init()) {
        pl_log("cyw43_arch_init FAILED -- halting\r\n");
        return false;
    }
    pl_log("cyw43_arch_init OK\r\n");
    return true;
}

#if PL_BOARD_HAS_VOICE
#include "cyw43439_bt_sco_fix.h"
#endif

#if PL_BOARD_HAS_VOICE
static unsigned long s_resets;

static cyw43439_sco_fix_result_t apply_patch(const char *why) {
    // BTstack's run loop is the cyw43 async context worker, so the lock is
    // already held (it is recursive); ENTER/EXIT keeps the lib's contract
    // explicit.
    CYW43_THREAD_ENTER
    cyw43439_sco_fix_result_t r = cyw43439_bt_sco_apply_all_cyw43(&cyw43_state.cyw43_ll, CYW43439_SCO_POOL_DEFAULT);
    CYW43_THREAD_EXIT
    pl_log("BT: cyw43 SCO apply_all (%s) result=%d (%s)\r\n", why, (int)r,
           r == CYW43439_SCO_FIX_OK              ? "OK"
           : r == CYW43439_SCO_FIX_ERR_SIGNATURE ? "ERR_SIGNATURE"
           : r == CYW43439_SCO_FIX_ERR_SLOT_BUSY ? "ERR_SLOT_BUSY"
           : r == CYW43439_SCO_FIX_ERR_VERIFY    ? "ERR_VERIFY"
                                                 : "?");
    return r;
}
#endif

void pl_bt_transport_on_hci_working(void) {
#if PL_BOARD_HAS_VOICE
    (void)apply_patch("boot");
#endif
}

#if PL_BOARD_HAS_VOICE
bool pl_bt_transport_voice_poll(void) {
    static uint64_t last_us;
    uint64_t now = time_us_64();
    if (now - last_us < 1000000u) return false;
    last_us = now;
    cyw43439_sco_hci_stats_t st;
    CYW43_THREAD_ENTER
    cyw43439_bt_sco_hci_read_stats_cyw43(&cyw43_state.cyw43_ll, &st);
    CYW43_THREAD_EXIT
    if (!st.active) {
        // Controller reset behind our back: the patchram hooks are gone.
        pl_log("BT: cyw43 SCO patch inactive (controller reset), re-applying\r\n");
        bool ok = apply_patch("recover") == CYW43439_SCO_FIX_OK;
        CYW43_THREAD_ENTER
        cyw43439_bt_sco_hci_clear_stats_cyw43(&cyw43_state.cyw43_ll);
        CYW43_THREAD_EXIT
        s_resets++;
        (void)ok;
        return true;
    }
#ifdef PL_DEBUG_REMOTE
    pl_log("voice: hci tx_ovf=%lu tx_under=%lu mic_skip=%lu mic_alloc=%lu resets=%lu\r\n", (unsigned long)st.tx_overflow,
           (unsigned long)st.tx_underrun, (unsigned long)st.mic_skipped, (unsigned long)st.mic_alloc_fail,
           (unsigned long)s_resets);
#endif
    return false;
}
#else
bool pl_bt_transport_voice_poll(void) {
    return false;
}
#endif
