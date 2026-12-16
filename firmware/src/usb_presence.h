// Pico Link firmware -- bead pico-link-dag6.1: USB personality (presented /
// hidden). See usb_presence_logic.h and
// .planning/design/2026-12-16-usb-audio-hide-when-disconnected.md.
//
// Hidden = no audio function: two vendor placeholder interfaces at 0/1 (so
// 2..7 keep their numbers), mic dropped, its own bcdDevice and MS OS 2.0 set.
// Independent of the USB audio class (UAC2 Standard, UAC1 Compatible, ...).
#ifndef PICO_LINK_USB_PRESENCE_H
#define PICO_LINK_USB_PRESENCE_H

#include <stdbool.h>

// True while the hidden personality is the one the descriptor callbacks serve.
// Changes only while the device is detached from the bus.
bool pl_usb_presence_hidden(void);

// True from a request until the new personality is attached.
bool pl_usb_presence_swapping(void);

// Ask for a personality. Thread context only (never an IRQ). The swap runs
// from pl_usb_presence_service(). Returns false if it is already that
// personality, a swap is under way, or the ESP updater owns the bus.
bool pl_usb_presence_request(bool hidden);

// Superloop service: starts a requested swap and attaches after the settle.
void pl_usb_presence_service(void);

// Completed swaps since boot (debug status).
unsigned pl_usb_presence_swap_count(void);

#endif // PICO_LINK_USB_PRESENCE_H
