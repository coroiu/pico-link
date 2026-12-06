// Pico Link firmware -- bead pico-link-24wp.19: "Pico Link Now Playing", a
// zero-endpoint TinyUSB vendor class driver on ITF_NUM_NOWPLAYING (iface 7).
// Design of record: .planning/design/2026-12-06-now-playing-protocol.md and
// ADR 2026-12-06-now-playing-own-usb-interface. It copies iface 6's
// (usb_config_itf.h) conventions and shares NONE of its state: own bRequest
// namespace, own ring, own 3 s helper lease (in core, via pl_ui_np_touch),
// own reply buffer. Nothing here stamps or reads iface 6's 2 s EQ-preview
// lease.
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
// ART BUFFERS: two PSRAM regions (PL_PSRAM_ART0/ART1, 153,600 B each) owned by
// C. One is DISPLAYED (core reads it through the view from
// pl_ui_np_art_committed), the other is the receive buffer, written only by
// pl_ui_np_art_chunk from the poll. After core returns ART_COMMITTED the poll
// swaps the roles and calls pl_ui_np_art_committed with the new displayed
// pointer; core drops its previous view inside that put call, so the old
// displayed buffer is free to become the next receive buffer.
//
// PIXEL FORMAT: RGB565, one u16 per pixel, row-major, stored LITTLE-ENDIAN in
// memory, i.e. exactly the CPU-native in-memory form of core's framebuffer
// (FrameBuffer565::as_raw_u16, which st7789.c byte-swaps on the way out) and
// what core reads (`&[u16]` over the displayed buffer). On the wire that is
// low byte first, which is np_send.py's and the helper's default.
//
// NO PSRAM: pl_psram_ok() false means no art capability. core's wanted size
// stays None (status art 0x0, flags bit1 clear) because the only route to a
// wanted size is pl_np_itf_set_art_wanted(), which refuses without PSRAM.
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
#define PL_NP_STATUS_LEN     58
#define PL_NP_RING_SLOTS     4

// Class driver for ITF_NUM_NOWPLAYING, for usbd_app_driver_get_cb (usb_reset.c).
usbd_class_driver_t const *pl_npd_driver(void);

// Superloop, once per iteration, BEFORE anything else handles iface-7 data.
// Order inside: configure (once), link-lost, pl_ui_np_take_action, ring drain,
// status publish.
void pl_np_itf_poll(struct PlUi *ui);

// Persisted/changed NOW PLAYING settings byte (NowPlayingSettings::to_wire).
// Safe from any context; the poll applies it via pl_ui_np_configure.
void pl_np_itf_note_settings(uint8_t packed);

// Renderer API (bead pico-link-24wp.24). Thread context (superloop) only.
// Returns false (and leaves core's wanted size alone) if PSRAM is unusable or
// w*h*2 exceeds a buffer; w == 0 || h == 0 turns art off and is always allowed.
bool pl_np_itf_set_art_wanted(struct PlUi *ui, uint16_t w, uint16_t h);

// True if PSRAM art buffers exist.
bool pl_np_itf_art_capable(void);

// The displayed art buffer, or NULL if none is displayed. Valid until the next
// commit changes commit_seq or core drops the art (track change/abort); the
// renderer should re-check commit_seq/NULL per frame. Rust renderers should
// prefer PlUi::np_art_view() (already tied to core's ready state).
const uint8_t *pl_np_itf_displayed_art(size_t *len_bytes, uint16_t *xfer_id, uint32_t *commit_seq);

#endif // PICO_LINK_USB_NP_ITF_H
