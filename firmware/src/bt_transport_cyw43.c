// CYW43 transport: cyw43_arch_init() builds the async_context BTstack runs in
// and the CYW43 HCI transport. Moved verbatim out of main.c (pico-link-6r79.1).
#include "bt_transport.h"

#include "pico/cyw43_arch.h"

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

void pl_bt_transport_on_hci_working(void) {
#if PL_BOARD_HAS_VOICE
    // BTstack's run loop is the cyw43 async context worker, so the lock is
    // already held (it is recursive); ENTER/EXIT keeps the lib's contract
    // explicit.
    CYW43_THREAD_ENTER
    cyw43439_sco_fix_result_t r = cyw43439_bt_sco_apply_all_cyw43(&cyw43_state.cyw43_ll, CYW43439_SCO_POOL_DEFAULT);
    CYW43_THREAD_EXIT
    pl_log("BT: cyw43 SCO apply_all (pool+HCI hooks) result=%d (%s)\r\n", (int)r,
           r == CYW43439_SCO_FIX_OK              ? "OK"
           : r == CYW43439_SCO_FIX_ERR_SIGNATURE ? "ERR_SIGNATURE"
           : r == CYW43439_SCO_FIX_ERR_SLOT_BUSY ? "ERR_SLOT_BUSY"
           : r == CYW43439_SCO_FIX_ERR_VERIFY    ? "ERR_VERIFY"
                                                 : "?");
#endif
}
