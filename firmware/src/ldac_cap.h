// Bead pico-link-6r79.4: pure LDAC bitrate-cap -> ladder-rung mapping, header
// only so a host test can include the real code. Rungs follow libldac's EQMID
// table: 0=990, 1=660, 2=492, 3=396, 4=330 kbps (see codec_ldac.c).
#ifndef PL_LDAC_CAP_H
#define PL_LDAC_CAP_H

#include <stdint.h>

// Lowest-numbered (highest-bitrate) rung whose bitrate is <= max_kbps.
// max_kbps == 0 means unlimited -> rung 0. Caps below 330 return rung 4
// (the ladder's floor logic handles anything lower).
static inline int32_t pl_ldac_min_rung_for_cap(uint32_t max_kbps) {
    if (max_kbps == 0 || max_kbps >= 990) return 0;
    if (max_kbps >= 660) return 1;
    if (max_kbps >= 492) return 2;
    if (max_kbps >= 396) return 3;
    return 4;
}

#endif
