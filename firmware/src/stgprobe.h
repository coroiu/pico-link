// Bead pico-link-u4vc.2: in-situ PSRAM staging probe (debug only). Compiled ONLY
// with -DPL_STAGING_PROBE=ON (needs PL_DEBUG_REMOTE=ON); absent from normal builds.
// Rust side: core/src/stageprobe.rs (cycle-accurate DWT brackets around the real
// keys_to_art666 row staging, plus experiment modes). This file: DWT enable, the
// SRAM ldm8 copy, the prefetch DMA channel, the console command and the report.
#ifndef PL_STGPROBE_H
#define PL_STGPROBE_H

#include <stdbool.h>

// "STGPROBE <0-6>[v] | ROT | ROTV | OFF" (the text after "STGPROBE "). Returns true if
// recognised. Safe from debug_remote's poll (thread context, core 0).
bool pl_stgprobe_command(const char *arg);

// Drops whatever the accumulators hold from before this frame (call before render).
void pl_stgprobe_frame_begin(void);

// Reports (and in ROT mode advances) after the frame's compose. Prints at most one
// "stg:" block per art-swap frame, plus one per 2 s of non-swap Cover repaints.
void pl_stgprobe_frame_end(void);

#endif
