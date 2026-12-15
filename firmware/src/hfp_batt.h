// HFP Audio Gateway service-level connection (audio is hfp_audio.c's), mainly
// to read the headphones' battery level (bead pico-link-6cd0.7). Custom board (no CYW43) only; on the
// Pimoroni board every entry point is a no-op and hfp_batt.c is not compiled.
#ifndef PL_HFP_BATT_H
#define PL_HFP_BATT_H

#include <stdbool.h>
#include <stdint.h>

#include "board.h"

#if !PL_BOARD_HAS_VOICE
static inline void pl_hfp_batt_init(void) {}
static inline void pl_hfp_batt_on_a2dp_connected(const uint8_t *addr) { (void)addr; }
static inline void pl_hfp_batt_on_a2dp_released(void) {}
#else
// After sdp_init() and before HCI power-on (registers RFCOMM + SDP record).
void pl_hfp_batt_init(void);
// A2DP signaling is up to `addr`: open the SLC (unless already up) and
// re-push the current level.
void pl_hfp_batt_on_a2dp_connected(const uint8_t *addr);
// A2DP signaling released: drop the SLC and push "unknown".
void pl_hfp_batt_on_a2dp_released(void);
// ACL handle of the established SLC, or HCI_CON_HANDLE_INVALID (0xffff).
// For hfp_audio.c.
uint16_t pl_hfp_batt_slc_handle(void);
#ifdef PL_DEBUG_REMOTE
void pl_hfp_batt_debug_line(void);
#endif
#ifdef PL_HFP_BATT_TAP
void pl_hfp_batt_tap(const char *msg);
#endif
// The connected headset turned out to have no HFP service (SDP).
bool pl_hfp_batt_headset_lacks_hfp(void);
#endif

#endif
