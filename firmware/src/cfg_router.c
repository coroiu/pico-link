// Pico Link firmware -- bead pico-link-l838.8: the transport-neutral iface-6
// request router (design .planning/design/2026-12-15-ble-control.md section
// 3). Extracted from usb_config_itf.c with no USB behaviour change: this file
// now owns the mailbox, the published snapshot buffers, the poll-recency
// stamps, the preview lease and every pl_config_itf_poll_* superloop function;
// usb_config_itf.c is only the TinyUSB class-driver shell, and a BLE shell
// (l838.3) calls the same pl_cfg_route(). See usb_config_itf.h for the wire
// protocol and the IRQ-discipline contract, cfg_router_logic.h for the pure
// decision table and mailbox claim state machine.
//
// Any caller of pl_cfg_route() may be an IRQ (USB 0xC0 worker, BTstack's
// async_context): it never calls into Rust, only copies published bytes and
// claims the mailbox.

#include "cfg_router.h"

#include <stdbool.h>
#include <stddef.h>
#include <string.h>

#include "hardware/sync.h"
#include "pico/time.h"

#include "board.h"
#include "bt.h"
#include "host_lease_logic.h"
#include "esp_updater.h"
#include "esp_updater_logic.h"
#include "pico_link_ui.h"
#include "usb_class.h"
#include "usb_class_logic.h"
#include "usb_presence.h"
#include "usb_pump.h"
#include "a2dp.h"
#if PL_BOARD_HAS_ESP32
#include "bt_transport_esp32.h"
_Static_assert(PL_UC_HIRES_SUPPORTED == PL_CFG_USB_HIRES_SUPPORTED && PL_UC_HIRES_ON == PL_CFG_USB_HIRES_ON && PL_UC_HIRES_OFFERED == PL_CFG_USB_HIRES_OFFERED &&
                   PL_UC_HIRES_PENDING == PL_CFG_USB_HIRES_PENDING && PL_UC_HIRES_LAST_REVERT == PL_CFG_USB_HIRES_LAST_REVERT,
               "usb_hires bits drifted between usb_class_logic.h and usb_config_itf.h");
_Static_assert(PL_ESP_VER_UNKNOWN == PL_CFG_ESP_VER_UNKNOWN && PL_ESP_VER_OK == PL_CFG_ESP_VER_OK && PL_ESP_VER_NO_BANNER == PL_CFG_ESP_VER_NO_BANNER, "pl_esp_ver_state_t drifted from the cfg_router_logic mapping");
#endif
#if PL_BLE_CONTROL
#include "ble_control.h"
#include "ble_control_logic.h"
#endif


// The shared OUT mailbox. A transport claims it atomically at SETUP /
// first fragment (pl_mbx_try_claim), fills it while CLAIMED, and commits it
// PENDING; the superloop (pl_config_itf_poll / _host_op, thread context)
// reads it only while PENDING and releases it. The claim is what keeps the
// writer and reader windows disjoint, now across two IRQ-context callers.
// Design comment on pico-link-ryw.12, section 1 ("wLength <= 1024") and
// pico-link-jyhk.21's design section 5 ("IMPORT_PRESET and HOST_OP share
// the one 1KB mailbox").
static uint8_t s_mailbox_buf[PL_CONFIG_MAILBOX_LEN];
static pl_mbx_t s_mbx; // claim state machine: cfg_router_logic.h

// GET_STATUS's reply. No longer fits in one atomic word (widened past 4
// bytes to carry pl_ui_import_preset's real outcome/preset_id/error
// detail -- see usb_config_itf.h's struct comment), so the IRQ-context
// reader (GET_STATUS's SETUP handler) / thread-context writer
// (pl_config_itf_poll) boundary instead uses a short IRQ-disable critical
// section on the WRITER side only: configd_control_xfer_cb already runs
// with interrupts effectively excluded for the duration of its own
// handler (it IS the IRQ), so it can never observe a torn struct as long
// as the writer never leaves a partially-written s_status visible to an
// interrupt. save_and_disable_interrupts/restore_interrupts around the
// write is the same pattern bt.c/media_keys.c already use for this exact
// shape of problem.
static pl_cfg_status_wire_t s_status;

static void set_status(pl_cfg_status_wire_t wire) {
    uint32_t irq_state = save_and_disable_interrupts();
    s_status = wire;
    restore_interrupts(irq_state);
}

// Maps a PlImportResult's `code` (0 on success, else one of the small
// negative codes documented in ui-ffi/src/lib.rs's import_error_result)
// to GET_STATUS's single unsigned error byte.
static uint8_t import_error_byte(int32_t code) {
    if (code >= 0) {
        return 0;
    }
    // These codes are always small in magnitude (see import_error_result's
    // match arms: -1..-14) -- never anywhere near 256, so the narrowing
    // below never wraps.
    int32_t mag = -code;
    if (mag > 253) {
        mag = 253; // stay below the reserved PL_CFG_ERR_* range
    }
    return (uint8_t)mag;
}

// Truncates a PlImportResult u32 field (`line`/`band_index`, always tiny
// -- see PlImportResult's own doc comment) to the wire's u16.
static uint16_t import_u16(uint32_t value) {
    return (value > 0xFFFFu) ? 0xFFFFu : (uint16_t)value;
}

void pl_config_itf_poll(struct PlUi *ui) {
    uint16_t len;
    uint32_t gen;
    if (!pl_mbx_pending_begin(&s_mbx, PL_CFG_REQ_IMPORT_PRESET, &len, &gen)) {
        return;
    }

    // BUSY is already set by pl_cfg_out_complete (see its
    // comment) -- no need to set it again here.

    if (len < 2) {
        pl_log("usb-config: IMPORT_PRESET rejected -- header too short (len=%u)\r\n", (unsigned)len);
        set_status((pl_cfg_status_wire_t){ .state = PL_CFG_STATE_REJECTED, .error = PL_CFG_ERR_MALFORMED_HEADER });
        (void)pl_mbx_release(&s_mbx, gen);
        return;
    }

    uint8_t proto = s_mailbox_buf[0];
    uint8_t name_len = s_mailbox_buf[1];
    size_t header_len = (size_t)2 + (size_t)name_len;
    if (proto != 1 || name_len > PL_CONFIG_NAME_MAX || header_len > (size_t)len) {
        pl_log(
            "usb-config: IMPORT_PRESET rejected -- bad header (proto=%u name_len=%u len=%u)\r\n", (unsigned)proto,
            (unsigned)name_len, (unsigned)len
        );
        set_status((pl_cfg_status_wire_t){ .state = PL_CFG_STATE_REJECTED, .error = PL_CFG_ERR_MALFORMED_HEADER });
        (void)pl_mbx_release(&s_mbx, gen);
        return;
    }

    // Real save path (pico-link-ryw.12.4): one call, whole document. On
    // success this has ALREADY queued a Command::SavePreset before
    // returning (see pl_ui_import_preset's own doc comment) -- so
    // PL_CFG_STATE_SAVED below is only ever reported once that queueing
    // has happened, never before.
    const uint8_t *name = s_mailbox_buf + 2;
    const uint8_t *text = s_mailbox_buf + header_len;
    size_t text_len = (size_t)len - header_len;

    PlImportResult result = pl_ui_import_preset(ui, text, text_len, name, (size_t)name_len);
    if (result.code != 0) {
        pl_log(
            "usb-config: IMPORT_PRESET rejected code=%ld line=%lu band=%lu\r\n", (long)result.code,
            (unsigned long)result.line, (unsigned long)result.band_index
        );
        set_status((pl_cfg_status_wire_t){
            .state = PL_CFG_STATE_REJECTED,
            .error = import_error_byte(result.code),
            .line = import_u16(result.line),
            .band_index = import_u16(result.band_index),
            .value = result.value,
        });
        (void)pl_mbx_release(&s_mbx, gen);
        return;
    }

    pl_log(
        "usb-config: IMPORT_PRESET queued for saving (name_len=%u, %u text bytes, preset_id=%u, outcome=%u)\r\n",
        (unsigned)name_len, (unsigned)text_len, (unsigned)result.preset_id, (unsigned)result.outcome
    );
    set_status((pl_cfg_status_wire_t){
        .state = PL_CFG_STATE_SAVED,
        .outcome = result.outcome,
        .preset_id = result.preset_id,
    });
    (void)pl_mbx_release(&s_mbx, gen);
}

// --- bead pico-link-jyhk.21: HOST_OP (0x06) / GET_OP_STATUS (0x07) ---
// design section 4/11 Task 4.
//
// s_op_status_buf/s_op_status_len are published by pl_config_itf_poll_host_op
// (thread context) under save_and_disable_interrupts and read directly by
// configd_control_xfer_cb's GET_OP_STATUS SETUP handler (IRQ context) --
// the same publish pattern s_telemetry_buf/s_library_buf already use.
// Zero-initialized by static storage duration, which matches
// `HostOpStatus::default()`'s all-zero `state == 0` ("none") -- a
// GET_OP_STATUS before any HOST_OP has ever run correctly reports "no
// result yet", not a stale/garbage one.
static uint8_t s_op_status_buf[PL_CFG_OP_STATUS_MAX_LEN];
static volatile uint16_t s_op_status_len;

static void publish_op_status(const uint8_t *buf, size_t len) {
    size_t copy_len = (len > PL_CFG_OP_STATUS_MAX_LEN) ? PL_CFG_OP_STATUS_MAX_LEN : len;
    uint32_t irq_state = save_and_disable_interrupts();
    memcpy(s_op_status_buf, buf, copy_len);
    s_op_status_len = (uint16_t)copy_len;
    restore_interrupts(irq_state);
}

static void poll_backup_image(struct PlUi *ui);

void pl_config_itf_poll_host_op(struct PlUi *ui) {
    uint16_t len;
    uint32_t gen;
    if (!pl_mbx_pending_begin(&s_mbx, PL_CFG_REQ_HOST_OP, &len, &gen)) {
        return;
    }

    uint8_t tmp[PL_CFG_OP_STATUS_MAX_LEN];
    // One call runs the op AND encodes the GET_OP_STATUS reply (see
    // pl_ui_host_op's own doc comment) -- `pl_ui_host_op` never panics on a
    // malformed/truncated request (App::host_op's own contract), so `len`
    // is passed through unvalidated here, same discipline
    // pl_ui_import_preset's caller uses.
    size_t written = pl_ui_host_op(ui, s_mailbox_buf, (size_t)len, tmp, sizeof(tmp));
    // Bead pico-link-vu67.7: BACKUP_PREPARE leaves an image in core. Publish it
    // for GET_BACKUP BEFORE the op status below, so a host that reads the status
    // and immediately issues GET_BACKUP can never be served the previous image.
    poll_backup_image(ui);
    if (written == 0) {
        // Structurally impossible here (sizeof(tmp) == PL_CFG_OP_STATUS_MAX_LEN,
        // the worst case pl_ui_host_op can ever encode) -- see its own doc
        // comment: "0 ... C must not publish anything new". Leave whatever
        // was previously published in place, same as a too-small
        // pl_ui_telemetry/pl_ui_library call.
        pl_log("usb-config: HOST_OP produced no status (unexpected -- out_cap should always suffice)\r\n");
        (void)pl_mbx_release(&s_mbx, gen);
        return;
    }

    publish_op_status(tmp, written);
    (void)pl_mbx_release(&s_mbx, gen);
}

// --- bead pico-link-vu67.7: GET_BACKUP (0x09) ---
// s_backup_buf/s_backup_len hold the image BACKUP_PREPARE last published
// (pl_ui_backup_image, thread context, right after pl_ui_host_op). Published
// under save_and_disable_interrupts, read by the GET_BACKUP SETUP handler
// (IRQ context) -- same pattern as s_library_buf. The Rust call writes into a
// scratch buffer first so the IRQ-side reader never sees a half-written image.
static uint8_t s_backup_buf[PL_CONFIG_BACKUP_BUF_LEN];
static volatile uint16_t s_backup_len;
static uint8_t s_backup_scratch[PL_CONFIG_BACKUP_BUF_LEN];

static void poll_backup_image(struct PlUi *ui) {
    // pl_ui_backup_image returns the length once per prepare (0 = unchanged,
    // not prepared, or cap too small), so this is a cheap no-op on every other
    // host op.
    size_t len = pl_ui_backup_image(ui, s_backup_scratch, PL_CFG_BACKUP_MAX_LEN);
    if (len == 0 || len > PL_CONFIG_BACKUP_BUF_LEN) {
        return;
    }
    uint32_t irq_state = save_and_disable_interrupts();
    memcpy(s_backup_buf, s_backup_scratch, len);
    s_backup_len = (uint16_t)len;
    restore_interrupts(irq_state);
    pl_log("usb-config: backup image published (%u bytes)\r\n", (unsigned)len);
}

// --- bead pico-link-jyhk.4: GET_TELEMETRY (0x03) / GET_INFO (0x04) ---
// ADA DESIGN comment on pico-link-jyhk.1, sections 3-5.
//
// s_telemetry_buf/s_telemetry_len are published by
// pl_config_itf_poll_telemetry (thread context, main.c's superloop) under
// save_and_disable_interrupts and read directly by
// configd_control_xfer_cb's GET_TELEMETRY SETUP handler (IRQ context) --
// the same "writer excludes the IRQ, IRQ needs no lock" pattern as
// s_status/set_status above. configd_init (below) seeds both with a
// synthesized proto-1, snap_seq-0 "not ready" header at the full current
// wire length -- NOT the zero-length reply plain static zero-init would
// give (bead pico-link-s6hh: a 0-byte reply looked like a short/malformed
// transfer to the web companion for the ~10s before the first real
// snapshot, rather than the documented not-ready state; core's snap_seq
// field reads 0 until the first successful encode -- see
// App::telemetry_snapshot's doc comment). After that seed, the reply is
// simply however-many-bytes have ever been published, with no separate
// "reset to not-ready after further idle" step -- a deliberate
// simplification of design section 3 flow (c): once a page has attached
// at least once, serving its last real (if stale) snapshot rather than
// re-synthesizing not-ready matches the design's own "self-heals, not a
// delta log" philosophy (section 2) more closely than inventing a second
// not-ready representation would.
#define PL_TELEMETRY_POLL_RECENCY_US (1000ull * 1000ull) // 1s, design sec 3 flow (b)
#define PL_TELEMETRY_GEN_INTERVAL_US (20ull * 1000ull)   // 20ms, design sec 3 flow (b)

static uint8_t s_telemetry_buf[PL_CONFIG_TELEMETRY_BUF_LEN];
static volatile uint16_t s_telemetry_len;
// Stamped by the IRQ-context GET_TELEMETRY SETUP handler on every poll;
// read by pl_config_itf_poll_telemetry (thread context) to gate
// generation on "polled within the last second". A torn 64-bit read on
// this 32-bit core can only misjudge staleness by at most one loop
// iteration -- never a correctness hazard, same reasoning pl_prio.h/
// pl_loop_prof.h already rely on for their own newest-snapshot counters.
static volatile uint64_t s_telemetry_last_poll_us;
// Which page the last SETUP asked for (only PL_TELEMETRY_PAGE_HOME exists
// today, but this keeps a future page-1 poll driving generation of the
// page actually requested, not always page 0).
static volatile uint8_t s_telemetry_requested_page;
// Thread-context only (both read and written exclusively from
// pl_config_itf_poll_telemetry, which main.c calls from a single
// superloop on core 0) -- no lock needed, same single-writer/single-reader
// reasoning as pl_loop_prof.h's own module doc.
static uint64_t s_telemetry_last_gen_us;

// Copies `len` bytes (capped to the buffer) into s_telemetry_buf under a
// short IRQ-disable critical section, then publishes the new length --
// same set_status pattern as above (usb_config_itf.c:59-63 in the module's
// original numbering), so configd_control_xfer_cb's SETUP handler (which
// runs as the excluded IRQ) can never observe a torn buffer/length pair.
static void generate_radio(struct PlUi *ui);

static void publish_telemetry(const uint8_t *buf, size_t len) {
    size_t copy_len = (len > PL_CONFIG_TELEMETRY_BUF_LEN) ? PL_CONFIG_TELEMETRY_BUF_LEN : len;
    uint32_t irq_state = save_and_disable_interrupts();
    memcpy(s_telemetry_buf, buf, copy_len);
    s_telemetry_len = (uint16_t)copy_len;
    restore_interrupts(irq_state);
}

void pl_config_itf_poll_telemetry(struct PlUi *ui) {
    uint64_t now_us = time_us_64();

    // Design sec 3 flow (b): "run only if the last poll was under 1s ago."
    // No page attached (or it stopped polling) -- zero cost, no Rust call.
    uint64_t last_poll_us = s_telemetry_last_poll_us;
    if (last_poll_us == 0 || (now_us - last_poll_us) > PL_TELEMETRY_POLL_RECENCY_US) {
        return;
    }

    // "...and at least 20ms have passed since the last generation."
    if ((now_us - s_telemetry_last_gen_us) < PL_TELEMETRY_GEN_INTERVAL_US) {
        return;
    }
    s_telemetry_last_gen_us = now_us;

    // Page 0 carries radio_rev; publish the matching radio snapshot first so a
    // host that reads GET_RADIO because the rev moved never gets an older one.
    generate_radio(ui);

    uint8_t page = s_telemetry_requested_page;
    uint8_t tmp[PL_CONFIG_TELEMETRY_BUF_LEN];
    size_t written = pl_ui_telemetry(ui, page, tmp, sizeof(tmp));
    if (written == 0) {
        // Unsupported page, or (structurally impossible here, since
        // sizeof(tmp) is PL_CONFIG_TELEMETRY_BUF_LEN) too small a buffer
        // -- see pl_ui_telemetry's own doc comment: "0 means don't
        // publish this poll." Leave whatever was previously published in
        // place.
        return;
    }

    publish_telemetry(tmp, written);
}

// --- bead pico-link-jyhk.21: GET_LIBRARY (0x05) ---
// design section 3/11 Task 4. Same publish/poll-recency shape as
// GET_TELEMETRY just above -- see that section's comment for the
// "self-heals, not a delta log" reasoning, which applies unchanged here.
static uint8_t s_library_buf[PL_CONFIG_LIBRARY_BUF_LEN];
static volatile uint16_t s_library_len;
// Stamped by the IRQ-context GET_LIBRARY SETUP handler on every poll --
// own recency tracker, independent of s_telemetry_last_poll_us, since a
// host could poll one page without the other.
static volatile uint64_t s_library_last_poll_us;
// Thread-context only, same single-writer/single-reader reasoning as
// s_telemetry_last_gen_us above.
static uint64_t s_library_last_gen_us;

static void publish_library(const uint8_t *buf, size_t len) {
    size_t copy_len = (len > PL_CONFIG_LIBRARY_BUF_LEN) ? PL_CONFIG_LIBRARY_BUF_LEN : len;
    uint32_t irq_state = save_and_disable_interrupts();
    memcpy(s_library_buf, buf, copy_len);
    s_library_len = (uint16_t)copy_len;
    restore_interrupts(irq_state);
}

void pl_config_itf_poll_library(struct PlUi *ui) {
    uint64_t now_us = time_us_64();

    uint64_t last_poll_us = s_library_last_poll_us;
    if (last_poll_us == 0 || (now_us - last_poll_us) > PL_TELEMETRY_POLL_RECENCY_US) {
        return;
    }

    if ((now_us - s_library_last_gen_us) < PL_TELEMETRY_GEN_INTERVAL_US) {
        return;
    }
    s_library_last_gen_us = now_us;

    uint8_t tmp[PL_CONFIG_LIBRARY_BUF_LEN];
    size_t written = pl_ui_library(ui, tmp, sizeof(tmp));
    if (written == 0) {
        // Too-small buffer (structurally impossible here) OR the freshly
        // encoded library_rev is unchanged from the last publish -- see
        // pl_ui_library's own doc comment. Either way, leave whatever was
        // previously published in place.
        return;
    }

    publish_library(tmp, written);
}

// --- bead pico-link-jyhk.29: GET_RADIO (0x08) -- design section 13.4 ---
static uint8_t s_radio_buf[PL_CFG_RADIO_MAX_LEN];
static volatile uint16_t s_radio_len;
static volatile uint64_t s_radio_last_poll_us; // stamped by the GET_RADIO SETUP
static uint64_t s_radio_last_gen_us;           // thread context only

_Static_assert(PL_CFG_RADIO_MAX_LEN <= PL_CONFIG_LIBRARY_BUF_LEN, "radio snapshot must fit the shared reply buffer");

// Publishes a fresh snapshot if core's radio_rev moved (pl_ui_radio returns 0
// when unchanged, which leaves the published bytes in place).
static void generate_radio(struct PlUi *ui) {
    uint8_t tmp[PL_CFG_RADIO_MAX_LEN];
    size_t written = pl_ui_radio(ui, tmp, sizeof(tmp));
    if (written == 0 || written > sizeof(tmp)) {
        return;
    }
    uint32_t irq_state = save_and_disable_interrupts();
    memcpy(s_radio_buf, tmp, written);
    s_radio_len = (uint16_t)written;
    restore_interrupts(irq_state);
}

void pl_config_itf_poll_radio(struct PlUi *ui) {
    uint64_t now_us = time_us_64();

    uint64_t last_poll_us = s_radio_last_poll_us;
    if (last_poll_us == 0 || (now_us - last_poll_us) > PL_TELEMETRY_POLL_RECENCY_US) {
        return;
    }

    if ((now_us - s_radio_last_gen_us) < PL_TELEMETRY_GEN_INTERVAL_US) {
        return;
    }
    s_radio_last_gen_us = now_us;

    generate_radio(ui);
}

// --- bead pico-link-jyhk.21: preview lease -- design section 7 ---
//
// Stamped by configd_control_xfer_cb on EVERY iface-6 SETUP (all seven
// requests, not just GET_TELEMETRY), thread-context read only by
// pl_config_itf_poll_preview_lease. No lock: same "at most one loop
// iteration of slop, never a correctness hazard" reasoning as
// s_telemetry_last_poll_us above -- ending a preview one iteration late
// or early is not a safety issue.

static volatile uint64_t s_last_host_setup_us;
// True once pl_ui_host_lease_expired has already been called for the
// CURRENT idle period -- reset to false by every fresh SETUP stamp, so a
// long idle stretch calls it exactly once, not every superloop iteration.
static volatile bool s_preview_lease_notified;
// Bead pico-link-vu67.7: set by configd_reset (IRQ context, which must never
// call Rust) when the configuration resets (bus reset / unplug / re-enumerate);
// pl_config_itf_poll_preview_lease (thread context) then drops any
// preview/scan/restore-staging lease immediately instead of waiting 2 s.
static volatile bool s_reset_lease_pending;

// Last USB stamp, kept apart so a BLE link drop can tell whether a USB page is
// still the present host (l838.3).
#if PL_BLE_CONTROL
static volatile uint64_t s_last_usb_setup_us;
#endif

static void stamp_host_setup(pl_cfg_transport_t transport) {
    uint64_t now = time_us_64();
    s_last_host_setup_us = now;
#if PL_BLE_CONTROL
    if (transport == PL_CFG_XPORT_USB) {
        s_last_usb_setup_us = now;
    }
#endif
    s_preview_lease_notified = false;
}

void pl_config_itf_poll_preview_lease(struct PlUi *ui) {
    static pl_host_lease_t s_lease;
    pl_host_lease_track(&s_lease, pl_bt_inquiry_active(), time_us_64());
    if (s_reset_lease_pending) {
        s_reset_lease_pending = false;
        pl_ui_host_lease_expired(ui);
        s_preview_lease_notified = true;
        return;
    }
    uint64_t last = s_last_host_setup_us;
    // last == 0: no iface-6 SETUP has EVER landed -- nothing to expire.
    if (last == 0 || s_preview_lease_notified) {
        return;
    }
    if (pl_host_lease_lapsed(&s_lease, last, time_us_64())) {
        pl_ui_host_lease_expired(ui);
        s_preview_lease_notified = true;
    }
}

// Builds the "not ready" GET_TELEMETRY reply -- a proto-1 header
// (proto/page/len) with snap_seq (and everything after it) zeroed, at the
// full current wire length. Published by configd_init below in place of
// s_telemetry_len == 0 (bead pico-link-s6hh: replying zero bytes for ~10s
// after boot looked like a short/malformed reply to the web companion
// rather than the documented "not ready" state -- ADA DESIGN comment on
// pico-link-jyhk.1, core/src/app/telemetry.rs's module doc: "snap_seq ...
// `0` means not ready"). No Rust call: this is plain bytes, matching the
// same "C only copies opaque bytes" discipline the SETUP handler itself
// already follows.
static void publish_telemetry_not_ready(void) {
    uint8_t tmp[PL_CFG_HOME_SNAPSHOT_LEN];
    memset(tmp, 0, sizeof(tmp));
    tmp[PL_CFG_TELEMETRY_OFF_PROTO] = PL_CFG_TELEMETRY_PROTO_VERSION;
    tmp[PL_CFG_TELEMETRY_OFF_PAGE] = PL_TELEMETRY_PAGE_HOME;
    tmp[PL_CFG_TELEMETRY_OFF_LEN] = (uint8_t)(PL_CFG_HOME_SNAPSHOT_LEN & 0xFFu);
    tmp[PL_CFG_TELEMETRY_OFF_LEN + 1] = (uint8_t)((PL_CFG_HOME_SNAPSHOT_LEN >> 8) & 0xFFu);
    publish_telemetry(tmp, sizeof(tmp));
}

// Set by the ENTER_ESP_UPDATER SETUP handler (IRQ context), consumed by
// pl_config_itf_poll_esp_updater_entry (thread context).
static volatile bool s_enter_esp_updater;

void pl_config_itf_poll_esp_updater_entry(void) {
    if (!s_enter_esp_updater) {
        return;
    }
    s_enter_esp_updater = false;
    pl_log("usb-config: ENTER_ESP_UPDATER accepted -- rebooting into updater mode\r\n");
    pl_esp_updater_request_entry();
}

// The critical section the pure mailbox logic runs under (see
// cfg_router_logic.h): the same IRQ-disable pattern the publish_* writers use.
uint32_t pl_cfg_irq_save(void) {
    return save_and_disable_interrupts();
}

void pl_cfg_irq_restore(uint32_t state) {
    restore_interrupts(state);
}

void pl_cfg_router_init(void) {
    pl_mbx_init(&s_mbx);
    set_status((pl_cfg_status_wire_t){ .state = PL_CFG_STATE_IDLE });
    publish_telemetry_not_ready();
    s_telemetry_last_poll_us = 0;
    s_telemetry_last_gen_us = 0;
    s_telemetry_requested_page = PL_TELEMETRY_PAGE_HOME;
    s_library_len = 0;
    s_library_last_poll_us = 0;
    s_library_last_gen_us = 0;
    s_radio_len = 0;
    s_radio_last_poll_us = 0;
    s_radio_last_gen_us = 0;
    s_op_status_len = 0;
    s_backup_len = 0;
    s_reset_lease_pending = false;
    s_last_host_setup_us = 0;
#if PL_BLE_CONTROL
    s_last_usb_setup_us = 0;
#endif
    s_preview_lease_notified = false;
}

void pl_cfg_transport_reset(pl_cfg_transport_t transport) {
    pl_mbx_drop_owner(&s_mbx, transport);
    if (transport == PL_CFG_XPORT_USB) {
        s_reset_lease_pending = true;
    }
#if PL_BLE_CONTROL
    else if (time_us_64() - s_last_usb_setup_us > PL_HOST_LEASE_US) {
        // BLE link drop (l838.3): revert previews at once, exactly like a USB
        // reset -- but only if no USB page stamped within the lease period, so
        // unplugging a phone never ends a USB page's preview.
        s_reset_lease_pending = true;
    }
#endif
}

void pl_cfg_out_abort(pl_cfg_transport_t transport) {
    pl_mbx_abort_owner(&s_mbx, transport);
}

bool pl_cfg_out_refresh(pl_cfg_transport_t transport) {
    return pl_mbx_refresh(&s_mbx, transport, time_us_64());
}

bool pl_cfg_out_owned(pl_cfg_transport_t transport) {
    return pl_mbx_claimed_by(&s_mbx, transport);
}

pl_cfg_status_t pl_cfg_out_complete(pl_cfg_transport_t transport, uint8_t request, uint16_t len) {
    // The HOST_OP op byte only exists once the payload has arrived, so the
    // per-transport allow list for HOST_OP is checked here, before the
    // superloop can see the request.
    if (request == PL_CFG_REQ_HOST_OP && len >= 2 && !pl_cfg_xport_allows(transport, request, s_mailbox_buf[1])) {
        (void)pl_mbx_abort_owner(&s_mbx, transport);
        return PL_CFG_ST_USB_ONLY;
    }
    // Bead pico-link-l838.22.4: a phone can only turn Phone control Off (op 31 On over
    // BLE is refused, so the Off drop window cannot be cancelled by the phone).
    if (request == PL_CFG_REQ_HOST_OP && pl_cfg_ble_phone_control_refused(transport, s_mailbox_buf, len)) {
        pl_log("ble: op 31 On over BLE refused\r\n");
        (void)pl_mbx_abort_owner(&s_mbx, transport);
        return PL_CFG_ST_REFUSED;
    }
#if PL_BLE_CONTROL
    // Bead pico-link-l838.11 (and f1rf.16.8 for op 32): op 27 is allowed over BLE but rate-limited by
    // uptime (usb_class_logic.h) so a phone cannot reboot-loop the dongle.
    if (transport == PL_CFG_XPORT_BLE && request == PL_CFG_REQ_HOST_OP && len >= 2 &&
        (s_mailbox_buf[1] == PL_CFG_HOST_OP_SET_USB_CLASS || s_mailbox_buf[1] == PL_CFG_HOST_OP_SET_USB_HIRES)) {
        pl_uc_ble_refusal_t why = pl_uc_ble_switch_refusal((uint32_t)(time_us_64() / 1000u));
        if (why != PL_UC_BLE_OK) {
            pl_log("usb-class: BLE op %u refused (%d)\r\n", (unsigned)s_mailbox_buf[1], (int)why);
            (void)pl_mbx_abort_owner(&s_mbx, transport);
            return PL_CFG_ST_REFUSED;
        }
    }
#endif
    if (request == PL_CFG_REQ_IMPORT_PRESET) {
        // BUSY is set here, before the mailbox turns PENDING, not just by the
        // superloop: the ACK completes before the host can issue its next
        // SETUP, so a GET_STATUS in the gap before pl_config_itf_poll picks
        // the import up must not see the *previous* import's final status.
        // set_status disables interrupts around its own write and is the only
        // other writer of s_status.
        set_status((pl_cfg_status_wire_t){ .state = PL_CFG_STATE_BUSY });
    }
    // HOST_OP has no GET_STATUS-style BUSY: the host polls GET_OP_STATUS.
    return pl_mbx_commit(&s_mbx, transport, len) ? PL_CFG_ST_OK : PL_CFG_ST_STALL;
}

static pl_cfg_result_t stall(void) {
    return (pl_cfg_result_t){ .status = PL_CFG_ST_STALL };
}

static pl_cfg_result_t reply(const void *src, uint16_t have, uint16_t wLength, uint8_t *buf, uint16_t cap) {
    uint16_t n = pl_cfg_clamp_reply(have, wLength, cap);
    memcpy(buf, src, n);
    return (pl_cfg_result_t){ .status = PL_CFG_ST_OK, .len = n };
}

pl_cfg_result_t pl_cfg_route(
    pl_cfg_transport_t transport, uint8_t request, pl_cfg_dir_t dir, uint16_t wValue, uint16_t wLength,
    uint8_t *reply_buf, uint16_t reply_cap
) {
    // A new request from a serialised transport (USB EP0; one BLE request in
    // flight per link) means any OUT it left half-received was abandoned by the
    // host: drop that stale claim, or it would starve the other transport.
    pl_mbx_abort_owner(&s_mbx, transport);

    // Host-lease stamping decision (l838.10): stamped for EVERY transport. A
    // phone over BLE editing a preview is as much a present host as the web
    // page over USB, and the lease exists to revert preview state when the
    // controlling host goes away. The cost: BLE traffic that is not host
    // intent (keepalives, a notification subscribe) would hold a preview open,
    // so the BLE shell must call pl_cfg_route() only for real requests, never
    // for link housekeeping. Only a USB reset reverts at once
    // (pl_cfg_transport_reset sets s_reset_lease_pending for USB only); a BLE
    // link drop just stops stamping and the lease lapses on its normal timeout.
    // l838.3 may extend the reset path to BLE if that proves too slow.
    // Every request counts as a present host for the preview lease, including
    // ones that go on to stall (a confused host is still a present host).
    stamp_host_setup(transport);

    // Per-transport allow list (design section 4). HOST_OP is checked again at
    // out_complete, once its op byte has arrived.
    if (!pl_cfg_xport_allows(transport, request, 0)) {
        return (pl_cfg_result_t){ .status = PL_CFG_ST_USB_ONLY };
    }

    pl_cfg_action_t act =
        pl_cfg_decide(request, dir, wValue, wLength, PL_ESP_UPDATER_ENTRY_ALLOWED != 0, PL_ESP_UPD_ENTER_WVALUE);

    switch (act) {
    case PL_CFG_ACT_OUT_IMPORT:
    case PL_CFG_ACT_OUT_HOST_OP:
        if (!pl_mbx_try_claim(&s_mbx, transport, request, time_us_64())) {
            pl_log_locked(
                "usb-config: %s SETUP stalled (pending=%d wLength=%u)\r\n",
                request == PL_CFG_REQ_IMPORT_PRESET ? "IMPORT_PRESET" : "HOST_OP", 1, (unsigned)wLength
            );
            return (pl_cfg_result_t){ .status = PL_CFG_ST_BUSY };
        }
        return (pl_cfg_result_t){ .status = PL_CFG_ST_OK, .out_buf = s_mailbox_buf, .len = wLength };

    case PL_CFG_ACT_GET_STATUS:
        // Plain read: the writer (set_status) excludes IRQs while it writes, so
        // this is always a complete snapshot.
        return reply(&s_status, (uint16_t)sizeof(s_status), wLength, reply_buf, reply_cap);

    case PL_CFG_ACT_GET_TELEMETRY: {
        // Stamp poll-recency + requested page BEFORE copying the reply. NO
        // pl_log in this path.
        s_telemetry_last_poll_us = time_us_64();
        s_telemetry_requested_page = (uint8_t)(wValue & 0xFFu);
        // A short (possibly zero-length) reply before the first generation is
        // legal, not a stall.
        return reply(s_telemetry_buf, s_telemetry_len, wLength, reply_buf, reply_cap);
    }

    case PL_CFG_ACT_GET_INFO: {
        // Static configuration plus the USB class state (info_ver 6): no Rust
        // call, and the class snapshot is a short interrupt-disabled copy.
        pl_cfg_info_wire_t info;
        memset(&info, 0, sizeof(info));
        const char *version = PL_FW_VERSION_STRING;
        size_t version_len = strnlen(version, sizeof(info.version));

        info.info_ver = PL_CFG_INFO_VERSION;
        info.import_proto = PL_CFG_IMPORT_PROTO_VERSION;
        info.status_ver = PL_CFG_STATUS_VERSION;
        info.telemetry_proto = PL_CFG_TELEMETRY_PROTO_VERSION;
        info.telemetry_page_mask = PL_CFG_TELEMETRY_PAGE_MASK;
        info.version_len = (uint8_t)version_len;
        memcpy(info.version, version, version_len);
        // info_ver 2 append (bead pico-link-jyhk.21, design sec 8).
        info.lib_proto = PL_CFG_LIB_PROTO_VERSION;
        info.op_proto = PL_CFG_OP_PROTO_VERSION;
        info.mailbox_len = PL_CONFIG_MAILBOX_LEN;
        info.op_mask = pl_cfg_xport_op_mask(transport, PL_CFG_OP_MASK);
#if PL_BLE_CONTROL
        // Bead pico-link-l838.6.1: PHONE_ALLOW/PHONE_FORGET are compile-time in the
        // mask but only real when the controller does LE (an ESP32 on the BR/EDR-only
        // 1.1.0 image does not).
        if (!pl_ble_control_le_ok()) {
            info.op_mask &= ~((1u << 28) | (1u << 29) | (1u << 31));
        }
#endif
        info.library_max_len = PL_CFG_LIBRARY_MAX_LEN;
        // info_ver 3 append (bead pico-link-vu67.7).
        info.backup_max_len = PL_CFG_BACKUP_MAX_LEN;
        // info_ver 4 append (bead pico-link-1q4u.19).
        info.features = (PL_BOARD_HAS_VOICE ? PL_CFG_FEATURE_VOICE : 0) |
                        (PL_BOARD_HAS_ESP32 ? PL_CFG_FEATURE_ESP_UPDATER : 0) |
                        (PL_BOARD_HAS_BOOTSEL_BUTTON ? PL_CFG_FEATURE_HW_BUTTON : 0) |
                        (PL_BOARD_HAS_DISPLAY ? 0 : PL_CFG_FEATURE_HEADLESS) |
                        (PL_BLE_CONTROL ? PL_CFG_FEATURE_BLE : 0);
#if PL_BLE_CONTROL
        if (!pl_ble_control_le_ok()) {
            info.features &= (uint8_t)~PL_CFG_FEATURE_BLE;
        }
#endif
        if (transport == PL_CFG_XPORT_BLE) {
            info.features &= (uint8_t)~PL_CFG_FEATURE_ESP_UPDATER;
        }
        // info_ver 5 append (bead pico-link-jyhk.29).
        info.radio_proto = PL_CFG_RADIO_PROTO_VERSION;
        info.radio_max_len = PL_CFG_RADIO_MAX_LEN;
        // info_ver 6 append (bead pico-link-53wk.3).
        bool uc_result_pending;
        {
            pl_usb_class_status_t uc;
            pl_usb_class_status(&uc);
            const pl_uc_state_t st = {.committed = uc.committed, .trial = uc.trial, .trial_attempts = uc.trial_attempts, .last_result = uc.last_result};
            uint8_t f[4];
            uc_result_pending = pl_uc_info_fields(&st, uc.active, f);
            info.usb_class_active = f[0];
            info.usb_class_committed = f[1];
            info.usb_class_trial = f[2];
            info.usb_class_last_result = f[3];
            info.usb_modes_supported = (uint8_t)PL_UC_MODES_SUPPORTED;
            // info_ver 10 append (bead pico-link-f1rf.6).
            info.usb_class_last_trial = uc.last_result == PL_UC_RESULT_REVERTED ? uc.last_trial : 0u;
            // info_ver 12 append (bead pico-link-f1rf.16.8).
            info.usb_hires = uc.hires;
        }
        // info_ver 7 fields (bead pico-link-l838.3), unconditional from v8: the
        // BLE values stay 0 (from the memset) when BLE is not built.
        info.transport = (uint8_t)transport;
#if PL_BLE_CONTROL
        if (pl_ble_control_le_ok()) {
            info.ble_proto = PL_BLE_PROTO;
            info.phone_max = PL_BLE_PHONE_MAX;
        }
#endif
        // info_ver 8 append (bead pico-link-l9py.3). Read-only, so not filtered
        // per transport.
        {
            char esp_ver[32] = {0};
            int esp_ver_state = PL_CFG_ESP_VER_UNKNOWN;
#if PL_BOARD_HAS_ESP32
            esp_ver_state = (int)pl_esp_version_get(esp_ver);
#endif
            pl_cfg_info_esp_fields(PL_BOARD_HAS_ESP32 != 0, esp_ver_state, esp_ver, &info.esp_state, &info.esp_version_len, info.esp_version);
        }
        // info_ver 9 append (bead pico-link-dag6.6). Read-only: the setting and the
        // personality being presented right now.
        info.usb_hide = (uint8_t)((pl_usb_hide_enabled() ? PL_CFG_USB_HIDE_ENABLED : 0u) | (pl_usb_presence_hidden() ? PL_CFG_USB_HIDE_HIDDEN : 0u));
        // info_ver 11 append (bead pico-link-l838.22.4). Zero where BLE control is not built.
#if PL_BLE_CONTROL
        // Without LE the setting reads as unavailable (0), like a build without BLE.
        if (pl_ble_control_le_ok()) {
            info.phone_control = (uint8_t)((pl_ble_control_enabled() ? PL_CFG_PHONE_CONTROL_ON : 0u) |
                                           (pl_ble_control_confirm_pending() ? PL_CFG_PHONE_CONTROL_CONFIRM : 0u));
        }
#endif
        pl_cfg_result_t r = reply(&info, (uint16_t)sizeof(info), wLength, reply_buf, reply_cap);
        // Only a reply long enough to carry last_result consumes the one-shot.
        // (Set at build time, not at the status stage: delivery is not
        // observable here; a lost reply costs one repeat of the result.)
        // USB only (bead pico-link-l838.11, I3): a BLE read must not eat the
        // result before the USB-side web/screen has shown it.
        if (uc_result_pending && transport == PL_CFG_XPORT_USB &&
            pl_uc_info_reply_carries_result(r.len, (uint16_t)(offsetof(pl_cfg_info_wire_t, usb_class_last_result) + 1u))) {
            pl_usb_class_note_result_read();
        }
        return r;
    }

    case PL_CFG_ACT_GET_LIBRARY:
        // Stamp poll-recency BEFORE copying, same as GET_TELEMETRY.
        s_library_last_poll_us = time_us_64();
        return reply(s_library_buf, s_library_len, wLength, reply_buf, reply_cap);

    case PL_CFG_ACT_GET_RADIO:
        s_radio_last_poll_us = time_us_64();
        return reply(s_radio_buf, s_radio_len, wLength, reply_buf, reply_cap);

    case PL_CFG_ACT_GET_BACKUP: {
        // wValue = byte offset into the published image; zero-length (legal)
        // at/after the end.
        uint16_t image_len = s_backup_len;
        if (wValue >= image_len) {
            return (pl_cfg_result_t){ .status = PL_CFG_ST_OK, .len = 0 };
        }
        return reply(s_backup_buf + wValue, (uint16_t)(image_len - wValue), wLength, reply_buf, reply_cap);
    }

    case PL_CFG_ACT_GET_OP_STATUS:
        // Plain read of bytes published by pl_config_itf_poll_host_op.
        return reply(s_op_status_buf, s_op_status_len, wLength, reply_buf, reply_cap);

    case PL_CFG_ACT_ENTER_ESP_UPDATER:
        s_enter_esp_updater = true;
        return (pl_cfg_result_t){ .status = PL_CFG_ST_OK, .len = 0 };

    case PL_CFG_ACT_STALL:
    default:
        break;
    }

    if (request == PL_CFG_REQ_ENTER_ESP_UPDATER && dir == PL_CFG_DIR_OUT) {
        pl_log_locked(
            "usb-config: ENTER_ESP_UPDATER refused (allowed=%d wValue=0x%04x wLength=%u)\r\n",
            (int)PL_ESP_UPDATER_ENTRY_ALLOWED, (unsigned)wValue, (unsigned)wLength
        );
    } else if ((request == PL_CFG_REQ_IMPORT_PRESET || request == PL_CFG_REQ_HOST_OP) && dir == PL_CFG_DIR_OUT) {
        pl_log_locked(
            "usb-config: %s SETUP stalled (pending=%d wLength=%u)\r\n",
            request == PL_CFG_REQ_IMPORT_PRESET ? "IMPORT_PRESET" : "HOST_OP", (int)(s_mbx.state != PL_MBX_FREE),
            (unsigned)wLength
        );
    }
    return stall();
}
