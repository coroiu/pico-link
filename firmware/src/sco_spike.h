// SCO-over-HCI loopback spike (bead pico-link-1q4u.4, design
// .planning/design/2026-12-07-hd-voice.md spike S1). Throwaway, compiled only
// with -DPL_SCO_SPIKE=ON (custom board + PL_DEBUG_REMOTE).
#ifndef PL_SCO_SPIKE_H
#define PL_SCO_SPIKE_H

#include <stdint.h>

// Run-loop setup. Call once, after hfp_ag_init() and before HCI power-on.
void pl_sco_spike_init(void);

// HFP AG meta events (audio connection established/released), from
// hfp_batt.c's packet handler. BTstack context.
void pl_sco_spike_hfp_event(const uint8_t *packet, uint16_t size);

// Console command after "SCO ": "START", "START CVSD" or "STOP". Thread
// context; only stages the request. Returns false if not recognised.
bool pl_sco_spike_command(const char *arg);

#endif
