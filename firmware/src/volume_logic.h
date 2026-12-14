// The volume knob's arithmetic, host-testable (tests/test_volume_logic.c).
// Canonical volume is 0..127; the display shows percent. Stepping in percent
// moves the displayed number by exactly that much, since 0..127 is finer than
// percent. Same arithmetic as core's VolumeState::percent/stepped_level.
#ifndef PICO_LINK_VOLUME_LOGIC_H
#define PICO_LINK_VOLUME_LOGIC_H

#include <stdint.h>

static inline int pl_volume_level_to_percent(uint8_t level) {
    return (level * 100 + 63) / 127;
}

static inline uint8_t pl_volume_step_level(uint8_t level, int delta_percent) {
    int percent = pl_volume_level_to_percent(level) + delta_percent;
    if (percent < 0) percent = 0;
    if (percent > 100) percent = 100;
    return (uint8_t)((percent * 127 + 50) / 100);
}

#endif // PICO_LINK_VOLUME_LOGIC_H
