// CYW43 transport: cyw43_arch_init() builds the async_context BTstack runs in
// and the CYW43 HCI transport. Moved verbatim out of main.c (pico-link-6r79.1).
#include "bt_transport.h"

#include "pico/cyw43_arch.h"
#include "pico/time.h"

#include "board.h"
#include "usb_pump.h"

void pl_bt_transport_early(void) {}

bool pl_bt_transport_init(void) {
    if (cyw43_arch_init()) {
        pl_log("cyw43_arch_init FAILED -- halting\r\n");
        return false;
    }
    pl_log("cyw43_arch_init OK\r\n");
#if defined(PL_DEBUG_REMOTE) && PL_BOARD_HAS_VOICE
    // q3ww: do NOT sample here. Any backplane read (core_ready / probe / read_stats) between cyw43_arch_init and the
    // first HCI power-on HardFaults (CFSR 0x10000000 NOCP, PC in cyw43 SPI pin setup) -> watchdog boot loop.
#endif
    return true;
}

#if PL_BOARD_HAS_VOICE
#include "cyw43439_bt_sco_fix.h"
#include "hfp_audio.h"
#endif

#if PL_BOARD_HAS_VOICE
// BTstack's run loop is the cyw43 async context worker, so the lock is already
// held (it is recursive); ENTER/EXIT keeps the lib's contract explicit.
static cyw43439_sco_state_t probe_state(void) {
    CYW43_THREAD_ENTER
    cyw43439_sco_state_t st = cyw43439_bt_sco_probe_cyw43(&cyw43_state.cyw43_ll);
    CYW43_THREAD_EXIT
    return st;
}

static void btpatch_log(const char *msg, void *user) {
    (void)user;
    pl_log("btpatch: %s\r\n", msg);
}

static void apply_patch(const char *why) {
    cyw43439_bt_sco_set_log_callback(btpatch_log, NULL);
#ifdef PL_DEBUG_REMOTE
    cyw43439_bt_sco_set_log_level(1);  // verbose: installs, reset recoveries, "core not ready"
#endif
    pl_log("BT: cyw43439-btpatch v%s probe(before %s)=%s\r\n", cyw43439_btpatch_version(), why,
           cyw43439_sco_state_str(probe_state()));
    CYW43_THREAD_ENTER
    cyw43439_sco_fix_result_t r = cyw43439_bt_sco_apply_all_cyw43(&cyw43_state.cyw43_ll, CYW43439_SCO_POOL_DEFAULT);
    CYW43_THREAD_EXIT
    pl_log("BT: cyw43 SCO apply_all (%s) result=%d (%s)\r\n", why, (int)r, cyw43439_sco_fix_result_str(r));
    pl_log("BT: cyw43 SCO probe(after)=%s\r\n", cyw43439_sco_state_str(probe_state()));
}
#endif

#if PL_BOARD_HAS_VOICE
static bool s_hci_up;  // MANDATORY: any backplane read before the first HCI_STATE_WORKING HardFaults (q3ww, measured)
#endif

void pl_bt_transport_on_hci_working(void) {
#if PL_BOARD_HAS_VOICE
    apply_patch("boot");
    s_hci_up = true;
#endif
}

#if PL_BOARD_HAS_VOICE
#ifdef PL_DEBUG_REMOTE
// Probe state right after a debug force-reset, reported on the next recovery line
// (the immediate log line is gone before a one-shot console reader attaches).
static const char *s_forced_probe;
static uint32_t s_forced_hooks;
#endif
// One compact line: the library's recovery record (real crash vs false positive).
static void log_recovery_record(const char *tag) {
    cyw43439_sco_hci_diag_t r;
    CYW43_THREAD_ENTER
    cyw43439_bt_sco_hci_read_diag_cyw43(&cyw43_state.cyw43_ll, &r);
    CYW43_THREAD_EXIT
    pl_log("BT: sco %s rec hooks_seen=0x%02lx tx_before=%lu ok_before=%lu glitch=%lu resets=%lu\r\n", tag,
           (unsigned long)r.last_reset_hooks_seen, (unsigned long)r.last_reset_tx_active_before,
           (unsigned long)r.last_reset_polls_ok_before, (unsigned long)r.glitches_filtered,
           (unsigned long)r.resets_recovered);
}

bool pl_bt_transport_voice_poll(void) {
    static uint64_t last_us;
    uint64_t now = time_us_64();
    if (!s_hci_up || now - last_us < 1000000u) return false;
    last_us = now;
    CYW43_THREAD_ENTER
    cyw43439_sco_poll_t p = cyw43439_bt_sco_poll_cyw43(&cyw43_state.cyw43_ll, CYW43439_SCO_POOL_DEFAULT);
    CYW43_THREAD_EXIT
    if (p == CYW43439_SCO_POLL_NOT_READY) return false;  // core down: nothing to drop, library stays armed
    if (p == CYW43439_SCO_POLL_RESET_RECOVERED) {
        pl_log("BT: cyw43 SCO controller reset, hooks re-applied (resets=%lu)\r\n",
               (unsigned long)cyw43439_bt_sco_reset_count());
        log_recovery_record("recovered");
#ifdef PL_DEBUG_REMOTE
        if (s_forced_probe) {
            cyw43439_sco_hci_diag_t d2;
            CYW43_THREAD_ENTER
            cyw43439_bt_sco_hci_read_diag_cyw43(&cyw43_state.cyw43_ll, &d2);
            CYW43_THREAD_EXIT
            pl_log("BT: force-reset result: probe_after_force=%s hooks_after_force=0x%02lx -> recovered probe=%s hooks=0x%02lx %s resets=%lu\r\n",
                   s_forced_probe, (unsigned long)s_forced_hooks, cyw43439_sco_state_str(probe_state()),
                   (unsigned long)d2.hooks_mask, d2.hooks_mask == CYW43439_SCO_HOOKS_MASK_FULL ? "hooks OK" : "hooks MISMATCH",
                   (unsigned long)cyw43439_bt_sco_reset_count());
            s_forced_probe = NULL;
        }
#endif
        return true;
    }
    if (p == CYW43439_SCO_POLL_RECOVER_FAILED) {
        cyw43439_sco_fix_result_t e = cyw43439_bt_sco_last_error();
        pl_log("BT: cyw43 SCO controller reset, re-apply FAILED result=%d (%s)\r\n", (int)e,
               cyw43439_sco_fix_result_str(e));
        log_recovery_record("FAILED");
        return true;
    }
#ifdef PL_DEBUG_REMOTE
    cyw43439_sco_hci_stats_t st;
    cyw43439_sco_hci_diag_t dg;
    CYW43_THREAD_ENTER
    cyw43439_bt_sco_hci_read_stats_cyw43(&cyw43_state.cyw43_ll, &st);
    cyw43439_bt_sco_hci_read_diag_cyw43(&cyw43_state.cyw43_ll, &dg);
    CYW43_THREAD_EXIT
    // Idle polls run at 1 Hz too; print the line every 10 s then to spare the console.
    static unsigned idle_n;
    if (pl_hfp_audio_state() == PL_HFP_AUDIO_ON || (idle_n++ % 10u) == 0u) {
        if (!st.valid || !dg.valid) {
            pl_log("voice: hci invalid (BT core not up) resets=%lu\r\n", (unsigned long)dg.resets_recovered);
        } else {
            pl_log("voice: hci tx_ovf=%lu tx_under=%lu mic_skip=%lu mic_alloc=%lu resets=%lu glitch=%lu hooks=0x%02lx %s\r\n",
                   (unsigned long)st.tx_overflow, (unsigned long)st.tx_underrun, (unsigned long)st.mic_skipped,
                   (unsigned long)st.mic_alloc_fail, (unsigned long)dg.resets_recovered, (unsigned long)dg.glitches_filtered,
                   (unsigned long)dg.hooks_mask, dg.hooks_mask == CYW43439_SCO_HOOKS_MASK_FULL ? "hooks OK" : "hooks MISMATCH");
        }
    }
#endif
    return false;
}

#ifdef PL_DEBUG_REMOTE
int pl_bt_transport_debug_force_reset(void) {
    if (pl_hfp_audio_state() != PL_HFP_AUDIO_OFF) return -1;  // refuse with a SCO link / setup in flight
    cyw43439_sco_hci_diag_t d;
    CYW43_THREAD_ENTER
    cyw43439_sco_state_t fr = cyw43439_bt_sco_debug_force_reset_cyw43(&cyw43_state.cyw43_ll);
    cyw43439_bt_sco_hci_read_diag_cyw43(&cyw43_state.cyw43_ll, &d);
    CYW43_THREAD_EXIT
    s_forced_hooks = d.hooks_mask;
    s_forced_probe = cyw43439_sco_state_str(fr);  // library's own post-force probe
    pl_log("BT: cyw43 SCO debug_force_reset done, probe=%s hooks=0x%02lx\r\n", s_forced_probe, (unsigned long)s_forced_hooks);
    return 0;
}
#endif
#else
bool pl_bt_transport_voice_poll(void) {
    return false;
}
#ifdef PL_DEBUG_REMOTE
int pl_bt_transport_debug_force_reset(void) {
    return -2;
}
#endif
#endif
