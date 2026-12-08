// Pico Link firmware -- bead pico-link-24wp.19: "Pico Link Now Playing", a
// zero-endpoint TinyUSB vendor class driver on ITF_NUM_NOWPLAYING (iface 7).
// Design of record: .planning/design/2026-12-06-now-playing-protocol.md and
// ADR 2026-12-06-now-playing-own-usb-interface. It copies iface 6's
// (usb_config_itf.h) conventions and shares NONE of its state: own bRequest
// namespace, own ring, own 3 s helper lease (in core, via pl_ui_np_touch),
// own reply buffer. Nothing here stamps or reads iface 6's 2 s EQ-preview
// lease.
//
// FLOW CONTROL (bead pico-link-24wp.28): with the ring full, an OUT request is
// not refused; its data stage is left unarmed (EP0 NAKs) until a slot frees.
// The host needs no change.
//
// WIRE (CLASS request, recipient INTERFACE, wIndex == ITF_NUM_NOWPLAYING; NOT
// VENDOR -- TinyUSB routes VENDOR-type requests to tud_vendor_control_xfer_cb,
// never to a class driver, same as iface 6):
//   0x01 NP_GET_STATUS  IN,  wValue 0,         reply = last published snapshot
//   0x02 NP_PUT         OUT, wValue 0,         wLength 4..512
//   0x03 NP_ART_CHUNK   OUT, wValue = index,   wLength 1..2048
// Core owns every format; C copies bytes and does integer SETUP checks only.
//
// CONTEXT (answers bead pico-link-6o2 for this module): tud_task() runs in the
// 0xC0 user-IRQ worker (usb_pump.c), so npd_control_xfer_cb, npd_reset and the
// tud_umount/suspend hooks all run in IRQ context. They NEVER call Rust and
// never touch PSRAM. Payloads land (via tud_control_xfer) in SRAM slots of
// ONE ordered ring; pl_np_itf_poll(), called once per superloop from main.c
// (thread context, core 0, same context as pl_ui_tick), drains the ring in
// arrival order and is the only caller of pl_ui_np_*. Ordering matters: an
// ART_END put must not overtake the chunks that preceded it, which is why puts
// and chunks share one ring instead of two.
//
// ART BUFFERS: two PSRAM regions (PL_PSRAM_ART0/ART1, 230,400 B each) owned by
// C. One is DISPLAYED (core reads it through the view from
// pl_ui_np_art_committed), the other is the receive buffer, written only by
// pl_ui_np_art_chunk from the poll. After core returns ART_COMMITTED the poll
// swaps the roles and calls pl_ui_np_art_committed with the new displayed
// pointer; core drops its previous view inside that put call, so the old
// displayed buffer is free to become the next receive buffer.
//
// PIXEL FORMATS (art_format, row-major, no padding; core says which one a
// committed image is via PlNpAction.format):
//   1 RGB565  one u16 per pixel, stored LITTLE-ENDIAN in memory, i.e. exactly
//             the CPU-native form of core's framebuffer
//             (FrameBuffer565::as_raw_u16). On the wire low byte first.
//   2 RGB888  bytes R, G, B per pixel.
//
// NO PSRAM: pl_psram_ok() false means no art capability. core's wanted size
// stays None (status art 0x0, flags bit1 clear): poll tells core the board is not
// art-capable (pl_ui_np_set_art_capable), and core only requests a size when it is.
#ifndef PICO_LINK_USB_NP_ITF_H
#define PICO_LINK_USB_NP_ITF_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "device/usbd_pvt.h"

struct PlUi;

#define PL_NP_REQ_GET_STATUS 0x01
#define PL_NP_REQ_PUT        0x02
#define PL_NP_REQ_ART_CHUNK  0x03

#define PL_NP_PUT_MIN_LEN    4
#define PL_NP_PUT_MAX_LEN    512
#define PL_NP_ART_CHUNK_LEN  2048
#define PL_NP_STATUS_LEN     60
#define PL_NP_RING_SLOTS     4

// Class driver for ITF_NUM_NOWPLAYING, for usbd_app_driver_get_cb (usb_reset.c).
usbd_class_driver_t const *pl_npd_driver(void);

// Superloop, once per iteration, BEFORE anything else handles iface-7 data.
// Order inside: configure (once), link-lost, pl_ui_np_take_action, ring drain,
// status publish.
void pl_np_itf_poll(struct PlUi *ui);

// Superloop pacing sleep (bead pico-link-24wp.28): sleeps until deadline_us,
// draining art chunks meanwhile so the ring is not limited to one drain per
// frame. Same thread context as pl_np_itf_poll().
void pl_np_itf_idle_wait(struct PlUi *ui, uint64_t deadline_us);

// USB context only (usb_pump.c's worker, pl_usb_mutex held, after tud_task()):
// arms, or after 300 ms STALLs, a data stage held because the ring was full.
void pl_np_itf_usb_service(void);

// True while an art receive is open; usb_pump.c then services EP0 without
// waiting for the 1 ms tick. Any context.
bool pl_np_itf_rx_open(void);

// Persisted/changed NOW PLAYING settings byte (NowPlayingSettings::to_wire).
// Safe from any context; the poll applies it via pl_ui_np_configure.
void pl_np_itf_note_settings(uint8_t packed);

// True if PSRAM art buffers exist (poll reports it to core once at boot).
bool pl_np_itf_art_capable(void);

// There is deliberately NO "displayed art" accessor here. The renderer reads the
// image only through core's own view (pl_ui_np_art_committed -> PlUi::np_art_view),
// which is dropped the moment core drops its ready art (track change, clear,
// ART_NONE, size change). A C-side accessor could outlive that (the 24wp.19
// review's stale-pointer hole), so it was removed rather than patched.

#endif // PICO_LINK_USB_NP_ITF_H
