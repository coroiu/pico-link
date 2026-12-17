// Pico Link btstack_config.h -- grown for M4 S1 (A2DP source, SBC) from its
// M2 scope of bringing the radio up through pico-sdk's own HCI transport
// (pico_btstack_hci_transport_cyw43, the ready-made piece the C-first pivot
// exists to use -- see
// .planning/decisions/2026-08-27-c-first-pico-sdk-owns-main.md). M2 sized
// this file for inquiry plus a single logged connect intent; M4 needs a real
// signalling (AVDTP) channel, a media (AVDTP) channel, AVRCP, and SDP --
// see .planning/design/2026-08-29-a2dp-source-pipeline.md sec 9, which
// names MAX_NR_L2CAP_CHANNELS/MAX_NR_L2CAP_SERVICES as "definitely too
// small" at their old value of 1.
//
// Retyped from reading (never copying) BTstack's own
// example/embedded/btstack_config.h shape and a2dp_source_demo.c, and per
// the bead's explicit instruction, USBPods' btstack_config.h (read from a
// scratch clone outside this repo tree -- copying it would inherit GPL-3
// across the link boundary). The values below are our own choice for our
// own scope, not a transcription. Per design sec 9: BTstack #errors loudly
// by name for anything missing, so most of these were found by letting the
// build fail and reading the error -- EXCEPT the ACL buffer counts
// (MAX_NR_CONTROLLER_ACL_BUFFERS / HCI_HOST_ACL_PACKET_NUM), which throttle
// SILENTLY (media-send backlog / pkt_fail, not a compile error) and were
// raised from M2's inquiry-only floor of 3 on that basis, not measurement
// yet -- sec 12.5 leaves the exact right number as an open hardware
// question for a future tuning pass.
#ifndef BTSTACK_CONFIG_H
#define BTSTACK_CONFIG_H

#define ENABLE_CLASSIC
#define ENABLE_LOG_ERROR
// -DPL_BTSTACK_QUIET=1 silences log_info only. Off globally by default;
// CMakeLists.txt sets it for hfp_ag.c alone on the custom board, whose
// log_info floods the CDC log ring (pico-link-1q4u.12).
#if !defined(PL_BTSTACK_QUIET) || !PL_BTSTACK_QUIET
#define ENABLE_LOG_INFO
#endif
// hci_dump_embedded_stdout.c (linked unconditionally by pico_btstack_base)
// hard-errors at compile time without this.
#define ENABLE_PRINTF_HEXDUMP

// pico-sdk's cyw43 HCI transport + async_context run loop combination
// needs these two -- millisecond timers (no embedded tick source here) and
// btstack_assert mapped onto pico-sdk's own assert().
#define HAVE_EMBEDDED_TIME_MS
#define HAVE_ASSERT

#define HCI_ACL_PAYLOAD_SIZE (1691 + 4)
#define HCI_OUTGOING_PRE_BUFFER_SIZE 4
// Required by pico_btstack_hci_transport_cyw43 (btstack_hci_transport_cyw43.c).
#define HCI_ACL_CHUNK_SIZE_ALIGNMENT 4

// One ACL connection at a time (still true for M4: one paired sink). L2CAP
// channels now need to cover AVDTP signalling + AVDTP media + AVRCP (target
// and controller) concurrently on that one connection, plus SDP queries
// made against the sink while pairing -- design sec 9. L2CAP services
// (registered PSMs) cover AVDTP, AVRCP, and SDP itself.
#define MAX_NR_HCI_CONNECTIONS 1
#define MAX_NR_L2CAP_CHANNELS 6
#define MAX_NR_L2CAP_SERVICES 4
#define MAX_NR_BTSTACK_LINK_KEY_DB_MEMORY_ENTRIES 1
#define MAX_NR_WHITELIST_ENTRIES 1
#define MAX_NR_SM_LOOKUP_ENTRIES 1

// pico_btstack_classic links btstack_link_key_db_tlv.c unconditionally
// (flash-backed link key storage), which hard-errors at compile time
// without this. Bead pico-link-cz0.6 (M5 persistence) raised this from 1 to
// 8: the TLV store's own per-record shape (design point 1) makes extra link
// key slots free (no format migration either way), and it matches this
// bead's device record store's own future slot count (design point 2 -- 8
// per-device records, though only slot 0 is used by this bead's MVP
// slice).
#define NVM_NUM_LINK_KEYS 8

// --- M4 additions: AVDTP/A2DP/AVRCP/SDP (design sec 9) ---
//
// One stream endpoint per codec_table.c row (S1: SBC only, so 1 -- table
// grows, this must grow with it per design sec 4.1), one AVDTP connection
// (the single paired sink), one A2DP-source-side connection tracked
// implicitly through it, and AVRCP target + controller connections for the
// same sink (registered per a2dp_source_demo.c's SDP/service shape -- see
// a2dp.c's module doc for why AVRCP is plumbed even though S1 doesn't act
// on transport controls yet).
// pico-link-cz0.5.5 (LDAC L2): raised from 1 -- codec_table.c still has
// only the SBC row, but MAX_NR_AVDTP_STREAM_ENDPOINTS bounds how many rows
// a2dp.c's endpoint-registration loop (pl_a2dp_init) can ever create, and
// this bead's whole point is switching that loop over to explicit
// negotiation ahead of L3 adding the LDAC row. Bump it now, not when L3
// lands, so this bead can be built and reasoned about against its real
// target shape.
#define MAX_NR_AVDTP_STREAM_ENDPOINTS 4
#define MAX_NR_AVDTP_CONNECTIONS 1
// pico-link-4v2.3 (T3), root-caused on hardware: raised from 1 -- one
// `avrcp_connect()` to a SINGLE peer allocates TWO avrcp_connection_t
// objects from this ONE shared pool (avrcp.c's avrcp_connection_storage,
// sized by this macro) -- one for AVRCP_CONTROLLER, one for AVRCP_TARGET
// (avrcp.c:1213-1220, both roles are plumbed per a2dp.h's module doc).
// With the pool at capacity 1, avrcp_connect() ALWAYS returned
// BTSTACK_MEMORY_ALLOC_FAILED (0x56) on this hardware -- measured directly,
// not inferred -- which explains both this bead's own AVRCP volume path
// and the pre-existing pico-link-wnk (HID media keys silently not working
// on Andreas's headphones): AVRCP never connected in either direction. 2
// is exactly enough for one peer using both roles; still bounded (no
// dynamic growth), still O(1) memory.
#define MAX_NR_AVRCP_CONNECTIONS 2

// SDP: four service records at boot (A2DP Source, AVRCP Target, AVRCP
// Controller, Device ID; the custom board adds HFP AG below), plus enough query buffer space
// for one on-demand SDP client query issued against the sink we're
// connecting to (a2dp_source_establish_stream drives this internally to
// discover the sink's AVDTP PSM).
#define ENABLE_SDP
#define SDP_CLIENT_MAX_ATTRIBUTE_VALUE_SIZE 512
// One per pl_sdp_register() call (sdp_register.h). Without HAVE_MALLOC an
// undefined pool is size 0 and every registration fails (pico-link-86r3).
// Adding a record means raising this.
#define MAX_NR_SERVICE_RECORD_ITEMS 4

// Flow control + buffer limits to avoid overrunning the cyw43 shared SPI
// bus. M2's floor of 3 was sized for inquiry-only traffic; sustained A2DP
// media (one SBC media packet roughly every ~13ms, design sec 3.3) wants
// more outstanding buffers so the link doesn't stall waiting on ACL credit
// -- design sec 9 says start at 8 and tune against pkt_fail, since this is
// the one class of limit that throttles SILENTLY rather than #error-ing at
// compile time.
#define MAX_NR_CONTROLLER_ACL_BUFFERS 8
#define MAX_NR_CONTROLLER_SCO_PACKETS 3
#define ENABLE_HCI_CONTROLLER_TO_HOST_FLOW_CONTROL
#define HCI_HOST_ACL_PACKET_LEN 1024
#define HCI_HOST_ACL_PACKET_NUM 8
#define HCI_HOST_SCO_PACKET_LEN 120
#define HCI_HOST_SCO_PACKET_NUM 3

// pico-link-cz0.5.5 (LDAC L2): defined as of this bead -- switches off
// BTstack's implicit SBC-hardcoded auto-selection (a2dp.c:591-626 in the
// vendored BTstack source) and parks its state machine at
// A2DP_DISCOVERY_DONE after A2DP_SUBEVENT_SIGNALING_CAPABILITIES_COMPLETE,
// waiting for us to call a2dp_source_set_config_*. Our a2dp.c now handles
// that event and runs the preference-ordered codec_table.c walk -- design
// sec 4.1, .planning/design/2026-08-30-ldac.md Q2/Q5.
#define ENABLE_A2DP_EXPLICIT_CONFIG

// Bead pico-link-oevr: without this, l2cap_register_service() calls
// gap_connectable_control(1) unconditionally on every service registration
// (l2cap.c:5023-5026), silently fighting bt.c's pl_bt_update_scan_mode --
// the ONLY place in this tree allowed to set connectable/discoverable
// scan state. With it defined, l2cap_init/register/unregister no longer
// touch scan state at all; bt.c owns it explicitly, including the initial
// connectable=1 at pl_bt_init (before any service registration runs).
#define ENABLE_EXPLICIT_CONNECTABLE_MODE_CONTROL

// Bead pico-link-6cd0.7: HFP AG service-level connection for headphone
// battery, custom board only (hfp_batt.c). Pimoroni/CYW43 is untouched.
#include "pico.h"
#if defined(PICO_LINK_HW) || defined(PL_CYW43_VOICE)
#undef MAX_NR_L2CAP_CHANNELS
#define MAX_NR_L2CAP_CHANNELS 8
#undef MAX_NR_L2CAP_SERVICES
#define MAX_NR_L2CAP_SERVICES 5 // + RFCOMM
#undef MAX_NR_SERVICE_RECORD_ITEMS
#define MAX_NR_SERVICE_RECORD_ITEMS 5 // + HFP AG
#define MAX_NR_RFCOMM_MULTIPLEXERS 1
#define MAX_NR_RFCOMM_SERVICES 1
#define MAX_NR_RFCOMM_CHANNELS 1
#define MAX_NR_HFP_CONNECTIONS 1
#define ENABLE_HFP_AT_MESSAGES // hfp_batt.c needs the raw line to validate Apple battery events
// HD voice (hfp_audio.c): SCO over HCI with mSBC. The SCO link is a second
// hci_connection_t; bt.c's inbound filter keeps it to one ACL.
#define ENABLE_SCO_OVER_HCI
#define ENABLE_HFP_WIDE_BAND_SPEECH
#undef MAX_NR_HCI_CONNECTIONS
#define MAX_NR_HCI_CONNECTIONS 2
#endif

// Bead pico-link-l838.3: LE peripheral for the BLE control service (CYW43 boards,
// CMake PL_BLE_CONTROL). Sizing is the soak spike's (l838.2) plus Secure
// Connections (uECC is already compiled into pico_btstack_base).
#if defined(PL_BLE_CONTROL) && PL_BLE_CONTROL
#ifndef ENABLE_BLE
#define ENABLE_BLE
#endif
#define ENABLE_LE_PERIPHERAL
#define ENABLE_LE_DATA_LENGTH_EXTENSION
#define ENABLE_LE_SECURE_CONNECTIONS
#define ENABLE_MICRO_ECC_FOR_LE_SECURE_CONNECTIONS
#define MAX_NR_GATT_CLIENTS 1
#define MAX_ATT_DB_SIZE 512
#undef MAX_NR_SM_LOOKUP_ENTRIES
#define MAX_NR_SM_LOOKUP_ENTRIES 3
#define MAX_NR_LE_DEVICE_DB_ENTRIES 6
#define NVM_NUM_DEVICE_DB_ENTRIES 6
// One ATT request buffer lives in every hci_connection_t; the default is a whole
// ACL payload (1.7 KB). 247 = the ATT MTU the service asks for (244-byte fragments).
#define ATT_REQUEST_BUFFER_SIZE 247
// The phone's LE link is one more connection on top of the headphone ACL (and the
// SCO slot on voice builds).
#undef MAX_NR_HCI_CONNECTIONS
#if defined(PICO_LINK_HW) || defined(PL_CYW43_VOICE)
#define MAX_NR_HCI_CONNECTIONS 3
#else
#define MAX_NR_HCI_CONNECTIONS 2
#endif
#endif

#endif // BTSTACK_CONFIG_H
