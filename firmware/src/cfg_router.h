// Pico Link firmware -- bead pico-link-l838.8: the transport-neutral iface-6
// request router's API. Shells (usb_config_itf.c today, ble_control.c in
// l838.3) translate their wire into these calls; see cfg_router.c.
//
//   pl_cfg_route()        one request in, one result out. IRQ-safe.
//   pl_cfg_out_complete() the OUT payload has fully arrived in out_buf.
//   pl_cfg_out_abort()    the OUT transfer died before completing.
//   pl_cfg_transport_reset() bus reset / link drop: drop that transport's state.
//
// OUT flow: route() returns PL_CFG_ST_OK with out_buf != NULL and
// len == wLength; the mailbox is CLAIMED for `transport` from that moment (the
// atomic test-and-set that replaces the old "check pending at SETUP, set it at
// ACK"). The shell fills out_buf (zero-copy: TinyUSB receives straight into
// it; BLE reassembles fragments into it), then calls out_complete(), which
// hands it to the superloop. If the transfer fails, out_abort().
#ifndef PICO_LINK_CFG_ROUTER_H
#define PICO_LINK_CFG_ROUTER_H

#include <stdint.h>

#include "cfg_router_logic.h"
#include "usb_config_itf.h"

// Smallest reply buffer that holds every IN reply in full (the largest is the
// library snapshot). A smaller one truncates, it never overruns.
#define PL_CFG_REPLY_BUF_LEN PL_CONFIG_LIBRARY_BUF_LEN

typedef enum {
    PL_CFG_ST_OK = 0,
    PL_CFG_ST_STALL = 1, // what USB stalls on (bad request/args/disallowed)
    PL_CFG_ST_BUSY = 2,  // OUT claim lost: mailbox held; USB stalls, BLE retries
    PL_CFG_ST_USB_ONLY = 3, // refused on this transport by policy (BLE only; USB stalls)
    PL_CFG_ST_REFUSED = 4,  // refused for now by device state (BLE op 27 guard); retry later
} pl_cfg_status_t;

typedef struct {
    pl_cfg_status_t status;
    uint8_t *out_buf; // OUT with a data stage: where the payload goes (else NULL)
    uint16_t len;     // IN: reply bytes in reply_buf; OUT: expected payload length
} pl_cfg_result_t;

// `wLength` is the host's requested/offered length. For IN, `reply_buf` of
// `reply_cap` bytes receives the reply (callers keep it alive until sent).
pl_cfg_result_t pl_cfg_route(
    pl_cfg_transport_t transport, uint8_t request, pl_cfg_dir_t dir, uint16_t wValue, uint16_t wLength,
    uint8_t *reply_buf, uint16_t reply_cap
);
// Returns OK, or USB_ONLY when the completed request is refused on this transport
// (a HOST_OP whose op byte is USB-only over BLE): the mailbox claim is dropped.
pl_cfg_status_t pl_cfg_out_complete(pl_cfg_transport_t transport, uint8_t request, uint16_t len);
void pl_cfg_out_abort(pl_cfg_transport_t transport);
// True while `transport` still owns the OUT mailbox claim (bead l838.11, I2).
bool pl_cfg_out_owned(pl_cfg_transport_t transport);
// The transport accepted another OUT fragment: restart the claim's timeout clock
// so a slow link can fill a large OUT (bead pico-link-br0j.1). False if the claim
// is no longer this transport's.
bool pl_cfg_out_refresh(pl_cfg_transport_t transport);
void pl_cfg_transport_reset(pl_cfg_transport_t transport);

// Zero all router state (USB: configd_init).
void pl_cfg_router_init(void);

#endif // PICO_LINK_CFG_ROUTER_H
