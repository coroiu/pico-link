// Pico Link firmware -- bead pico-link-l60: this project's own driverless-
// reset (picotool BOOTSEL) TinyUSB class driver. See usb_reset.h for why
// this file exists instead of pico-sdk's reset_interface.c.
//
// PROVENANCE: ported near-verbatim from pico-sdk's
// src/rp2_common/pico_stdio_usb/reset_interface.c (BSD-3-Clause, Copyright
// 2021 Raspberry Pi (Trading) Ltd) -- see usb_reset.h's module doc for
// exactly what changed (the #if gates removed, no activity LED, two pl_log
// telemetry lines added).

#include "tusb.h"

#include "pico/stdio_usb/reset_interface.h"
#include "device/usbd_pvt.h"

#include "esp_updater.h"
#include "reboot.h"
#include "usb_config_itf.h"
#include "usb_descriptors.h"
#include "usb_np_itf.h"
#include "usb_pump.h"

static uint8_t itf_num;

static void resetd_init(void) {
}

static void resetd_reset(uint8_t __unused rhport) {
    itf_num = 0;
}

static uint16_t resetd_open(uint8_t __unused rhport, tusb_desc_interface_t const *itf_desc, uint16_t max_len) {
    TU_VERIFY(TUSB_CLASS_VENDOR_SPECIFIC == itf_desc->bInterfaceClass &&
              RESET_INTERFACE_SUBCLASS == itf_desc->bInterfaceSubClass &&
              RESET_INTERFACE_PROTOCOL == itf_desc->bInterfaceProtocol, 0);

    uint16_t const drv_len = sizeof(tusb_desc_interface_t);
    TU_VERIFY(max_len >= drv_len, 0);

    itf_num = itf_desc->bInterfaceNumber;

    // Bead pico-link-l60 telemetry: proves the driver bound to an
    // interface at all, before picotool ever sends a control request --
    // its absence on the one verification flash means M3/M4 (descriptor /
    // driver dispatch), not the compiled-out-branch bug this file fixes.
    pl_log_locked("usb-reset: itf bound itf=%u\r\n", (unsigned)itf_num);

    return drv_len;
}

// Support for parameterized reset via vendor interface control request.
// Unlike upstream pico-sdk's reset_interface.c, both the BOOTSEL and
// FLASH-boot branches below are UNCONDITIONAL -- see usb_reset.h for why
// gating them on PICO_STDIO_USB_RESET_INTERFACE_SUPPORT_* silently compiled
// them out in this project's build.
static bool resetd_control_xfer_cb(uint8_t rhport, uint8_t stage, tusb_control_request_t const * request) {
    // Bead pico-link-l60 telemetry: logged for EVERY setup-stage control
    // transfer on this interface (not just the ones we recognize), so a
    // hardware run can tell "picotool never asked" (M2) apart from
    // "picotool asked and our handler was wrong" (M1) even if the request
    // doesn't match RESET_REQUEST_BOOTSEL/RESET_REQUEST_FLASH.
    if (stage == CONTROL_STAGE_SETUP) {
        pl_log_locked(
            "usb-reset: ctrl bmReq=0x%02x bReq=0x%02x wValue=0x%04x wIndex=%u\r\n",
            (unsigned)request->bmRequestType,
            (unsigned)request->bRequest,
            (unsigned)request->wValue,
            (unsigned)request->wIndex
        );
    }

    // nothing to do with DATA & ACK stage
    if (stage != CONTROL_STAGE_SETUP) return true;

    if (request->wIndex == itf_num) {
        if (request->bRequest == RESET_REQUEST_BOOTSEL) {
            // ACK now (without it the host times out with EIO); the superloop
            // drops the links and resets at least 100 ms later (reboot.c), so
            // the status packet gets out.
            tud_control_status(rhport, request);
            pl_reboot_request_bootsel(request->wValue & 0x7f);
            return true;
        }

        if (request->bRequest == RESET_REQUEST_FLASH) {
            tud_control_status(rhport, request);
            pl_reboot_request(PL_REBOOT_TO_FLASH);
            return true;
        }
    }
    return false;
}

static bool resetd_xfer_cb(uint8_t __unused rhport, uint8_t __unused ep_addr, xfer_result_t __unused result, uint32_t __unused xferred_bytes) {
    return true;
}

static usbd_class_driver_t const _resetd_driver =
{
#if CFG_TUSB_DEBUG >= 2
    .name = "RESET",
#endif
    .init             = resetd_init,
    .reset            = resetd_reset,
    .open             = resetd_open,
    .control_xfer_cb  = resetd_control_xfer_cb,
    .xfer_cb          = resetd_xfer_cb,
    .sof              = NULL
};

// Bead pico-link-dag6.1: the hidden USB personality's two audio-less
// placeholder interfaces (usb_descriptors.h section 5). Without a driver that
// claims them SET_CONFIGURATION asserts (usbd.c TU_ASSERT(drv_id < ...)). No
// endpoints, no control requests: open() claims only the placeholder
// subclass/protocol and consumes just the interface descriptor.
static void placeholderd_init(void) {
}

static void placeholderd_reset(uint8_t __unused rhport) {
}

static uint16_t placeholderd_open(uint8_t __unused rhport, tusb_desc_interface_t const *itf_desc, uint16_t max_len) {
    TU_VERIFY(TUSB_CLASS_VENDOR_SPECIFIC == itf_desc->bInterfaceClass &&
              PL_PLACEHOLDER_INTERFACE_SUBCLASS == itf_desc->bInterfaceSubClass &&
              PL_PLACEHOLDER_INTERFACE_PROTOCOL == itf_desc->bInterfaceProtocol, 0);
    TU_VERIFY(max_len >= sizeof(tusb_desc_interface_t), 0);
    return sizeof(tusb_desc_interface_t);
}

static bool placeholderd_control_xfer_cb(uint8_t __unused rhport, uint8_t __unused stage, tusb_control_request_t const * __unused request) {
    return false; // nothing is addressed to a placeholder: STALL
}

static bool placeholderd_xfer_cb(uint8_t __unused rhport, uint8_t __unused ep_addr, xfer_result_t __unused result, uint32_t __unused xferred_bytes) {
    return true;
}

static usbd_class_driver_t const _placeholderd_driver =
{
#if CFG_TUSB_DEBUG >= 2
    .name = "PLACEHOLDER",
#endif
    .init             = placeholderd_init,
    .reset            = placeholderd_reset,
    .open             = placeholderd_open,
    .control_xfer_cb  = placeholderd_control_xfer_cb,
    .xfer_cb          = placeholderd_xfer_cb,
    .sof              = NULL
};

// Implement callback to add our custom drivers. This is the strong
// usbd_app_driver_get_cb symbol -- pico-sdk's reset_interface.c must NOT
// also define it (see CMakeLists.txt:
// PICO_STDIO_USB_ENABLE_RESET_VIA_VENDOR_INTERFACE=0 compiles that whole
// translation unit down to nothing, freeing the symbol for this file).
//
// Bead pico-link-ryw.12.5: also returns pl_configd_driver()
// (usb_config_itf.c), the "Pico Link Config" preset-import interface --
// per its design comment, "usbd_app_driver_get_cb returns [resetd,
// configd]". Order matters no more than array order ever does here: both
// drivers dispatch purely on wIndex/itf_num, not on table position.
usbd_class_driver_t const *usbd_app_driver_get_cb(uint8_t *driver_count) {
    // TinyUSB wants a CONTIGUOUS array of usbd_class_driver_t (see
    // usbd.c: `_app_driver = usbd_app_driver_get_cb(...)`, then indexed as
    // `_app_driver[drvid]`), not an array of pointers -- so this copies
    // both driver tables into one static array rather than returning
    // pointers to them.
    static usbd_class_driver_t drivers[5];
    drivers[0] = _resetd_driver;
    drivers[1] = *pl_configd_driver();
    drivers[2] = *pl_npd_driver(); // bead pico-link-24wp.19, iface 7
    // Bead pico-link-zj1c.14: ESP32 updater mode's interface. Only its own
    // configuration descriptor carries a matching interface, so it never binds
    // in normal firmware.
    drivers[3] = *pl_esp_upd_driver();
    drivers[4] = _placeholderd_driver; // bead pico-link-dag6.1, hidden personality
    *driver_count = 5;
    return drivers;
}
