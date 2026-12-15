// Pico Link firmware -- bead pico-link-ryw.12.5: "Pico Link Config" vendor
// class driver -- see usb_config_itf.h for the module doc, wire protocol
// and IRQ-discipline contract.
//
// Bead pico-link-l838.8: this file is now ONLY the TinyUSB class-driver
// shell. The request switch, the mailbox, the published buffers, the lease
// and the superloop pollers live in the transport-neutral cfg_router.c, which
// the BLE shell also calls. This shell maps a SETUP to pl_cfg_route() and the
// result to tud_control_xfer / tud_control_status / stall.
//
// PROVENANCE: the class-driver skeleton (itf_num tracking,
// usbd_class_driver_t table, open/reset/xfer_cb shape) follows
// usb_reset.c's own pattern in this tree, which is itself ported from
// pico-sdk's reset_interface.c (BSD-3-Clause) -- see usb_reset.c's own
// provenance note. The control-transfer state machine
// (SETUP/DATA/ACK-stage handling via tud_control_xfer) follows the shape
// common to every TinyUSB class driver's control_xfer_cb (e.g.
// audiod_control_xfer_cb, hidd_control_xfer_cb in
// $PICO_SDK_PATH/lib/tinyusb/src/class -- MIT), not copied from any one
// of them.

#include "usb_config_itf.h"

#include <stdbool.h>
#include <stddef.h>

#include "tusb.h"

#include "cfg_router.h"
#include "usb_descriptors.h"
#include "usb_pump.h"

static uint8_t itf_num;

// Shared IN-reply staging buffer. EP0 serialises control transfers, so there
// is never a second SETUP in flight reusing it before tud_control_xfer has
// consumed the first (design section 5: ONE static reply buffer sized for the
// largest reply).
static uint8_t s_reply_buf[PL_CFG_REPLY_BUF_LEN];

static void configd_init(void) {
    pl_cfg_router_init();
}

static void configd_reset(uint8_t __unused rhport) {
    itf_num = 0;
    pl_cfg_transport_reset(PL_CFG_XPORT_USB);
}

static uint16_t configd_open(uint8_t __unused rhport, tusb_desc_interface_t const *itf_desc, uint16_t max_len) {
    TU_VERIFY(TUSB_CLASS_VENDOR_SPECIFIC == itf_desc->bInterfaceClass &&
              PL_CONFIG_INTERFACE_SUBCLASS == itf_desc->bInterfaceSubClass &&
              PL_CONFIG_INTERFACE_PROTOCOL == itf_desc->bInterfaceProtocol, 0);

    uint16_t const drv_len = sizeof(tusb_desc_interface_t);
    TU_VERIFY(max_len >= drv_len, 0);

    itf_num = itf_desc->bInterfaceNumber;
    pl_log_locked("usb-config: itf bound itf=%u\r\n", (unsigned)itf_num);

    return drv_len;
}

// IRQ context (tud_task runs in the 0xC0 user-IRQ worker in this project --
// see usb_config_itf.h's module doc). Never calls into Rust.
static bool configd_control_xfer_cb(uint8_t rhport, uint8_t stage, tusb_control_request_t const *request) {
    if (request->wIndex != itf_num) {
        return false;
    }
    // pico-sdk 2.1.1's TinyUSB usbd.c routes every type==VENDOR control
    // request straight to tud_vendor_control_xfer_cb (never to a class
    // driver's control_xfer_cb), so a real VENDOR request can never reach
    // this callback and would always stall. type==CLASS + recipient
    // INTERFACE IS routed here by wIndex -- the same convention usb_reset.c's
    // resetd already relies on for its BOOTSEL request. Accept CLASS, not
    // VENDOR.
    if (request->bmRequestType_bit.type != TUSB_REQ_TYPE_CLASS ||
        request->bmRequestType_bit.recipient != TUSB_REQ_RCPT_INTERFACE) {
        return false;
    }

    if (stage == CONTROL_STAGE_SETUP) {
        pl_cfg_dir_t dir = (request->bmRequestType_bit.direction == TUSB_DIR_IN) ? PL_CFG_DIR_IN : PL_CFG_DIR_OUT;
        pl_cfg_result_t r = pl_cfg_route(
            PL_CFG_XPORT_USB, request->bRequest, dir, request->wValue, request->wLength, s_reply_buf,
            sizeof(s_reply_buf)
        );
        if (r.status != PL_CFG_ST_OK) {
            return false; // STALL and BUSY both stall on USB
        }
        if (dir == PL_CFG_DIR_IN) {
            return tud_control_xfer(rhport, request, s_reply_buf, r.len);
        }
        if (r.out_buf == NULL) {
            return tud_control_status(rhport, request); // no data stage
        }
        if (!tud_control_xfer(rhport, request, r.out_buf, r.len)) {
            pl_cfg_out_abort(PL_CFG_XPORT_USB); // release the claim just taken
            return false;
        }
        return true;
    }

    if (stage == CONTROL_STAGE_ACK) {
        // DATA-stage completion: TinyUSB has already copied wLength bytes into
        // the mailbox. Hand it to the superloop.
        if (request->bRequest == PL_CFG_REQ_IMPORT_PRESET || request->bRequest == PL_CFG_REQ_HOST_OP) {
            (void)pl_cfg_out_complete(PL_CFG_XPORT_USB, request->bRequest, request->wLength);
        }
        return true;
    }

    // DATA stage: nothing to do (TinyUSB itself moves the bytes).
    return true;
}

static bool configd_xfer_cb(uint8_t __unused rhport, uint8_t __unused ep_addr, xfer_result_t __unused result, uint32_t __unused xferred_bytes) {
    return true;
}

static usbd_class_driver_t const _configd_driver = {
#if CFG_TUSB_DEBUG >= 2
    .name = "PL-CONFIG",
#endif
    .init             = configd_init,
    .reset            = configd_reset,
    .open             = configd_open,
    .control_xfer_cb  = configd_control_xfer_cb,
    .xfer_cb          = configd_xfer_cb,
    .sof              = NULL
};

usbd_class_driver_t const *pl_configd_driver(void) {
    return &_configd_driver;
}
