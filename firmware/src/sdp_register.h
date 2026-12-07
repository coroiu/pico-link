// The one way to register an SDP record: sdp_register_service() fails only by
// return value, which went unnoticed for months (pico-link-86r3). Include
// after the other headers; bare calls are then a compile error.
#ifndef PL_SDP_REGISTER_H
#define PL_SDP_REGISTER_H

#include <stddef.h>
#include <stdint.h>

#include "btstack.h"
#include "usb_pump.h" // pl_log

static inline void pl_sdp_register(const char *name, const uint8_t *record, size_t buf_size) {
    unsigned len = (unsigned)de_get_len(record);
    if (len > buf_size) {
        // The create function has already written past the buffer.
        pl_log("sdp: FAILED %s record is %u bytes, buffer %u\r\n", name, len, (unsigned)buf_size);
        return;
    }
    uint8_t status = sdp_register_service(record);
    pl_log(
        "sdp: %s %s status=0x%02x len=%u/%u\r\n", status == ERROR_CODE_SUCCESS ? "registered" : "FAILED", name, status,
        len, (unsigned)buf_size
    );
}

#pragma GCC poison sdp_register_service

#endif
