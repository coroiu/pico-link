// Pico Link firmware -- which USB audio class the device enumerates as
// (bead pico-link-53wk, design .planning/design/2026-12-15-uac-runtime-switch.md
// sec 3.3). One image carries both a UAC2 and a UAC1 descriptor set; the class
// is a byte chosen once, before tusb_init(), and read-only afterwards. This is
// the only place class-dependent code branches; never branch on the board.
//
// Declarations only (no TinyUSB, no descriptor macros): tusb_config.h includes
// this for the runtime audio function lengths.
#ifndef PICO_LINK_USB_CLASS_H
#define PICO_LINK_USB_CLASS_H

#include <stdbool.h>
#include <stdint.h>

// Bead pico-link-f1rf.16.3 (H2): the two axes are separate. The class (UAC1 or UAC2)
// is pl_uac_mode_t; the 96 kHz setting is a boolean next to it (pl_usb_hires_offered()).
// With it on, BOTH classes advertise 48000 and 96000 (UAC2: clock RANGE with two
// subranges and a 388 B endpoint; UAC1: Type I format with two discrete rates, the
// endpoint sampling-frequency control and a 388 B endpoint) and the host picks.
// There is no class value 3.
typedef enum {
    PL_UAC1 = 1,
    PL_UAC2 = 2,
} pl_uac_mode_t;

#ifndef PL_HIRES_USB
#define PL_HIRES_USB 0
#endif

// Call once before tusb_init(). main() passes pl_persist_usb_class_boot()'s
// answers (bead pico-link-53wk.2): the class and whether 96 kHz is offered this
// boot. `hires` is ignored (false) in an image without PL_HIRES_USB. Read-only
// afterwards.
void pl_usb_uac_mode_init(pl_uac_mode_t mode, bool hires);

// The class a VIRGIN settings store starts on (CMake PL_USB_UAC_DEFAULT:
// UAC2 until the D8 gate passes). Existing installs are pinned to UAC2.
#ifndef PL_USB_UAC_DEFAULT
#define PL_USB_UAC_DEFAULT 2
#endif

// The class this boot enumerates as. PL_UAC2 until pl_usb_uac_mode_init().
pl_uac_mode_t pl_usb_uac_mode(void);

static inline bool pl_usb_is_uac1(void) {
    return pl_usb_uac_mode() == PL_UAC1;
}

// The class (1 = UAC1, 2 = UAC2) this boot enumerates as: what GET_INFO calls
// usb_class_active. Never 3.
uint8_t pl_usb_class_id(void);

// True when this boot's descriptors actually offer 96 kHz to the host (either
// class). The only runtime source of "96 kHz this boot" (read by boot_health,
// GET_INFO, codec_ldac.c and the rate answers in usb_audio.c).
bool pl_usb_hires_offered(void);
// The rate a stream starts at: always 48000. With 96 kHz offered the host moves
// it to 96000 itself (usb_audio.c latches into the ring-rate switch); main() sets
// the boot PCM ring rate from this (pl_pcm_set_rate_hz).
uint32_t pl_usb_uac_rate_hz(void);

// Bytes of the speaker / microphone audio function (IAD through the last
// class-specific endpoint descriptor) in the active class's configuration
// descriptor. The mic length is 0 without PL_USB_MIC. These back TinyUSB's
// CFG_TUD_AUDIO_FUNC_1/2_DESC_LEN, read by audio_device.c at enumeration.
uint16_t pl_usb_uac_speaker_desc_len(void);
uint16_t pl_usb_uac_mic_desc_len(void);

// --- Trial / commit / revert (bead pico-link-53wk.2, usb_class_logic.h) ---

// main(), after pl_usb_uac_mode_init(): remember whether this boot is an
// uncommitted trial (the host must confirm it), so the fail timer runs.
void pl_usb_class_trial_begin(bool trial_boot);

// IRQ-safe latch: the host's audio driver sent a class request on the speaker
// function (FU, clock or UAC1 endpoint request). Idempotent.
void pl_usb_class_note_audio_request(void);

// IRQ-safe latch: a GET_INFO reply carried the one-shot trial result
// (last_result != 0), so the superloop clears it (pl_uc_ack_result). Idempotent.
void pl_usb_class_note_result_read(void);

// Superloop, every iteration, any build: turns the latch into a persisted
// commit, runs the 15 s fail timer (reboots to count a failed attempt), and
// sequences "switch written, then reboot ~300 ms later".
void pl_usb_class_service(uint32_t now_ms);

// Ask for class `cls` (1 = UAC1, 2 = UAC2; anything else, 3 included, is a no-op)
// as a trial: stages the PL:S:12 write, then reboots once it is on flash. False if
// nothing to do or invalid. Thread context. R3's op 27 and a restored backup come
// through here too.
bool pl_usb_class_request_switch(uint8_t cls);

// Bead pico-link-f1rf.16.8 (op 32): the same for the 96 kHz toggle, as a trial of
// the (class, 96 kHz) pair composed onto any pending candidate. Always false in an
// image without PL_HIRES_USB.
bool pl_usb_class_request_hires(bool on);

// Debug/status snapshot. `trial_boot` = this boot still owes a commit.
typedef struct {
    uint8_t active, committed, trial, trial_attempts, last_result, last_trial;
    uint8_t hires; // GET_INFO usb_hires byte (PL_UC_HIRES_*)
    bool trial_boot;
} pl_usb_class_status_t;
void pl_usb_class_status(pl_usb_class_status_t *out);

#endif // PICO_LINK_USB_CLASS_H
