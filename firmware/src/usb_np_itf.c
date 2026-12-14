// Pico Link firmware -- bead pico-link-24wp.19: "Pico Link Now Playing"
// class driver (iface 7). Module doc, wire, context and buffer-ownership
// contract: usb_np_itf.h. Class-driver skeleton follows usb_config_itf.c.

#include "usb_np_itf.h"

#include <stdbool.h>
#include <stddef.h>
#include <string.h>

#include "tusb.h"
#include "device/dcd.h" // dcd_edpt_stall

#include "hardware/sync.h"
#include "pico/rand.h"
#include "pico/time.h"

#include "pico_link_ui.h"
#include "esp_updater.h"
#include "psram.h"
#include "usb_descriptors.h"
#include "usb_ep0_dbg.h"
#include "usb_pump.h"
#include "voice.h"


#define PL_NP_LEASE_US          3000000u
#define PL_NP_STATUS_FAST_US    2000u
#define PL_NP_STATUS_SLOW_US    250000u
#define PL_NP_SUMMARY_US        1000000u
#define PL_NP_REJECT_LOG_US     1000000u
// Longest a data stage is held for a ring slot before STALLing. Must stay under
// the helper's 500 ms control timeout (helper/src/transport.rs).
#define PL_NP_HOLD_MAX_US       300000u
// Ring drain cadence inside the superloop's pacing sleep during a receive.
#define PL_NP_IDLE_DRAIN_US     500u

#if PL_USB_EP0_OUT_DIRECT
// Bead pico-link-yw8j.3 (E2, sdk-patch 08, defined in usbd_control.c): the OUT
// data stage goes into the SRAM ring slot as one multi-packet DCD transfer
// continued in the USB ISR. Still SRAM only, never PSRAM/flash from IRQ; the
// slot is uncommitted until the ACK stage advances s_wr, so an aborted stage
// leaves nothing behind.
bool tud_control_xfer_out_direct(uint8_t rhport, const tusb_control_request_t *request, void *buffer, uint16_t len);
void pl_ep0_direct_counts(uint32_t *arms, uint32_t *done, uint32_t *fallbacks);
#endif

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

// Backpressure: an OUT request that arrived with the ring full. EP0 is left
// unarmed (the host sees NAKs) until pl_np_itf_usb_service() finds a slot.
// All of it is touched only in USB context (0xC0 worker), except s_hold, which
// the superloop reads to decide whether to kick the worker.
static volatile bool s_hold;
static tusb_control_request_t s_hold_req;
static uint8_t s_hold_rhport;
static uint32_t s_hold_setup_count;
static uint32_t s_hold_t0_us;
static volatile uint32_t s_c_held, s_c_hold_max_us;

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
static uint32_t s_rx_held0, s_rx_stall0, s_rx_fast0, s_rx_capped0; // counters at OPEN_RX
static uint32_t s_c_put_ok, s_c_put_rej, s_c_chunk_ok, s_c_chunk_rej, s_c_chunk_drop, s_c_commits, s_c_aborts;
#ifdef PL_NP_E0_TIMING
// Bead pico-link-yw8j.5: where an ART_CHUNK control transfer dies.
static volatile uint32_t s_c_ch_setup, s_c_ch_arm_ok, s_c_ch_arm_fail, s_c_ch_data, s_c_ch_ack;
#endif
static uint32_t s_logged_sum;
static uint64_t s_last_summary_us, s_last_reject_log_us;
static uint32_t s_suppressed_rejects;

static uint8_t s_reply[PL_NP_STATUS_LEN];

// ---------------------------------------------------------------- IRQ side

// Bus reset, unmount or suspend. Also ends voice mode (bead 1q4u.10): the
// call's audio has nowhere to go. Only records intent, so this context is
// fine; the voice tick closes SCO and releases A2DP, and nothing restarts it.
#ifdef PL_NP_E0_TIMING
// Bead pico-link-yw8j.2 (E0): per-chunk EP0 timing, written only from the USB
// IRQ (timer reads + stores, no logging), read at ART_END from the superloop.
#define E0_MAX_CHUNKS 256u
static uint16_t e0_sa[E0_MAX_CHUNKS];  // SETUP -> data-stage ACK, us (saturating)
static uint16_t e0_gap[E0_MAX_CHUNKS]; // previous chunk ACK -> this chunk SETUP, us
static uint16_t e0_runs[E0_MAX_CHUNKS]; // event-driven worker runs inside the data stage
static volatile uint32_t e0_n_sa, e0_n_gap, e0_chunks, e0_bytes;
static uint32_t e0_t_setup, e0_t_ack, e0_runs_setup, e0_drops0, e0_runs0;
static bool e0_have_ack;

static uint16_t e0_sat(uint32_t v) {
    return v > 0xFFFFu ? 0xFFFFu : (uint16_t)v;
}
static void e0_reset(void) {
    e0_n_sa = e0_n_gap = e0_chunks = e0_bytes = 0;
    e0_have_ack = false;
    pl_usb_pump_e0_counts(&e0_runs0, &e0_drops0);
}
static void e0_on_setup(void) {
    uint32_t now = time_us_32();
    uint32_t r, d;
    pl_usb_pump_e0_counts(&r, &d);
    if (e0_have_ack && e0_n_gap < E0_MAX_CHUNKS) {
        e0_gap[e0_n_gap++] = e0_sat(now - e0_t_ack);
    }
    e0_t_setup = now;
    e0_runs_setup = r;
}
static void e0_on_ack(uint16_t len) {
    uint32_t now = time_us_32();
    uint32_t r, d;
    pl_usb_pump_e0_counts(&r, &d);
    if (e0_n_sa < E0_MAX_CHUNKS) {
        e0_sa[e0_n_sa] = e0_sat(now - e0_t_setup);
        e0_runs[e0_n_sa] = e0_sat(r - e0_runs_setup);
        e0_n_sa++;
    }
    e0_chunks++;
    e0_bytes += len;
    e0_t_ack = now;
    e0_have_ack = true;
}
static void e0_sort(uint16_t *a, uint32_t n) {
    for (uint32_t i = 1; i < n; i++) {
        uint16_t v = a[i];
        uint32_t j = i;
        while (j > 0 && a[j - 1] > v) {
            a[j] = a[j - 1];
            j--;
        }
        a[j] = v;
    }
}
extern volatile unsigned int pl_ep_double_arm_count[32];
extern volatile unsigned int pl_ep_inactive_xfer_count[32];

// Bead pico-link-yw8j.5: one line that says where an ART_CHUNK control
// transfer got to. ep0 indices: 0 = EP0 OUT, 1 = EP0 IN.
static void pl_np_e0_counters(const char *why) {
    uint32_t da = 0, dd = 0, df = 0;
#if PL_USB_EP0_OUT_DIRECT
    pl_ep0_direct_counts(&da, &dd, &df);
#endif
    pl_log("usb-np: e0ctr %s direct=%d arms=%lu done=%lu fallbacks=%lu | ch setup=%lu arm_ok=%lu arm_fail=%lu "
           "data=%lu ack=%lu ok=%lu rej=%lu | setup_isr=%lu | dblarm0/1=%u/%u inact0/1=%u/%u\r\n",
           why ? why : "?", (int)PL_USB_EP0_OUT_DIRECT, (unsigned long)da, (unsigned long)dd, (unsigned long)df,
           (unsigned long)s_c_ch_setup, (unsigned long)s_c_ch_arm_ok, (unsigned long)s_c_ch_arm_fail,
           (unsigned long)s_c_ch_data, (unsigned long)s_c_ch_ack, (unsigned long)s_c_chunk_ok,
           (unsigned long)s_c_chunk_rej, (unsigned long)pl_usb_pump_setup_count(), pl_ep_double_arm_count[0],
           pl_ep_double_arm_count[1], pl_ep_inactive_xfer_count[0], pl_ep_inactive_xfer_count[1]);
}

static void e0_print(uint32_t total_ms) {
    uint32_t n = e0_n_sa, ng = e0_n_gap, r, d;
    pl_usb_pump_e0_counts(&r, &d);
    e0_sort(e0_sa, n);
    e0_sort(e0_gap, ng);
    e0_sort(e0_runs, n);
    pl_log("usb-np: e0 chunks=%lu bytes=%lu ms=%lu sa_us=%u/%u/%u gap_us=%u/%u/%u runs=%u/%u/%u"
           " runs_total=%lu dropped=%lu (min/med/max)\r\n",
           (unsigned long)e0_chunks, (unsigned long)e0_bytes, (unsigned long)total_ms,
           n ? e0_sa[0] : 0, n ? e0_sa[n / 2] : 0, n ? e0_sa[n - 1] : 0,
           ng ? e0_gap[0] : 0, ng ? e0_gap[ng / 2] : 0, ng ? e0_gap[ng - 1] : 0,
           n ? e0_runs[0] : 0, n ? e0_runs[n / 2] : 0, n ? e0_runs[n - 1] : 0,
           (unsigned long)(r - e0_runs0), (unsigned long)(d - e0_drops0));
#if PL_USB_EP0_OUT_DIRECT
    uint32_t da, dd, df;
    pl_ep0_direct_counts(&da, &dd, &df);
    pl_log("usb-np: e0 direct=1 arms=%lu done=%lu fallbacks=%lu (cumulative since boot)\r\n",
           (unsigned long)da, (unsigned long)dd, (unsigned long)df);
#endif
}
#endif

static void host_gone(void) {
    s_hold = false;
    s_link_lost = true;
    pl_voice_stop();
}

static void npd_init(void) {
    s_wr = s_rd = 0;
    s_pending_valid = false;
    s_status_len = 0;
}

static void npd_reset(uint8_t __unused rhport) {
    itf_num = 0;
    s_pending_valid = false;
    host_gone(); // bus reset: helper is gone until it says HELLO again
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

// Also tells the ESP32 updater personality (esp_updater.c) the host went away,
// so a write in progress is abandoned instead of waiting forever (zj1c.19).
void tud_umount_cb(void) {
    host_gone();
    pl_esp_updater_on_bus_gone();
}
void tud_suspend_cb(bool __unused remote_wakeup_en) {
    host_gone();
    pl_esp_updater_on_bus_gone();
}

static inline bool np_ctrl_out(uint8_t rhport, tusb_control_request_t const *request, uint8_t *slot) {
#if PL_USB_EP0_OUT_DIRECT
    // ART_CHUNK only (the 2 KB transfers); small PUTs keep the stock path.
    if (request->bRequest == PL_NP_REQ_ART_CHUNK) {
#ifdef PL_NP_E0_TIMING
        pl_ep0_dbg_mark(PL_EP0_DBG_TAG_SETUP);
        bool ok = tud_control_xfer_out_direct(rhport, request, slot, request->wLength);
        if (ok) {
            s_c_ch_arm_ok++;
        } else {
            s_c_ch_arm_fail++;
        }
        pl_ep0_dbg_mark(PL_EP0_DBG_TAG_ARM);
        return ok;
#else
        return tud_control_xfer_out_direct(rhport, request, slot, request->wLength);
#endif
    }
    return tud_control_xfer(rhport, request, slot, request->wLength);
#else
    return tud_control_xfer(rhport, request, slot, request->wLength);
#endif
}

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
        s_hold = false; // a new request supersedes a held one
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

#ifdef PL_NP_E0_TIMING
        if (request->bRequest == PL_NP_REQ_ART_CHUNK) {
            s_c_ch_setup++;
            e0_on_setup();
        }
#endif
        if (used >= PL_NP_RING_SLOTS) {
            // Bead pico-link-24wp.28: do not STALL (the helper abandons the
            // image on a stall); accept and arm the data stage later.
            s_hold_req = *request;
            s_hold_rhport = rhport;
            s_hold_setup_count = pl_usb_pump_setup_count();
            s_hold_t0_us = time_us_32();
            s_pending_valid = false;
            s_c_held++;
            s_hold = true;
            return true;
        }
        s_pending_valid = true;
        return np_ctrl_out(rhport, request, s_ring[wr % PL_NP_RING_SLOTS].data);
    }

#ifdef PL_NP_E0_TIMING
    if (stage == CONTROL_STAGE_DATA && request->bRequest == PL_NP_REQ_ART_CHUNK) {
        s_c_ch_data++;
        pl_ep0_dbg_mark(PL_EP0_DBG_TAG_DATA);
    }
#endif

    if (stage == CONTROL_STAGE_ACK) {
        if (s_pending_valid && request->bmRequestType_bit.direction == TUSB_DIR_OUT &&
            (request->bRequest == PL_NP_REQ_PUT || request->bRequest == PL_NP_REQ_ART_CHUNK)) {
            np_slot_t *s = &s_ring[s_wr % PL_NP_RING_SLOTS];
            s->kind = request->bRequest;
            s->len = request->wLength;
            s->idx = request->wValue;
#ifdef PL_NP_E0_TIMING
            if (request->bRequest == PL_NP_REQ_ART_CHUNK) {
                s_c_ch_ack++;
                pl_ep0_dbg_mark(PL_EP0_DBG_TAG_ACK);
                e0_on_ack(request->wLength);
            }
#endif
            s_pending_valid = false;
            s_wr = s_wr + 1; // publish last: the superloop reads slot only after this
        }
        return true;
    }
    return true;
}

bool pl_np_itf_rx_open(void) {
    return s_rx_open;
}

void pl_np_itf_usb_service(void) {
    if (!s_hold) {
        return;
    }
    uint32_t waited = time_us_32() - s_hold_t0_us;
    // Interrupts off so no new SETUP can slip in between the check and the arm.
    uint32_t irq = save_and_disable_interrupts();
    if (pl_usb_pump_setup_count() != s_hold_setup_count) {
        s_hold = false; // the host moved on
    } else if (s_wr - s_rd < PL_NP_RING_SLOTS) {
        s_hold = false;
        s_pending_valid = true;
        np_ctrl_out(s_hold_rhport, &s_hold_req, s_ring[s_wr % PL_NP_RING_SLOTS].data);
        if (waited > s_c_hold_max_us) {
            s_c_hold_max_us = waited;
        }
    } else if (waited > PL_NP_HOLD_MAX_US) {
        s_hold = false;
        s_c_stall_full++;
        dcd_edpt_stall(s_hold_rhport, 0x00);
        dcd_edpt_stall(s_hold_rhport, 0x80);
    }
    restore_interrupts(irq);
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
        s_rx_held0 = s_c_held;
        s_rx_stall0 = s_c_stall_full;
        s_c_hold_max_us = 0;
#ifdef PL_NP_E0_TIMING
        e0_reset();
        pl_ep0_dbg_reset();
#endif
        pl_usb_pump_ep0_fast_stats(&s_rx_fast0, &s_rx_capped0);
        pl_log("usb-np: art open xfer=%u len=%lu buf=%u\r\n", (unsigned)a->xfer_id, (unsigned long)a->total_len,
               (unsigned)s_rx_idx);
        break;
    case PL_NP_ACTION_ABORT_RX:
        if (s_rx_open) {
            s_c_aborts++;
            pl_log("usb-np: art abort xfer=%u\r\n", (unsigned)s_rx_xfer);
#ifdef PL_NP_E0_TIMING
            pl_np_e0_counters("abort");
            pl_ep0_dbg_dump("abort");
#endif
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
        bool ok = pl_ui_np_art_committed(ui, a->xfer_id, committed, a->total_len, a->format);
        s_c_commits++;
        uint32_t ms = (uint32_t)((now - s_rx_start_us) / 1000u);
        uint32_t kbps = ms ? (uint32_t)(((uint64_t)a->total_len * 1000u / ms) / 1024u) : 0;
        pl_log("usb-np: art committed xfer=%u hash=%08lx %ux%u fmt=%u %lu B in %lu ms = %lu KB/s view=%d\r\n",
               (unsigned)a->xfer_id, (unsigned long)a->hash, (unsigned)a->w, (unsigned)a->h, (unsigned)a->format,
               (unsigned long)a->total_len, (unsigned long)ms,
               (unsigned long)kbps, (int)ok);
#ifdef PL_NP_E0_TIMING
        e0_print(ms);
        pl_np_e0_counters("commit");
#endif
        uint32_t fast, capped;
        pl_usb_pump_ep0_fast_stats(&fast, &capped);
        pl_log("usb-np: art xfer=%u held=%lu hold_max_us=%lu stall_full=%lu ep0_fast=%lu capped=%lu\r\n",
               (unsigned)a->xfer_id, (unsigned long)(s_c_held - s_rx_held0), (unsigned long)s_c_hold_max_us,
               (unsigned long)(s_c_stall_full - s_rx_stall0), (unsigned long)(fast - s_rx_fast0),
               (unsigned long)(capped - s_rx_capped0));
        break;
    }
    case PL_NP_ACTION_ART_UNCHANGED:
        // Same track, same pixels as the displayed art: keep the displayed
        // buffer and the roles as they are (the receive buffer is reused), and
        // let nothing repaint. Core already reports the receive as committed.
        s_rx_open = false;
        pl_log("usb-np: art unchanged, skipped xfer=%u hash=%08lx\r\n", (unsigned)a->xfer_id,
               (unsigned long)a->hash);
        break;
    default:
        break;
    }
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

static void drain_chunk(struct PlUi *ui, const np_slot_t *s, uint64_t now) {
    if (!s_rx_open) {
        s_c_chunk_drop++;
        return;
    }
    uint8_t err = pl_ui_np_art_chunk(ui, s->idx, s->data, s->len, rx_buf(), rx_cap());
    if (err == 0) {
        s_c_chunk_ok++;
    } else {
        s_c_chunk_rej++;
        note_reject("ART_CHUNK", err, now);
    }
}

// Frees the slot at s_rd and wakes the worker if the host is waiting for it.
static void slot_done(void) {
    __compiler_memory_barrier();
    s_rd = s_rd + 1;
    if (s_hold) {
        pl_usb_pump_kick();
    }
}

void pl_np_itf_idle_wait(struct PlUi *ui, uint64_t deadline_us) {
    for (;;) {
        // Chunks only: a PUT keeps its place for pl_np_itf_poll(), which owns
        // the ordering against pl_ui_np_take_action.
        while (!s_link_lost && s_rd != s_wr && s_ring[s_rd % PL_NP_RING_SLOTS].kind == PL_NP_REQ_ART_CHUNK) {
            drain_chunk(ui, &s_ring[s_rd % PL_NP_RING_SLOTS], time_us_64());
            slot_done();
        }
        uint64_t now = time_us_64();
        if (now >= deadline_us) {
            return;
        }
        uint64_t left = deadline_us - now;
        if (s_rx_open && left > PL_NP_IDLE_DRAIN_US) {
            left = PL_NP_IDLE_DRAIN_US;
        }
        sleep_us(left);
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

#ifdef PL_NP_E0_TIMING
    // Bead pico-link-yw8j.5 insurance: if a receive is open and 3 s have gone
    // by with nothing committed, dump the EP0 ring once without waiting for
    // the abort action to come back from core.
    static bool s_e0_stuck_dumped;
    if (s_rx_open && s_c_chunk_ok == 0 && (now - s_rx_start_us) > 3000000u) {
        if (!s_e0_stuck_dumped) {
            s_e0_stuck_dumped = true;
            pl_np_e0_counters("stuck");
            pl_ep0_dbg_dump("stuck");
        }
    } else if (!s_rx_open) {
        s_e0_stuck_dumped = false;
    }
#endif

    if (!s_configured) {
        s_configured = true;
        s_first_status = true;
        s_boot_id = get_rand_32() | 1u;
        s_setup_seen = s_setup_seq;
        configure_from_settings(ui);
        // Core picks the wanted art size from VIEW STYLE / ALBUM ART and the face
        // size (every pl_ui_tick); C only says whether art can be held at all.
        bool capable = pl_np_itf_art_capable();
        pl_ui_np_set_art_capable(ui, capable);
        if (!capable) {
            pl_log("usb-np: no PSRAM, art capability off\r\n");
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
        } else {
            drain_chunk(ui, s, now);
        }
        slot_done();
    }

    bool recent = s_last_setup_us != 0 && (now - s_last_setup_us) < (uint64_t)PL_NP_LEASE_US + 1000000u;
    uint32_t interval = recent ? PL_NP_STATUS_FAST_US : PL_NP_STATUS_SLOW_US;
    if (s_first_status || (now - s_status_gen_us) >= interval) {
        s_first_status = false;
        s_status_gen_us = now;
        uint8_t tmp[PL_NP_STATUS_LEN];
        if (pl_ui_np_status(ui, tmp, sizeof tmp) == PL_NP_STATUS_LEN) {
            uint32_t irq = save_and_disable_interrupts();
#if PL_USB_EP0_OUT_DIRECT
            // Status flags bit4 "fast_rx": EP0 OUT data stages are continued
            // in the USB ISR, so a helper may keep several chunks in flight
            // (E1). Constant per build, so status_rev is unaffected. Core does
            // not know this; it is a property of this firmware's USB layer.
            tmp[19] |= 0x10;
#endif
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
