// Pico Link firmware -- bead pico-link-24wp.19: "Pico Link Now Playing"
// class driver (iface 7). Module doc, wire, context and buffer-ownership
// contract: usb_np_itf.h. Class-driver skeleton follows usb_config_itf.c.

#include "usb_np_itf.h"

#include <stdbool.h>
#include <stddef.h>
#include <string.h>

#include "tusb.h"

#include "hardware/sync.h"
#include "pico/rand.h"
#include "pico/time.h"

#include "pico_link_ui.h"
#include "psram.h"
#include "usb_descriptors.h"
#include "usb_pump.h"

#ifndef PL_NP_TEST_ART_W
#define PL_NP_TEST_ART_W 0
#endif
#ifndef PL_NP_TEST_ART_H
#define PL_NP_TEST_ART_H 0
#endif

#define PL_NP_LEASE_US          3000000u
#define PL_NP_STATUS_FAST_US    2000u
#define PL_NP_STATUS_SLOW_US    250000u
#define PL_NP_SUMMARY_US        1000000u
#define PL_NP_REJECT_LOG_US     1000000u

static uint8_t itf_num;

// --- the ordered SRAM ring (IRQ writes slots, superloop drains) ---
typedef struct {
    uint8_t data[PL_NP_ART_CHUNK_LEN] __attribute__((aligned(4)));
    uint16_t len;
    uint16_t idx;
    uint8_t kind; // PL_NP_REQ_PUT or PL_NP_REQ_ART_CHUNK
} np_slot_t;

static np_slot_t s_ring[PL_NP_RING_SLOTS];
static volatile uint32_t s_wr; // written only by the IRQ side (ACK stage)
static volatile uint32_t s_rd; // written only by the superloop
static volatile bool s_pending_valid; // a data stage into slot s_wr is in flight

// --- IRQ-visible state ---
static volatile uint32_t s_setup_seq; // bumped on every iface-7 SETUP
static volatile bool s_link_lost;
static volatile bool s_rx_open;
static volatile uint32_t s_rx_total;
static uint8_t s_status[PL_NP_STATUS_LEN];
static volatile uint16_t s_status_len;
// IRQ-context counters (read by the poll for the summary line).
static volatile uint32_t s_c_stall_full, s_c_stall_bad, s_c_setups;
static volatile uint32_t s_c_hwm;

// --- superloop-only state ---
static bool s_configured;
static bool s_first_status;
static uint32_t s_setup_seen;
static uint64_t s_last_setup_us;
static uint64_t s_status_gen_us;
static volatile uint16_t s_settings_packed = 0x100; // bit8 = "none noted yet" -> defaults (home block on)
static uint16_t s_settings_applied = 0xFFFF;
static uint32_t s_boot_id;
static int8_t s_disp_idx = -1; // displayed PSRAM buffer, -1 none
static uint8_t s_rx_idx = 0;   // receive PSRAM buffer
static uint16_t s_rx_xfer;
static uint64_t s_rx_start_us;
static uint32_t s_commit_seq;
static uint16_t s_disp_xfer;
static uint32_t s_disp_len;
static uint32_t s_c_put_ok, s_c_put_rej, s_c_chunk_ok, s_c_chunk_rej, s_c_chunk_drop, s_c_commits, s_c_aborts;
static uint32_t s_logged_sum;
static uint64_t s_last_summary_us, s_last_reject_log_us;
static uint32_t s_suppressed_rejects;

static uint8_t s_reply[PL_NP_STATUS_LEN];

// ---------------------------------------------------------------- IRQ side

static void npd_init(void) {
    s_wr = s_rd = 0;
    s_pending_valid = false;
    s_status_len = 0;
}

static void npd_reset(uint8_t __unused rhport) {
    itf_num = 0;
    s_pending_valid = false;
    s_link_lost = true; // bus reset: helper is gone until it says HELLO again
}

static uint16_t npd_open(uint8_t __unused rhport, tusb_desc_interface_t const *itf_desc, uint16_t max_len) {
    TU_VERIFY(TUSB_CLASS_VENDOR_SPECIFIC == itf_desc->bInterfaceClass &&
              PL_NP_INTERFACE_SUBCLASS == itf_desc->bInterfaceSubClass &&
              PL_NP_INTERFACE_PROTOCOL == itf_desc->bInterfaceProtocol, 0);
    uint16_t const drv_len = sizeof(tusb_desc_interface_t);
    TU_VERIFY(max_len >= drv_len, 0);
    itf_num = itf_desc->bInterfaceNumber;
    pl_log("usb-np: itf bound itf=%u\r\n", (unsigned)itf_num);
    return drv_len;
}

void tud_umount_cb(void) { s_link_lost = true; }
void tud_suspend_cb(bool __unused remote_wakeup_en) { s_link_lost = true; }

// IRQ context. Integer checks and byte copies only; never calls Rust and
// never touches PSRAM.
static bool npd_control_xfer_cb(uint8_t rhport, uint8_t stage, tusb_control_request_t const *request) {
    if (request->wIndex != itf_num) {
        return false;
    }
    if (request->bmRequestType_bit.type != TUSB_REQ_TYPE_CLASS ||
        request->bmRequestType_bit.recipient != TUSB_REQ_RCPT_INTERFACE) {
        return false;
    }

    if (stage == CONTROL_STAGE_SETUP) {
        s_c_setups++;
        s_setup_seq++;
        uint32_t wr = s_wr;
        uint32_t used = wr - s_rd;
        if (used > s_c_hwm) {
            s_c_hwm = used;
        }

        if (request->bRequest == PL_NP_REQ_GET_STATUS && request->bmRequestType_bit.direction == TUSB_DIR_IN) {
            uint32_t irq = save_and_disable_interrupts();
            uint16_t n = s_status_len;
            memcpy(s_reply, s_status, n);
            restore_interrupts(irq);
            if (n > request->wLength) {
                n = request->wLength;
            }
            return tud_control_xfer(rhport, request, s_reply, n);
        }

        if (request->bmRequestType_bit.direction != TUSB_DIR_OUT) {
            return false;
        }

        if (request->bRequest == PL_NP_REQ_PUT) {
            if (request->wLength < PL_NP_PUT_MIN_LEN || request->wLength > PL_NP_PUT_MAX_LEN) {
                s_c_stall_bad++;
                return false;
            }
        } else if (request->bRequest == PL_NP_REQ_ART_CHUNK) {
            uint32_t total = s_rx_total;
            uint32_t off = (uint32_t)request->wValue * PL_NP_ART_CHUNK_LEN;
            if (!s_rx_open || request->wLength == 0 || request->wLength > PL_NP_ART_CHUNK_LEN ||
                off >= total || off + request->wLength > total) {
                s_c_stall_bad++;
                return false;
            }
        } else {
            return false;
        }

        if (used >= PL_NP_RING_SLOTS) {
            s_c_stall_full++;
            return false;
        }
        s_pending_valid = true;
        return tud_control_xfer(rhport, request, s_ring[wr % PL_NP_RING_SLOTS].data, request->wLength);
    }

    if (stage == CONTROL_STAGE_ACK) {
        if (s_pending_valid && request->bmRequestType_bit.direction == TUSB_DIR_OUT &&
            (request->bRequest == PL_NP_REQ_PUT || request->bRequest == PL_NP_REQ_ART_CHUNK)) {
            np_slot_t *s = &s_ring[s_wr % PL_NP_RING_SLOTS];
            s->kind = request->bRequest;
            s->len = request->wLength;
            s->idx = request->wValue;
            s_pending_valid = false;
            s_wr = s_wr + 1; // publish last: the superloop reads slot only after this
        }
        return true;
    }
    return true;
}

static bool npd_xfer_cb(uint8_t __unused rhport, uint8_t __unused ep_addr, xfer_result_t __unused result,
                        uint32_t __unused xferred_bytes) {
    return true;
}

static usbd_class_driver_t const _npd_driver = {
#if CFG_TUSB_DEBUG >= 2
    .name = "PL-NP",
#endif
    .init = npd_init,
    .reset = npd_reset,
    .open = npd_open,
    .control_xfer_cb = npd_control_xfer_cb,
    .xfer_cb = npd_xfer_cb,
    .sof = NULL,
};

usbd_class_driver_t const *pl_npd_driver(void) {
    return &_npd_driver;
}

// ------------------------------------------------------- superloop (thread)

bool pl_np_itf_art_capable(void) {
    return pl_psram_ok() && pl_psram_region(PL_PSRAM_ART0) != NULL && pl_psram_region(PL_PSRAM_ART1) != NULL;
}

void pl_np_itf_note_settings(uint8_t packed) {
    s_settings_packed = packed;
}

static uint8_t *rx_buf(void) {
    return pl_psram_region((pl_psram_region_t)(PL_PSRAM_ART0 + s_rx_idx));
}

static size_t rx_cap(void) {
    return pl_psram_region_size((pl_psram_region_t)(PL_PSRAM_ART0 + s_rx_idx));
}

static void apply_action(struct PlUi *ui, const PlNpAction *a, uint64_t now) {
    switch (a->kind) {
    case PL_NP_ACTION_OPEN_RX:
        if (!pl_np_itf_art_capable() || a->total_len == 0 || a->total_len > rx_cap()) {
            s_rx_open = false;
            pl_log("usb-np: OPEN_RX refused xfer=%u len=%lu (psram=%d cap=%lu)\r\n", (unsigned)a->xfer_id,
                   (unsigned long)a->total_len, (int)pl_np_itf_art_capable(), (unsigned long)rx_cap());
            break;
        }
        s_rx_xfer = a->xfer_id;
        s_rx_total = a->total_len;
        s_rx_open = true;
        s_rx_start_us = now;
        pl_log("usb-np: art open xfer=%u len=%lu buf=%u\r\n", (unsigned)a->xfer_id, (unsigned long)a->total_len,
               (unsigned)s_rx_idx);
        break;
    case PL_NP_ACTION_ABORT_RX:
        if (s_rx_open) {
            s_c_aborts++;
            pl_log("usb-np: art abort xfer=%u\r\n", (unsigned)s_rx_xfer);
        }
        s_rx_open = false;
        break;
    case PL_NP_ACTION_ART_COMMITTED: {
        // Core accepted ART_END. Swap roles, then hand core the new displayed
        // pointer (it drops its previous view inside the put call that returned
        // this action, so the old displayed buffer is free to receive next).
        uint8_t *committed = rx_buf();
        s_rx_open = false;
        s_disp_idx = (int8_t)s_rx_idx;
        s_rx_idx = (uint8_t)(1 - s_disp_idx);
        bool ok = pl_ui_np_art_committed(ui, a->xfer_id, committed, a->total_len);
        s_commit_seq++;
        s_disp_xfer = a->xfer_id;
        s_disp_len = a->total_len;
        s_c_commits++;
        uint32_t ms = (uint32_t)((now - s_rx_start_us) / 1000u);
        uint32_t kbps = ms ? (uint32_t)(((uint64_t)a->total_len * 1000u / ms) / 1024u) : 0;
        pl_log("usb-np: art committed xfer=%u %ux%u %lu B in %lu ms = %lu KB/s view=%d\r\n", (unsigned)a->xfer_id,
               (unsigned)a->w, (unsigned)a->h, (unsigned long)a->total_len, (unsigned long)ms,
               (unsigned long)kbps, (int)ok);
        break;
    }
    default:
        break;
    }
}

bool pl_np_itf_set_art_wanted(struct PlUi *ui, uint16_t w, uint16_t h) {
    if (w != 0 && h != 0) {
        if (!pl_np_itf_art_capable() || (uint32_t)w * h * 2u > pl_psram_region_size(PL_PSRAM_ART0)) {
            return false;
        }
    }
    PlNpAction a;
    uint8_t err = pl_ui_np_set_art_wanted(ui, w, h, &a);
    apply_action(ui, &a, time_us_64());
    return err == 0;
}

const uint8_t *pl_np_itf_displayed_art(size_t *len_bytes, uint16_t *xfer_id, uint32_t *commit_seq) {
    if (commit_seq) *commit_seq = s_commit_seq;
    if (s_disp_idx < 0) {
        if (len_bytes) *len_bytes = 0;
        return NULL;
    }
    if (len_bytes) *len_bytes = s_disp_len;
    if (xfer_id) *xfer_id = s_disp_xfer;
    return pl_psram_region((pl_psram_region_t)(PL_PSRAM_ART0 + s_disp_idx));
}

static void note_reject(const char *what, uint8_t err, uint64_t now) {
    if (now - s_last_reject_log_us >= PL_NP_REJECT_LOG_US) {
        pl_log("usb-np: %s rejected err=%u (+%lu suppressed)\r\n", what, (unsigned)err,
               (unsigned long)s_suppressed_rejects);
        s_last_reject_log_us = now;
        s_suppressed_rejects = 0;
    } else {
        s_suppressed_rejects++;
    }
}

static void configure_from_settings(struct PlUi *ui) {
    uint16_t p = s_settings_packed;
    if (p == s_settings_applied) {
        return;
    }
    s_settings_applied = p;
    bool wants = (p & 0x100) ? true : (((p & 1) != 0) || (((p >> 5) & 7) != 0));
    pl_ui_np_configure(ui, s_boot_id, wants, false);
}

void pl_np_itf_poll(struct PlUi *ui) {
    uint64_t now = time_us_64();

    if (!s_configured) {
        s_configured = true;
        s_first_status = true;
        s_boot_id = get_rand_32() | 1u;
        s_setup_seen = s_setup_seq;
        configure_from_settings(ui);
        if (!pl_np_itf_art_capable()) {
            pl_log("usb-np: no PSRAM, art capability off\r\n");
        } else if (PL_NP_TEST_ART_W > 0 && PL_NP_TEST_ART_H > 0) {
            bool ok = pl_np_itf_set_art_wanted(ui, PL_NP_TEST_ART_W, PL_NP_TEST_ART_H);
            pl_log("usb-np: TEST art wanted %ux%u ok=%d\r\n", (unsigned)PL_NP_TEST_ART_W, (unsigned)PL_NP_TEST_ART_H,
                   (int)ok);
        }
        pl_log("usb-np: ready boot_id=%08lx\r\n", (unsigned long)s_boot_id);
    }
    configure_from_settings(ui);

    if (s_link_lost) {
        s_link_lost = false;
        uint32_t irq = save_and_disable_interrupts();
        s_rd = s_wr; // drop everything queued before the reset/suspend
        restore_interrupts(irq);
        s_rx_open = false;
        pl_ui_np_link_lost(ui);
        s_last_setup_us = 0;
    }

    uint32_t seq = s_setup_seq;
    if (seq != s_setup_seen) {
        s_setup_seen = seq;
        s_last_setup_us = now;
        pl_ui_np_touch(ui);
    }

    // Once per iteration, BEFORE this iteration's puts (FFI contract).
    PlNpAction act;
    if (pl_ui_np_take_action(ui, &act)) {
        apply_action(ui, &act, now);
    }

    while (s_rd != s_wr) {
        np_slot_t *s = &s_ring[s_rd % PL_NP_RING_SLOTS];
        if (s->kind == PL_NP_REQ_PUT) {
            PlNpAction a;
            uint8_t err = pl_ui_np_put(ui, s->data, s->len, &a);
            if (err == 0) {
                s_c_put_ok++;
            } else {
                s_c_put_rej++;
                note_reject("NP_PUT", err, now);
            }
            apply_action(ui, &a, now);
        } else if (!s_rx_open) {
            s_c_chunk_drop++;
        } else {
            uint8_t err = pl_ui_np_art_chunk(ui, s->idx, s->data, s->len, rx_buf(), rx_cap());
            if (err == 0) {
                s_c_chunk_ok++;
            } else {
                s_c_chunk_rej++;
                note_reject("ART_CHUNK", err, now);
            }
        }
        s_rd = s_rd + 1;
    }

    bool recent = s_last_setup_us != 0 && (now - s_last_setup_us) < (uint64_t)PL_NP_LEASE_US + 1000000u;
    uint32_t interval = recent ? PL_NP_STATUS_FAST_US : PL_NP_STATUS_SLOW_US;
    if (s_first_status || (now - s_status_gen_us) >= interval) {
        s_first_status = false;
        s_status_gen_us = now;
        uint8_t tmp[PL_NP_STATUS_LEN];
        if (pl_ui_np_status(ui, tmp, sizeof tmp) == PL_NP_STATUS_LEN) {
            uint32_t irq = save_and_disable_interrupts();
            memcpy(s_status, tmp, sizeof tmp);
            s_status_len = PL_NP_STATUS_LEN;
            restore_interrupts(irq);
        }
    }

    // Low-rate progress line: only when something happened since the last one.
    uint32_t sum = s_c_put_ok + s_c_put_rej + s_c_chunk_ok + s_c_chunk_rej + s_c_chunk_drop + s_c_stall_full +
                   s_c_stall_bad + s_c_commits + s_c_aborts;
    if (sum != s_logged_sum && (now - s_last_summary_us) >= PL_NP_SUMMARY_US) {
        s_logged_sum = sum;
        s_last_summary_us = now;
        pl_log("usb-np: put ok/rej=%lu/%lu chunk ok/rej/drop=%lu/%lu/%lu stall full/bad=%lu/%lu ring_hwm=%lu "
               "commits=%lu aborts=%lu setups=%lu\r\n",
               (unsigned long)s_c_put_ok, (unsigned long)s_c_put_rej, (unsigned long)s_c_chunk_ok,
               (unsigned long)s_c_chunk_rej, (unsigned long)s_c_chunk_drop, (unsigned long)s_c_stall_full,
               (unsigned long)s_c_stall_bad, (unsigned long)s_c_hwm, (unsigned long)s_c_commits,
               (unsigned long)s_c_aborts, (unsigned long)s_c_setups);
    }
}
