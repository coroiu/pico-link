// Pico Link firmware -- bead pico-link-dag6.4: the Bluetooth/voice facts the USB hide
// policy reads. A separate unit because bt.h/a2dp.h (BTstack) and tusb.h
// cannot be included together.
#ifndef PICO_LINK_USB_PRESENCE_ENV_H
#define PICO_LINK_USB_PRESENCE_ENV_H

#include <stdbool.h>

bool pl_usb_presence_env_link_connected(void); // headphones' A2DP link CONNECTED
bool pl_usb_presence_env_voice_active(void);   // HFP voice mode
bool pl_usb_presence_env_a2dp_idle(void);      // no A2DP session: the PCM consumer is idle
void pl_usb_presence_env_flush_pcm(void);      // pl_pcm_reset(), only when the consumer is idle

#endif
