// Pico Link firmware -- bead pico-link-yw8j.5. TEMPORARY debug instrument for
// the EP0 OUT data stage (sdk-patch 08 / PL_USB_EP0_OUT_DIRECT).
//
// Compiled only when PL_NP_E0_TIMING is defined. It adds a SECOND shared
// handler on USBCTRL_IRQ at a LOWER order priority than the DCD's
// (PICO_SHARED_IRQ_HANDLER_HIGHEST_ORDER_PRIORITY), so it runs AFTER
// dcd_rp2040_irq() has handled buf_status and (for a multi-packet transfer)
// re-armed the next EP0 OUT buffer. Each run appends the post-DCD EP0 buffer
// control registers to an SRAM ring, which the np driver dumps to the console
// when an art transfer aborts. No USB traffic, no PSRAM, no flash.
#ifndef PL_USB_EP0_DBG_H
#define PL_USB_EP0_DBG_H

#include <stdint.h>

#ifdef PL_NP_E0_TIMING

// Tags for pl_ep0_dbg_mark(); the ring stores them in place of the IRQ count.
#define PL_EP0_DBG_TAG_IRQ 0u      // written by the shared IRQ handler
#define PL_EP0_DBG_TAG_SETUP 1u    // np SETUP stage for ART_CHUNK, thread side
#define PL_EP0_DBG_TAG_ARM 2u      // direct arm returned, thread side
#define PL_EP0_DBG_TAG_DATA 3u     // np CONTROL_STAGE_DATA for ART_CHUNK
#define PL_EP0_DBG_TAG_ACK 4u      // np CONTROL_STAGE_ACK for ART_CHUNK

void pl_ep0_dbg_init(void);
void pl_ep0_dbg_mark(uint32_t tag);
// Dumps the ring (oldest first) and stops recording until pl_ep0_dbg_reset().
void pl_ep0_dbg_dump(const char *why);
void pl_ep0_dbg_reset(void);

#else
#define pl_ep0_dbg_init() ((void)0)
#define pl_ep0_dbg_mark(tag) ((void)0)
#define pl_ep0_dbg_dump(why) ((void)0)
#define pl_ep0_dbg_reset() ((void)0)
#endif

#endif // PL_USB_EP0_DBG_H
