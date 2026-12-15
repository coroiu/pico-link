// Pico Link firmware -- bead pico-link-l838.8: the iface-6 ("Pico Link
// Config") protocol constants that the transport-neutral router and its
// host tests need, split out of usb_config_itf.h so they can be included
// without TinyUSB. usb_config_itf.h includes this; the values and their
// meaning are unchanged (see usb_config_itf.h's module doc for the wire
// protocol).
#ifndef PICO_LINK_CFG_PROTO_H
#define PICO_LINK_CFG_PROTO_H

// bRequest values, interface recipient, wIndex == ITF_NUM_CONFIG.
#define PL_CFG_REQ_IMPORT_PRESET  0x01
#define PL_CFG_REQ_GET_STATUS     0x02
#define PL_CFG_REQ_GET_TELEMETRY  0x03
#define PL_CFG_REQ_GET_INFO       0x04
#define PL_CFG_REQ_GET_LIBRARY    0x05
#define PL_CFG_REQ_HOST_OP        0x06
#define PL_CFG_REQ_GET_OP_STATUS  0x07
#define PL_CFG_REQ_GET_RADIO      0x08
// Bead pico-link-vu67.7: GET_BACKUP, IN, wValue = byte offset into the published
// backup image (.planning/design/2026-12-06-backup-wire-protocol.md).
#define PL_CFG_REQ_GET_BACKUP     0x09
// Bead pico-link-zj1c.14 (ESP-2): ENTER_ESP_UPDATER, OUT, wLength 0, wValue must
// be PL_ESP_UPD_ENTER_WVALUE (esp_updater_logic.h). Reboots the dongle into the
// ESP32 updater personality (esp_updater.h); the device re-enumerates with a
// single vendor interface. Stalls on a bad wValue, and on boards/builds where
// PL_ESP_UPDATER_ENTRY_ALLOWED is 0 (a release Pimoroni build). Handled in C:
// there is no state for core to own.
#define PL_CFG_REQ_ENTER_ESP_UPDATER 0x0A

// Only page implemented today; matches
// `pico_link_core::app::telemetry::TELEMETRY_PAGE_HOME`.
#define PL_TELEMETRY_PAGE_HOME 0

// Shared OUT mailbox capacity for IMPORT_PRESET (0x01) and HOST_OP (0x06)
// -- design section 5: "HOST_OP <= 1024B (the existing mailbox,
// PL_CONFIG_IMPORT_BUF_LEN) ... IMPORT_PRESET and HOST_OP share the one 1KB
// mailbox and its pending flag." Named PL_CONFIG_MAILBOX_LEN, not
// PL_CONFIG_IMPORT_BUF_LEN, to reflect that sharing; also reported to hosts
// via GET_INFO's `mailbox_len` (info_ver 2).
#define PL_CONFIG_MAILBOX_LEN 1024

#endif // PICO_LINK_CFG_PROTO_H
