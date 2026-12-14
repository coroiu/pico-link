// Decides when a wedged Bluetooth media path warrants a reboot (bead
// pico-link-pvsy). Pure, so it is host-tested (tests/test_bt_wedge_logic.c).
//
// The wedge: a stream is live with packets queued, no send grant arrives, and
// the host stack cannot send (the HCI packet buffer stays reserved, or the
// controller never returns ACL credits). HCI commands are stuck too, so
// gap_disconnect cannot clear it. An out-of-range link looks similar only
// until the link supervision timeout drops it, so the threshold sits well
// beyond that timeout.
#pragma once

#include <stdbool.h>
#include <stdint.h>

#define PL_BT_WEDGE_MIN_MS 30000u
// Added to the supervision timeout in effect.
#define PL_BT_WEDGE_MARGIN_MS 10000u
// Used when the peer disabled supervision (timeout 0).
#define PL_BT_WEDGE_NO_SUPERVISION_MS 60000u
// A longer hole between samples means "continuously" was not observed.
#define PL_BT_WEDGE_MAX_SAMPLE_GAP_US 1000000u

typedef struct {
    bool streaming;      // media state is STREAMING
    bool inquiring;      // a GAP inquiry is running (ESP32 boards stream under it)
    uint32_t tx_queued;  // sealed packets waiting for a grant
    bool acl_present;    // an ACL connection exists, incl. one being torn down
    bool buf_reserved;   // hci_is_packet_buffer_reserved()
    bool acl_can_send;   // hci_can_send_acl_packet_now()
    uint32_t grants;     // cumulative send grants
    uint16_t supervision_slots; // link supervision timeout, 0.625 ms units
} pl_bt_wedge_input_t;

typedef struct {
    bool timing;
    uint64_t since_us;
    uint64_t last_sample_us;
    uint32_t grants;
} pl_bt_wedge_state_t;

static inline uint32_t pl_bt_supervision_ms(uint16_t slots) {
    return (uint32_t)slots * 5u / 8u;
}

static inline uint32_t pl_bt_wedge_threshold_ms(uint16_t supervision_slots) {
    if (supervision_slots == 0) {
        return PL_BT_WEDGE_NO_SUPERVISION_MS;
    }
    uint32_t ms = pl_bt_supervision_ms(supervision_slots) + PL_BT_WEDGE_MARGIN_MS;
    return ms > PL_BT_WEDGE_MIN_MS ? ms : PL_BT_WEDGE_MIN_MS;
}

// How long the blocked condition has held as of the last sample.
static inline uint32_t pl_bt_wedge_blocked_ms(const pl_bt_wedge_state_t *st) {
    return st->timing ? (uint32_t)((st->last_sample_us - st->since_us) / 1000u) : 0u;
}

// Feed one sample. True once the path has been blocked, with no grant, for
// the whole threshold.
static inline bool pl_bt_wedge_step(pl_bt_wedge_state_t *st, uint64_t now_us, const pl_bt_wedge_input_t *in) {
    bool blocked = in->streaming && !in->inquiring && in->tx_queued > 0 && in->acl_present &&
                   (in->buf_reserved || !in->acl_can_send);
    if (!blocked) {
        st->timing = false;
        return false;
    }
    if (!st->timing || in->grants != st->grants || now_us - st->last_sample_us > PL_BT_WEDGE_MAX_SAMPLE_GAP_US) {
        st->timing = true;
        st->since_us = now_us;
        st->grants = in->grants;
    }
    st->last_sample_us = now_us;
    return pl_bt_wedge_blocked_ms(st) >= pl_bt_wedge_threshold_ms(in->supervision_slots);
}
