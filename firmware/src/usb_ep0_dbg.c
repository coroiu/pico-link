// Pico Link firmware -- bead pico-link-yw8j.5. See usb_ep0_dbg.h.
#include "usb_ep0_dbg.h"

#ifdef PL_NP_E0_TIMING

#include <stdbool.h>
#include <stdio.h>

#include "hardware/irq.h"
#include "hardware/structs/usb.h"
#include "pico/time.h"

#include "usb_pump.h" // pl_log

#ifndef PICO_SHARED_IRQ_HANDLER_HIGHEST_ORDER_PRIORITY
#define PICO_SHARED_IRQ_HANDLER_HIGHEST_ORDER_PRIORITY 0xff
#endif

#define PL_EP0_DBG_N 96u

typedef struct {
    uint32_t t_us;
    uint32_t out_ctrl; // usb_dpram->ep_buf_ctrl[0].out AFTER the DCD ran
    uint32_t in_ctrl;  // usb_dpram->ep_buf_ctrl[0].in
    uint16_t ints;     // usb_hw->ints as seen by this (second) handler
    uint16_t tag;      // PL_EP0_DBG_TAG_*
} pl_ep0_ev_t;

static pl_ep0_ev_t s_ev[PL_EP0_DBG_N];
static volatile uint32_t s_n;      // total events ever recorded
static volatile bool s_frozen;     // stop recording after a dump

static void __not_in_flash_func(pl_ep0_dbg_push)(uint32_t tag, uint32_t ints) {
    if (s_frozen) {
        return;
    }
    uint32_t i = s_n++;
    if (i >= PL_EP0_DBG_N) {
        return; // keep the FIRST N events: the interesting end is the start
    }
    pl_ep0_ev_t *e = &s_ev[i];
    e->t_us = time_us_32();
    e->out_ctrl = usb_dpram->ep_buf_ctrl[0].out;
    e->in_ctrl = usb_dpram->ep_buf_ctrl[0].in;
    e->ints = (uint16_t)ints;
    e->tag = (uint16_t)tag;
}

static void __not_in_flash_func(pl_ep0_dbg_irq)(void) {
    pl_ep0_dbg_push(PL_EP0_DBG_TAG_IRQ, usb_hw->ints);
}

void pl_ep0_dbg_init(void) {
    // Order priority below the DCD's, so this runs AFTER dcd_rp2040_irq().
    irq_add_shared_handler(USBCTRL_IRQ, pl_ep0_dbg_irq, 0x40);
}

void pl_ep0_dbg_mark(uint32_t tag) {
    pl_ep0_dbg_push(tag, 0);
}

void pl_ep0_dbg_reset(void) {
    s_frozen = true;
    s_n = 0;
    s_frozen = false;
}

void pl_ep0_dbg_dump(const char *why) {
    s_frozen = true;
    uint32_t n = s_n;
    uint32_t shown = n > PL_EP0_DBG_N ? PL_EP0_DBG_N : n;
    // Bead pico-link-yw8j.5: EP0's ep->endpoint_control is NULL in the DCD, so
    // the stock double-buffer test in _hw_endpoint_xfer_sync() reads address 0.
    // Print what that read actually returns (bit 30 = EP_CTRL_DOUBLE_BUFFERED).
    pl_log("ep0dbg: %s n=%lu shown=%lu sie_status=%08lx sie_ctrl=%08lx buf_status=%08lx inte=%08lx "
           "stall_arm=%08lx abort=%08lx abort_done=%08lx out=%08lx in=%08lx\r\n",
           why ? why : "?", (unsigned long)n, (unsigned long)shown, (unsigned long)usb_hw->sie_status,
           (unsigned long)usb_hw->sie_ctrl, (unsigned long)usb_hw->buf_status, (unsigned long)usb_hw->inte,
           (unsigned long)usb_hw->ep_stall_arm, (unsigned long)usb_hw->abort, (unsigned long)usb_hw->abort_done,
           (unsigned long)usb_dpram->ep_buf_ctrl[0].out, (unsigned long)usb_dpram->ep_buf_ctrl[0].in);
    uint32_t t0 = shown ? s_ev[0].t_us : 0;
    // Four events per line: the console ring drops long bursts.
    for (uint32_t i = 0; i < shown; i += 4u) {
        char line[200];
        uint32_t o = 0;
        for (uint32_t j = i; j < i + 4u && j < shown; j++) {
            const pl_ep0_ev_t *e = &s_ev[j];
            int w = snprintf(line + o, sizeof line - o, " %lu:t%u,%lu,%04lx,%02x", (unsigned long)j,
                             (unsigned)e->tag, (unsigned long)(e->t_us - t0), (unsigned long)(e->out_ctrl & 0xffffu),
                             (unsigned)e->ints);
            if (w <= 0 || (uint32_t)w >= sizeof line - o) {
                break;
            }
            o += (uint32_t)w;
        }
        pl_log("ep0dbg:%s\r\n", line);
    }
}

#endif // PL_NP_E0_TIMING
