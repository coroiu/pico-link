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

typedef enum {
    PL_UAC1 = 1,
    PL_UAC2 = 2,
} pl_uac_mode_t;

// Bead pico-link-53wk.1: hard-wired to PL_UAC2 (the boot-time selection is
// pico-link-53wk.2). Call once before tusb_init().
void pl_usb_uac_mode_init(pl_uac_mode_t mode);

// The class this boot enumerates as. PL_UAC2 until pl_usb_uac_mode_init().
pl_uac_mode_t pl_usb_uac_mode(void);

static inline bool pl_usb_is_uac1(void) {
    return pl_usb_uac_mode() == PL_UAC1;
}

// Bytes of the speaker / microphone audio function (IAD through the last
// class-specific endpoint descriptor) in the active class's configuration
// descriptor. The mic length is 0 without PL_USB_MIC. These back TinyUSB's
// CFG_TUD_AUDIO_FUNC_1/2_DESC_LEN, read by audio_device.c at enumeration.
uint16_t pl_usb_uac_speaker_desc_len(void);
uint16_t pl_usb_uac_mic_desc_len(void);

#endif // PICO_LINK_USB_CLASS_H
