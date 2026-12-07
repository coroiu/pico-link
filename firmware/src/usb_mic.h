// USB glue for the microphone function (bead pico-link-1q4u.5): hooks called
// by usb_audio.c (TinyUSB's audio callbacks are shared by both functions) and
// usb_pump.c. The application-facing API is in usb_audio.h.
#ifndef PICO_LINK_USB_MIC_H
#define PICO_LINK_USB_MIC_H

#include <stdbool.h>
#include <stdint.h>

#include "tusb.h"

// Bus (re)configured: the mic is closed until the host opens it again.
void pl_usb_mic_bus_reset(void);
// 1 ms pump tick.
void pl_usb_mic_tick(void);

// Bead pico-link-1q4u.11: called from pl_usb_sof_isr_sample() in TRUE USB ISR
// context, once per SOF, with the raw AVAIL bit of EP 0x86 IN read at that
// instant. Same instrument (and the same reading convention) as the ISO-OUT
// sof_* counters in usb_pump.c, in the other direction: a frame where no new
// packet was loaded AND the buffer was not armed is a frame WE lost.
void pl_usb_mic_sof_isr(bool ep_in_armed);

// usb_pump.c reports its own fast-path skip count through the mic's stats
// block, since that is the path the mic's re-arm depends on.
void pl_usb_mic_note_fast_skip(void);

#if PL_USB_MIC
bool pl_usb_mic_get_req(uint8_t rhport, tusb_control_request_t const *p_request);
bool pl_usb_mic_set_req(uint8_t rhport, tusb_control_request_t const *p_request, uint8_t const *buf);
void pl_usb_mic_set_alt(uint8_t alt);
#endif

#endif // PICO_LINK_USB_MIC_H
