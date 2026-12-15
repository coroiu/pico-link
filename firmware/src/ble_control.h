// Pico Link firmware -- bead pico-link-l838.3: BLE control transport. A GATT
// service that tunnels the iface-6 request protocol through the transport-neutral
// router (cfg_router.h) with its own claim (PL_CFG_XPORT_BLE). Design:
// .planning/design/2026-12-15-ble-control.md. Built only with -DPL_BLE_CONTROL=ON
// on CYW43 boards; everything here runs in BTstack's context (the async_context
// background IRQ), never thread context, and never calls Rust.
//
// Security is split: this bead rejects every request unless the link is encrypted
// AND bonded (or the temporary PL_BLE_DEV_OPEN flag); the pairing policy (60 s
// "Allow a phone" window, 4 phones, forget) is bead l838.4.
#ifndef PICO_LINK_BLE_CONTROL_H
#define PICO_LINK_BLE_CONTROL_H

#include <stdbool.h>
#include <stdint.h>

// Call once from pl_bt_init, after pl_persist_init and before HCI power-on.
void pl_ble_control_init(void);

// True while a phone is connected.
bool pl_ble_control_connected(void);

#endif // PICO_LINK_BLE_CONTROL_H
