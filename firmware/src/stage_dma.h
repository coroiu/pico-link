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

// Wait (bounded) until the prefetch channel is idle; no-op without a channel. Flash
// writes run with XIP/QMI in direct mode and PSRAM shares that QMI, so an in-flight
// PSRAM-reading DMA must not overlap them. The _and_invalidate form also drops core's
// prefetched row: it is the one called from flash_lockout's single choke point (every
// flash writer goes through flash_safe_execute). Thread context only (the Rust engine is
// not reentrant; flash writes run from the superloop, the same context as compose, so no
// compose is mid-row). A stale tag would be harmless only if art cannot change meanwhile;
// invalidating makes that moot.
void pl_stage_dma_quiesce(void);
void pl_stage_dma_quiesce_and_invalidate(void);

#ifdef PL_XFADE
// Routes the prefetch of PSRAM rows through the XIP streaming FIFO (see
// stage_dma.c). Sticky; the cover transition blit sets and clears it.
void pl_stage_dma_set_stream(bool on);
#endif

// Debug: "STAGEDMA 0|1|?" (text after "STAGEDMA "), run-time A/B switch and hit/miss counters.
bool pl_stage_dma_command(const char *arg);

#endif
