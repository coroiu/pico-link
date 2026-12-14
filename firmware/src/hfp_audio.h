// HFP AG audio: the (e)SCO link to the headset (HD voice step 6, design
// .planning/design/2026-12-07-hd-voice.md). Custom board only; the SLC itself
// is owned by hfp_batt.c.
//
// Every function here and every callback runs in BTstack run-loop context.
// The caller must suspend A2DP before open() and resume it after OFF.
#ifndef PL_HFP_AUDIO_H
#define PL_HFP_AUDIO_H

#include <stdbool.h>
#include <stdint.h>

typedef enum {
    PL_HFP_AUDIO_OFF,
    PL_HFP_AUDIO_OPENING,
    PL_HFP_AUDIO_ON,
    PL_HFP_AUDIO_CLOSING,
} pl_hfp_audio_state_t;

// Values match BTstack's HFP_CODEC_*.
typedef enum {
    PL_HFP_AUDIO_CODEC_NONE = 0,
    PL_HFP_AUDIO_CODEC_CVSD = 1, // payload: 16-bit LE linear PCM, 8 kHz mono
    PL_HFP_AUDIO_CODEC_MSBC = 2, // payload: transparent mSBC stream (H2), 16 kHz mono
} pl_hfp_audio_codec_t;

typedef enum {
    PL_HFP_AUDIO_REASON_NONE,
    PL_HFP_AUDIO_REASON_CLOSED,    // close() completed
    PL_HFP_AUDIO_REASON_FAILED,    // headset or controller refused
    PL_HFP_AUDIO_REASON_TIMEOUT,
    PL_HFP_AUDIO_REASON_REMOTE,    // headset released the audio link
    PL_HFP_AUDIO_REASON_LINK_LOST, // HFP service level connection went away
} pl_hfp_audio_reason_t;

// Any member may be NULL.
typedef struct {
    // `codec` is valid in ON, `reason` in OFF.
    void (*state)(pl_hfp_audio_state_t state, pl_hfp_audio_codec_t codec, pl_hfp_audio_reason_t reason);
    // One received SCO payload. `packet_status` is the HCI Packet_Status_Flag
    // (0 good, 1 possibly bad, 2 nothing received, 3 partly lost).
    void (*rx)(const uint8_t *payload, uint16_t len, uint8_t packet_status);
    // Fill exactly `len` bytes to send. This is the SCO-clock tick for TX.
    void (*tx)(uint8_t *payload, uint16_t len);
} pl_hfp_audio_client_t;

typedef struct {
    uint32_t rx_packets, tx_packets, tx_errors, rx_wrong_handle;
} pl_hfp_audio_stats_t;

// Before HCI power-on; called by pl_hfp_batt_init().
void pl_hfp_audio_init(void);
// `client` must have static lifetime. Returns the previous one.
const pl_hfp_audio_client_t *pl_hfp_audio_set_client(const pl_hfp_audio_client_t *client);
// An HFP service level connection is up, so open() can be tried.
bool pl_hfp_audio_available(void);
// False (nothing happens, no callback) if there is no SLC. Otherwise the
// outcome arrives through `state`. `allow_wideband` false forces CVSD.
// Do not assume mSBC: use the codec reported with ON.
bool pl_hfp_audio_open(bool allow_wideband);
void pl_hfp_audio_close(void);
pl_hfp_audio_state_t pl_hfp_audio_state(void);
// Counters since the link last came up.
pl_hfp_audio_stats_t pl_hfp_audio_stats(void);

// --- plumbing for hfp_batt.c and bt.c ---
// HFP AG meta events: audio established/released, AT messages.
void pl_hfp_audio_hfp_event(const uint8_t *packet, uint16_t size);
void pl_hfp_audio_on_slc_down(void);
// Any HFP AG connection (SLC up or not) to `addr`.
bool pl_hfp_audio_has_hfp_link(uint8_t *addr);

#endif
