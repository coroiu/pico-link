// Bead pico-link-u4vc.3: DMA prefetch of the next art row for core's staging
// copies (core/src/render/stage_dma.rs holds the design and the correctness rules).
//
// OWNERSHIP: this module owns one DMA channel, claimed once at boot by
// pl_stage_dma_init() with dma_claim_unused_channel(false) and never released
// (except right away if core refuses the hooks). Core sees only two function
// pointers. FAILURE MODE: no free channel, or core built without the
// capability (PL_CORE1_COMPOSE, PL_STAGING_PROBE) -> nothing is installed and
// core stages with its plain copy, byte-identical output, just slower.
#ifndef PL_STAGE_DMA_H
#define PL_STAGE_DMA_H

#include <stdbool.h>

// Call once, after the panel's 666 capability is known (the prefetch serves only
// the Rgb888 666 compose path; other boards skip it) and after the other DMA
// users have claimed their channels, so this best-effort claim never takes a
// channel one of them needs. Returns true if the prefetch is live.
bool pl_stage_dma_init(void);

// Debug: "STAGEDMA 0|1|?" (text after "STAGEDMA "), run-time A/B switch and hit/miss counters.
bool pl_stage_dma_command(const char *arg);

#endif
