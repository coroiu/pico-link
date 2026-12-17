// Pico Link firmware -- bead pico-link-l838.3: BLE control transport. A GATT
// service that tunnels the iface-6 request protocol through the transport-neutral
// router (cfg_router.h) with its own claim (PL_CFG_XPORT_BLE). Design:
// .planning/design/2026-12-15-ble-control.md. Built only with -DPL_BLE_CONTROL=ON
// on CYW43 boards; everything here runs in BTstack's context (the async_context
// background IRQ), never thread context, and never calls Rust.
//
// Security (bead l838.22.17, design 2026-12-17-phone-pairing-approval-gate.md): pairing
// is Just Works and BTstack completes it on its own; whether a bonded phone may command
// the dongle is a separate persisted flag, BTstack's le_device_db authorized byte for its
// bond. An encrypted bonded but unapproved link may only read hello, subscribe, and send
// the BLE-local APPROVAL frame (status / request / cancel); every other frame is answered
// NOT_APPROVED before the router. A request starts a 30 s hold answered by a press on the
// dongle (or Allow on a screen board); a 60 s pre-approval window (host op 28) approves a
// pairing or request with no press. At most 4 approved phones plus one unapproved bond (a fifth approval replaces the least recently used phone)
// (6 table entries); unbonded, silent and unapproved-idle links are dropped.
#ifndef PICO_LINK_BLE_CONTROL_H
#define PICO_LINK_BLE_CONTROL_H

#include <stdbool.h>
#include <stdint.h>

// Call once from pl_bt_init, after pl_persist_init and before HCI power-on.
void pl_ble_control_init(void);

// True when the controller supports LE (bead pico-link-l838.6.1). Always true on a
// CYW43 board; on an ESP32 board false until HCI is working, and false for good on a
// BR/EDR-only controller image. Any context.
bool pl_ble_control_le_ok(void);

// True while a phone is connected.
bool pl_ble_control_connected(void);

#ifdef PL_DEBUG_REMOTE
// Bead pico-link-br0j.1, debug-remote only. BLEPRM: pin the connection-parameter
// request to these values (1.25 ms / 1.25 ms / events / 10 ms units); 0 0 0 0 clears
// the pin and returns to the adaptive policy. Applied within ~250 ms.
void pl_ble_control_debug_params(uint16_t itv_min, uint16_t itv_max, uint16_t latency, uint16_t timeout);
// BLESTAT: log link params, target, request/update counters and round-trip p50/p95.
void pl_ble_control_debug_stat(void);
// BLEBONDS: log each LE bond slot (index + 2-byte IRK prefix). BLEFORGET <idx|all> in
// debug_remote.c uses pl_ble_control_request_forget.
void pl_ble_control_debug_bonds(void);
#endif

// --- phones (bead pico-link-l838.4), thread-context API -----------------------------
// BTstack owns the bonds and the window; these only leave requests for it (applied
// within ~250 ms) and read the published snapshot.

#define PL_BLE_PHONES_MAX 4

typedef struct {
    uint8_t slot;
    uint8_t flags; // bit0 connected (approved bonds only are listed)
    uint8_t id_tail[2];
} pl_ble_phone_t;

typedef struct {
    bool window_open;
    // Generation (1..255) of the phone request waiting for a human on the dongle;
    // 0 = none pending (bead pico-link-l838.22.3).
    uint8_t confirm_gen;
    uint8_t count;
    pl_ble_phone_t phones[PL_BLE_PHONES_MAX];
} pl_ble_phones_t;

// Open the 60 s pre-approval window (host op 28 only; no button action). Refused (logged) only while the stack is down or Phone control is off; four approved phones no longer refuse it (the approval then replaces the phone used longest ago).
void pl_ble_control_request_allow(void);
// Answer the pending approval request shown for generation `gen`: accept approves the
// phone, otherwise the request ends and the bond stays unapproved (the phone may ask
// again). Stale generations are ignored. Applied
// within ~250 ms.
void pl_ble_control_request_confirm(uint8_t gen, bool accept);
// Bead pico-link-l838.22.4: turn phone control On or Off (thread context; applied
// within ~250 ms). Off declines a pending request, closes the window, stops
// advertising and drops the phone link once the BLE reply has been notified (or
// after 1 s). Bonds are kept; On restores every phone. Safe to call with the value
// already in force.
void pl_ble_control_set_enabled(bool on);
// The setting as last requested (so a GET_INFO read right after a change is not stale).
bool pl_ble_control_enabled(void);
// True while a phone request waits for a human on the dongle (the published snapshot).
bool pl_ble_control_confirm_pending(void);
// Forget a phone by slot; 0xFF = every phone. Disconnects it if connected.
void pl_ble_control_request_forget(uint8_t slot);
// Copy the latest snapshot; returns its generation (changes whenever the snapshot
// does; 0 = nothing published yet).
uint32_t pl_ble_control_phones(pl_ble_phones_t *out);

#endif // PICO_LINK_BLE_CONTROL_H
