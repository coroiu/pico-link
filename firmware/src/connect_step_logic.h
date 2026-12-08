// Which connect step a local attempt is at. Pure, so it is host-tested
// (tests/test_connect_step_logic.c). The step only moves forward within one
// page; a new page starts again at CONNECTING.
#pragma once

#include <stdbool.h>
#include <stdint.h>

// Raw wire values of ui-ffi's PlConnectStep enum (see ui-ffi/src/lib.rs). Not
// emitted by cbindgen into pico_link_ui.h because the FFI field is a plain
// u32 (see PlConnectStepChangedPayload there).
#define PL_CONNECT_STEP_CONNECTING 0u
#define PL_CONNECT_STEP_PAIRING 1u
#define PL_CONNECT_STEP_SETTING_UP_AUDIO 2u
#define PL_CONNECT_STEP_NEGOTIATING_CODEC 3u
// A's teardown during a break-before-make device switch.
#define PL_CONNECT_STEP_DISCONNECTING 4u

// Moves `*step` to `next` if that is forward. True if it moved, i.e. the new
// step is worth reporting.
static inline bool pl_connect_step_advance(uint32_t *step, uint32_t next) {
    if (next <= *step) {
        return false;
    }
    *step = next;
    return true;
}
