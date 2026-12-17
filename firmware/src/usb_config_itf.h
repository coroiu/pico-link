// Pico Link firmware -- bead pico-link-ryw.12.5: "Pico Link Config", a
// zero-endpoint TinyUSB vendor class driver on ITF_NUM_CONFIG (see
// usb_descriptors.h) that lets a host tool push an Equalizer APO preset
// into the running device over plain USB control transfers, present in
// BOTH debug and release builds. Design: pico-link-ryw.12's DESIGN
// comment, section "1. Transport".
//
// Why this exists instead of reusing PL_DEBUG_REMOTE's CDC console
// (pico-link-cd3/debug_remote.c): that whole module is compiled OUT of a
// release build (its own module doc explains why -- a debug-only NavIntent
// injection channel has no business existing in what ships), and CDC's
// other release-mode path is the tty, which memory note "CDC tty can
// kernel-panic this Mac" rules out for anything routine. A dedicated
// control-only vendor interface needs no tty, no CDC line discipline, and
// costs nothing when idle (no endpoints, no polling).
//
// SAFETY / SCOPE (the property this file exists to hold, not just
// document): there is no write-arbitrary-flash, erase, reboot, or
// memory-read request on this interface. The two requests below can only
// (a) copy up to 1KB into a static buffer, gated so at most one import is
// in flight, and (b) report the last result. The one flash side effect --
// saving a preset -- happens inside pl_config_itf_poll()'s Rust call,
// `pl_ui_import_preset` (bead pico-link-ryw.12.4): on success it queues a
// `Command::SavePreset` IMMEDIATELY (Andreas's ruling: no on-device
// confirm), so `PL_CFG_STATE_SAVED` below is only ever reported after that
// queueing has already happened -- never before, never speculatively.
// (An earlier revision of this bead routed through
// `pl_ui_debug_eq_command`'s live-only audition override, which is never
// persisted; that was a review finding, fixed by switching to the real
// `pl_ui_import_preset` call below.)
//
// IRQ DISCIPLINE (pico-link-6o2 / pico-link-tfj): tud_task() runs in the
// 0xC0 user-IRQ worker in this project, so BOTH configd_control_xfer_cb
// (below, via the TinyUSB class driver table) and TinyUSB's own
// usbd_control_xfer_cb that invokes it run in IRQ context. Neither may
// call into Rust. configd_control_xfer_cb only copies bytes into
// s_mailbox_buf (via tud_control_xfer, which does the copying itself) and
// sets a flag; pl_config_itf_poll() -- called from main.c's superloop,
// thread context only, same call site as pl_link_input_poll /
// pl_debug_remote_poll -- is the one place that flag is consumed and the
// one place pl_ui_import_preset() is called.
//
// WIRE PROTOCOL (bmRequestType type==CLASS, recipient==INTERFACE, wIndex ==
// ITF_NUM_CONFIG -- NOT type==VENDOR: pico-sdk 2.1.1's TinyUSB usbd.c routes
// every VENDOR-type request to tud_vendor_control_xfer_cb and never to a
// class driver, so a real vendor request would always stall here; CLASS is
// the same convention usb_reset.c's resetd already uses). Exactly two
// requests, matching tools/usb-console/pl_eq_import.py:
//   0x01 IMPORT_PRESET, OUT, wLength 2..1024:
//     byte 0: proto version, must be 1
//     byte 1: name_len, <= PL_CONFIG_NAME_MAX (16)
//     bytes [2, 2+name_len): name, UTF-8, passed to `pl_ui_import_preset`
//       as the fallback name (used only if the document itself has no
//       `Name:` line -- see that function's own doc comment)
//     bytes [2+name_len, wLength): Equalizer APO / AutoEQ text, passed to
//       `pl_ui_import_preset` whole (not split into a BEGIN/<line>/END
//       debug session -- that was an interim seam, replaced).
//     SETUP stalls (returns false) if an import is already pending, or
//     wLength is 0 or exceeds the 1KB mailbox -- see PL_CONFIG_MAILBOX_LEN.
//   0x02 GET_STATUS, IN, exactly sizeof(pl_cfg_status_wire_t) bytes:
//     {u8 state, u8 error, u8 outcome, u8 reserved, u16 preset_id,
//      u16 line, u16 band_index, f32 value} -- see the enums and struct
//     below for which fields are valid in which state.
//
// Bead pico-link-jyhk.4 adds two more requests on the SAME interface, SAME
// bRequest namespace (ADA DESIGN comment on pico-link-jyhk.1, sections 3-5
// -- the durable design; see also .planning/design/2026-09-26-web-home-
// telemetry.md if a scribe has since filed it). Both are CLASS, recipient
// INTERFACE, wIndex == ITF_NUM_CONFIG, same as the two above -- not VENDOR,
// for the same reason documented above (pico-sdk 2.1.1's TinyUSB usbd.c
// routes VENDOR-type requests to tud_vendor_control_xfer_cb, never here).
//   0x03 GET_TELEMETRY, IN, wValue = page id (only page 0, "Home", exists
//     today): replies with the most recently generated telemetry snapshot
//     for that page, or a shorter/all-zero reply if none has been
//     generated yet (host reads the payload's own `len` field and treats
//     `snap_seq == 0` as "not ready" -- see core/src/app/telemetry.rs for
//     the wire layout, which this file copies opaquely and never parses).
//     Stalls if `wValue` names an unsupported page. Generation is gated in
//     pl_config_itf_poll_telemetry (thread context, main.c's superloop):
//     it runs only while a GET_TELEMETRY SETUP has arrived within the last
//     second, and at most once every 20ms -- see that function's own
//     comment. A page that never attaches costs nothing.
//   0x04 GET_INFO, IN, wire size grows with `info_ver` (currently 6, see
//     pl_cfg_info_wire_t): a capability/version handshake (plus the USB class state) -- no Rust
//     call. The host calls this once, first, to learn
//     which proto versions, telemetry pages and HOST_OP ops this firmware
//     build supports.
//
// Bead pico-link-jyhk.21 adds three more requests on the SAME interface,
// implementing Task 4 of .planning/design/2026-09-27-iface6-eq-management-
// protocol.md ("the design") -- read that file's sections 3-8 for the full
// wire layouts, which this file copies opaquely (core owns every format,
// per the design's section 1 invariant) and never reinterprets.
//   0x05 GET_LIBRARY, IN: replies with the most recently generated
//     GET_LIBRARY snapshot (effects + paired devices, one atomic view) --
//     same "self-heals, not a delta log" shape as GET_TELEMETRY: a short or
//     all-zero reply before the first generation is a legal transfer, not a
//     stall. Generation happens in pl_config_itf_poll_library, gated the
//     same poll-recency way as telemetry, and BEFORE the telemetry step
//     (design section 3: "Generation runs ... BEFORE the telemetry step so
//     page 0 carries the fresh rev").
//   0x06 HOST_OP, OUT, wLength 1..PL_CONFIG_MAILBOX_LEN: one mutation,
//     preview or parse request (design section 4's op table). Shares
//     s_mailbox_buf and its single pending flag with IMPORT_PRESET (design
//     section 5: "SETUP of either stalls while one is pending") -- SETUP
//     stalls while ANY mailbox request (import or host-op) is already
//     pending. Runs synchronously in pl_config_itf_poll_host_op (thread
//     context): no BUSY status is ever written for this request (design
//     section 4: "This removes the need for C to write a BUSY status at
//     ACK") -- the host instead polls GET_OP_STATUS until its own `seq`
//     comes back.
//   0x07 GET_OP_STATUS, IN: replies with the result of the last HOST_OP,
//     published by pl_config_itf_poll_host_op. A plain read of already-
//     published bytes, same shape as GET_STATUS -- no Rust call from this
//     SETUP handler.
//
// Bead pico-link-jyhk.29 adds device management (design section 13):
//   0x08 GET_RADIO, IN: the radio snapshot (scan list, connect progress, last
//     outcome; section 13.4, at most PL_CFG_RADIO_MAX_LEN bytes). Published
//     like GET_LIBRARY. The writes are HOST_OP ops 7-13.
//
// Preview lease (design section 7): C stamps s_last_host_setup_us on EVERY
// iface-6 SETUP (all seven requests, not just GET_TELEMETRY), and
// pl_config_itf_poll_preview_lease (thread context) calls
// pl_ui_host_lease_expired once ~2s have passed with no iface-6 SETUP at all
// (ends a host preview and cancels a host-owned scan, section 13.6) --
// telemetry's own 30Hz poll is therefore the keepalive, no new traffic
// needed to hold either. A running GAP inquiry suspends the lease, because
// EP0 stalls the page then (host_lease_logic.h, bead pico-link-t2js).
#ifndef PICO_LINK_USB_CONFIG_ITF_H
#define PICO_LINK_USB_CONFIG_ITF_H

#include <stddef.h>
#include <stdint.h>

#include "device/usbd_pvt.h"
#include "pico_link_ui.h"

struct PlUi;

// bRequest values: see cfg_proto.h (transport-neutral, host-testable).
#include "cfg_proto.h"

// Matches the DESIGN comment's name_len bound ("name bytes up to 16").
#define PL_CONFIG_NAME_MAX 16

// GET_STATUS's `state` byte. No PL_CFG_STATE_AWAITING_USER: Andreas's
// 2026-09-25 ruling on pico-link-ryw.12 is "no on-device confirmation --
// imports save immediately", so this bead's state machine only ever
// produces IDLE, BUSY (transiently, while pl_config_itf_poll() is
// running), SAVED or REJECTED. DISCARDED is reserved for a future
// confirmation flow the ruling explicitly ruled out; kept in the enum so
// the wire's state byte has a stable meaning if one is ever added, not
// because this firmware emits it.
enum {
    PL_CFG_STATE_IDLE = 0,
    PL_CFG_STATE_BUSY = 1,
    PL_CFG_STATE_SAVED = 2,
    PL_CFG_STATE_DISCARDED = 3,
    PL_CFG_STATE_REJECTED = 4,
};

// GET_STATUS's `outcome` byte, valid only when state == SAVED. Mirrors
// `pico_link_core::dsp::ImportOutcome` via `PlImportResult::outcome`
// (ui-ffi/src/lib.rs).
enum {
    PL_CFG_OUTCOME_CREATED = 0,
    PL_CFG_OUTCOME_REPLACED = 1,
    PL_CFG_OUTCOME_RENAMED = 2,
};

// GET_STATUS's `error` byte when state == REJECTED: the magnitude of
// `PlImportResult::code` (ui-ffi/src/lib.rs's `import_error_result` --
// 1..14, reusing `eq_apo_error_code`'s 2..8 for parse errors), or one of
// these transport-level codes for failures that never reach the parser.
#define PL_CFG_ERR_MALFORMED_HEADER 254

// The GET_STATUS reply, wire-exact (no padding -- packed). Wider than the
// original 4-byte reply (pico-link-ryw.12.5's review finding: the transport
// needs to carry `pl_ui_import_preset`'s real outcome/preset_id/error
// detail, not just state+error+line) -- see `pl_config_itf_poll`'s own
// comment for how the wider struct stays consistent across the
// IRQ-context reader / thread-context writer boundary despite no longer
// fitting in one atomic word.
typedef struct __attribute__((packed)) {
    uint8_t state;
    // Valid only when state == REJECTED: PL_CFG_ERR_* or an
    // import-error magnitude (see above).
    uint8_t error;
    // Valid only when state == SAVED: PL_CFG_OUTCOME_*.
    uint8_t outcome;
    uint8_t reserved;
    // Valid only when state == SAVED: the imported/updated preset's id.
    uint16_t preset_id;
    // Valid only when state == REJECTED and the failure is a parse
    // error: the 1-based source line, else 0.
    uint16_t line;
    // Valid only when state == REJECTED and the failure is a
    // range-check error (gain/freq/Q/preamp out of range): the 1-based
    // `Filter N:` band index, else 0.
    uint16_t band_index;
    // Valid only when state == REJECTED and the failure is a
    // range-check error: the offending value (dB, Hz or Q, matching
    // `error`), else 0.0.
    float value;
} pl_cfg_status_wire_t;

// --- GET_TELEMETRY (0x03) / GET_INFO (0x04) -- bead pico-link-jyhk.4 ---


// Working/publish buffer size for a telemetry snapshot. Sized with
// headroom over `HOME_SNAPSHOT_LEN` (169 bytes as of proto 1 + the
// pico-link-jyhk.18 append, owned by core/src/app/telemetry.rs -- not
// duplicated here) for a future page's growth within the same append-only
// proto; `pl_ui_telemetry` itself enforces the real per-page length and
// returns 0 rather than overflow this buffer.
#define PL_CONFIG_TELEMETRY_BUF_LEN 256

// The full current wire length of a page-0 Home snapshot -- bead
// `pico-link-5adh`: was a hand-copied literal `169` here with no link back
// to `core` at all; now an alias for cbindgen-generated
// `PL_HOME_SNAPSHOT_LEN` (`pico_link_ui.h`, from `ui-ffi`'s
// `PL_HOME_SNAPSHOT_LEN`, itself compile-time-asserted against
// `pico_link_core::app::telemetry::HOME_SNAPSHOT_LEN` -- see that Rust
// constant's doc comment for why it's a checked literal, not a direct
// cross-crate reference). `configd_init` (bead pico-link-s6hh) uses this to
// synthesize a proto-1, snap_seq-0 "not ready" header of the CORRECT length
// before the first real snapshot is ever published, without calling into
// Rust from C static-init. See core/src/app/telemetry.rs's
// `golden_bytes_layout_is_stable` test for the value that must stay in
// sync.
#define PL_CFG_HOME_SNAPSHOT_LEN PL_HOME_SNAPSHOT_LEN

// PL_CONFIG_TELEMETRY_BUF_LEN (above) is the shared publish buffer every
// telemetry page copies into (`pl_ui_telemetry`'s `cap`); it must never be
// smaller than the widest page's snapshot -- page 0's, `PL_CFG_
// HOME_SNAPSHOT_LEN` -- or a future append could make `pl_ui_telemetry`
// silently refuse to publish (it returns 0 rather than overflow the
// buffer, per that function's own doc comment). Caught at compile time,
// not by runtime observation of an always-zero telemetry reply.
_Static_assert(PL_CONFIG_TELEMETRY_BUF_LEN >= PL_CFG_HOME_SNAPSHOT_LEN,
               "PL_CONFIG_TELEMETRY_BUF_LEN must be >= PL_CFG_HOME_SNAPSHOT_LEN");

// Byte offsets of the three header fields every telemetry page shares
// (design section 4) -- mirrors core/src/app/telemetry.rs's
// OFF_PROTO/OFF_PAGE/OFF_LEN. Only these three are populated in the
// synthesized not-ready header below; snap_seq (offset 8) and everything
// after it is left zeroed by the buffer's static storage duration, which
// is exactly what "not ready" (snap_seq == 0) requires.
#define PL_CFG_TELEMETRY_OFF_PROTO 0
#define PL_CFG_TELEMETRY_OFF_PAGE  1
#define PL_CFG_TELEMETRY_OFF_LEN   2

// --- GET_LIBRARY (0x05) -- bead pico-link-jyhk.21 ---

// Working/publish buffer size for a GET_LIBRARY snapshot. The design's own
// ceiling (section 3) is 14 (header) + 8*84 (effects, MAX_PRESETS) +
// 8*42 (devices, MAX_PAIRED_DEVICES) = 1022 bytes; 1536 leaves append
// headroom within lib_proto 1, same reasoning as PL_CONFIG_TELEMETRY_BUF_LEN.
#define PL_CONFIG_LIBRARY_BUF_LEN 1536

// Ceiling on a fully-populated GET_LIBRARY snapshot (1022 of records plus
// the 3-byte button-map tail and the 18-byte settings tail: cushion, floor, then
// a quality byte and an LDAC capability byte per device, bead pico-link-f1rf.6) (see PL_CONFIG_LIBRARY_BUF_LEN's comment) -- reported to hosts
// via GET_INFO's `library_max_len` (info_ver 2) so a host can size its own
// read buffer without hardcoding core's per-record layout.
// BLE-control builds add the 18-byte phones tail (bead pico-link-l838.4); other
// builds keep reporting 1043 (f1rf.6: was 1035 before the LDAC capability bytes).
#if PL_BLE_CONTROL
#define PL_CFG_LIBRARY_MAX_LEN 1061
#else
#define PL_CFG_LIBRARY_MAX_LEN 1043
#endif

// --- GET_RADIO (0x08) -- bead pico-link-jyhk.29 ---
// Publish buffer size and GET_INFO's `radio_max_len` (info_ver 5): cbindgen's
// PL_RADIO_SNAPSHOT_MAX_LEN, compile-time checked against core.
#define PL_CFG_RADIO_MAX_LEN PL_RADIO_SNAPSHOT_MAX_LEN
#define PL_CFG_RADIO_PROTO_VERSION 1

// --- GET_BACKUP (0x09) -- bead pico-link-vu67.7 ---
// Publish buffer for the backup image (core's BACKUP_MAX_LEN is 1119; 1536
// leaves headroom, same as the library buffer) and the max length reported
// via GET_INFO's `backup_max_len` (info_ver 3). pl_ui_backup_image must be
// given a cap >= PL_CFG_BACKUP_MAX_LEN.
#define PL_CONFIG_BACKUP_BUF_LEN 1536
#define PL_CFG_BACKUP_MAX_LEN 1119
_Static_assert(PL_CFG_BACKUP_MAX_LEN <= PL_CONFIG_BACKUP_BUF_LEN, "backup image must fit the publish buffer");

// --- HOST_OP (0x06) / GET_OP_STATUS (0x07) -- bead pico-link-jyhk.21 ---


// GET_OP_STATUS's worst-case wire size -- mirrors
// `pico_link_core::app::MAX_OP_STATUS_LEN` (21-byte header +
// PARSE_APO's largest payload). Not `_Static_assert`-checked against the
// Rust side (that constant isn't exposed through cbindgen -- see
// pl_ui_host_op's own doc comment, "GET_OP_STATUS's header alone is 21
// bytes"); pl_ui_host_op itself returns 0 rather than overflow whatever
// buffer C actually passes, so a drift here only shrinks the reply, never
// corrupts memory.
#define PL_CFG_OP_STATUS_MAX_LEN 120

// GET_INFO's static version numbers -- bump the relevant one whenever the
// corresponding wire layout changes (ADA DESIGN section 5: "each request
// is versioned on its own").
// Bead pico-link-l9py.3 (design .planning/design/2026-12-15-getinfo-esp-fields.md):
// info_ver 8 is ONE linear layout, 99 bytes, emitted by every build. A field that
// does not apply is zero; `#if` is allowed around values, never around fields.
// (v6 and v7 never shipped: v0.18.0 speaks v5.)
// info_ver 9 (bead pico-link-dag6.6) appends one byte, `usb_hide` (100 bytes).
// info_ver 10 (bead pico-link-f1rf.6) appends one byte, `usb_class_last_trial` (101 bytes).
// info_ver 11 (bead pico-link-l838.22.4) appends one byte, `phone_control` (102 bytes).
// info_ver 12 (bead pico-link-f1rf.16.8) appends one byte, `usb_hires` (103 bytes).
#define PL_CFG_INFO_VERSION            12
#define PL_CFG_IMPORT_PROTO_VERSION    1
#define PL_CFG_STATUS_VERSION          1
#define PL_CFG_TELEMETRY_PROTO_VERSION 1
// bead pico-link-jyhk.21, design section 3/4. 2: effect blobs may be v3 (mic
// boost); the web writes v3 only when it reads >= 2.
#define PL_CFG_LIB_PROTO_VERSION 2
#define PL_CFG_OP_PROTO_VERSION  1

// GET_INFO `features` (info_ver 4). Voice: the board has the headset-mic
// path (voice.c), i.e. no CYW43 radio.
#define PL_CFG_FEATURE_VOICE (1u << 0)
// Bead pico-link-zj1c.14: the board has an ESP32 coprocessor and this build can
// enter ESP32 updater mode (ENTER_ESP_UPDATER above). Set on the custom board only,
// so the web never offers an ESP32 update on a board without one.
#define PL_CFG_FEATURE_ESP_UPDATER (1u << 1)
// The board's one button is configurable: HOST_OP 24 (SetButtonMap) and the
// GET_LIBRARY button-map tail. Set it, and op_mask bit 24, only where
// PL_BOARD_HAS_BOOTSEL_BUTTON.
#define PL_CFG_FEATURE_HW_BUTTON (1u << 2)
// The board has no display: the web page is its only user interface, hides
// screen-only settings and identifies the board (headless Pico 2 W) by it.
#define PL_CFG_FEATURE_HEADLESS (1u << 3)
// Bead pico-link-l838.3: BLE control is built into this firmware (info_ver 7).
#define PL_CFG_FEATURE_BLE (1u << 4)

// Bitmask of supported telemetry pages, bit N == page N. Only Home (page
// 0) exists today.
#define PL_CFG_TELEMETRY_PAGE_MASK (1u << PL_TELEMETRY_PAGE_HOME)

// Bitmask of supported HOST_OP ops, bit N == op N (design section 8: "u32
// op_mask (bit N = op N)") -- lets a host gate each Effects action without
// hardcoding which ops this firmware build understands. All six ops
// documented in host_op.rs's module doc (SAVE_EFFECT=1 .. PARSE_APO=6) are
// supported as of this bead; bit 0 is unused (there is no op 0).
#define PL_CFG_OP_MASK \
    ((1u << 1) | (1u << 2) | (1u << 3) | (1u << 4) | (1u << 5) | (1u << 6) | \
     /* bead pico-link-jyhk.29: SCAN_START, SCAN_STOP, CONNECT, DISCONNECT, FORGET, */ \
     /* SET_DEVICE_QUALITY, CONNECT_CANCEL (C side: pico-link-chc3). */ \
     (1u << 7) | (1u << 8) | (1u << 9) | (1u << 10) | (1u << 11) | (1u << 12) | (1u << 13) | \
     /* bead pico-link-vu67.7: backup ops 14-20 (BACKUP_PREPARE .. RESTORE_STATUS). */ \
     (1u << 14) | (1u << 15) | (1u << 16) | (1u << 17) | (1u << 18) | (1u << 19) | (1u << 20) | \
     /* bead pico-link-3eic: SET_BRIGHTNESS. */ \
     (1u << 21) | \
     /* bead pico-link-1q4u.14: SET_VOICE_MODE (core rejects it where there is no voice). */ \
     (1u << 22) | \
     /* bead pico-link-2tc2.13: SET_DEVICE_CODEC. */ \
     (1u << 23) | \
     /* bead pico-link-g40i.3: SET_CUSHION_POLICY, SET_ABR_FLOOR. */ \
     (1u << 25) | (1u << 26) | \
     /* bead pico-link-53wk.3: SET_USB_CLASS. Ops 28 and up are reserved for BLE (l838). */ \
     /* NOTE: op 32 (SET_USB_HIRES, bead pico-link-f1rf.16.8) does not fit a u32 mask; it is offered */ \
     /* iff GET_INFO usb_hires has PL_CFG_USB_HIRES_SUPPORTED. */ \
     (1u << 27) | \
     /* bead pico-link-dag6.6: SET_USB_HIDE. Allowed over BLE (it never reboots; Off brings the card back). */ \
     (1u << 30) | \
     /* bead pico-link-l838.22.4: SET_PHONE_CONTROL -- only where BLE control is built; allowed over BLE. */ \
     (PL_BLE_CONTROL ? (1u << 31) : 0u) | \
     /* bead pico-link-g40i.4: SET_BUTTON_MAP, only where there is the button (board.h). */ \
     (PL_BOARD_HAS_BOOTSEL_BUTTON ? (1u << 24) : 0u) | \
     /* bead pico-link-l838.4: PHONE_ALLOW, PHONE_FORGET -- only where BLE control is built. */ \
     (PL_BLE_CONTROL ? ((1u << 28) | (1u << 29)) : 0u))

// Firmware version string reported by GET_INFO. Overridable at compile
// time (e.g. from CMake via a git describe); no such wiring exists yet, so
// this is a placeholder until one is added on its own bead.
#ifndef PL_FW_VERSION_STRING
#define PL_FW_VERSION_STRING "dev"
#endif

// The GET_INFO reply, wire-exact (packed, fixed size regardless of the
// real version string length -- `version_len` tells the host how many of
// `version`'s bytes are meaningful; the rest are zero-padded).
//
// info_ver 1 -> 2 (bead pico-link-jyhk.21, design section 8) is a pure
// append after `version[32]`: `lib_proto`, `op_proto`, `mailbox_len`,
// `op_mask`, `library_max_len`. The first 41 bytes are byte-identical to
// the v1 struct, so an old host that only ever reads wLength 41 (this
// file's GET_INFO SETUP handler replies with min(wLength, sizeof(reply)),
// never more than asked) keeps working unmodified -- see
// fixtures/telemetry/info-v1.bin, kept as the historical golden of exactly
// those 41 bytes.
typedef struct __attribute__((packed)) {
    uint8_t info_ver;
    uint8_t import_proto;
    uint8_t status_ver;
    uint8_t telemetry_proto;
    uint32_t telemetry_page_mask;
    uint8_t version_len;
    uint8_t version[32];
    // --- info_ver 2 append (bead pico-link-jyhk.21) ---
    uint8_t lib_proto;
    uint8_t op_proto;
    uint16_t mailbox_len;
    uint32_t op_mask;
    uint16_t library_max_len;
    // --- info_ver 3 append (bead pico-link-vu67.7): the largest backup
    // image GET_BACKUP can serve (core's BACKUP_MAX_LEN, 1119). ---
    uint16_t backup_max_len;
    // --- info_ver 4 append (bead pico-link-1q4u.19): PL_CFG_FEATURE_*. ---
    uint8_t features;
    // --- info_ver 5 append (bead pico-link-jyhk.29): GET_RADIO. ---
    uint8_t radio_proto;
    uint16_t radio_max_len;
    // --- info_ver 6 append (bead pico-link-53wk.3): the USB audio class state,
    // 1 = UAC1, 2 = UAC2 (design .planning/design/2026-12-15-uac-runtime-switch.md
    // sec 6). `active` is what this boot enumerated as, `committed` what survives
    // a reboot, `trial` the class being tried (0 = none), `last_result` the
    // one-shot outcome of the last trial (0 none, 1 committed, 2 reverted),
    // cleared once a GET_INFO reply has carried it. ---
    uint8_t usb_class_active;
    uint8_t usb_class_committed;
    uint8_t usb_class_trial;
    uint8_t usb_class_last_result;
    // Bitmask of the class values this image accepts (bit N = class N; today
    // UAC1|UAC2 = 0x06, bead pico-link-f1rf.2). Appended to v6 before v6 shipped.
    uint8_t usb_modes_supported;
    // --- info_ver 7 fields (bead pico-link-l838.3, design
    // .planning/design/2026-12-15-ble-control.md sec 3), unconditional from v8:
    // which transport this reply travelled on (0 USB, 1 BLE), the BLE framing
    // version (0 = BLE not built) and the phone slot count (0 = BLE not built). ---
    uint8_t transport;
    uint8_t ble_proto;
    uint8_t phone_max;
    // --- info_ver 8 append (bead pico-link-l9py.3): the ESP32 controller's
    // version, read from its boot log. esp_state: 0 no ESP32 on this board,
    // 1 still reading, 2 version valid, 3 not reported (4/5 reserved for
    // pico-link-zj1c.23). esp_version is ASCII, zero-padded past esp_version_len
    // (0 unless esp_state == 2). ---
    uint8_t esp_state;
    uint8_t esp_version_len;
    uint8_t esp_version[32];
    // --- info_ver 9 append (bead pico-link-dag6.6): the hide-USB-audio setting.
    // PL_CFG_USB_HIDE_ENABLED = the setting is On; PL_CFG_USB_HIDE_HIDDEN = the
    // hidden USB personality is being presented right now. ---
    uint8_t usb_hide;
    // --- info_ver 10 append (bead pico-link-f1rf.6): the class whose trial last
    // reverted (1, 2 or 3; 0 = unknown). Meaningful only while usb_class_last_result
    // is 2 (reverted); RAM-only in C, so it survives only until a power cycle. A
    // host names the failed mode with it and falls back to generic words on 0. ---
    uint8_t usb_class_last_trial;
    // --- info_ver 11 append (bead pico-link-l838.22.4): PL_CFG_PHONE_CONTROL_ON =
    // the Phone control setting is On; PL_CFG_PHONE_CONTROL_CONFIRM = a phone request
    // is waiting for a human on the dongle. Zero without BLE control. ---
    uint8_t phone_control;
    // --- info_ver 12 append (bead pico-link-f1rf.16.8): the 96 kHz USB toggle. Bits
    // PL_CFG_USB_HIRES_*; zero when this image has no PL_HIRES_USB. ---
    uint8_t usb_hires;
} pl_cfg_info_wire_t;
// usb_hires bits (usb_class_logic.h PL_UC_HIRES_* carries the same values, checked in cfg_router.c).
#define PL_CFG_USB_HIRES_SUPPORTED   (1u << 0) // this image was built with PL_HIRES_USB
#define PL_CFG_USB_HIRES_ON          (1u << 1) // the committed toggle
#define PL_CFG_USB_HIRES_OFFERED     (1u << 2) // this boot's descriptors offer 96 kHz
#define PL_CFG_USB_HIRES_PENDING     (1u << 3) // a toggle change rides the pending trial
#define PL_CFG_USB_HIRES_LAST_REVERT (1u << 4) // the last revert's candidate differed in the 96 kHz axis
#define PL_CFG_PHONE_CONTROL_ON      (1u << 0)
#define PL_CFG_PHONE_CONTROL_CONFIRM (1u << 1)
#define PL_CFG_USB_HIDE_ENABLED (1u << 0)
#define PL_CFG_USB_HIDE_HIDDEN  (1u << 1)

// Wire-exact size check (bead pico-link-jyhk.9, extended by pico-link-
// jyhk.21): fixtures/telemetry/info-v1.bin is a hand-written golden of this
// struct's first 41 bytes at today's defaults (info_ver=1 in that fixture
// specifically -- it predates this bump -- import_proto=1, status_ver=1,
// telemetry_proto=1, telemetry_page_mask=1, version_len=3, version="dev"
// then 29 zero bytes); fixtures/telemetry/info-v2.bin is the golden of the
// full 51-byte v2 struct (lib_proto=1, op_proto=1, mailbox_len=1024,
// op_mask=PL_CFG_OP_MASK, library_max_len=1022). Those are the first 51
// bytes (41 + 1+1+2+4+2); info_ver 3, 4, 5 and 6 append 2, 1, 3 and 5 more (62
// total, no padding: the struct is packed; info-v5.bin and info-v6.bin are the
// goldens of the 57 and 62 byte replies). A
// layout change here
// must also update whichever fixture golden it affects (and bump the
// affected PL_CFG_*_VERSION) or the web companion's GET_INFO decode
// silently breaks against real hardware.
_Static_assert(sizeof(pl_cfg_info_wire_t) == 103, "pl_cfg_info_wire_t size changed -- info_ver 12 is 102 (v11: 101 (v10: 100 (v9: 99 (v8: 62 (v6) + 3 BLE u8 + esp_state + esp_version_len + esp_version[32]) + usb_hide) + usb_class_last_trial) + phone_control) + usb_hires");
_Static_assert(offsetof(pl_cfg_info_wire_t, usb_hires) == 102, "usb_hires moved");
_Static_assert(offsetof(pl_cfg_info_wire_t, phone_control) == 101, "phone_control moved");
_Static_assert(offsetof(pl_cfg_info_wire_t, usb_hide) == 99, "usb_hide moved");
_Static_assert(offsetof(pl_cfg_info_wire_t, usb_class_last_trial) == 100, "usb_class_last_trial moved");
_Static_assert(offsetof(pl_cfg_info_wire_t, usb_class_last_result) == 60, "usb_class_last_result moved");
_Static_assert(offsetof(pl_cfg_info_wire_t, transport) == 62, "transport moved");
_Static_assert(offsetof(pl_cfg_info_wire_t, esp_state) == 65, "esp_state moved");
_Static_assert(offsetof(pl_cfg_info_wire_t, esp_version) == 67, "esp_version moved");

// Thread context (main.c's superloop). Acts on an accepted ENTER_ESP_UPDATER:
// logs and reboots into updater mode. Never returns once it has acted.
void pl_config_itf_poll_esp_updater_entry(void);

// Returns the TinyUSB class driver for ITF_NUM_CONFIG, for
// usb_reset.c's usbd_app_driver_get_cb to return alongside resetd.
usbd_class_driver_t const *pl_configd_driver(void);

// Thread-context only (main.c's superloop, unconditional -- NOT gated on
// PL_DEBUG_REMOTE, unlike pl_debug_remote_poll: this transport must exist
// in release builds). Drains at most one pending IMPORT_PRESET into `ui`
// and updates the GET_STATUS state. A no-op when nothing is pending.
void pl_config_itf_poll(struct PlUi *ui);

// Thread-context only, called from main.c's superloop right after
// pl_dsp_service() (ADA DESIGN section 3: "the snapshot carries this
// iteration's levels and bitrate"). Regenerates the published telemetry
// snapshot from `ui` (a read-only borrow -- never touches dirty, damage or
// idle state) at most once every 20ms, and only while a GET_TELEMETRY
// SETUP has arrived within the last second; otherwise a no-op, so an
// unattached page costs nothing. The one place `pl_ui_telemetry` is
// called from C.
void pl_config_itf_poll_telemetry(struct PlUi *ui);

// Thread-context only, called from main.c's superloop BEFORE
// pl_config_itf_poll_telemetry (design section 3: "Generation runs ...
// BEFORE the telemetry step so page 0 carries the fresh rev"). Regenerates
// the published GET_LIBRARY snapshot from `ui` at most once every 20ms, and
// only while a GET_LIBRARY SETUP has arrived within the last second -- same
// poll-recency gate and "unattached page costs nothing" shape as
// pl_config_itf_poll_telemetry. The one place `pl_ui_library` is called
// from C.
void pl_config_itf_poll_library(struct PlUi *ui);

// Thread-context only, called from main.c's superloop before
// pl_config_itf_poll_telemetry. Publishes the GET_RADIO snapshot while a
// GET_RADIO SETUP has arrived within the last second, at most once every
// 20ms. (pl_config_itf_poll_telemetry also publishes it, so the snapshot is
// never older than the radio_rev page 0 advertises.) `pl_ui_radio` is called
// only from these two.
void pl_config_itf_poll_radio(struct PlUi *ui);

// Thread-context only (main.c's superloop, unconditional -- like
// pl_config_itf_poll, NOT gated on PL_DEBUG_REMOTE: this transport must
// exist in release builds). Drains at most one pending HOST_OP into `ui`
// and publishes the resulting GET_OP_STATUS reply. A no-op when nothing is
// pending. The one place `pl_ui_host_op` is called from C.
void pl_config_itf_poll_host_op(struct PlUi *ui);

// Thread-context only, called from main.c's superloop once per iteration
// (design section 7's lease): if at least one iface-6 SETUP has ever
// landed and none has landed for PL_HOST_PREVIEW_LEASE_US, calls
// `pl_ui_host_lease_expired` exactly once per idle period (not every
// iteration -- see this function's own definition for how it avoids
// repeating the call). A no-op otherwise.
void pl_config_itf_poll_preview_lease(struct PlUi *ui);

#endif // PICO_LINK_USB_CONFIG_ITF_H
