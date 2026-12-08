// Bead pico-link-2tc2.5: pure media-payload capacity arithmetic, header only so
// a host test can include the real code.
#ifndef PL_A2DP_PAYLOAD_H
#define PL_A2DP_PAYLOAD_H

#include <stdint.h>

// Bytes of encoded audio one media payload can carry: the negotiated payload
// size minus the codec's reserved header, capped at the codec row's
// max_payload_bytes (0 == no cap).
static inline uint32_t pl_a2dp_usable_payload(int max_media_payload_size, uint8_t header_bytes, uint16_t max_payload_bytes) {
    uint32_t usable =
        max_media_payload_size > (int)header_bytes ? (uint32_t)(max_media_payload_size - (int)header_bytes) : 0u;
    if (max_payload_bytes != 0 && usable > max_payload_bytes) {
        usable = max_payload_bytes;
    }
    return usable;
}

#endif
