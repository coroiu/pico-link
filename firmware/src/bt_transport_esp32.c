// ESP32 HCI-UART transport: stub. The real implementation is pico-link-6r79.2.
// Until then PL_DIAG_SKIP_BT stays forced for this board, so this is never called.
#include "bt_transport.h"

#include "usb_pump.h"

void pl_bt_transport_early(void) {}

bool pl_bt_transport_init(void) {
    pl_log("ESP32 HCI transport not implemented\r\n");
    return false;
}
