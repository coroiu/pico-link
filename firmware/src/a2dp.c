// Pico Link firmware -- M4 S1: A2DP source (bead pico-link-cz0.5.2).
// .planning/design/2026-08-29-a2dp-source-pipeline.md is the design of
// record; this file implements its sec 4 (codec table wiring), sec 4.3
// (Stage 1 implicit negotiation flow), sec 5 (media timer, IRQ-context
// contract), and sec 7 (counters/report line).
//
// Provenance (design sec 11.1): the overall shape -- SDP/AVRCP/A2DP
// service init, the a2dp_source_packet_handler event switch, the SBC
// storage-buffer accumulate-then-send pattern -- mirrors BlueKitchen's own
// ${PICO_SDK_PATH}/lib/btstack/example/a2dp_source_demo.c, read directly
// from the pico-sdk's vendored btstack submodule (never USBPods -- GPL-3
// would taint this whole binary, including core/ui-ffi).
//
// The divergence from the demo (sec 11.2), NARROWED after bead
// pico-link-pbv -- the original wording here ("encode work is capped at
// PL_A2DP_MAX_FRAMES_PER_TICK per timer tick") is what let a real bug
// hide behind a plausible-sounding sentence for one whole milestone, so
// stated precisely this time: the demo's a2dp_demo_audio_timeout_handler
// derives elapsed_time * sample_rate to decide how many SAMPLES its
// SYNTHETIC source produced this tick -- it doesn't need a per-tick frame
// cap because a synthetic source can never build an unbounded backlog.
// Our audio is real, ring-fed PCM (pcm_ring.h, from usb_audio.c's real USB
// arrival), which CAN build a backlog (a stall, a late tick) -- so unlike
// the demo, this file's drain genuinely needs both things design sec 1
// requires: a real clock (samples_owed, credit-pacing accrued from
// time_us_64() deltas at microsecond resolution -- pl_a2dp_ctx_t's doc
// comment below) so steady-state throughput is exactly the RP2350
// crystal's 375 SBC-frames/s regardless of tick jitter or MTU alignment,
// AND a bounded per-tick dwell cap so a real backlog can never make one
// IRQ dwell arbitrarily long (PL_A2DP_MAX_ENCODE_DWELL_US, enforced as a
// real TIME check inside pl_a2dp_fill_sbc_buffer's loop as of round 2 --
// round 1's frame-count proxy for this, frames_per_tick_cap, turned out to
// be indistinguishable from healthy in steady state and was retired; see
// that constant's own doc comment). Before pico-link-pbv this file had
// ONLY the second half (a fixed PL_A2DP_MAX_FRAMES_PER_TICK=5) and NO
// clock at all -- pl_a2dp_fill_sbc_buffer was a pure data-driven drain,
// exactly what design sec 1 (lines 44-48) names and forbids, and it only
// looked stable because the accidental rate limiter (cap 5 x the
// negotiated payload's frame-boundary interaction x the real ~91Hz tick
// rate = ~319 frames/s) happened to sit below the 375 frames/s real-time
// demand. Raising the cap alone (to e.g. 7) would have removed that
// accidental limiter without replacing it with a real one -- the ring
// would drain faster than the host supplies, empty out, and look "fixed"
// for about ten seconds before failing the other direction. ROUND 1's OWN
// FIX THEN REPRODUCED A DIFFERENT LATENT BUG (unclamped credit windup --
// see samples_owed's doc comment and credit_clamped_samples's doc comment on
// pl_a2dp_ctx_t): the drain oscillated between catch-up bursts above 375
// frames/s and real starvation instead of sitting steadily below it. See
// bead pico-link-pbv's comment history for both rounds' measurements and
// Ada's two design passes.
//
// IRQ-context contract (design sec 5): pl_a2dp_media_timer_handler,
// pl_a2dp_fill_sbc_buffer, and pl_a2dp_send_media_packet run in the
// cyw43/BTstack background IRQ (PICO_LOWEST_IRQ_PRIORITY, 0xFF) -- the
// media hot path. NEVER call pl_log from those three functions: pl_log
// takes pl_usb_mutex, and the 0xC0 USB worker's mutex_try_enter then skips
// its tick entirely, and enough skipped ticks kills the ISO-OUT endpoint
// permanently (bead pico-link-0d2). Counters only there; pl_a2dp_report
// (thread context, superloop) is where they get printed. One-off
// signalling transitions (connect/codec-configured/stream-started/etc, all
// in pl_a2dp_packet_handler) are NOT the hot path -- bt.c's own packet
// handler already calls pl_log freely from this same IRQ context for
// exactly this class of low-frequency event, so this file does too.
//
// Bead pico-link-pbv ROUND 3 (R3-5): the media timer's REAL cadence is
// ~11.3ms, not the nominal PL_A2DP_AUDIO_TIMEOUT_MS=10. Cause, read
// directly from pico-sdk 2.1.1's
// src/rp2_common/pico_btstack/btstack_run_loop_async_context.c:
// btstack_run_loop_set_timer (line 51) adds a whole extra millisecond
// (`timeout_in_ms + 1`) on top of to_ms_since_boot's own truncation to
// whole milliseconds, and btstack_work_pending (lines 144-153) re-derives
// the next deadline from that already-truncated ms value, re-inflating it
// by up to another 1ms. This is expected pico-sdk behaviour, not a bug in
// this file, and credit-pacing accrual (samples_owed) is IMMUNE to it --
// accrual is driven by a real time_us_64() delta every tick, never by the
// nominal timer period. But it is an AMPLIFIER for anything that assumes
// a fixed tick period: NO DERIVATION IN THIS FILE MAY ASSUME 100 ticks/s.
// Both prior design rounds made that assumption silently, and round 3's
// root cause (the credit clamp bound sitting on the drain's natural
// operating point, see samples_owed's and credit_clamped_samples's doc
// comments) is exactly what that silent assumption produced. Where a real
// elapsed period is needed, derive it from the measured
// worst_tick_interval_us or (preferably, since that field is a
// monotone maximum across the WHOLE stream, only reset at
// STREAM_STARTED -- bead pico-link-r44) the current tick's own
// elapsed_us -- never from PL_A2DP_AUDIO_TIMEOUT_MS.
#include "hfp_batt.h"
#include "a2dp.h"
#include "stack_guard.h" // pico-link-fl24.4 STKTEST (debug-remote only)
#ifdef PL_CORE1_COMPOSE
#include "st7789.h" // core 1 compose job (pico-link-naq0)
#endif
#include "a2dp_payload.h"

#include <stdio.h>
#include <string.h>

#include "pico/time.h"

#include "btstack.h"


#include "bt.h"
#include "bt_wedge_logic.h"
#include "acl_retry_logic.h"
#include "panic_recorder.h"
#include "board.h"
#if !PL_BOARD_HAS_CYW43
#include "bt_transport_esp32.h"
#endif
#include "codec_ldac.h"
#include "codec_negotiate.h"
#include "codec_sbc.h"
#include "codec_table.h"
#include "ldac_rate_logic.h"
#include "core1_tick_logic.h"
#include "drain_servo.h" // pl_drain_servo_* -- bead pico-link-ycm2.7.1, the PI rate-matcher moved here from usb_audio.c
#include "host_clock_ref.h" // pl_host_clock_ref_ppm -- bead pico-link-ycm2.7.1.1, the independent cross-check
#if defined(PL_HIRES_USB) && PL_HIRES_USB
#include "decim96.h"
#include "interp48.h"
#include "rate_switch_logic.h"
#endif
#include "dsp.h"
#include "hardware/sync.h" // __dmb() -- tx ring cross-core barriers, see s_ctx.tx doc comment
#include "media_keys.h"
#include "pcm_ring.h"
#include "rate_path_logic.h"
#include "voice.h"
#include "persist.h"
#include "pl_prio.h"
#include "sdp_register.h"
#include "starve_logic.h"
#include "tusb_config.h" // CFG_TUD_AUDIO_FUNC_1_RESOLUTION_RX
#include "usb_audio.h"
#include "usb_pump.h"
#include "avrcp_volume_logic.h"
#include "volume.h" // pl_volume_take_avrcp_desired (T3) / pl_volume_notify_sink, pl_volume_take_fu_report (T4, pico-link-4v2.4)
#include "watchdog_sup.h"

// Bead pico-link-quzf: flash_lockout.h moved out of the PL_ENCODER_ON_CORE1
// guard below -- flash_lockout.c is compiled unconditionally
// (firmware/CMakeLists.txt), and pl_a2dp_report needs
// pl_flash_lockout_timeout_count()/_active_count() in BOTH builds (see the
// design doc's "Before CMakeLists.txt:322 flips OFF -> ON" step 1). The
// counters themselves already read a harmless zero on a single-core
// build/boot (flash_lockout.h's own doc comment).
#include "flash_lockout.h"

#ifdef PL_DIAG_AAC_BENCH
#include "aac_bench.h"
#endif

#ifdef PL_ENCODER_ON_CORE1
// Bead pico-link-nli.4 (G3, epic pico-link-nli): the LDAC encoder moves to
// core1. pico/multicore.h for multicore_launch_core1() -- see this file's
// "CORE1" section below, just above pl_a2dp_media_timer_handler.
#include "pico/multicore.h"
#endif

// Bead pico-link-85v (D1): renamed from SBC_STORAGE_SIZE -- generous
// headroom over any real AVDTP media MTU (~650-1013B typical), -1 reserved
// for the media payload header byte (num_frames), see pl_a2dp_slot_t. The
// old SBC_ prefix was a codec-identity smell in a file forbidden from
// having one (module doc, constraint 2) -- this is a payload-storage
// ceiling, not an SBC property. Same value, 1030, matches
// a2dp_source_demo.c's own SBC_STORAGE_SIZE.
#define PL_A2DP_PAYLOAD_SLOT_BYTES 1030

// Bead pico-link-85v (D2): tx queue depth. N = 1 (head, being filled) +
// B_tick (sealed this tick) + B_tick (unsent from last tick), where
// B_tick = ceil(dwell_budget / (worst_case_encode_us * frames_per_packet)).
// At the compile-time backstop (PL_A2DP_MAX_ENCODE_DWELL_US = 6000us):
//   SBC:      ceil(6000 / (800 * 7))  = ceil(1.07) = 2
//   LDAC HQ:  ceil(6000 / (1100 * 3)) = ceil(1.82) = 2  (see
//             .planning/design/2026-08-30-ldac.md's tightened ~1100us/frame
//             stopping rule, amended by this same design's D4 consequence)
// N = 1 + 2*2 = 5. Recomputed per-stream at STREAM_ESTABLISHED against the
// actually-negotiated frames_per_packet and the active codec row's
// worst_case_encode_us -- see that handler for the loud WARNING if the
// live derivation would exceed this compile-time count (pico-link-r44
// lesson: a silent clamp is worse than a loud one).
//
// Bead pico-link-nli.3 (G2, `.planning/decisions/2026-09-03-ldac-encoder-on-
// core1.md` sec 3.2): 5 -> 8. Raised to a POWER OF TWO so tx_count's
// derived-count subtraction below can mask instead of modulo, and to add
// headroom now that a filled slot may sit unsent across a cross-core
// handoff rather than just across one tick.
#define PL_A2DP_TX_QUEUE_SLOTS 8
_Static_assert(
    (PL_A2DP_TX_QUEUE_SLOTS & (PL_A2DP_TX_QUEUE_SLOTS - 1)) == 0,
    "PL_A2DP_TX_QUEUE_SLOTS must be a power of two for the tx_head - tx_tail mask derivation"
);
#define PL_A2DP_TX_QUEUE_MASK (PL_A2DP_TX_QUEUE_SLOTS - 1u)

// Bead pico-link-7jol.3, design sec 3.1: the LDAC ABR controller's bands
// and dwell timers. Units of PL_A2DP_TX_QUEUE_SLOTS - 1 (7) usable slots,
// Q8 fixed point (1 slot == 256). The dead band (1.0..4.0 slots) is
// deliberately enormous -- see the design doc's rationale: we are choosing
// between five discrete operating points, not tracking a continuous
// setpoint. Asymmetric dwell (1s down, 10s up) is the anti-oscillation
// mechanism (sec 3.4) -- do not narrow SETTLE_US without re-reading that
// section's limit-cycle argument. Up-dwell shortened from 60s to 10s
// 2026-09-24 (bead pico-link-qiow, Andreas approved): 60s of q_ema<=Q_LO
// plus zero stop_queue_full meant a real link practically never returned
// to HQ (detective finding on pico-link-dge6).
//
// Bead pico-link-ge8s, 2026-09-25: PL_LDAC_ABR_Q_LO raised 1*256(1.0) ->
// 2*256(2.0). Root cause (Nova's investigation, this bead's comments): the
// tx queue's real steady-state resting depth is NOT a fixed property of
// "healthy" -- it rises monotonically with the applied rung's bitrate
// (more bytes sealed per packet -> more natural queue occupancy), so a
// single absolute floor calibrated against a low-bitrate rung's baseline
// is unreachable at a high-bitrate rung even on a perfectly clean link.
// Measured on hardware (headphones connected, real music, this bead's own
// a2dp.c change making q_ema run whenever an LDAC stream is up -- not only
// Adaptive -- is what made a PINNED rung's baseline measurable at all),
// each window 60+s with stop_queue_full flat (zero events) throughout:
//   HQ  (rung0, 990kbps, adaptive-resting): abr_q_ema 1.55-1.79, median 1.68
//   SQ  (rung1, 660kbps, pinned):           abr_q_ema 1.10-1.32, median 1.19
//   MQ  (rung4, 330kbps, pinned):           abr_q_ema 0.64-0.71, median 0.67
// (The picker only exposes rungs 0/1/4 -- the two intermediate rungs,
// 492/396 kbps, are Adaptive-only and unmeasured here, but since the
// series above is monotone in bitrate, their baselines fall between SQ's
// and HQ's, i.e. still comfortably under this constant.) HQ is the
// bitrate ceiling of the ladder, so it is also the ceiling of this
// monotone resting-depth series -- anchoring Q_LO just above HQ's
// observed max (1.79) with margin therefore covers every rung's up-step,
// including a future step INTO HQ (the one this bead's bug report is
// about) and any step between the lower rungs (whose baselines are all
// lower still). 2.0 gives ~12% margin over the measured HQ max while
// sitting at exactly half of Q_HI (4.0), so HQ retains a large window
// before an up-step's post-step EMA (reseeded from the live tx_count,
// see the reseed comment at the step-up call site) could ever trip the
// down-gate and bounce. Do not lower this without a fresh multi-minute
// HQ capture -- see this bead's comments for the raw numbers.
#define PL_LDAC_ABR_Q_HI (4 * 256)
#define PL_LDAC_ABR_Q_LO (2 * 256)
#define PL_LDAC_ABR_SETTLE_US 1000000ULL
#define PL_LDAC_ABR_UP_DWELL_US 10000000ULL

// design sec 1: our own crystal, via btstack_run_loop timers, paces the
// A2DP media stream -- matches a2dp_source_demo.c's own AUDIO_TIMEOUT_MS.
#define PL_A2DP_AUDIO_TIMEOUT_MS 10

// Bead pico-link-du0, design section 21 E17/C8: how often the OUT-meter
// peak/RMS accumulator below is reduced to one Event::LevelsChanged push.
// `core`'s own render-side staleness window (`OUT_LEVEL_STALE_AFTER`,
// `core/src/render/hero.rs`) is derived from this exact cadence and must
// not silently drift from it.
//
// Bead pico-link-ajj (step D, 2026-09-06): lowered from the previous
// 250ms/~4Hz to 50ms/20Hz -- gated on measuring core0's superloop rate
// under a REAL live LDAC stream first (`pl_a2dp_poll_levels`, called once
// per superloop iteration in main.c, is the hard ceiling on how often a
// fresh reading can actually be read and rendered). Measured on hardware,
// WH-1000XM3 connected and genuinely streaming (usb-audio: streaming +
// a2dp: codec=LDAC + pkt_sent climbing, not idle/codec=none): the
// pl_loop_prof "lpf ph=tot" histogram's p50 iteration period was 20ms
// (~50 iterations/s), with two independent frame-counter-vs-wall-clock
// spot checks giving ~86/s and ~165/s -- every one of those, including
// the most conservative (p50), clears the ~20/s (50ms) floor this
// interval needs by 2.5x-8x. This supersedes the previous "ship at 250ms,
// do not tune" override on this same bead -- that override predates this
// measurement.
//
// The publish reduction itself (2 divisions for the mean-square + 2
// `pl_a2dp_isqrt` calls, each an internal division per Newton iteration)
// is still negligible at the new rate: it runs once per push, not once
// per sample, so 50ms -> 20 pushes/s is ~700 divisions/s total -- versus
// the LDAC encoder's own `enc_max_us` measured at ~1.9ms *per frame* on
// this same hardware (a2dp.c's own PL_A2DP_MAX_ENCODE_DWELL_US
// falsifier), i.e. several orders of magnitude more budget than this adds.
#define PL_A2DP_LEVEL_PUSH_INTERVAL_MS 50

// Bead pico-link-4vb.2 (bug 3): how long the wizard's plain-success screen
// stays up before auto-dismissing to Home. "A couple of seconds" per the
// investigation -- long enough to register as a real confirmation, short
// enough that Andreas isn't left waiting on a screen he's done with.
#define PL_A2DP_WIZARD_DISMISS_DELAY_MS 2000

// Bead pico-link-chc3, review fix-first: bounded fallback for a cancel's
// teardown (see cancel_teardown_armed's doc comment on pl_a2dp_ctx_t).
// Comfortably longer than a real
// a2dp_source_disconnect -> SIGNALING_CONNECTION_RELEASED round trip ever
// takes on hardware (that's normally sub-second), short enough that a user
// who reconnects into a genuinely wedged teardown isn't left staring at a
// stuck wizard for long.
#define PL_A2DP_CANCEL_TEARDOWN_TIMEOUT_MS 3000

// Bead pico-link-pbv: PL_A2DP_MAX_FRAMES_PER_TICK (a fixed constant, 5) is
// GONE. Round 1 replaced it with s_ctx.frames_per_tick_cap, a per-stream
// FRAME-COUNT cap computed from the negotiated payload size and the
// codec's worst_case_encode_us. Round 2 found that frame-count proxy
// arithmetically indistinguishable from a healthy steady state whenever it
// equals frames_per_packet (its own falsifier instrumentation could not
// tell "the dwell cap tripped" from "a packet legitimately filled") and
// retired it: pl_a2dp_fill_sbc_buffer now enforces the same "one IRQ dwell
// must stay bounded" property (design sec 3.5/5) directly, as a real TIME
// check against this constant (accumulating the already-measured
// per-encode dt), with stop_dwell as the resulting true safety-trip
// counter. This is a SAFETY bound on top of, not instead of, the real
// clock (samples_owed credit-pacing below, now windup-clamped -- C2-1) --
// see the module doc's sec 11.2 rewrite for why both are required
// together.
// LISTENING TEST 2026-08-31 (bead pico-link-p1r / the LDAC crackle):
// 6000u was an SBC-era value from when a frame cost ~800us. An LDAC frame
// costs ~1159us, so 6000 caps the fill loop at 5 frames/tick while credit
// needs 6.26 -- measured on hardware as 18.5% of ticks tripping this
// backstop (pico-link-zmg, delta stop_dwell/delta tick_count = 0.1851)
// alongside a 9.8% encode shortfall. 10000u allows 8 frames/tick.
// The loop-hogging this bound protects against is already moot at 6Hz
// (pico-link-p1r): 4ms more dwell against a 164ms iteration is noise.
#define PL_A2DP_MAX_ENCODE_DWELL_US 10000u

// Bead pico-link-nli.4 (G3), G4 review hardening: a hard per-call
// wall-clock cap on pl_a2dp_fill()'s loop under PL_ENCODER_ON_CORE1,
// independent of PL_A2DP_MAX_ENCODE_DWELL_US above (that computation stays
// #ifndef'd out for core1 -- see its own doc comment -- this is a NEW,
// separate bound, not a revival of it). Why one is needed here and not
// under the legacy build: samples_owed is clamped to what's actually in
// the PCM ring (see samples_owed's/credit_clamped_samples's doc comments),
// so a single pl_a2dp_fill() call's iteration count is bounded by ring
// depth, not by wall time directly -- a large backlog immediately before a
// quiesce (e.g. after a scheduling gap) could in principle still push one
// call's real duration past pl_a2dp_core1_quiesce_and_wait()'s 5ms
// timeout, which would then be racing a live, still-encoding core1 rather
// than the wedged one it was designed to detect -- a different and worse
// failure. 2ms leaves 3ms of headroom under that 5ms budget for the
// in-flight call to actually finish once it trips this cap and returns.
// See pl_a2dp_fill's loop (stop_core1_budget) for the check that uses it.
#define PL_A2DP_CORE1_FILL_BUDGET_US (2u * 1000u)
#if defined(PL_HIRES_USB) && PL_HIRES_USB
// Bead pico-link-f1rf.16.2: the ring->codec converter is decim96 (96 -> 48) OR
// interp48 (48 -> 96), never both; the budget term is whichever is active.
#define PL_A2DP_DECIM_WORST_CASE_US PL_DECIM96_WORST_CASE_US
#define PL_A2DP_INTERP_WORST_CASE_US PL_INTERP48_WORST_CASE_US
#else
#define PL_A2DP_DECIM_WORST_CASE_US 0u
#define PL_A2DP_INTERP_WORST_CASE_US 0u
#endif

// Bead pico-link-85v (D4): work-bound multiplier -- the fill loop never
// needs more than CATCHUP_K times the work real time has owed it; beyond
// that is not catch-up, it is running ahead of the sink. K=2 retires a
// backlog at twice real time: a 100ms stall absorbs in 100ms.
#define PL_A2DP_CATCHUP_K 2u

// design sec 3.5 case 2 ("host silent"): no PCM available for >200ms while
// streaming is not a fault (the user paused) -- auto-pause and re-prime
// rather than starving the link forever. 200ms / 10ms tick = 20 ticks.
#define PL_A2DP_HOST_SILENT_TICKS 20

typedef enum {
    PL_A2DP_MEDIA_IDLE,
    // Holding the media stream until pl_pcm_fill_bytes() reaches
    // PL_PCM_TARGET_FILL_BYTES before calling a2dp_source_start_stream --
    // design sec 3.5 case 3, avoids a guaranteed underrun burst in the
    // first second of a fresh connection or an auto-resume.
    PL_A2DP_MEDIA_PRIMING,
    PL_A2DP_MEDIA_STREAMING,
} pl_a2dp_media_state_t;

// Bead pico-link-85v (D1): one fixed payload slot. byte 0 of data[] is a
// reserved media-payload header (the SBC media header / frame-count byte
// today); do not hardcode that offset anywhere new -- route it through
// pl_a2dp_usable_payload (this file, below), the single correction point.
// pico-link-cz0.5.6 moves ownership of that header byte to the codec via
// pl_codec_frame_info_t's header_bytes field; this slot shape does not
// change when that lands.
typedef struct {
    uint8_t data[PL_A2DP_PAYLOAD_SLOT_BYTES];
    uint16_t len;    // bytes INCLUDING the reserved header byte
    uint16_t frames; // accumulated during fill -- NOT derived by division (D5)
    uint32_t rtp_ts; // stamped at SEAL, not at send
} pl_a2dp_slot_t;

typedef struct {
    uint16_t a2dp_cid;
    uint8_t local_seid;
    uint8_t remote_seid;

    // Bead pico-link-chc3, ADA DESIGN v2, design
    // .planning/design/2026-08-30-cancel-connect.md "v2" section: replaces
    // v1's global `attempt_live`/`cancel_addr`/`held_connect_*` with an
    // explicit attempt-identity struct plus a separate `session_seq` for
    // whichever seq owns the live `a2dp_cid` (0 = remote/none -- an
    // incoming, headset-initiated session is always accepted and reported,
    // never gated by a local attempt at all; see F1/F6 in the design's v2
    // "Findings"). `phase` replaces the old boolean pair: ATT_NONE (no
    // local attempt live), ATT_IN_FLIGHT (a real establish_stream is out, or
    // its 0x0b retry is armed). A connect that has to wait for the radio is
    // held by bt.c's switch state, never here. `cid` is the a2dp_cid this attempt
    // owns once known (0 before signaling establishes). `attempt_epoch` is
    // unchanged: hardware-verification instrumentation only, never crosses
    // the FFI, nothing branches on its value.
    struct {
        uint16_t seq;
        bd_addr_t addr;
        uint16_t cid;
        enum { PL_A2DP_ATT_NONE, PL_A2DP_ATT_IN_FLIGHT } phase;
        // The last PL_CONNECT_STEP_* reached by this page.
        uint32_t step;
    } attempt;
    uint32_t attempt_epoch;
    // `session_seq`: the seq owning whatever `a2dp_cid` is currently live.
    // Set from `attempt.seq` on a local success, 0 for a remote/incoming
    // session (F1) or when nothing owns the current cid. Outlives
    // `attempt`'s own conclusion (a connect attempt concludes the instant
    // it succeeds/fails; the session it produced keeps its seq for as long
    // as it stays up, so a later cancel targeting `session_seq` -- the S5
    // late-success race core hasn't seen yet -- can still find it).
    uint16_t session_seq;
    // True from a SIGNALING_CONNECTION_ESTABLISHED success to its release,
    // i.e. exactly while `connect_addr` describes the live `a2dp_cid`.
    // `a2dp_cid` alone is also set for a still-paging attempt, whose peer is
    // `attempt.addr` and may differ from a stale `connect_addr`.
    bool session_established;
    // `cancel_cid`: sticky (survives past the teardown it caused) until the
    // NEXT cancel overwrites it; 0 = no cancel armed. An emitted event is
    // suppressed / D3-torn-down iff `cancel_cid != 0 && event_cid ==
    // cancel_cid` -- scoped to exactly the cid being cancelled, never
    // global, so any other session (including every incoming one) is
    // untouched. `cancel_disconnect_pending` is pl_a2dp_service_cancel's own
    // input (was v1's `cancel_pending`): armed by pl_a2dp_cancel_connect
    // (bookkeeping only, D4), consumed by the heartbeat, which makes the
    // actual a2dp_source_disconnect call.
    uint16_t cancel_cid;
    bool cancel_disconnect_pending;
    // C6: falsifiable counters, printed from pl_a2dp_report. Read together:
    // cancels_late_success == 0 proves nothing about whether the S5 race
    // (design's per-stage abort table) exists unless cancels_requested is
    // also nonzero. cancel_done_released/cancel_done_prefail/cancels_stale/
    // remote_sessions added by ADA DESIGN v2 -- see pl_a2dp_cancel_connect
    // and pl_a2dp_cancel_teardown_done's doc comments for what increments
    // each.
    volatile uint32_t cancels_requested;
    volatile uint32_t cancels_late_success;
    volatile uint32_t events_suppressed;
    volatile uint32_t cancel_done_released;
    volatile uint32_t cancel_done_prefail;
    volatile uint32_t cancels_stale;
    volatile uint32_t remote_sessions;

    // Bead pico-link-chc3, review fix-first: bounded fallback for the
    // cancel_disconnect_pending window above. Armed the instant it goes
    // true (i.e. there is a real a2dp_source_disconnect outstanding),
    // disarmed by pl_a2dp_cancel_teardown_done once the teardown actually
    // completes (RELEASED, or the ESTABLISHED-failure branch for a pre-OPEN
    // connection -- ADA DESIGN v2 F3). If neither arrives (a wedged stack,
    // or a session that was already dead at the HCI layer when
    // a2dp_source_disconnect was issued), this fires once and forces
    // recovery (pl_a2dp_session_idle stops reporting busy) -- see
    // pl_a2dp_cancel_teardown_timeout_handler. cancel_teardown_timeouts is a
    // falsifiable counter in pl_a2dp_report, same discipline as
    // cancels_requested/cancels_late_success above: it should stay 0 on
    // healthy hardware.
    btstack_timer_source_t cancel_teardown_timer;
    bool cancel_teardown_armed;
    volatile uint32_t cancel_teardown_timeouts;

    // Bead pico-link-0cq2: split into the ATTEMPT (`pending_addr`) and the
    // COMMITTED session (`connect_addr`) -- they used to be one field,
    // written at the start of every establish_stream call, which meant a
    // failed attempt at device B (while A's session was still live)
    // clobbered `connect_addr` to B even though A's radio session was
    // untouched: a later live LDAC-quality apply on A silently landed on
    // B's `pl_a2dp_is_connected_ldac` check instead, and a codec
    // renegotiation read B's address for what was actually A's stream.
    // `pending_addr` is written by `pl_a2dp_establish_stream_now` and read
    // by pre-signaling failure/retry paths; `connect_addr` is committed
    // from it only at A2DP_SUBEVENT_SIGNALING_CONNECTION_ESTABLISHED
    // success and is what every post-signaling path (codec
    // configuration/renegotiation, AVRCP, live quality apply,
    // post-signaling failure pushes) reads -- exactly the established
    // session, never a still-in-flight attempt.
    bd_addr_t pending_addr; // the in-flight connect attempt's target
    bd_addr_t connect_addr; // the COMMITTED session's address, for ConnectFailed/CodecChanged's addr payload

    pl_codec_t *codec; // NULL until A2DP_SUBEVENT_SIGNALING_MEDIA_CODEC_SBC_CONFIGURATION
    pl_codec_format_t format;
    pl_codec_frame_info_t frame;

    // Bead pico-link-cz0.5.5 (LDAC L2): capability bits captured from
    // A2DP_SUBEVENT_SIGNALING_MEDIA_CODEC_SBC_CAPABILITY while BTstack
    // walks the remote's SEPs, read back at
    // A2DP_SUBEVENT_SIGNALING_CAPABILITIES_COMPLETE to drive the
    // preference-ordered PL_CODECS walk (pl_a2dp_choose_codec). SBC-shaped
    // only for now -- codec_table.c has no other row; L3 adds an OTHER-
    // capability slot alongside this one when the LDAC row lands. First
    // offering remote SEP wins (a real headphone offers SBC at most once).
    // Reset at SIGNALING_CONNECTION_ESTABLISHED, the one point a fresh
    // discovery pass begins.
    struct {
        bool sbc_offered;
        uint8_t sbc_remote_seid;
        uint8_t sbc_sampling_frequency_bitmap;
        uint8_t sbc_channel_mode_bitmap;
        uint8_t sbc_block_length_bitmap;
        uint8_t sbc_subbands_bitmap;
        uint8_t sbc_allocation_method_bitmap;
        uint8_t sbc_min_bitpool_value;
        uint8_t sbc_max_bitpool_value;

        // Vendor codec SEPs, one slot per PL_CODECS row.
        pl_codec_remote_sep_t vendor[PL_CODEC_ROWS_MAX];
        // Most preferred row the remote offered; set at
        // CAPABILITIES_COMPLETE, read for "degraded".
        size_t first_offered_row;
        // This headphone's stored codec pin, 0 = Automatic; also set at
        // CAPABILITIES_COMPLETE.
        uint8_t pinned_codec_id;
    } discovered;

    pl_a2dp_media_state_t state;
    btstack_timer_source_t media_timer;
    bool timer_armed;

    // Bead pico-link-648, widened by g40i.5: bounded backoff retry for
    // ERROR_CODE_ACL_CONNECTION_ALREADY_EXISTS (0x0b) at
    // A2DP_SUBEVENT_SIGNALING_CONNECTION_ESTABLISHED. Measured on hardware:
    // after a short-gap reboot the headset still holds the old ACL, HCI
    // reports 0x0b, and BTstack frees the failed attempt's own connection
    // object with no resume path (see pl_a2dp_failure_reason_for_status's
    // doc comment) -- but a SECOND, unsolicited
    // HCI_EVENT_CONNECTION_COMPLETE with status=0x00 on a fresh handle
    // follows about a second later with nothing on our side asking for it
    // (most likely the headset's own auto-reconnect re-paging us). This
    // timer waits, then reissues establish_stream. acl_retry_logic.h bounds
    // the schedule per connect() call; past it, 0x0b is reported as a real
    // failure.
    btstack_timer_source_t reconnect_retry_timer;
    bool reconnect_retry_armed; // true iff reconnect_retry_timer is currently added to the run loop
    bool reconnect_window_open; // true once this connect() attempt has seen a 0x0b
    uint32_t reconnect_window_start_ms;
    // Bead pico-link-cz0.6 code review: the exact status that armed the
    // retry above, so the STREAM_ESTABLISHED cascade-suppression check
    // (below) can confirm the cascaded failure is really the SAME failure
    // being retried, not a genuinely different one that happens to land in
    // the same ~1.5s window. Meaningful only while reconnect_retry_armed is
    // true.
    uint8_t reconnect_retry_armed_status;

    // Bead pico-link-4vb.2 (bug 2): true once ConnectSucceeded/
    // LinkState(Connected) has been pushed for the CURRENT stream --
    // guards against A2DP_SUBEVENT_STREAM_STARTED (which no longer pushes
    // anything itself) somehow firing twice, and is the natural place to
    // hang "has this stream already announced success" for any future
    // caller. Reset false at A2DP_SUBEVENT_SIGNALING_CONNECTION_
    // ESTABLISHED (a fresh discovery pass, same reset point as
    // s_ctx.discovered above).
    bool connect_succeeded_pushed;

    // Bead pico-link-4vb.2 (bug 3): PL_EVENT_TAG_WIZARD_AUTO_DISMISS had no
    // producer anywhere in firmware -- this one-shot timer is armed right
    // after a ConnectSucceeded push (STREAM_ESTABLISHED above) and fires
    // pl_bt_push_wizard_auto_dismiss() a couple of seconds later. Same
    // armed-flag idiom as reconnect_retry_armed above.
    btstack_timer_source_t wizard_dismiss_timer;
    bool wizard_dismiss_armed;

    int max_media_payload_size;
    // Bead pico-link-85v (D1): rtp_next replaces the old rtp_timestamp --
    // stamped into a slot at SEAL time (not at send), and advanced by
    // frames*pcm_frames_per_encoded_frame at seal, not at send. Preserved
    // across STREAM_SUSPENDED (auto-resume continues one timeline); reset
    // to 0 at STREAM_ESTABLISHED/STREAM_RELEASED/
    // SIGNALING_CONNECTION_RELEASED -- see D6's flush table.
    uint32_t rtp_next;

    // Bead pico-link-85v (D1): the tx ring. Replaces sbc_storage/
    // sbc_storage_count/sbc_ready_to_send. tx_head is the slot currently
    // being filled/sealed (producer side); tx_tail is the next slot to
    // send (consumer side). send_requested mirrors whether we currently
    // have an outstanding request_can_send_now with BTstack.
    //
    // CONCURRENCY, REWRITTEN for bead pico-link-nli.3 (G2). This used to
    // say "none", correctly, because both the fill/seal side and the send
    // side ran in the same 0xFF background IRQ context on one core and an
    // IRQ-nesting argument covered it. As of the `pico-link-nli` epic
    // (`.planning/decisions/2026-09-03-ldac-encoder-on-core1.md` sec 3.2)
    // that stops being true: G3 moves the fill/seal side to core1 thread
    // context while the send side stays core0 0xFF. Two cores execute
    // simultaneously, so an IRQ-nesting argument protects nothing here --
    // a stale "no second context" comment sitting above genuinely
    // concurrent code is worse than no comment. This bead (G2) makes the
    // ring ready for that split WHILE STILL SINGLE-CORE, so any regression
    // it causes is attributable to the ring change alone:
    //
    // - tx_head/tx_tail are `volatile uint32_t`. Each side writes only its
    //   own index (producer writes tx_head, consumer writes tx_tail),
    //   same discipline pcm_ring.h already has.
    // - There is no stored tx_count. It was a read-modify-write touched by
    //   BOTH sides (incremented at seal, decremented at send) -- exactly
    //   the shape that is a lost update once the two sides are on
    //   different cores. The count is DERIVED as
    //   `(tx_head - tx_tail) & PL_A2DP_TX_QUEUE_MASK` by pl_a2dp_tx_count()
    //   below. PL_A2DP_TX_QUEUE_SLOTS is a power of two (8) precisely so
    //   this mask is exact without a modulo.
    // - `__dmb()` brackets each side's publish: the producer orders its
    //   slot writes before publishing tx_head; the consumer orders its
    //   read of tx_head before it reads that slot's data. See
    //   pl_a2dp_seal_head() and pl_a2dp_send_media_packet() below.
    pl_a2dp_slot_t tx[PL_A2DP_TX_QUEUE_SLOTS];
    volatile uint32_t tx_head;
    volatile uint32_t tx_tail;
    bool send_requested;

    // Bead pico-link-nli.4 (G3): `volatile`. Written by pl_a2dp_fill() --
    // core1's thread context as of this epic -- and read by core0's media
    // timer handler for the auto-pause decision while streaming is
    // genuinely concurrent on both cores (not a quiesced transition point).
    // pause_requested/auto_resume/state below stay plain: they are written
    // and read ONLY from core0 (the packet handler and the media timer
    // handler), never touched by pl_a2dp_fill() itself.
    volatile uint32_t silent_ticks;
    bool pause_requested;
    bool auto_resume;

    // --- bead pico-link-pbv round 2 (C2-5): host-silent detection. The
    // auto-pause below must fire only on a REAL host-silent signal, never
    // on our own drain outrunning the ring (that is a counted bug signal --
    // underrun_events/silent_ticks above -- not a state transition). Tracks
    // the last-seen USB packet count and when it last changed; "unchanged
    // for >200ms while pl_usb_audio_streaming() is true" is host-silent,
    // same as "streaming went false" outright.
    uint32_t last_packet_count;
    uint64_t last_packet_change_us;

    // Bead pico-link-9eq2.3.2, design `.planning/design/2026-09-07-audio-
    // fault-model.md` §5.6.2: the media-timer handler's own `host_silent`
    // local, stashed here every tick so fault.c's thread-context evaluator
    // (which has no other way to see it -- host_silent is computed fresh
    // each IRQ-context tick and never otherwise escapes this function) can
    // gate on the SAME signal the fhf trim and the ABR controller already
    // gate on, rather than re-deriving it from a second formula that could
    // drift out of sync with this one. Single aligned word, IRQ-context
    // writer / thread-context reader -- same benign-race convention as
    // every other volatile in this struct.
    volatile bool host_silent;

    // Bead pico-link-9eq2.3.2, design §6.2: backs the `AIR LINK LOST` key
    // (ord 4), otherwise the one catalogue row with no counter at all
    // (design §1.4 row 24). Incremented in the STREAM_SUSPENDED/
    // STREAM_RELEASED/SIGNALING_CONNECTION_RELEASED handlers, ONLY when the
    // transition catches the pipeline actually STREAMING and the host was
    // not the one who went silent (i.e. not our own auto-pause) -- see each
    // handler's capture of `was_streaming_not_silent` BEFORE it mutates
    // `state`. IRQ-context producer (same BTstack packet-handler context as
    // every other one-off transition counter in this file), thread-context
    // consumer (pl_a2dp_link_lost_events(), fault.c).
    volatile uint32_t link_lost_events;

    // --- design sec 7 counters -- IRQ-context producer, thread-context
    // (pl_a2dp_report) consumer. Plain volatile, no formatting here. ---
    //
    // Bead pico-link-rzqd (Ada's design, comment on the bead, 2026-09-23):
    // underrun_events is EDGE-counted -- incremented once per starvation
    // EPISODE (starve_logic.h: from the first starved call until the ring
    // is back at half its target fill), not once per poll. Under
    // PL_ENCODER_ON_CORE1 the fill loop is called from core1's tight
    // superloop (~50k+/s while parked in a starved tick, no WFE -- see
    // pl_a2dp_core1_entry's doc comment), so per-poll counting inflated
    // this by 5-6 orders of magnitude relative to the actual number of
    // starvation episodes and made fault.c's BUF STARVED count
    // (design sec 8.1's "underrun_events reached 13" convention)
    // meaningless under ON. stop_ring_empty (below) stays the RAW per-poll
    // counter -- it is the diagnostic that wants every trip of the
    // ring-empty break, not just the episode boundary.
    volatile uint32_t underrun_events;
    // Cumulative wall-clock microseconds spent in COMPLETED starved
    // streaks (added when a streak ends, i.e. the tick silent_ticks
    // drops back to 0 -- see pl_a2dp_fill's doc comment at the bottom of
    // its body). A streak still in progress is not yet reflected here;
    // this is a coarse diagnostic (feeds pl_a2dp_report only), not a
    // real-time signal, so that lag is acceptable.
    volatile uint32_t starved_us;
    volatile uint32_t enc_max_us;
    volatile uint32_t pkt_sent;
    volatile uint32_t pkt_fail;

    // --- bead pico-link-nli.9 (P1, Ada's design on nli.8): per-report-window
    // mean encode cost, the number the core1-vs-core0 decision rule is
    // actually made on (enc_max_us alone can't distinguish "one outlier" from
    // "every encode is slow"). Same producer/consumer discipline as the
    // block above -- IRQ-context (or core1 fill-loop) producer, thread-
    // context pl_a2dp_report consumer, racy-but-diagnostic-only: a torn
    // read of enc_sum_us/enc_count can only skew one window's mean, never
    // corrupt state that anything else depends on. enc_win_max_us mirrors
    // enc_max_us but is RESET every window (enc_max_us stays cumulative
    // since stream start, unchanged) so a stale early spike can't hide a
    // regression in a later window.
    volatile uint32_t enc_sum_us;
    volatile uint32_t enc_count;
    volatile uint32_t enc_win_max_us;

    // --- bead pico-link-pbv tick-cadence instrumentation: is the media
    // timer firing at its intended ~10ms cadence? Counters only, updated
    // from IRQ context (same producer as the block above), read from
    // pl_a2dp_report (thread context) -- never pl_log from the hot path
    // itself. last_tick_us doubles as the credit-pacing clock's own
    // elapsed-time source below -- one time_us_64() delta serves both.
    volatile uint64_t last_tick_us;
    volatile uint32_t worst_tick_interval_us;
    volatile uint32_t tick_count;
    // Bead pico-link-85v (D4): this tick's own measured interval (the same
    // elapsed_us computed for worst_tick_interval_us/credit accrual below),
    // stashed for pl_a2dp_fill's duty-bound derivation -- same producer
    // context, no new time_us_64() call. 0 means "not yet measured" (boot,
    // or the very first tick ever) -- pl_a2dp_fill treats 0 as "duty bound
    // not yet known" and skips it rather than spuriously binding at 0.
    uint32_t last_tick_elapsed_us;
    // Cumulative frames actually encoded -- the RATE (delta between two
    // pl_a2dp_report samples, ~1s apart) is what the pbv acceptance
    // criterion calls "enc_frames": must read 375 +/- 2 per second in
    // steady state once credit-pacing is correct. Renamed from
    // frames_filled_total (pbv's original diagnostic-only name) to match
    // the design's own vocabulary now that it is a real pass/fail signal,
    // not just a diagnostic.
    volatile uint32_t enc_frames_total;
    // Bead pico-link-85v (D1/D7): ticks_send_pending is RETIRED -- there is
    // no sbc_ready_to_send left to pend on; the fill loop now seals and
    // continues instead of stopping on a pending send. grants (below)
    // replaces its regression-check role.

    // --- bead pico-link-pbv FIX (Ada's design, accepted 2026-08-29):
    // credit-pacing gives pl_a2dp_fill_sbc_buffer a real clock instead of
    // being a pure data-driven drain (design sec 1, forbidden verbatim at
    // .planning/design/2026-08-29-a2dp-source-pipeline.md lines 44-48).
    // samples_owed is PCM SAMPLE-FRAMES (not SBC-encoded frames -- stays
    // correct across codecs with a different pcm_frames_per_encoded_frame,
    // e.g. a future LDAC row) owed and not yet encoded, accrued every
    // media-timer tick from a REAL time_us_64() delta at microsecond
    // resolution: owed_us_hz = elapsed_us * sample_rate_hz +
    // samples_owed_rem_us (the sub-sample-frame remainder carried forward
    // so long-run accrual has ZERO systematic drift from truncation --
    // same idea as a2dp_source_demo.c's own acc_num_missed_samples, just
    // at us instead of ms resolution). The fill loop may encode a frame
    // only while samples_owed >= pcm_frames_per_encoded_frame, decrementing
    // it by that amount each time -- so steady-state throughput is exactly
    // sample_rate_hz/pcm_frames_per_encoded_frame (375/s at 48kHz/128),
    // pinned to the RP2350 crystal, independent of tick cadence, MTU, or
    // any per-tick cap. Both fields are RESET to 0 at STREAM_STARTED (not
    // before -- accrual during IDLE/PRIMING is harmless and discarded
    // there) so the credit clock always starts fresh exactly when real
    // streaming begins, never carrying a fake backlog from however long
    // priming took.
    volatile uint32_t samples_owed;
    volatile uint32_t samples_owed_rem_us;

    // --- bead pico-link-pbv ROUND 2 (Ada's design, accepted 2026-08-29):
    // round 1's windup bug. samples_owed had no upper clamp, so any tick
    // where the drain fell behind real time (a late tick, a starved tick)
    // converted that lag PERMANENTLY into stored credit that never expired
    // -- once it exceeded one packet's worth, the credit-clock stop
    // condition (see pl_a2dp_fill_sbc_buffer) stopped firing and the drain
    // degenerated back into the pure data-driven form design sec 1 forbids.
    // C2-1: samples_owed is now clamped every tick. ROUND 3 (R3-1)
    // corrects the clamp BOUND itself: round 2's bound (exactly one media
    // packet's worth) sits precisely on the drain's natural steady-state
    // operating point (measured ~7.2 frames against a 7-frame bound), so
    // it stopped being a windup guard and became an in-band regulator that
    // converts ordinary tick jitter into permanently destroyed credit --
    // see pl_a2dp_media_timer_handler's clamp site for the corrected
    // derivation (one packet + this tick's real accrual + one frame,
    // still self-scaling, still incapable of accumulating across ticks).
    //
    // R3-2: credit_clamped (encoded frames, ROUNDED DOWN via integer
    // division) is RETIRED -- round 3's measurement showed that rounding
    // silently undercounts roughly half of the real loss (every sub-frame
    // clamp event was invisible; every super-frame event lost its
    // fractional part), which is exactly why round 2's conservation
    // check could not close. Replaced with two exact counters:
    // credit_clamped_samples (cumulative PCM SAMPLES discarded by the
    // clamp, no division, no truncation -- feeds the conservation
    // identity directly) and credit_clamp_events (ticks on which the
    // clamp bound; expected ~0/s once R3-1 lands, see acceptance A3-4).
    volatile uint32_t credit_clamped_samples;
    volatile uint32_t credit_clamp_events;

    // Computed once per stream at STREAM_ESTABLISHED. How many
    // frame_bytes-sized encoded frames fit in one negotiated AVDTP media
    // payload -- used both by C2-1's clamp above and C2-4's priming-cushion
    // derivation below. NOT a per-tick loop bound any more (round 1's
    // frames_per_tick_cap/ticks_cap_bound are GONE -- round 2 replaced the
    // frame-count dwell cap with a real TIME bound inside the fill loop
    // itself, see PL_A2DP_MAX_ENCODE_DWELL_US and stop_dwell below).
    uint32_t frames_per_packet;

    // --- bead pico-link-pbv round 2 (C2-2), retuned by pico-link-85v
    // (D1/D7): stop-REASON instrumentation. Each counts the actual break
    // site reached in pl_a2dp_fill's loop -- see that function's doc
    // comment for what each one means and why stop_dwell, not
    // stop_credit/stop_queue_full/stop_ring_empty, is the one true
    // safety-trip signal that must read 0 in a healthy run.
    //
    // stop_packet_full is RETIRED by pico-link-85v D1/D5/D7: a full head
    // slot is no longer a loop *stop* -- it is a SEAL, and the loop
    // continues into the next slot. payloads_sealed (below) counts the
    // same event correctly, without conflating it with a real stop.
    // stop_packet_full_hot is RETIRED with it -- its ceiling
    // (one-packet-per-tick output) is exactly what this design removes;
    // stop_queue_full is its replacement tripwire, for the NEW ceiling
    // (no free slot).
    volatile uint32_t stop_credit;
    volatile uint32_t stop_ring_empty;
    volatile uint32_t stop_dwell;
    // Bead pico-link-85v (D7): the new ceiling tripwire, inheriting
    // stop_packet_full_hot's job. Incremented when the fill loop cannot
    // seal because every slot is full (pl_a2dp_tx_count() >=
    // PL_A2DP_TX_QUEUE_SLOTS - 1 -- see pl_a2dp_tx_count()'s doc comment
    // for why the usable ceiling is SLOTS-1, not SLOTS, as of bead
    // pico-link-nli.3) -- the only remaining loop-stop condition besides
    // dwell/credit/ring-empty. Predicted 0 for SBC (acceptance item 1);
    // nonzero means the SEND side, not fill, is the limiter -- read
    // grants/s.
    volatile uint32_t stop_queue_full;

    // Bead pico-link-nli.4 (G3), G4 review hardening: counts trips of
    // PL_A2DP_CORE1_FILL_BUDGET_US's wall-clock cap -- see that macro's
    // doc comment. ONLY wired under PL_ENCODER_ON_CORE1 (asserted 0 under
    // the legacy build, same convention as stop_dwell there); a nonzero
    // reading here under core1 means a single fill() call actually
    // approached the quiesce timeout's margin on real backlog, worth
    // investigating but not itself a correctness bug -- the cap's job is
    // exactly to make that case return promptly instead of overrunning.
    volatile uint32_t stop_core1_budget;
    // Bead pico-link-f1rf.12: fill() calls whose total dwell exceeded the
    // cap PLUS one worst-case unit (codec + DSP + decimator) -- the only
    // state in which the quiesce margin is actually eroded. A cap trip alone
    // (stop_core1_budget) is the cap working as designed on a backlog.
    volatile uint32_t dwell_over_bound;

    // Bead pico-link-85v (D7): payloads_sealed's rate vs pkt_sent's rate is
    // the single most important stop/send-side split -- divergence means
    // the send side, not fill, is the limiter. Incremented once per SEAL
    // (a full slot handed off to the tx ring), replacing stop_packet_full's
    // old (and, post-D1, incorrect) role of standing in for this event.
    volatile uint32_t payloads_sealed;
    // High-water of pl_a2dp_tx_count(), reset at STREAM_STARTED
    // (pico-link-r44 lesson: a high-water mark that never resets poisons
    // later derivations). tx_depth_max == PL_A2DP_TX_QUEUE_SLOTS - 1
    // means D2's depth is AT the usable ceiling (see pl_a2dp_tx_count()),
    // i.e. maximally marginal, not merely close to it as it was when
    // tx_count was a true stored counter that could reach SLOTS itself.
    volatile uint32_t tx_depth_max;
    // CAN_SEND_MEDIA_PACKET_NOW events. grants/s vs pkt_sent/s separates
    // "grants are slow" (ACL-credit-bound, expected) from "we did not ask"
    // (a re-arm bug). grants/s is also the number that answers whether
    // LDAC HQ's 140 packets/s is reachable at all -- see the design's
    // capture item (h).
    volatile uint32_t grants;
    // A CAN_SEND_MEDIA_PACKET_NOW grant that arrived with tx_count == 0
    // (D6: a grant already pending inside BTstack when a flush emptied the
    // queue). Nonzero only around SUSPEND/reconnect is healthy; nonzero
    // mid-stream is a bug.
    volatile uint32_t spurious_grants;
    // High-water of fill dwell (dwell_us in pl_a2dp_fill), reset at
    // STREAM_STARTED. Without this, "stop_dwell reads 0" says nothing
    // about how close the loop came to the backstop.
    volatile uint32_t dwell_max_us;
    // Bead pico-link-okx D10: the uncounted break below (pl_a2dp_fill_sbc_buffer,
    // "got != pcm_bytes_needed") -- the ring's fill_bytes() promised at
    // least pcm_bytes_needed but pl_pcm_read() returned less. Shouldn't
    // happen; counted so a conservation check can tell "never happens"
    // from "silently happens sometimes" instead of assuming the former.
    volatile uint32_t fill_short_read;

    // Bead pico-link-8b7: OUT-meter publish instrumentation. Bead
    // pico-link-nli.5 (G4) retargeted these from a bt.c ring push to the
    // seqlock snapshot (pl_a2dp_publish_levels), but the counters mean the
    // same things. level_push_count is a real snapshot publish (the ONLY
    // thing pl_a2dp_poll_levels/hero.rs's OUT_LEVEL_STALE_AFTER can see).
    // level_push_skip_empty is pl_a2dp_publish_levels's sample_count==0
    // early return (suspect 1 in the original bead). level_push_skip_interval
    // is the 250ms-not-elapsed early return (expected to dominate in a
    // healthy run -- fill() is called far more often than every 250ms).
    volatile uint32_t level_push_count;
    volatile uint32_t level_push_skip_empty;
    volatile uint32_t level_push_skip_interval;

    // Bead pico-link-pbv round 2 (C2-6): cumulative whole frames dropped by
    // pl_pcm_reset() (a2dp.c's STREAM_ESTABLISHED/SUSPENDED/RELEASED
    // handlers) -- an uncounted route PCM leaves the ring by, outside
    // pl_a2dp_fill_sbc_buffer's own accounting. Without this the
    // drain-vs-supply books cannot be balanced (acceptance A1,
    // conservation) -- this is exactly why round 1's enc_frames rate
    // looked arithmetically impossible against ovr_frames=0.
    volatile uint32_t flush_frames;

    // Bead pico-link-pbv round 2 (C2-3/C2-4): round 1 trimmed the ring down
    // to exactly PL_PCM_TARGET_FILL_BYTES at STREAM_STARTED, which discards
    // the very cushion that keeps one late tick from reaching zero -- C2-3
    // deletes that trim outright. C2-4 replaces the priming wait condition
    // (pl_pcm_fill_bytes() >= this) with a value DERIVED at
    // STREAM_ESTABLISHED from what was actually negotiated (one media
    // packet's worth of PCM bytes) plus one ISO packet plus the measured
    // tick jitter, floored at PL_PCM_TARGET_FILL_BYTES so a fresh
    // connection (no jitter measurement yet) still primes to a sane
    // minimum. See the STREAM_ESTABLISHED handler for the derivation.
    uint32_t priming_target_bytes;

    // Bead pico-link-pbv (C5), UNCHANGED by round 2's C2-3 (which deletes
    // the call site that used to increment this, not the field itself --
    // acceptance's conservation check (A1) still sums this term). As of
    // pico-link-fhf this is the primary surplus-side resync counter: the
    // media-timer trim block below increments it by pl_pcm_trim_to()'s
    // return value whenever the EMA sustains above the hysteresis band.
    volatile uint32_t resync_drops;

    // Bead pico-link-fhf: how many DISCRETE trims fired, as opposed to how
    // many frames they dropped (resync_drops). Needed because resync_drops
    // alone can't distinguish one large trim from many small ones -- that
    // distinction is exactly the pass/fail line in the injection test (test
    // A: exactly one event vs a double-cut).
    volatile uint32_t resync_events;

    // Bead pico-link-fhf: pbv_now_us at the last trim, for the
    // PL_PCM_TRIM_MIN_INTERVAL_US lockout gate in the media-timer handler.
    uint64_t last_resync_us;

    // Bead pico-link-7jol.3 (design .planning/design/2026-09-07-ldac-abr-
    // control-loop.md sec 2-3): the ABR controller's DECIDE-phase state --
    // owned and evaluated entirely on core0's media-timer IRQ, same
    // context as the fhf resync trim above and shaped after it. q_ema is
    // Q8 fixed point (units of 1/256 of a tx-queue slot); last_step_us
    // gates BOTH directions' settle/dwell timers (design sec 3.1's asym-
    // metric SETTLE_US/UP_DWELL_US -- which one applies is inferred from
    // the direction of the step that set it); qfull_snapshot is the
    // stop_queue_full value at the start of the current up-dwell window,
    // for the "clean minute" veto (design sec 2.3). Reset whenever
    // STREAM_STARTED, STREAM_ESTABLISHED, or a quality change fires (sec
    // 5.2) -- there is no carried-over controller state, ever.
    //
    // Bead pico-link-jphl: qfull_snapshot alone made the up-step a one-way
    // door -- it was only ever refreshed when a step fired, so ONE
    // queue-full after the last step blocked every future up-step until a
    // down-step happened (which itself needs q_ema >= Q_HI). up_clean_since_us
    // decouples this from step timing: it is the wall-clock start of the
    // current run of ticks with no NEW queue-full, and is restarted (to
    // "now") on EVERY tick where stop_queue_full has moved since the
    // snapshot -- not just at a step. The up-step then reads UP_DWELL off
    // this clock instead of abr_last_step_us, so a link that goes clean
    // again keeps counting down to an up-step instead of being vetoed
    // forever. Down-step's SETTLE gate is untouched -- it still reads
    // abr_last_step_us exclusively.
    int32_t abr_q_ema;
    uint64_t abr_last_step_us;
    uint32_t abr_qfull_snapshot;
    uint64_t abr_up_clean_since_us;
    // Bead pico-link-d42g (design sec 4): a LIFETIME counter (never reset
    // by init(), same convention as codec_ldac.c's s_ldac_abr_rail_hits --
    // this is the decide-side equivalent: "sitting at the configured floor
    // and STILL congested", which is exactly this bead's own trigger for
    // needing a floor at all). Rate-limited to once per SETTLE window by
    // reusing abr_last_step_us, same as a real step.
    uint32_t abr_floor_hits;

    // Bead pico-link-quzf: the resync trim's DECIDE/COMPLETE-side sequence
    // cursor -- core0-private, written ONLY by pl_a2dp_resync_complete()
    // (never by decide, never by the applier). Holds the last
    // s_trim_ack_seq value COMPLETE has consumed; decide's "is a request
    // already outstanding" check compares s_trim_req_seq against this, not
    // against s_trim_ack_seq directly, so a request that has been applied
    // but not yet completed still reads as outstanding. See this file's
    // pl_a2dp_resync_decide/_apply/_complete doc comments (just above the
    // CORE1 section) for the full design.
    uint32_t trim_seen_ack;

    // Bead pico-link-8pp1.1 (design .planning/design/2026-09-24-congestion-
    // cushion.md sec 5): S1 instrumentation, gap-only additions -- none of
    // these feed any decision, they exist purely so S2's hardware round has
    // something to read. All written from core0's media-timer IRQ (grant
    // gap: pl_a2dp_send_media_packet, same 0xFF context, called from the
    // same A2DP packet handler as the rest of this file's IRQ-context
    // writers), read from pl_a2dp_report at thread context -- same
    // single-writer discipline as resync_drops/resync_events above.

    // Widest gap between two consecutive CAN_SEND_MEDIA_PACKET_NOW grants
    // this stream, and how many of those gaps crossed each of three
    // thresholds (design sec 5's "stall histogram (>20/50/100ms)"; each
    // bucket is cumulative -- a >100ms gap also counts in the >50/>20
    // buckets). stall_episodes is every gap that crossed the lowest
    // threshold (>20ms) -- the same count as stall_gap_over_20ms, kept as
    // a separate named field because the design doc calls out "stall
    // episodes" as its own top-line stat.
    volatile uint32_t max_grant_gap_us;
    volatile uint32_t stall_episodes;
    volatile uint32_t stall_gap_over_20ms;
    volatile uint32_t stall_gap_over_50ms;
    volatile uint32_t stall_gap_over_100ms;

    // High-water mark of pl_drain_servo_fill_ema() as read by
    // pl_a2dp_resync_decide -- design sec 5's "fill_ema peak". Signed in
    // the EMA's own units (bytes) but only ever compared/stored when
    // positive (a negative EMA reading is not a fill level -- see the
    // decide() trip condition's own `fill_ema > 0` guard).
    volatile uint32_t fill_ema_peak_bytes;

    // Largest single trim's dropped-frame count -- design sec 5's "max
    // single trim". resync_drops (above) is the cumulative sum across
    // every trim; this is the high-water mark of one cut, folded in by
    // pl_a2dp_resync_complete alongside resync_drops/resync_events.
    volatile uint32_t max_trim_frames;

    // AVDTP delay report (design sec 1's instrument gap: "AVDTP delay
    // reports are received and ignored, a2dp.c:3204"). S1 only stores and
    // prints the sink's own stated buffer, in the wire unit
    // (A2DP_SUBEVENT_SIGNALING_DELAY_REPORT's delay_100us, i.e. 1/10ms) --
    // acting on it (e.g. sizing the cushion from it) is out of scope here.
    // have_delay_report distinguishes "never reported" (prints as such,
    // not a false zero) from "reported exactly 0".
    volatile uint32_t last_delay_100us;
    volatile bool have_delay_report;
} pl_a2dp_ctx_t;

static pl_a2dp_ctx_t s_ctx;

#ifdef PL_DEBUG_REMOTE
#ifndef PL_ENCODER_ON_CORE1
// Bead pico-link-fhf, test A. Set by pl_a2dp_debug_skip_media_ticks()
// (thread context, debug_remote.c's poll) and consumed at the top of the
// drain step in pl_a2dp_media_timer_handler (the same 0xFF IRQ context that
// owns every other s_ctx field this file writes from there) -- single
// aligned 32-bit word, one thread-context writer, one IRQ-context
// reader/decrementer, so no tear and no lock needed, same discipline as
// pcm_ring's s_head/s_tail.
static volatile uint32_t s_debug_skip_media_ticks;
#else
// Bead pico-link-quzf, "Debug injection under ON": the core1-side
// equivalent of s_debug_skip_media_ticks above. Unlike the OFF one-shot
// (a plain decrementing tick count, consumed by the same core that ticks
// it), core1 runs asynchronously to the media timer, so this needs a
// sequence number rather than a counter -- pl_a2dp_debug_skip_media_ticks()
// writes the duration then bumps the seq; core1's loop (pl_a2dp_core1_entry)
// detects the seq change and latches its own absolute deadline from it.
// One thread-context writer, one core1-context reader, both single aligned
// 32-bit words -- no tear, no lock.
static volatile uint32_t s_dbg_core1_skip_us;
static volatile uint32_t s_dbg_core1_skip_seq;
#endif
#endif

// SDP service record buffers -- sized exactly like a2dp_source_demo.c's
// own (sdp_a2dp_source_service_buffer[150] / sdp_avrcp_target_service_buffer[200] /
// sdp_avrcp_controller_service_buffer[200] / device_id_sdp_service_buffer[100]).
static uint8_t s_sdp_a2dp_source_buf[150];
static uint8_t s_sdp_avrcp_target_buf[200];
static uint8_t s_sdp_avrcp_controller_buf[200];
static uint8_t s_sdp_device_id_buf[100];

// Encode scratch -- file-scope static (not a stack array) matching
// usb_audio.c's pl_usb_audio_task's own `static uint8_t scratch[256]`
// convention for IRQ-context buffers. 256 stereo int16 frames is
// generously above SBC's 128 (8 subbands x 16 blocks); a future codec
// needing more would need this to grow, guarded below.
static uint32_t pl_a2dp_codec_rate_or_default(void); // defined with the credit clock below
// Bead pico-link-f1rf.5: the decimator works in place and needs its 62-frame
// history in front of the 2 x 128 input frames (decim96.h). Built only with
// PL_HIRES_USB: a 48 kHz-only build has no 96 kHz ring, so none of this exists.
#if defined(PL_HIRES_USB) && PL_HIRES_USB
static int16_t s_pcm_scratch[PL_DECIM96_WORK_FRAMES * 2];
// 96 -> 48 kHz decimator state (96 kHz ring, sink not at 96 kHz). Core1 under
// PL_ENCODER_ON_CORE1, same owner as the fill loop. 248 bytes.
static pl_decim96_t s_decim96;
// Bead pico-link-f1rf.16.2: 48 -> 96 kHz interpolator state (48 kHz host, 96 kHz
// codec). Same owner/context. 124 bytes of history. Its window counters mirror the
// decimator's.
static pl_interp48_t s_interp48;
static volatile uint32_t s_interp_sum_us;
static volatile uint32_t s_interp_count;
static volatile uint32_t s_interp_win_max_us;
// Windowed decimator cost (written by the fill context, read-and-reset by the
// report; same tolerated-race discipline as the enc_* window counters).
static volatile uint32_t s_decim_sum_us;
static volatile uint32_t s_decim_count;
static volatile uint32_t s_decim_win_max_us;
_Static_assert(PL_INTERP48_WORK_FRAMES_MAX <= PL_DECIM96_WORK_FRAMES, "the interpolator block must fit the scratch the decimator sized");
#else
static int16_t s_pcm_scratch[256 * 2];
#endif

// Bead pico-link-du0 (design section 21 E17/C8): the OUT-meter accumulator.
// Updated cheaply (integer only, no sqrt/float) inside pl_a2dp_fill's
// per-unit loop, right where the PCM already sits in s_pcm_scratch for
// encoding -- "sampled cheaply where the PCM already is", never a
// separate read of its own. Reduced to one seqlock-snapshot publish every
// PL_A2DP_LEVEL_PUSH_INTERVAL_MS by pl_a2dp_publish_levels (bead
// pico-link-nli.5, G4 -- originally a direct Event::LevelsChanged ring
// push, see that function's doc comment), called once per pl_a2dp_fill
// call. That call site is IRQ context (media timer handler) under
// PL_ENCODER_ON_CORE1=OFF and core1 thread context under =ON -- either
// way this whole struct is touched from exactly one context per build, so
// no lock is needed here (same single-writer shape s_ctx itself has; the
// seqlock in pl_a2dp_publish_levels is for its OWN reader, a different
// core/context, not for this accumulator).
typedef struct {
    uint32_t peak_l; // running max abs sample this window (0..32768)
    uint32_t peak_r;
    uint64_t sum_sq_l; // running sum of squared samples this window, for RMS
    uint64_t sum_sq_r;
    uint32_t sample_count; // stereo frames accumulated this window
    uint64_t last_push_us; // time_us_64() at the last push (0 == never pushed)
} pl_a2dp_level_accum_t;

static pl_a2dp_level_accum_t s_level_accum;

// Bead pico-link-nli.5 (G4, design sec 5): the cross-core level publish.
// Replaces the old bt.c-ring push (pl_bt_push_levels_changed, deleted by
// this bead) with a seqlock snapshot: a level is not an event -- the
// newest value is always the wanted one, and a ring that drops the NEWEST
// entry when full (bt.c's own documented policy) is exactly backwards for
// that. A seqlock has no queue to overflow: the writer always wins, and
// the reader (pl_a2dp_poll_levels below, core0's superloop) simply takes
// whatever is current, retrying only if it caught a write in progress.
//
// `seq` is even when the snapshot is quiescent and odd while a write is in
// flight. The writer brackets its field writes with two `__dmb()`s (same
// publish-after-write discipline as the tx ring's `tx_head`, see that
// field's doc comment) so the reader never observes a field write before
// the odd `seq` that guards it, nor the final even `seq` before the field
// writes it guards. This is the standard seqlock shape (Linux's
// `include/linux/seqlock.h` is the canonical reference) with plain
// `__dmb()` in place of `smp_wmb()`/`smp_rmb()` -- RP2350's two M33s share
// coherent SRAM with no cache to maintain, so only store ORDERING needs
// enforcing, exactly design sec 3.1's argument for the two PCM/tx rings.
//
// No lock: the writer never blocks and never disables interrupts, which is
// what makes this legal to call from core1 (design sec 4.3 invariant 3 --
// the multicore lockout handshake in flash_lockout.c depends on core1
// never sitting in a critical section).
//
// `seq == 0` is the sentinel "never published" -- the writer's first
// publish takes it to 2 (0 -> 1 -> 2), never back to 0, so the reader can
// tell "no sample yet" from "a real even sequence" unambiguously.
typedef struct {
    volatile uint32_t seq;
    uint8_t peak_l;
    uint8_t peak_r;
    uint8_t rms_l;
    uint8_t rms_r;
} pl_a2dp_level_snapshot_t;

static pl_a2dp_level_snapshot_t s_level_snapshot;

// Folds `frame_count` stereo PCM frames (interleaved L/R int16, exactly
// s_pcm_scratch's own layout) into s_level_accum. Integer-only: an abs
// and a compare for peak, one 16x16->32-bit multiply-accumulate for the
// RMS sum-of-squares -- negligible next to the encode call this sits
// beside (dwell_max_us tracks THAT cost, not this one, deliberately kept
// separate so this addition is visible if it ever isn't negligible).
static inline void pl_a2dp_accumulate_levels(const int16_t *pcm, uint16_t frame_count) {
    for (uint16_t i = 0; i < frame_count; i++) {
        int32_t l = pcm[2 * i];
        int32_t r = pcm[2 * i + 1];
        uint32_t abs_l = (uint32_t)(l < 0 ? -l : l);
        uint32_t abs_r = (uint32_t)(r < 0 ? -r : r);
        if (abs_l > s_level_accum.peak_l) {
            s_level_accum.peak_l = abs_l;
        }
        if (abs_r > s_level_accum.peak_r) {
            s_level_accum.peak_r = abs_r;
        }
        s_level_accum.sum_sq_l += (uint64_t)((int64_t)l * (int64_t)l);
        s_level_accum.sum_sq_r += (uint64_t)((int64_t)r * (int64_t)r);
    }
    s_level_accum.sample_count += frame_count;
}

// Integer square root (Newton's method, a handful of iterations) -- no
// libm dependency for the once-per-push RMS reduction below. `value` is
// at most a uint32_t's worth of mean-square (see the call site), so this
// converges in well under 32 iterations; capped defensively anyway.
static uint32_t pl_a2dp_isqrt(uint64_t value) {
    if (value == 0) {
        return 0;
    }
    uint64_t x = value;
    uint64_t y = (x + 1) / 2;
    for (int i = 0; i < 32 && y < x; i++) {
        x = y;
        y = (x + value / x) / 2;
    }
    return (uint32_t)x;
}

// Reduces s_level_accum to one seqlock-published snapshot, if
// PL_A2DP_LEVEL_PUSH_INTERVAL_MS has elapsed since the last one AND at
// least one sample was accumulated this window (an empty window -- the
// ring genuinely starved, design's "silent, not zero-but-live" case --
// publishes nothing rather than a misleading all-zero reading; the Home
// hero's own staleness window then correctly shows the meter as absent
// once PL_A2DP_LEVEL_PUSH_INTERVAL_MS's worth of silence has passed. See
// core/src/render/hero.rs's OUT_LEVEL_STALE_AFTER doc comment). Called
// once per pl_a2dp_fill invocation.
//
// Bead pico-link-nli.5 (G4): this is s_level_snapshot's SOLE writer, but
// which execution context that is depends on PL_ENCODER_ON_CORE1 -- IRQ
// context (media timer handler) when OFF, core1 thread context when ON.
// Either way there is exactly one writer at a time, so no writer-side lock
// is needed; the seqlock exists for the READER (a different core, or a
// different context on the same core) to observe consistent fields, not
// to arbitrate between writers. Invariant 4 (no pl_log) and invariant 6
// (no bt.c ring push) both hold here in both builds -- this function
// touches only its own file-scope statics and the seqlock below.
//
// peak_l/peak_r/rms_l/rms_r are linear 0-255 (matching
// PlLevelsChangedPayload's scale, 255 == full-scale/clipping): a 16-bit
// PCM sample's magnitude tops out at 32768, so `>> 7` maps that range
// onto 0-255 (32768 >> 7 == 256, clamped to 255 below for the exact
// full-scale sample).
static void pl_a2dp_publish_levels(void) {
    if (s_level_accum.sample_count == 0) {
        s_ctx.level_push_skip_empty++;
        return;
    }
    uint64_t now = time_us_64();
    if (s_level_accum.last_push_us != 0 &&
        now - s_level_accum.last_push_us < (uint64_t)PL_A2DP_LEVEL_PUSH_INTERVAL_MS * 1000) {
        s_ctx.level_push_skip_interval++;
        return;
    }
    s_ctx.level_push_count++;

    uint32_t mean_sq_l = (uint32_t)(s_level_accum.sum_sq_l / s_level_accum.sample_count);
    uint32_t mean_sq_r = (uint32_t)(s_level_accum.sum_sq_r / s_level_accum.sample_count);
    uint32_t rms_l = pl_a2dp_isqrt(mean_sq_l);
    uint32_t rms_r = pl_a2dp_isqrt(mean_sq_r);

    uint8_t peak_l_u8 = (uint8_t)(s_level_accum.peak_l >> 7 > 255 ? 255 : s_level_accum.peak_l >> 7);
    uint8_t peak_r_u8 = (uint8_t)(s_level_accum.peak_r >> 7 > 255 ? 255 : s_level_accum.peak_r >> 7);
    uint8_t rms_l_u8 = (uint8_t)(rms_l >> 7 > 255 ? 255 : rms_l >> 7);
    uint8_t rms_r_u8 = (uint8_t)(rms_r >> 7 > 255 ? 255 : rms_r >> 7);

    // Seqlock write. seq starts even (or 0, the sentinel); bump to odd
    // FIRST so a reader that samples mid-write sees odd and retries, THEN
    // publish the fields, THEN bump back to even so a reader that sampled
    // the new even seq is guaranteed (by the __dmb() below) to see the
    // fields that go with it, not a torn mix of old and new.
    uint32_t seq = s_level_snapshot.seq;
    s_level_snapshot.seq = seq + 1u; // odd -- write in flight, readers must retry
    __dmb(); // publish-after-write half 1: the odd seq must be visible before the fields change
    s_level_snapshot.peak_l = peak_l_u8;
    s_level_snapshot.peak_r = peak_r_u8;
    s_level_snapshot.rms_l = rms_l_u8;
    s_level_snapshot.rms_r = rms_r_u8;
    __dmb(); // publish-after-write half 2: the fields must be visible before the even seq is
    s_level_snapshot.seq = seq + 2u; // even -- consistent, and never back to the 0 sentinel

    s_level_accum.peak_l = 0;
    s_level_accum.peak_r = 0;
    s_level_accum.sum_sq_l = 0;
    s_level_accum.sum_sq_r = 0;
    s_level_accum.sample_count = 0;
    s_level_accum.last_push_us = now;
}

// Bead pico-link-nli.5 (G4): s_level_snapshot's sole reader. Intended to be
// called once per superloop iteration, thread context (main.c), AFTER
// pl_ui_tick -- deliberately, not before. pl_ui_tick is what advances the
// app core's own clock (ui-ffi's `now_us`, which becomes
// Event::LevelsChanged's received_at on the Rust side, core/src/app.rs's
// `on_levels_changed`); calling this before tick would stamp a fresh
// sample with the PREVIOUS iteration's clock value, which was
// pico-link-8b7's original staleness-at-birth bug (main.c used to drain
// BTstack/level events before ticking). Reading directly in the superloop
// and pushing right here closes that at the root: the sample is now
// timestamped in the same iteration that will render it.
//
// No time-based rate limit is needed on this side beyond "did the
// sequence actually change since last time": the writer already
// rate-limits itself to one publish per PL_A2DP_LEVEL_PUSH_INTERVAL_MS
// (pl_a2dp_publish_levels above), so an unchanged sequence means nothing
// new landed, and re-pushing the same values with a fresher received_at
// would be misleading, not helpful.
void pl_a2dp_poll_levels(struct PlUi *ui) {
    static uint32_t s_last_seen_seq;

    uint32_t seq_before = 0;
    uint32_t seq_after = 0;
    uint8_t peak_l = 0;
    uint8_t peak_r = 0;
    uint8_t rms_l = 0;
    uint8_t rms_r = 0;
    bool consistent = false;

    // Bounded retry, not a spin: an odd seq or a seq that changed under us
    // means the writer was mid-publish, and that critical section is four
    // field writes between two __dmb()s -- microseconds. A handful of
    // retries comfortably covers that; if it's still inconsistent after
    // this many tries something is more wrong than a race (a wedged
    // writer), and spinning the superloop waiting for it would turn a
    // diagnostic overlay into a real-time hazard. Bail and try again next
    // iteration instead.
    for (int tries = 0; tries < 8; tries++) {
        seq_before = s_level_snapshot.seq;
        if (seq_before & 1u) {
            continue; // writer mid-publish
        }
        __dmb();
        peak_l = s_level_snapshot.peak_l;
        peak_r = s_level_snapshot.peak_r;
        rms_l = s_level_snapshot.rms_l;
        rms_r = s_level_snapshot.rms_r;
        __dmb();
        seq_after = s_level_snapshot.seq;
        if (seq_after == seq_before) {
            consistent = true;
            break;
        }
    }
    if (!consistent) {
        return;
    }
    if (seq_before == 0 || seq_before == s_last_seen_seq) {
        // 0: never published yet (the sentinel, see s_level_snapshot's doc
        // comment). Otherwise: same value already delivered -- see this
        // function's doc comment for why that's a no-op, not a re-push.
        return;
    }
    s_last_seen_seq = seq_before;

    struct PlEvent event = {
        .version = PL_EVENT_ABI_VERSION,
        .tag = PL_EVENT_TAG_LEVELS_CHANGED,
        .payload = {.levels_changed = {.peak_l = peak_l, .peak_r = peak_r, .rms_l = rms_l, .rms_r = rms_r}},
    };
    pl_ui_push_event(ui, event);
}

// T3 (pico-link-4v2.3), design sec 9: the AVRCP connection's cid, tracked
// here because this is the one handler that sees both
// CONNECTION_ESTABLISHED and CONNECTION_RELEASED. 0 is BTstack's "no
// connection" sentinel (cids are allocated starting at 1) -- matches
// volume.c's own convention of a dirty flag rather than a magic value.
// Read from pl_a2dp_avrcp_volume_service() below, which runs on the SAME
// cyw43 background IRQ (0xFF) this handler runs on, so no synchronization
// is needed between the two -- both are BTstack packet-handler/timer
// callbacks on one run loop, never preempted by each other.
static uint16_t s_avrcp_cid;

// T3: gates "one SET_ABSOLUTE_VOLUME in flight at a time" (design sec 9's
// explicit constraint -- AVCTP shares the link with A2DP media and this
// project has a documented crackle history from flooding it). Also 0xFF
// context only, same reasoning as s_avrcp_cid above. Timeout and bounded
// retry rules: avrcp_volume_logic.h.
static pl_avrcp_vol_t s_avrcp_vol;

// T4 (pico-link-4v2.4), design sec 6/9: whether the connected sink actually
// supports AVRCP_NOTIFICATION_EVENT_VOLUME_CHANGED, learned from the
// AVRCP_SUBEVENT_NOTIFICATION_STATE response to our
// avrcp_controller_enable_notification() call below.
// PL_AVRCP_VOLUME_NOTIFY_UNKNOWN until that response (or a fresh connect)
// says otherwise -- a rejection is a SUPPORTED outcome per the design, not
// a bug: direction A still works, direction B is silently absent. 0xFF
// context only, same reasoning as s_avrcp_cid above.
typedef enum {
    PL_AVRCP_VOLUME_NOTIFY_UNKNOWN = 0,
    PL_AVRCP_VOLUME_NOTIFY_SUPPORTED,
    PL_AVRCP_VOLUME_NOTIFY_UNSUPPORTED,
} PlAvrcpVolumeNotifySupport;
static PlAvrcpVolumeNotifySupport s_avrcp_volume_notify_support = PL_AVRCP_VOLUME_NOTIFY_UNKNOWN;

static void pl_a2dp_avrcp_packet_handler(uint8_t packet_type, uint16_t channel, uint8_t *packet, uint16_t size) {
    (void)channel;
    (void)size;
    if (packet_type != HCI_EVENT_PACKET) {
        return;
    }
    if (hci_event_packet_get_type(packet) != HCI_EVENT_AVRCP_META) {
        return;
    }
    switch (packet[2]) {
        case AVRCP_SUBEVENT_CONNECTION_ESTABLISHED:
            s_avrcp_cid = avrcp_subevent_connection_established_get_avrcp_cid(packet);
            pl_log("avrcp: connection established, cid=%u\r\n", s_avrcp_cid);
            // T4 (pico-link-4v2.4), design sec 9: register for
            // AVRCP_NOTIFICATION_EVENT_VOLUME_CHANGED as soon as the
            // signaling connection exists -- this is direction B's only
            // entry point. Outcome (supported/rejected) arrives later as
            // AVRCP_SUBEVENT_NOTIFICATION_STATE in the controller packet
            // handler below.
            s_avrcp_volume_notify_support = PL_AVRCP_VOLUME_NOTIFY_UNKNOWN;
            uint8_t enable_status = avrcp_controller_enable_notification(s_avrcp_cid, AVRCP_NOTIFICATION_EVENT_VOLUME_CHANGED);
            pl_log("avrcp: enable VOLUME_CHANGED notification -> status=0x%02x cid=%u\r\n", enable_status, s_avrcp_cid);
            break;
        case AVRCP_SUBEVENT_CONNECTION_RELEASED:
            pl_log("avrcp: connection released, cid=%u\r\n", s_avrcp_cid);
            s_avrcp_cid = 0;
            pl_avrcp_vol_reset(&s_avrcp_vol);
            s_avrcp_volume_notify_support = PL_AVRCP_VOLUME_NOTIFY_UNKNOWN;
            break;
        default:
            break;
    }
}

// T3 (pico-link-47z.3, design sec 3): media-key passthrough FROM the
// headphones arrives here, not in pl_a2dp_avrcp_controller_packet_handler
// above -- BTstack's avrcp_target.c is the module that handles
// AVRCP_CMD_OPCODE_PASS_THROUGH and emits AVRCP_SUBEVENT_OPERATION
// (avrcp_target.c:1092-1109); the controller module only emits
// OPERATION_START/COMPLETE for commands *we* send, which nothing here does
// yet. This runs on the cyw43/BTstack background IRQ (priority 0xFF, same
// context as pl_bt_packet_handler -- see bt.c:50-127's doc comment), so it
// must only push into media_keys.c's ring and return; it must NEVER call
// tud_hid_* directly (that is media_keys.c's exclusive job, see its module
// doc) nor call into Rust (pico-link-6o2's constraint).
//
// avrcp_target_operation_accepted() is already called by BTstack itself at
// avrcp_target.c:1104, BEFORE this handler's event is even emitted -- we
// must not call avrcp_target_operation_accepted/rejected ourselves, or the
// AVCTP response would be double-sent.
static void pl_a2dp_avrcp_target_packet_handler(uint8_t packet_type, uint16_t channel, uint8_t *packet, uint16_t size) {
    (void)channel;
    (void)size;
    if (packet_type != HCI_EVENT_PACKET) {
        return;
    }
    if (hci_event_packet_get_type(packet) != HCI_EVENT_AVRCP_META) {
        return;
    }
    if (packet[2] != AVRCP_SUBEVENT_OPERATION) {
        return;
    }

    uint8_t operation_id = avrcp_subevent_operation_get_operation_id(packet);
    // button_pressed: nonzero on press, zero on release (avrcp_target.c:1102
    // derives it from (packet[6] & 0x80) == 0, but BTstack's own accessor
    // already gives us the resolved value) -- press and release arrive as
    // two separate AVRCP_SUBEVENT_OPERATION events with the same
    // operation_id, design sec 3.2.
    bool pressed = avrcp_subevent_operation_get_button_pressed(packet) != 0;

    // pico-link-wnk: this is the ONE unambiguous signal that a real headphone
    // button press physically arrived over AVRCP passthrough -- distinct from
    // any console-injected MEDIA PLAYPAUSE/NEXT/PREV command, which never
    // reaches this function. Log unconditionally, unconditionally on every
    // operation_id (even ones this handler ignores below), so a single
    // morning button-press is visible in the log with no ambiguity about
    // which producer fired. Timestamp is time_us_64() -- this handler runs on
    // the cyw43/BTstack background IRQ, so it is not gated by the superloop's
    // own cadence.
    pl_log(
        "avrcp-target: PASSTHROUGH operation_id=0x%02x %s at t=%llu us\r\n", operation_id,
        pressed ? "PRESS" : "release", (unsigned long long)time_us_64()
    );

    // Design sec 3.4's mapping. PLAY and PAUSE both map to the single
    // 0x00CD toggle usage -- deliberately, not an oversight: we never call
    // avrcp_target_set_playback_status, so the headphone's own view of
    // play/pause state is not ours to keep in sync, and mapping both
    // operation IDs to the toggle is correct regardless of which one the
    // XM3 happens to send. Discrete play/pause is a later bead once
    // playback status is reported upstream (design sec 9).
    uint16_t usage;
    switch (operation_id) {
        case AVRCP_OPERATION_ID_PLAY:
        case AVRCP_OPERATION_ID_PAUSE:
            usage = PL_MEDIA_KEY_USAGE_PLAY_PAUSE;
            break;
        case AVRCP_OPERATION_ID_FORWARD:
            usage = PL_MEDIA_KEY_USAGE_SCAN_NEXT;
            break;
        case AVRCP_OPERATION_ID_BACKWARD:
            usage = PL_MEDIA_KEY_USAGE_SCAN_PREV;
            break;
        default:
            // Anything else (design sec 3.4: "anything else -- ignored, no
            // report") -- e.g. volume up/down, which this bead does not
            // implement. Still log it: the PASSTHROUGH line above already
            // proved the button arrived, but this line says whether THIS
            // firmware maps it to anything, which matters if the morning
            // test is a button this handler does not recognize.
            pl_log("avrcp-target: operation_id=0x%02x not mapped, no HID report\r\n", operation_id);
            return;
    }

#if PL_BOARD_HAS_VOICE
    // In voice mode play/pause means "hang up"; the host must not see it.
    static bool s_voice_took_press;
    if (usage == PL_MEDIA_KEY_USAGE_PLAY_PAUSE) {
        if (pressed) {
            s_voice_took_press = pl_voice_call_button();
        }
        if (s_voice_took_press) {
            return;
        }
    }
#endif

    if (pressed) {
        pl_media_keys_push_press(usage);
    } else {
        pl_media_keys_push_release();
    }
    pl_log("avrcp-target: mapped to HID usage 0x%04x, pushed to media_keys ring\r\n", (unsigned)usage);
}

// T3 (pico-link-4v2.3), design sec 9: the response side of
// avrcp_controller_set_absolute_volume, sent from
// pl_a2dp_avrcp_volume_service() below. Clears the in-flight gate so the
// next SET can go out.
//
// T4 (pico-link-4v2.4), design sec 9: also handles direction B --
// AVRCP_SUBEVENT_NOTIFICATION_VOLUME_CHANGED (the sink telling us its
// volume moved) and AVRCP_SUBEVENT_NOTIFICATION_STATE (the
// enable_notification response, which is where a rejection surfaces).
static void pl_a2dp_avrcp_controller_packet_handler(uint8_t packet_type, uint16_t channel, uint8_t *packet, uint16_t size) {
    (void)channel;
    (void)size;
    if (packet_type != HCI_EVENT_PACKET) {
        return;
    }
    if (hci_event_packet_get_type(packet) != HCI_EVENT_AVRCP_META) {
        return;
    }
    switch (packet[2]) {
        case AVRCP_SUBEVENT_SET_ABSOLUTE_VOLUME_RESPONSE: {
            uint16_t cid = avrcp_subevent_set_absolute_volume_response_get_avrcp_cid(packet);
            uint8_t applied = avrcp_subevent_set_absolute_volume_response_get_absolute_volume(packet);
            pl_log("avrcp: SET_ABSOLUTE_VOLUME response cid=%u applied=%u\r\n", cid, applied);
            pl_avrcp_vol_response(&s_avrcp_vol);
            break;
        }
        case AVRCP_SUBEVENT_NOTIFICATION_STATE: {
            // Bead pico-link-2ue/rmp's design sec 6 M1 verdict made this
            // path real: does the sink support
            // AVRCP_NOTIFICATION_EVENT_VOLUME_CHANGED at all? A rejection
            // here (status != SUCCESS) is a SUPPORTED outcome (design sec
            // 4.3's table, sec 9's T4 doc) -- direction A keeps working,
            // direction B is silently absent. Not scoped to any other
            // event_id: this device only ever registers for
            // VOLUME_CHANGED, but check anyway rather than assume.
            uint8_t event_id = avrcp_subevent_notification_state_get_event_id(packet);
            if (event_id != (uint8_t)AVRCP_NOTIFICATION_EVENT_VOLUME_CHANGED) {
                break;
            }
            uint8_t status = avrcp_subevent_notification_state_get_status(packet);
            uint8_t enabled = avrcp_subevent_notification_state_get_enabled(packet);
            if (status == ERROR_CODE_SUCCESS) {
                s_avrcp_volume_notify_support = PL_AVRCP_VOLUME_NOTIFY_SUPPORTED;
                pl_log("avrcp: VOLUME_CHANGED notification state -> enabled=%u (supported)\r\n", enabled);
            } else {
                s_avrcp_volume_notify_support = PL_AVRCP_VOLUME_NOTIFY_UNSUPPORTED;
                pl_log("avrcp: VOLUME_CHANGED notification REJECTED status=0x%02x -- sink does not support direction B\r\n", status);
            }
            break;
        }
        case AVRCP_SUBEVENT_NOTIFICATION_VOLUME_CHANGED: {
            // Direction B (design sec 9, T4): the sink is telling us its
            // volume changed. `absolute_volume` is already 0..127, the
            // canonical AVRCP domain -- design sec 5, no mapping needed.
            // Feed it through the SAME loop rule host SETs go through
            // (volume.c's pl_volume_notify_sink); it is what decides
            // whether this is actually new or an echo to be absorbed.
            uint8_t volume = avrcp_subevent_notification_volume_changed_get_absolute_volume(packet);
            pl_log("avrcp: VOLUME_CHANGED notification -> absolute_volume=%u\r\n", volume);
#if PL_BOARD_HAS_VOICE
            // During voice the volume is HFP's; a headset may report its call
            // volume here as well.
            if (!pl_voice_active())
#endif
            {
                pl_avrcp_vol_sink_changed(&s_avrcp_vol);
                pl_volume_notify_sink(volume);
            }
            // AVRCP notifications are one-shot per the spec's
            // INTERIM/CHANGED lifecycle -- BTstack's avrcp_controller.c
            // (avrcp_controller_handle_notification, CHANGED_STABLE case)
            // already re-arms internally unless we ask it to deregister,
            // but re-registering here too is cheap, idempotent per
            // avrcp_controller_register_notification's own early-return
            // guards, and removes any dependence on that internal
            // behaviour continuing to hold -- see this bead's comment log
            // for the source read that found it.
            if (s_avrcp_cid != 0) {
                avrcp_controller_enable_notification(s_avrcp_cid, AVRCP_NOTIFICATION_EVENT_VOLUME_CHANGED);
            }
            break;
        }
        default:
            break;
    }
}

// T3 (pico-link-4v2.3): called once per pl_bt_wdt_heartbeat_handler tick
// (bt.c, cyw43 background IRQ 0xFF -- design sec 2/9's "-> heartbeat (0xFF)
// -> avrcp_controller_set_absolute_volume" path). Consumes volume.c's
// outbound AVRCP latch and sends AT MOST one SET_ABSOLUTE_VOLUME, gated on
// the previous one's response (or a timeout, which re-sends the newest
// value a bounded number of times) -- design sec 9's explicit
// "one SET in flight at a time" constraint, since AVCTP shares the link
// with A2DP media (this project's crackle history).
void pl_a2dp_avrcp_volume_service(uint64_t now_us) {
#if PL_BOARD_HAS_VOICE
    if (pl_voice_volume_service()) {
        pl_avrcp_vol_reset(&s_avrcp_vol); // voice.c resends on the way out
        return;
    }
#endif
    if (pl_avrcp_vol_busy(&s_avrcp_vol, now_us)) {
        return; // still waiting for AVRCP_SUBEVENT_SET_ABSOLUTE_VOLUME_RESPONSE
    }

    uint8_t new_level = 0;
    bool has_new = pl_volume_take_avrcp_desired(&new_level);
    pl_avrcp_vol_action_t action = pl_avrcp_vol_next(&s_avrcp_vol, has_new, new_level, now_us);
    if (action == PL_AVRCP_VOL_GIVE_UP) {
        pl_log("avrcp: SET_ABSOLUTE_VOLUME unconfirmed, not retrying, level=%u cid=%u\r\n", s_avrcp_vol.level, s_avrcp_cid);
    }
    if (action != PL_AVRCP_VOL_SEND) {
        return;
    }
    uint8_t level = s_avrcp_vol.level;
    if (s_avrcp_cid == 0) {
        // No AVRCP connection right now -- the value is dropped, not
        // queued (design sec 8/9 doesn't call for a retry-on-reconnect;
        // the next real host/sink edge will re-propagate once a
        // connection exists). Logged so this is visible, not silent.
        pl_avrcp_vol_reset(&s_avrcp_vol);
        pl_log("avrcp: volume SET dropped, no AVRCP connection, level=%u\r\n", level);
        return;
    }
    uint8_t status = avrcp_controller_set_absolute_volume(s_avrcp_cid, level);
    pl_avrcp_vol_sent(&s_avrcp_vol, status == ERROR_CODE_SUCCESS, now_us);
    if (status != ERROR_CODE_SUCCESS) {
        pl_log("avrcp: avrcp_controller_set_absolute_volume failed status=%u level=%u cid=%u\r\n", status, level, s_avrcp_cid);
        return;
    }
    pl_log(
        "avrcp: SET_ABSOLUTE_VOLUME sent level=%u cid=%u retry=%u\r\n", level, s_avrcp_cid, s_avrcp_vol.retries
    );
}

// Bead pico-link-pbv ROUND 3 (R3-4): the one true usable-payload
// computation. C2-10 established that the packet actually sent is
// sbc_storage_count + 1 bytes (the SBC media header byte), so the usable
// capacity for encoded-frame DATA is max_media_payload_size - 1, not
// max_media_payload_size -- but before round 3 that correction had been
// applied at the fill loop's packet-full check and the send-now trigger
// (both call sites below) while frames_per_packet's own computation at
// STREAM_ESTABLISHED still divided by the UNCORRECTED
// max_media_payload_size, a one-frame-too-generous off-by-one that was
// LATENT (today's MTU isn't an exact multiple of encoded_frame_bytes, so
// it never actually claimed a 7th frame that didn't fit) but stops being
// latent the moment R3-1 makes the credit clamp bound depend on
// frames_per_packet. One function, used at all three sites, so the
// correction can never drift out of sync again.
//
// Bead pico-link-cz0.5.6: the reserved header size is now the ACTIVE
// codec row's own header_bytes (codec_table.h), not a hardcoded 1 --
// SBC's row sets header_bytes=1, reproducing today's behaviour exactly;
// a future codec with a different header shape changes only its own row.
// The row's max_payload_bytes ceiling is applied here too. The function
// itself lives in a2dp_payload.h so a host test can include it.

// Bead pico-link-nli.3 (G2): the tx ring's depth, DERIVED rather than
// stored. The old stored `tx_count` was a read-modify-write touched by
// both the seal side (++) and the send side (--); that is a lost update
// the instant the two sides are on different cores (`pico-link-nli`
// epic, G3). tx_head/tx_tail are each written by only one side, so
// `(tx_head - tx_tail) & PL_A2DP_TX_QUEUE_MASK` needs no lock -- but the
// mask means this ring uses the SAME one-slot-reserved discipline
// pcm_ring.h's "capacity-1 usable" comment documents, and for the same
// reason: with tx_head/tx_tail each reduced mod PL_A2DP_TX_QUEUE_SLOTS
// (as they always have been, just via `%` before this bead and via `&`
// now), a masked subtraction cannot tell "0 sealed" from "SLOTS sealed"
// apart -- both give tx_head == tx_tail. Reserving one slot -- i.e.
// treating PL_A2DP_TX_QUEUE_SLOTS - 1 (7 of 8) as the real usable depth
// and never letting a caller seal past it -- removes the ambiguity: the
// count can now only ever read [0, SLOTS-1], so SLOTS-1 unambiguously
// means "at capacity" and is never confused with "empty" (0). This is
// WHY every full-check below now compares against
// `PL_A2DP_TX_QUEUE_SLOTS - 1`, not `PL_A2DP_TX_QUEUE_SLOTS` as the old
// stored counter's checks did -- that counter could legitimately reach
// SLOTS itself (all slots holding sealed data) because it was a true
// count, not a masked index distance. The new usable ceiling (7) is
// still strictly more headroom than the old hard ceiling (5), so this is
// not a capacity regression.
//
// Wraparound: unsigned subtraction of two uint32_t is defined to wrap
// modulo 2^32, so `tx_head - tx_tail` yields the true forward distance
// even across a 2^32 rollover (not reachable in any uptime that
// matters, but the arithmetic needs no special case for it), and the
// subsequent `& PL_A2DP_TX_QUEUE_MASK` reduces that distance into
// [0, SLOTS) exactly as it does for any non-wrapped difference.
static inline uint32_t pl_a2dp_tx_count(void) {
    return (s_ctx.tx_head - s_ctx.tx_tail) & PL_A2DP_TX_QUEUE_MASK;
}

// Bead pico-link-85v (D6): resets the tx ring to empty -- called at every
// point that already calls pl_pcm_reset() (STREAM_ESTABLISHED/SUSPENDED/
// RELEASED) plus SIGNALING_CONNECTION_RELEASED, which flushed nothing
// before this bead. rtp_next is deliberately NOT touched here -- it is
// preserved across SUSPEND (auto-resume continues one timeline) and reset
// explicitly by the three call sites that want it reset. A grant can
// arrive after this runs (send_requested may already be true inside
// BTstack) -- pl_a2dp_send_media_packet's tx_count==0 guard handles it
// (counted as spurious_grants).
// Bead pico-link-cz0.5.6: factored out of pl_a2dp_fill's two seal sites --
// the fixed-size capacity-full seal (SBC, unchanged behaviour) and the
// codec-reported payload_complete seal (LDAC, self-packetising). Both
// mean the same thing operationally: hand the head slot to the tx ring and
// arm a send. Caller is responsible for the
// `pl_a2dp_tx_count() < PL_A2DP_TX_QUEUE_SLOTS - 1` guard (stop_queue_full)
// BEFORE calling -- this function does not check it.
//
// Bead pico-link-nli.3 (G2): this is the tx ring's PRODUCER side, and as
// of the `pico-link-nli` epic (G3) it is the side that moves to core1.
// The `__dmb()` below is publish-after-write: it orders every store into
// *head (the RTP timestamp, and -- already done by the caller -- the
// slot's encoded payload bytes) BEFORE the tx_head update that hands the
// slot to core0's send side. Without it a core0 consumer could observe
// the new tx_head and read a still-in-flight/torn slot.
static void pl_a2dp_seal_head(void) {
    pl_a2dp_slot_t *head = &s_ctx.tx[s_ctx.tx_head];
    head->rtp_ts = s_ctx.rtp_next;
    s_ctx.rtp_next += (uint32_t)head->frames * s_ctx.frame.pcm_frames_per_encoded_frame;
    __dmb(); // publish-after-write: slot contents visible before tx_head advances
    s_ctx.tx_head = (s_ctx.tx_head + 1u) & PL_A2DP_TX_QUEUE_MASK;
    uint32_t depth = pl_a2dp_tx_count();
    if (depth > s_ctx.tx_depth_max) {
        s_ctx.tx_depth_max = depth;
    }
    s_ctx.payloads_sealed++;
#ifndef PL_ENCODER_ON_CORE1
    if (!s_ctx.send_requested) {
        s_ctx.send_requested = true;
        a2dp_source_stream_endpoint_request_can_send_now(s_ctx.a2dp_cid, s_ctx.local_seid);
    }
#endif
    // Bead pico-link-nli.4 (G3): under PL_ENCODER_ON_CORE1 this function
    // runs on core1, and a2dp_source_stream_endpoint_request_can_send_now
    // is a BTstack call -- forbidden from core1 (design sec 4.3 invariant
    // 5/6; BTstack is not reentrant across cores and owns no cross-core
    // locking of its own). The request is issued instead by core0's media
    // timer handler's "send kick" (design sec 5: "if slots pending and not
    // send_requested, request now") -- see pl_a2dp_media_timer_handler
    // below. send_requested itself stays a plain (non-volatile) bool under
    // core1 mode because it is then written/read ONLY from core0 (this
    // function no longer touches it; pl_a2dp_send_media_packet and the
    // media timer's send-kick are both core0) -- no cross-core access, no
    // barrier needed.
}

// Bead pico-link-nli.3 (G2): still core0-only today, and per the
// `pico-link-nli` epic design (sec 4.2) it stays that way after G3 too --
// every call site (STREAM_ESTABLISHED/SUSPENDED/RELEASED,
// SIGNALING_CONNECTION_RELEASED) runs on core0 while core1 is quiesced by
// the state-machine handshake, so this never races the producer side. No
// barrier needed here for that reason; do not add one speculatively.
static void pl_a2dp_tx_flush(void) {
    for (uint8_t i = 0; i < PL_A2DP_TX_QUEUE_SLOTS; i++) {
        s_ctx.tx[i].len = 0;
        s_ctx.tx[i].frames = 0;
    }
    s_ctx.tx_head = 0;
    s_ctx.tx_tail = 0;
    s_ctx.send_requested = false;
}

// Fills the tx ring from the PCM ring under CREDIT PACING (bead
// pico-link-pbv fix -- see the module doc's sec 11.2 rewrite and
// s_ctx.samples_owed's doc comment for why this replaced a pure
// data-driven drain). IRQ context (0xFF) -- see this file's module doc.
// No allocation (s_pcm_scratch is static, and the tx ring is a fixed
// array), no logging, no blocking; codec->encode() carries the same
// contract (codec_table.h).
//
// Bead pico-link-85v (D1/D4): renamed from pl_a2dp_fill_sbc_buffer. The
// loop is bounded by a real TIME budget, freshly derived every call (D4):
//   dwell_budget_us = min(PL_A2DP_MAX_ENCODE_DWELL_US backstop,
//                          CATCHUP_K * owed_frames * worst_case_encode_us,
//                          2/3 * this tick's own elapsed_us)
//                     floored at worst_case_encode_us (never deadlock).
// stop_dwell is the true safety-trip counter this produces -- nonzero in
// steady state means the dwell-safety bound, not the credit clock, is the
// actual limiter, which must never happen with the credit clamp in place.
//
// D1's core change: a full head slot is no longer a loop STOP. It is a
// SEAL -- the slot is handed to the tx ring and the loop continues into
// the next slot in the SAME tick. Only "no free slot" (stop_queue_full)
// ends the loop early for lack-of-room reasons; the earlier
// one-packet-per-tick ceiling (today a2dp.c's "tick with sbc_ready_to_send
// still true does no filling at all") is gone.
//
// The stop conditions are checked IN THIS ORDER -- dwell, credit,
// queue-full (inside the seal branch), ring-empty -- because the order is
// what makes `starved` (and therefore underrun_events/silent_ticks) mean
// anything. Under credit pacing, frames_this_tick == 0 ROUTINELY means
// "the clock owed less than one whole frame this tick" (normal -- most
// ticks fire faster than one SBC frame's worth of real time, ~2.67ms at
// 48kHz/128), NOT "the ring is empty". Only the ring-empty check, reached
// with the clock AND a slot both still willing, is a real starvation
// signal -- conflating the two would fire underrun_events on ordinary
// ticks, mid-music.
static void pl_a2dp_fill(void) {
    // Bead pico-link-7jol.3, design sec 6.2: the APPLY half of the ABR
    // decide/apply split. Runs once per call, in whichever context calls
    // pl_a2dp_fill (core0 IRQ legacy, core1 under PL_ENCODER_ON_CORE1) --
    // the SAME context that owns the encoder, which is what makes this
    // safe without a lock (see codec_table.h's doc comment on this
    // vtable slot). NULL for a codec row with no ladder (SBC) -- no
    // codec-identity branch, per codec_table.c's own convention.
    if (s_ctx.codec != NULL && s_ctx.codec->apply_pending_tuning != NULL) {
        s_ctx.codec->apply_pending_tuning(s_ctx.codec->state);
    }

    // Bead pico-link-ryw.1, design sec 1.2/3.3: the DSP program handoff's
    // apply step, once per fill -- same decide/apply split and same
    // encoder-owning-context safety argument as apply_pending_tuning
    // above. Never blocks (dsp.h's doc comment on pl_dsp_rt_apply_pending).
    pl_dsp_rt_apply_pending();

    uint16_t frame_bytes = s_ctx.frame.encoded_frame_bytes;
    uint16_t pcm_frame_count = s_ctx.frame.pcm_frames_per_encoded_frame;
    // Bead pico-link-f1rf.5: a 96 kHz ring feeding a 48 kHz codec reads two
    // ring frames per codec frame and decimates; every other supported pair
    // is 1:1. pcm_bytes_needed is RING bytes (the ring-empty test and the
    // read); pcm_frame_count stays CODEC frames (credit, DSP, meter, encode).
    const pl_rate_path_t rate_path = pl_rate_path(pl_pcm_rate_hz(), pl_a2dp_codec_rate_or_default());
#if defined(PL_HIRES_USB) && PL_HIRES_USB
    const bool decimate = rate_path == PL_RATE_PATH_DECIM_96_48;
    // Bead pico-link-f1rf.16.2: 48 kHz host into a 96 kHz codec. Reads half as many
    // ring frames as codec frames; the interpolator's output does not fit over its
    // input, so the input is staged after the output + history (interp48.h).
    const bool interpolate = rate_path == PL_RATE_PATH_INTERP_48_96;
#else
    const bool decimate = false;
    const bool interpolate = false;
#endif
    uint32_t pcm_bytes_needed = pl_rate_path_ring_frames(rate_path, pcm_frame_count) * PL_PCM_FRAME_BYTES;
    uint32_t scratch_bytes_needed = pcm_bytes_needed + (decimate ? 62u * PL_PCM_FRAME_BYTES : 0u);
#if defined(PL_HIRES_USB) && PL_HIRES_USB
    if (interpolate) {
        scratch_bytes_needed = PL_INTERP48_WORK_FRAMES(pcm_frame_count) * PL_PCM_FRAME_BYTES;
    }
#endif

    if (pcm_bytes_needed == 0 || scratch_bytes_needed > sizeof(s_pcm_scratch) ||
        (decimate && pcm_frame_count > 128u) || (interpolate && (pcm_frame_count > 128u || (pcm_frame_count & 1u) != 0u))) {
        // Would overflow s_pcm_scratch -- codec_table.h's frame_info
        // contract was violated (S1's only row, SBC at 128 PCM
        // frames/encoded frame, never hits this). Defensive only.
        s_ctx.pkt_fail++;
        return;
    }

    // Bead pico-link-pbv round 2 (C2-10), round 3 (R3-4), unchanged by
    // pico-link-85v: see pl_a2dp_usable_payload's doc comment for why this
    // must be the one shared computation -- the single correction point
    // for the reserved header-byte offset (do not hardcode `1` anywhere
    // else, D5/pico-link-cz0.5.6).
    uint32_t usable_payload = pl_a2dp_usable_payload(
        s_ctx.max_media_payload_size, s_ctx.frame.header_bytes, s_ctx.frame.max_payload_bytes
    );

#ifndef PL_ENCODER_ON_CORE1
    // Bead pico-link-85v (D4): the dwell budget, derived fresh every call.
    // Bead pico-link-nli.4 (G3), design sec 4.1 change 2: RETIRED under
    // PL_ENCODER_ON_CORE1 -- this bound exists solely to stop one IRQ
    // dwelling too long and starving something else on the SAME core;
    // core1 has no other tenant to yield to. This whole computation
    // (including its read of s_ctx.last_tick_elapsed_us, a core0-written
    // field) is compiled OUT under core1 mode rather than left as a
    // functionally-dead cross-core read -- see stop_dwell's own doc comment
    // on pl_a2dp_ctx_t for why the counter itself stays, wired to nothing,
    // asserted 0.
    uint32_t owed_frames = pcm_frame_count > 0 ? s_ctx.samples_owed / pcm_frame_count : 0;
    uint32_t work_bound_us =
        (uint32_t)((uint64_t)PL_A2DP_CATCHUP_K * owed_frames * s_ctx.frame.worst_case_encode_us);
    uint32_t duty_bound_us = s_ctx.last_tick_elapsed_us != 0
                                  ? (uint32_t)(((uint64_t)2 * s_ctx.last_tick_elapsed_us) / 3)
                                  : PL_A2DP_MAX_ENCODE_DWELL_US; // not yet measured -- don't spuriously bind
    uint32_t dwell_budget_us = PL_A2DP_MAX_ENCODE_DWELL_US;
    if (work_bound_us < dwell_budget_us) {
        dwell_budget_us = work_bound_us;
    }
    if (duty_bound_us < dwell_budget_us) {
        dwell_budget_us = duty_bound_us;
    }
    if (dwell_budget_us < s_ctx.frame.worst_case_encode_us) {
        dwell_budget_us = s_ctx.frame.worst_case_encode_us; // floored -- never deadlock
    }
#endif

    uint8_t frames_this_tick = 0;
    bool starved = false;
    // Bead pico-link-nli.4 (G3): dwell_us itself is kept unconditionally
    // (still feeds dwell_max_us below, a useful diagnostic even without
    // enforcement) -- only the enforcement break is retired under core1
    // mode.
    uint32_t dwell_us = 0;
    for (;;) {
#ifndef PL_ENCODER_ON_CORE1
        // 0. Dwell safety: has this tick's fill loop already consumed its
        // (freshly derived) dwell budget? The one true safety-trip stop
        // reason -- see this function's doc comment.
        if (dwell_us >= dwell_budget_us) {
            s_ctx.stop_dwell++;
            break;
        }
#else
        // 0. Bead pico-link-nli.4 (G3), G4 review hardening: core1's own
        // wall-clock cap -- see PL_A2DP_CORE1_FILL_BUDGET_US's doc
        // comment. Deliberately reuses dwell_us (real measured encode
        // time, accumulated below) rather than adding a second timer read
        // per iteration -- dwell_us is already kept unconditionally for
        // exactly this kind of diagnostic, per its own doc comment above.
        // This does NOT touch the retired frame-count dwell_budget_us
        // computation (still #ifndef'd out above) -- it is a new,
        // independent bound.
        if (dwell_us >= PL_A2DP_CORE1_FILL_BUDGET_US) {
            s_ctx.stop_core1_budget++;
            break;
        }
#endif
        // 1. Credit: has the real-time clock actually owed us a whole
        // encoded frame's worth of samples yet? Most-common stop reason
        // by far in steady state -- not a fault.
        if (s_ctx.samples_owed < pcm_frame_count) {
            s_ctx.stop_credit++;
            break;
        }

        // 1b. Queue-full, checked BEFORE touching the head slot.
        //
        // This looks redundant with the queue-full check inside the
        // payload-full branch below, and today it IS: when the queue is
        // at its usable ceiling the head slot aliases tx_tail's
        // sealed-unsent payload, but every seal happens BECAUSE the slot
        // could not take another frame, so that stale head always
        // re-trips payload-full and breaks there before anything is
        // written into it.
        //
        // That safety is EMERGENT, not structural -- it rests on the
        // invariant "every sealed slot is full". pico-link-cz0.5.6 breaks
        // that invariant on purpose: LDAC self-packetises and seals when
        // its encoder reports payload_complete, which can be well short
        // of usable_payload. A short sealed slot WOULD have room, would
        // fall through to the encode below, and would silently corrupt a
        // sealed, unsent packet already queued for transmission.
        //
        // So make the invariant explicit here rather than leaving the
        // next codec row to discover it as an audio-corruption bug.
        //
        // Bead pico-link-nli.3 (G2): the comparison is `SLOTS - 1`, not
        // `SLOTS` -- see pl_a2dp_tx_count()'s doc comment for why a
        // derived, masked count needs a reserved slot to disambiguate
        // full from empty.
        if (pl_a2dp_tx_count() >= PL_A2DP_TX_QUEUE_SLOTS - 1u) {
            s_ctx.stop_queue_full++;
            break;
        }

        pl_a2dp_slot_t *head = &s_ctx.tx[s_ctx.tx_head];
        if (head->len == 0) {
            // Fresh slot (never filled, or freed by a send/flush -- both
            // reset len to 0). Reserve the header byte(s) (data[0..],
            // written at send time -- see pl_a2dp_send_media_packet).
            // Bead pico-link-cz0.5.6: header_bytes is the active codec
            // row's own declared header size (codec_table.h), not a
            // hardcoded 1 -- SBC's row sets it to 1, reproducing today's
            // behaviour exactly.
            head->len = s_ctx.frame.header_bytes;
            head->frames = 0;
        }
        uint32_t data_bytes_so_far = (uint32_t)head->len - s_ctx.frame.header_bytes;

        // 2. Payload-full: is there room for one more frame in the head
        // slot? Not a fault -- it means this slot is done. SEAL it (D1)
        // and continue into the next slot in the SAME tick, unless there
        // is no next slot (stop_queue_full -- the new ceiling tripwire).
        //
        // Bead pico-link-cz0.5.6: this capacity-based seal is a FIXED-SIZE
        // codec concept -- it only applies when frame_bytes > 0 (SBC).
        // Self-packetising codecs (frame_bytes == 0, e.g. LDAC) have no
        // fixed per-frame size to check against usable_payload here; they
        // seal via the payload_complete branch after encode() below
        // instead. This is a branch on the row's DECLARED FRAME SHAPE
        // (codec_table.h's own encoded_frame_bytes==0 convention, S1's
        // design), not a codec-identity branch -- see codec_table.h:4-11.
        if (frame_bytes > 0 && data_bytes_so_far + frame_bytes > usable_payload) {
            if (pl_a2dp_tx_count() >= PL_A2DP_TX_QUEUE_SLOTS - 1u) {
                s_ctx.stop_queue_full++;
                break;
            }
            pl_a2dp_seal_head();
            continue; // re-evaluate dwell/credit/queue-full against the fresh head slot
        }

        // 3. Ring-empty: the clock says we should encode and there is
        // room to, but the ring genuinely has nothing to give us. This is
        // the ONE true starvation signal.
        if (pl_pcm_fill_bytes() < pcm_bytes_needed) {
            starved = true;
            s_ctx.stop_ring_empty++;
            break;
        }

        // Decimating: the ring frames land after the history slot; the
        // decimator turns them into pcm_frame_count frames at s_pcm_scratch[0].
#if defined(PL_HIRES_USB) && PL_HIRES_USB
        uint8_t *read_dst = (uint8_t *)s_pcm_scratch;
        if (decimate) {
            read_dst = (uint8_t *)&s_pcm_scratch[PL_DECIM96_HIST_FRAMES * 2u];
        } else if (interpolate) {
            read_dst = (uint8_t *)&s_pcm_scratch[(pcm_frame_count + PL_INTERP48_HIST_FRAMES) * 2u];
        }
        uint32_t got = pl_pcm_read(read_dst, pcm_bytes_needed);
#else
        uint32_t got = pl_pcm_read((uint8_t *)s_pcm_scratch, pcm_bytes_needed);
#endif
        if (got != pcm_bytes_needed) {
            // Bead pico-link-okx D10: was an uncounted break. Ring gave
            // less than its own fill_bytes() promised -- shouldn't happen,
            // defend anyway, but now visible if it does.
            s_ctx.fill_short_read++;
            break;
        }

        // Bead pico-link-ryw.1, design sec 1.2: t0 moved up here (was
        // right before encode) so dwell_us's final delta covers the DSP
        // stage too, not just encode -- see PL_DSP_WORST_CASE_US's doc
        // comment on the quiesce _Static_assert below for why that
        // honesty matters. pl_dsp_rt_process is in-place, int16 in and
        // out, and is a structural no-op (bit-exact bypass) when no
        // program is active.
        uint64_t t0 = time_us_64();
        uint64_t t_dec = t0;
#if defined(PL_HIRES_USB) && PL_HIRES_USB
        if (decimate) {
            pl_dsp_rt_decim96_process(&s_decim96, s_pcm_scratch, pcm_frame_count);
            t_dec = time_us_64();
            uint32_t dt_dec = (uint32_t)(t_dec - t0);
            s_decim_sum_us += dt_dec;
            s_decim_count++;
            if (dt_dec > s_decim_win_max_us) {
                s_decim_win_max_us = dt_dec;
            }
        } else if (interpolate) {
            pl_dsp_rt_interp48_process(&s_interp48, s_pcm_scratch, pcm_frame_count);
            t_dec = time_us_64();
            uint32_t dt_int = (uint32_t)(t_dec - t0);
            s_interp_sum_us += dt_int;
            s_interp_count++;
            if (dt_int > s_interp_win_max_us) {
                s_interp_win_max_us = dt_int;
            }
        }
#endif
        pl_dsp_rt_process(s_pcm_scratch, pcm_frame_count);
        uint64_t t_dsp = time_us_64();
        pl_dsp_rt_record_time((uint32_t)(t_dsp - t_dec));

        // Bead pico-link-du0: fold this unit's PCM into the OUT-meter
        // accumulator right where it's already sitting for encoding.
        // Bead pico-link-ryw.1: now reads POST-DSP (design sec 1.2's
        // "should the meter read post-DSP" recommendation) -- this call
        // moved below the pl_dsp_rt_process above, still before encode,
        // so this addition is still never mixed into dwell_us/enc_max_us's
        // own encode-cost accounting.
        pl_a2dp_accumulate_levels(s_pcm_scratch, pcm_frame_count);

        pl_codec_encode_result_t result = s_ctx.codec->encode(
            s_ctx.codec->state, s_pcm_scratch, &head->data[head->len], (uint16_t)(sizeof(head->data) - head->len)
        );
        uint32_t dt_enc = (uint32_t)(time_us_64() - t_dsp);
        if (dt_enc > s_ctx.enc_max_us) {
            s_ctx.enc_max_us = dt_enc;
        }
        // Bead pico-link-nli.9 (P1): windowed sum/count/max for
        // pl_a2dp_report's enc_mean_us -- see the struct fields' doc
        // comment for the producer/consumer discipline. Encode-only (dt_enc,
        // not dt0), per design sec 1.3: "Keep enc_* encode-only, so the two
        // costs stay separable."
        s_ctx.enc_sum_us += dt_enc;
        s_ctx.enc_count++;
        if (dt_enc > s_ctx.enc_win_max_us) {
            s_ctx.enc_win_max_us = dt_enc;
        }
        // Bead pico-link-ryw.1, design sec 1.2/1.3: dwell_us's final delta
        // is measured from t0 (before DSP), not t_dsp -- so this ONE
        // increment already covers DSP + encode combined for this unit;
        // adding dt_enc a second time here would double-count the encode
        // portion.
        dwell_us += (uint32_t)(time_us_64() - t0);
        if (dwell_us > s_ctx.dwell_max_us) {
            s_ctx.dwell_max_us = dwell_us;
        }
#ifdef PL_ENCODER_ON_CORE1
        // f1rf.12: real anomaly = beyond cap + one declared worst-case unit.
        if (dwell_us > PL_A2DP_CORE1_FILL_BUDGET_US + s_ctx.frame.worst_case_encode_us + PL_DSP_WORST_CASE_US +
                           (decimate ? PL_A2DP_DECIM_WORST_CASE_US : 0u) + (interpolate ? PL_A2DP_INTERP_WORST_CASE_US : 0u)) {
            s_ctx.dwell_over_bound++;
        }
#endif
        if (!result.ok) {
            s_ctx.pkt_fail++;
            break;
        }

        // Bead pico-link-cz0.5.6: bytes_written/frames_emitted may both be
        // 0 -- a self-packetising codec (LDAC) accumulating internally
        // with nothing to hand back yet. That is a SUCCESSFUL call (PCM
        // was consumed), not a failure and not a stop condition -- the PCM
        // unit's samples are spent below and the loop continues to the
        // next unit exactly as if a fixed-size codec had produced a frame.
        if (result.bytes_written > 0) {
            head->len = (uint16_t)(head->len + result.bytes_written);
            head->frames = (uint16_t)(head->frames + result.frames_emitted);
        }
        s_ctx.samples_owed -= pcm_frame_count;
        frames_this_tick++;

        // Bead pico-link-cz0.5.6: the codec-driven seal. Only self-
        // packetising codecs ever set this (SBC's row always returns
        // payload_complete=false, see codec_sbc.c -- this branch is
        // therefore dead code on the proven-audible SBC path, not a
        // behaviour change to it). The tx_count guard mirrors the
        // fixed-size seal's own stop_queue_full check above.
        if (result.payload_complete) {
            if (pl_a2dp_tx_count() >= PL_A2DP_TX_QUEUE_SLOTS - 1u) {
                s_ctx.stop_queue_full++;
                break;
            }
            pl_a2dp_seal_head();
        }
    }

    // Cumulative -- see enc_frames_total's doc comment on pl_a2dp_ctx_t
    // for the acceptance-criterion rate this feeds.
    s_ctx.enc_frames_total += frames_this_tick;

    // Beads pico-link-rzqd and c533: underrun_events counts starvation
    // EPISODES, starved_us the time in starved streaks -- see starve_logic.h.
    // silent_ticks is the pre-increment value here. s_starve is private to
    // whichever context calls pl_a2dp_fill (single-writer in both builds).
    static pl_starve_state_t s_starve;
    pl_starve_result_t starve = pl_starve_step(
        &s_starve, starved, s_ctx.silent_ticks, pl_pcm_fill_bytes(),
        pl_starve_end_fill_bytes(pl_pcm_target_fill_bytes()), time_us_64()
    );
    if (starve.new_episode) {
        s_ctx.underrun_events++;
    }
    s_ctx.starved_us += starve.streak_us;
    if (starved) {
        s_ctx.silent_ticks++;
    } else {
        s_ctx.silent_ticks = 0;
    }

    // Bead pico-link-du0: reduce/publish the OUT-meter accumulator, once
    // per fill call regardless of how many units this tick encoded --
    // keeps the once-per-window isqrt/publish cost off the per-unit hot
    // path above.
    //
    // Bead pico-link-nli.5 (G4): unconditional in both builds. Under
    // PL_ENCODER_ON_CORE1 this runs in core1 thread context and writes
    // only the seqlock below (design sec 4.3 invariant 6 -- no bt.c ring
    // push here, unlike the pico-link-nli.4 interim state this replaces);
    // under the OFF path it's the same IRQ-context call site pico-link-du0
    // originally wired. Either way the write lands in s_level_snapshot,
    // and core0's superloop (pl_a2dp_poll_levels, called from main.c after
    // pl_ui_tick) is what turns it into the actual LevelsChanged push.
    pl_a2dp_publish_levels();
}

// Bead pico-link-85v (D1/D6): sends the slot at tx_tail as one AVDTP media
// packet -- the tx-ring counterpart of the old single-buffer
// pl_a2dp_send_media_packet (SBC media header byte = frame count, RTP
// timestamp is the slot's own rtp_ts, stamped at SEAL not at send). Called
// from A2DP_SUBEVENT_STREAMING_CAN_SEND_MEDIA_PACKET_NOW, IRQ context.
//
// The re-arm below (request_can_send_now while the queue is still
// non-empty) is the whole fix this bead exists for, and it is legal:
// btstack's avdtp.c clears stream_endpoint->request_can_send_now BEFORE
// dispatching to us, then re-checks it AFTER we return and re-requests if
// we set it -- verified against pico-sdk 2.1.1's vendored btstack,
// avdtp.c:546-552. The next grant arrives as soon as L2CAP has an ACL
// buffer, not at the next media tick -- the drain becomes ACL-credit-bound
// rather than tick-bound.
//
// pico-link-j68 (D6): a grant can arrive after pl_a2dp_tx_flush() already
// ran (SUSPEND/reconnect) -- send_requested may still be true inside
// BTstack. The tx_count==0 guard below is the fix: previously this
// function checked neither state nor storage count and sent an
// unsolicited 1-byte payload with num_frames=0.
//
// Bead pico-link-nli.3 (G2): this is the tx ring's CONSUMER side, and
// stays on core0 (0xFF, this file's IRQ-context contract) even after the
// `pico-link-nli` epic moves the producer (pl_a2dp_seal_head) to core1.
// Two `__dmb()`s bracket the cross-core-sensitive part:
// - read-after-acquire, AFTER the tx_count()==0 check and BEFORE touching
//   `slot`: orders the read of tx_head/tx_tail (via pl_a2dp_tx_count()
//   above) before the reads of slot->frames/rtp_ts/data/len, mirroring
//   pl_a2dp_seal_head()'s publish-after-write on the other side --
//   without it this core could observe a just-sealed tx_head and still
//   read stale/torn slot bytes. It must sit after the tx_count() load
//   (an early return has nothing to order) and before the slot reads
//   (the actual dependency it protects), not before the tx_count() load
//   itself.
// - publish-after-read, before advancing tx_tail: orders every read of
//   `slot` above it before the tx_tail update that tells core1 the slot
//   is free to reuse. Without it core1 could start overwriting the slot
//   while this function is still mid-read of it.
// Bead pico-link-8pp1.1, design sec 5: "no stall-duration counter (grant
// gap)". 0 means "no grant observed yet this stream" (set at STREAM_STARTED
// alongside the other high-water-mark resets) -- the first real grant of a
// stream must not be measured against a stale timestamp from before it.
// Single-writer (this function, core0's 0xFF IRQ context, same as every
// other s_ctx write in this function), single-reader-never (nothing else
// touches it), so a plain static needs no volatile/lock, same as
// s_starve in pl_a2dp_fill.
static uint64_t s_last_grant_us;
// Bead pico-link-pvsy: 32-bit copy the thread-context report can read without
// tearing, so grant age stays live when grants stop. 0 = none this stream.
static volatile uint32_t s_last_grant_us32;

static void pl_a2dp_send_media_packet(void) {
    // Bead pico-link-8pp1.1: measure the gap BEFORE any early return below,
    // so a spurious grant (tx_count==0) still counts toward the real grant
    // cadence -- what's being measured is "is the radio granting us
    // CAN_SEND_MEDIA_PACKET_NOW at all", not "did we have something to
    // send when it did".
    uint64_t now_us = time_us_64();
    if (s_last_grant_us != 0) {
        uint32_t gap_us = (uint32_t)(now_us - s_last_grant_us);
        if (gap_us > s_ctx.max_grant_gap_us) {
            s_ctx.max_grant_gap_us = gap_us;
        }
        if (gap_us > 20000u) {
            s_ctx.stall_episodes++;
            s_ctx.stall_gap_over_20ms++;
            if (gap_us > 50000u) {
                s_ctx.stall_gap_over_50ms++;
                if (gap_us > 100000u) {
                    s_ctx.stall_gap_over_100ms++;
                }
            }
        }
    }
    s_last_grant_us = now_us;
    s_last_grant_us32 = (uint32_t)now_us | 1u;

    s_ctx.grants++;

    if (pl_a2dp_tx_count() == 0) {
        s_ctx.spurious_grants++;
        s_ctx.send_requested = false;
        return;
    }
    __dmb(); // read-after-acquire: order the tx_count() read above before the slot reads that follow

    pl_a2dp_slot_t *slot = &s_ctx.tx[s_ctx.tx_tail];
    // header_bytes == 1 is the shared 1-byte fragmentation/start/last/
    // num_frames header (SBC, LDAC). A row with no header has audio at
    // data[0], which must not be overwritten.
    if (s_ctx.frame.header_bytes == 1) {
        slot->data[0] = (uint8_t)slot->frames; // (fragmentation<<7)|(start<<6)|(last<<5)|num_frames -- no fragmentation here
    }
    uint8_t status;
    if (s_ctx.frame.rtp_header) {
        status = a2dp_source_stream_send_media_payload_rtp(
            s_ctx.a2dp_cid, s_ctx.local_seid, 0, slot->rtp_ts, slot->data, slot->len
        );
    } else {
        status = a2dp_source_stream_send_media_packet(s_ctx.a2dp_cid, s_ctx.local_seid, slot->data, slot->len);
    }
    if (status == ERROR_CODE_SUCCESS) {
        s_ctx.pkt_sent++;
    } else {
        s_ctx.pkt_fail++;
    }

    // Both send calls copy into an L2CAP
    // buffer synchronously -- the slot is free the instant this call
    // returns (no in-flight retention, no DMA-lifetime hazard). len == 0
    // is this slot's "fresh" sentinel for pl_a2dp_fill's next use of it.
    slot->len = 0;
    slot->frames = 0;
    __dmb(); // publish-after-read: slot reads above complete before tx_tail frees the slot for core1 to reuse
    s_ctx.tx_tail = (s_ctx.tx_tail + 1u) & PL_A2DP_TX_QUEUE_MASK;

    if (pl_a2dp_tx_count() > 0) {
        a2dp_source_stream_endpoint_request_can_send_now(s_ctx.a2dp_cid, s_ctx.local_seid);
    } else {
        s_ctx.send_requested = false;
    }
}

// Bead pico-link-nli.4 (G3), design sec 4.1 change 1: extracted from
// pl_a2dp_media_timer_handler's body so the SAME credit-clock arithmetic
// (samples_owed/samples_owed_rem_us accrual + the ring-keyed clamp) can be
// driven by two different tick sources without being re-derived: the media
// timer's own ~10ms elapsed_us under the legacy (single-core) build, or
// core1's own time_us_64() delta under PL_ENCODER_ON_CORE1 (see the CORE1
// section below). elapsed_us is the only input; every field this touches
// (samples_owed, samples_owed_rem_us, credit_clamped_samples,
// credit_clamp_events) is owned by whichever context is currently allowed
// to run the fill loop (core0 legacy, core1 under this epic) -- never both
// at once, so no cross-core synchronization is needed here even though the
// FUNCTION itself is now shared code.
// Bead pico-link-f1rf.3: the ring rate (the USB stream rate, pcm_ring.h) and
// the codec rate (what the encoder consumes per second) are two numbers that
// only coincide today. These convert a frame count between them for the same
// duration; they are the identity (no arithmetic) when the rates are equal,
// which is every build until the 96 kHz USB mode (f1rf.4) and the 96 -> 48
// decimator (f1rf.5) exist. The credit clock (samples_owed) counts CODEC-rate
// frames; the ring fill counts RING-rate bytes.
static uint32_t pl_a2dp_codec_rate_or_default(void) {
    uint32_t r = s_ctx.format.sample_rate_hz;
    return r != 0 ? r : PL_PCM_RATE_48K_HZ;
}

static uint32_t pl_a2dp_ring_to_codec_frames(uint32_t ring_frames) {
    uint32_t codec = pl_a2dp_codec_rate_or_default();
    uint32_t ring = pl_pcm_rate_hz();
    return codec == ring ? ring_frames : (uint32_t)(((uint64_t)ring_frames * codec) / ring);
}

static uint32_t pl_a2dp_codec_to_ring_frames(uint32_t codec_frames) {
    uint32_t codec = pl_a2dp_codec_rate_or_default();
    uint32_t ring = pl_pcm_rate_hz();
    return codec == ring ? codec_frames : (uint32_t)(((uint64_t)codec_frames * ring) / codec);
}

uint32_t pl_a2dp_codec_rate_hz(void) {
    return pl_a2dp_codec_rate_or_default();
}

static void pl_a2dp_accrue_credit(uint32_t elapsed_us) {
    // Credit-pacing accrual (bead pico-link-pbv fix). Accrues
    // unconditionally every tick, including IDLE/PRIMING -- harmless,
    // since STREAM_STARTED resets samples_owed/samples_owed_rem_us to
    // 0, so accrual only ever matters from the instant real streaming
    // begins. sample_rate_hz falls back to 48000 before the first
    // codec negotiation has populated s_ctx.format (a2dp.c never
    // reaches STREAMING before that anyway, so this only affects
    // idle-tick bookkeeping that gets discarded regardless).
    uint32_t sample_rate = pl_a2dp_codec_rate_or_default();
    uint64_t owed_us_hz = (uint64_t)elapsed_us * sample_rate + s_ctx.samples_owed_rem_us;
    // The real PCM-sample-frames accrued THIS tick. Bead pico-link-nzw:
    // no longer a term of the credit clamp bound below (that bound is
    // now keyed to the ring's fill, not to per-tick accrual or packet
    // size -- see the clamp's own comment) -- still needed here to
    // update samples_owed/samples_owed_rem_us.
    uint32_t accrued_this_tick = (uint32_t)(owed_us_hz / 1000000u);
    s_ctx.samples_owed_rem_us = (uint32_t)(owed_us_hz % 1000000u);

    // Bead pico-link-ycm2.7.1, design sec 2b: the drain-rate servo's
    // correction, applied here as accrual = sample_rate * (1 +
    // servo_ppm/1e6) -- drain_servo.c carries its own fixed-point
    // remainder across calls (see its doc comment on why that remainder
    // MUST be carried: a realistic ppm correction is sub-sample-per-tick).
    // Signed: clamp the combined accrual at 0, not negative -- a negative
    // servo correction can only ever slow this tick's accrual to nothing,
    // never make samples_owed go backwards.
    int64_t total_accrued = (int64_t)accrued_this_tick + pl_drain_servo_accrue_extra_samples(elapsed_us, sample_rate);
    if (total_accrued < 0) {
        total_accrued = 0;
    }
    s_ctx.samples_owed += (uint32_t)total_accrued;

    // Bead pico-link-pbv ROUND 3 (R3-1) / bead pico-link-nzw: clamp the
    // credit to the largest backlog the drain can genuinely retire.
    // Round 2's bound (exactly one packet) sat precisely on the
    // drain's natural steady-state operating point (measured ~7.2
    // frames against a 7-frame bound), so it stopped being a windup
    // guard and became an in-band regulator that converts ordinary
    // tick jitter into permanently destroyed credit -- see
    // credit_clamped_samples's doc comment on pl_a2dp_ctx_t for the
    // full mechanism.
    //
    // Round 3's fix (keyed to frames_per_packet, i.e. PACKET SIZE) was
    // itself wrong: credit is only fictitious when the RING is dry.
    // Keying the bound to packet size means it can ALSO bind while the
    // ring is deep, where the credit is genuine and destroying it is
    // simply lost drain -- every such event is a permanent step up in
    // ring fill, removable only by the +/-500ppm USB feedback loop at
    // ~96 B/s (roughly 48 SECONDS to work off one clamp event). See
    // bead pico-link-nzw and .planning/design/2026-08-30-pcm-pacing.md
    // finding 2.
    //
    // The corrected bound is keyed to the RING, not the packet: the
    // ring's current fill converted to sample-frames (pl_pcm_fill_bytes()
    // / PL_PCM_FRAME_BYTES -- everything the drain could legitimately
    // retire right now) plus one frame (the sub-frame remainder
    // pcm_frame_count granularity forces). This never binds while the
    // ring is full/deep (fill_bytes alone already exceeds any real
    // samples_owed there), and is exactly the deficit-side resync the
    // clamp was meant to be: it only bites when the ring is dry enough
    // that samples_owed has run ahead of what physically exists to
    // drain.
    //
    // pcm_frame_count_for_clamp guards against clamping before a codec
    // has negotiated (frames_per_packet/pcm_frames_per_encoded_frame
    // both 0 pre-negotiation) -- accrual during IDLE/PRIMING is
    // discarded at STREAM_STARTED anyway (see samples_owed's doc
    // comment), so skipping the clamp there is harmless.
    uint32_t pcm_frame_count_for_clamp = s_ctx.frame.pcm_frames_per_encoded_frame;
    if (s_ctx.frames_per_packet > 0 && pcm_frame_count_for_clamp > 0) {
        uint32_t max_samples_owed =
            pl_a2dp_ring_to_codec_frames(pl_pcm_fill_bytes() / PL_PCM_FRAME_BYTES) + pcm_frame_count_for_clamp;
        if (s_ctx.samples_owed > max_samples_owed) {
            uint32_t excess_samples = s_ctx.samples_owed - max_samples_owed;
            s_ctx.samples_owed = max_samples_owed;
            // R3-2: exact accounting, no division, no truncation --
            // see credit_clamped_samples's doc comment for why round
            // 2's floor-divided credit_clamped could not close the
            // conservation identity.
            s_ctx.credit_clamped_samples += excess_samples;
            s_ctx.credit_clamp_events++;
        }
    }
}

// === RESYNC TRIM (bead pico-link-quzf, design
// .planning/design/2026-09-23-core1-resync-trim.md): DECIDE on core0,
// APPLY on the tail owner, COMPLETE on core0. Same split as the 7jol.3
// LDAC ABR controller (DECIDE writes one request word on core0; APPLY runs
// where the encoder lives) -- reuse of that pattern, not a second one.
// Defined here, ABOVE the CORE1 section below, because
// pl_a2dp_resync_apply() is called from pl_a2dp_core1_entry under
// PL_ENCODER_ON_CORE1 and must already be visible to it; all three
// functions are plain (non-ifdef'd) statics compiled in BOTH builds, with
// the ifdef only at call sites (media timer handler below, and
// pl_a2dp_core1_entry/pl_a2dp_core1_arm_running in the CORE1 section).
//
// Only the tail owner (core1 under ON, core0's own IRQ under OFF) ever
// moves pcm_ring's s_tail via pl_pcm_trim_to -- the SPSC/single-writer
// invariant pcm_ring.h's module doc requires. Only core0 ever touches
// usb_audio state (pl_usb_audio_streaming) and drain_servo state
// (pl_drain_servo_fill_ema/_reset) and s_ctx's
// resync_drops/resync_events/last_resync_us counters -- core1 must not
// call into a module whose state it does not own (see s_enc_heartbeat's
// doc comment). No lock: pico_cyw43_arch_threadsafe_background
// (CMakeLists.txt) serializes BTstack timers/packet handlers into one
// async_context, so the media timer (decide/complete) and STREAM_STARTED
// (the cancel below) never run concurrently with each other on core0. Do
// NOT add a critical section here.
//
// One writer per shared word: core0 writes s_trim_req_seq; the applier
// (whoever it is per build) writes s_trim_dropped then s_trim_ack_seq. An
// outstanding request is (s_trim_req_seq != s_ctx.trim_seen_ack) -- decide
// refuses to fire again while true, so a stalled applier cannot bank
// multiple cuts and release them in a burst later. No payload travels with
// the request: the applier re-reads pl_pcm_target_fill_bytes() itself,
// which STREAM_ESTABLISHED writes once before RUNNING is published and
// never touches again while core1 runs, so it is stable to read from
// either core without a barrier of its own.
static volatile uint32_t s_trim_req_seq;
static volatile uint32_t s_trim_ack_seq;
static volatile uint32_t s_trim_dropped;

// Bead pico-link-8pp1.1, design sec 3 ("The mechanism: a hold timer, not a
// bigger target"): the trim's policy, core0-private, read only by
// pl_a2dp_resync_decide below -- APPLY/COMPLETE and the trim-to-target
// value are untouched by this bead (design sec 3's "Invariants"). Two
// separate aligned 32-bit words, not a struct, matching this file's
// existing convention for a value crossed between contexts without a lock
// (e.g. s_debug_skip_media_ticks above): the writer is
// pl_a2dp_debug_set_trim_policy(), called from debug_remote.c's poll
// (PL_DEBUG_REMOTE, thread context, superloop); the reader is decide()
// below, core0's media-timer IRQ. Each field is a single aligned word, so
// a read can never observe a torn value, only a slightly-stale one (one
// field updated, the other not yet) -- harmless for a live-tunable policy
// knob with no safety property resting on the two fields changing
// atomically together.
//
// Defaults are bit-identical to pre-8pp1.1 behaviour: hold_ms=0 means
// soft_trip in decide() below fires on the SAME tick over_soft first turns
// true (see decide()'s comment), and hard_band_bytes defaults to
// PL_PCM_TRIM_BAND_BYTES -- the same 15ms band decide() has always used --
// so with defaults, over_hard and soft_trip both become true at exactly
// the same instant decide() used to trip, and the trim fires on the same
// tick as before.
static volatile uint32_t s_trim_hold_ms;
// Held in milliseconds and converted at use (x pl_pcm_bytes_per_ms()), so a
// ring-rate change cannot leave a stale byte count (bead pico-link-f1rf.3).
static volatile uint32_t s_trim_hard_band_ms = PL_PCM_TRIM_BAND_MS;

// Bead pico-link-8pp1.4: the ALWAYS-COMPILED setter/getter -- S1's
// pl_a2dp_debug_set_trim_policy/pl_a2dp_debug_trim_policy below were
// PL_DEBUG_REMOTE-only (the CDC knob), but S3's persisted cushion policy
// (persist.c's boot load) and the SET_CUSHION_POLICY command handler
// (bt.c) both need to apply this policy in a SHIPPING build, where
// debug_remote.c is not even compiled in. hard_band_ms is stored as
// milliseconds; decide() below multiplies by pl_pcm_bytes_per_ms() (192 at
// 48 kHz, the old hard-coded conversion). Clamped to keep the hard
// band inside the ring's own headroom (design sec 3: target 30ms + hard
// 70ms + ~64ms EMA ramp lag ~= 164ms < the 32KB ring's 170ms capacity;
// anything above 70ms makes the drop-newest overflow reachable before the
// hard trip) and the hold time to a sane upper bound (a policy that never
// trips is a latent overflow, not a feature). Thread-context caller only
// (persist.c's boot init, bt.c's pending-queue drain, debug_remote.c's
// poll) -- same single-writer contract as s_debug_skip_media_ticks above:
// whichever caller runs, it runs on the superloop/async_context, never an
// IRQ.
void pl_a2dp_set_trim_policy(uint32_t hold_ms, uint32_t hard_band_ms) {
    if (hold_ms > 10000u) {
        hold_ms = 10000u;
    }
    if (hard_band_ms > 70u) {
        hard_band_ms = 70u;
    }
    s_trim_hold_ms = hold_ms;
    s_trim_hard_band_ms = hard_band_ms;
}

// Reports the CURRENT policy back in the same units the setter takes.
// Thread-context caller only, same contract as the setter above.
void pl_a2dp_trim_policy(uint32_t *hold_ms, uint32_t *hard_band_ms) {
    *hold_ms = s_trim_hold_ms;
    *hard_band_ms = s_trim_hard_band_ms;
}

// Bead pico-link-8pp1.4 (S3): maps `pico_link_core::audio::CushionPolicy`'s
// wire byte (`0` = unset, `1` = Low, `2` = Stable; the reserved future
// Super-stable `3` and any other value fall back to Low) onto the named
// hold_ms/hard_band_ms pairs from design sec 3 and calls
// pl_a2dp_set_trim_policy above -- the ONE place these two named policies'
// numeric values live, so persist.c's boot load and bt.c's
// PL_COMMAND_TAG_SET_CUSHION_POLICY handler both apply exactly the same
// values the design specifies (debug_remote.c's "TRIM POLICY LOW"/"TRIM
// POLICY STABLE" CDC commands predate this bead and keep their own
// inline literals -- see pico-link-8pp1.1 -- but they are the same
// numbers). Thread-context caller only, same contract as the setter
// above.
void pl_a2dp_set_cushion_policy(uint8_t policy_wire) {
    switch (policy_wire) {
        case 2:
            pl_a2dp_set_trim_policy(3000u, 70u); // Stable
            break;
        default:
            pl_a2dp_set_trim_policy(0u, 15u); // Low (also the fallback for 0/unset/3-reserved)
            break;
    }
}

#ifdef PL_DEBUG_REMOTE
// Bead pico-link-8pp1.1: the CDC knob (debug_remote.c) calls this to
// switch the policy live, no reflash -- design sec 5's measurement round
// needs arms A1/B1/A2/B2 to share one build and one RF environment. Thin
// wrapper over the always-compiled pl_a2dp_set_trim_policy above (bead
// pico-link-8pp1.4) -- kept as a separate debug-prefixed name/doc site so
// debug_remote.c's call sites and their history stay readable.
void pl_a2dp_debug_set_trim_policy(uint32_t hold_ms, uint32_t hard_band_ms) {
    pl_a2dp_set_trim_policy(hold_ms, hard_band_ms);
}

// Reports the CURRENT policy back in the same units the setter takes, for
// the CDC "TRIM POLICY GET" command -- thread-context caller only, same
// contract as the setter above.
void pl_a2dp_debug_trim_policy(uint32_t *hold_ms, uint32_t *hard_band_ms) {
    pl_a2dp_trim_policy(hold_ms, hard_band_ms);
}
#endif

// Media-timer DECIDE phase, BOTH builds, same call site the old ifndef'd
// fhf trim block used to occupy. Bead pico-link-8pp1.1, design sec 3:
// replaces the single fhf trip with two -- soft_trip (fill_ema over
// today's 15ms band, continuously for s_trim_hold_ms) and over_hard
// (fill_ema over target + s_trim_hard_band_ms x bytes/ms, immediate, an overflow
// guard) -- either one fires the same trim-to-target this file has always
// done. s_soft_over_since_us is this decide loop's own hold-timer state:
// 0 means "not currently over the soft band"; any other value is the
// instant it most recently became true. Reset to 0 on host_silent (a
// paused host must not accrue hold time toward a trim it will never need
// -- same reasoning as the ABR controller's host_silent gate above) and
// whenever the EMA drops back under the soft band. The outstanding-request
// guard is UNCHANGED from fhf/quzf: refuse to fire (or to update
// last_resync_us) while a request is outstanding, so decide can never
// stack a second cut ahead of the first one's COMPLETE.
static uint64_t s_soft_over_since_us;
// Bead pico-link-1015: core0-private, same owner as s_soft_over_since_us.
static pl_pcm_overflow_trim_t s_overflow_trim;

// Publishes one trim request to the tail owner.
static void pl_a2dp_resync_request(uint64_t now_us) {
    s_ctx.last_resync_us = now_us;
    __dmb(); // publish-after-write: order last_resync_us before the request that signals the applier
    s_trim_req_seq++;
}

static void pl_a2dp_resync_decide(uint64_t now_us, bool host_silent) {
    if (host_silent) {
        s_soft_over_since_us = 0;
        pl_pcm_overflow_trim_reset(&s_overflow_trim, pl_pcm_overrun_frames());
        return;
    }
    if (s_trim_req_seq != s_ctx.trim_seen_ack) {
        // Outstanding request: the previous cut has not been COMPLETEd yet
        // (or, under ON, not even APPLYed yet). Wait.
        return;
    }
    int32_t fill_ema = pl_drain_servo_fill_ema();
    uint32_t target = pl_pcm_target_fill_bytes();

    // Bead pico-link-1015: the ring overflowed since the last look -- trim
    // now, ahead of the EMA trips and their 2s lockout below. See
    // pl_pcm_overflow_trim_due (pcm_ring.h).
    if (pl_pcm_overflow_trim_due(&s_overflow_trim, pl_pcm_overrun_frames(), pl_pcm_fill_bytes(), target, now_us,
                                 s_ctx.last_resync_us)) {
        pl_a2dp_resync_request(now_us);
        return;
    }

    // Bead pico-link-8pp1.1, design sec 5 instrumentation: fill_ema peak,
    // updated whenever this decide loop actually reads a fresh EMA (i.e.
    // not host_silent, no outstanding request) -- a no-op write when the
    // EMA hasn't grown, so this costs nothing extra on the healthy-tick
    // path below.
    if (fill_ema > 0 && (uint32_t)fill_ema > s_ctx.fill_ema_peak_bytes) {
        s_ctx.fill_ema_peak_bytes = (uint32_t)fill_ema;
    }

    bool over_soft = fill_ema > 0 && (uint32_t)fill_ema > target + pl_pcm_trim_band_bytes();
    if (!over_soft) {
        s_soft_over_since_us = 0;
    } else if (s_soft_over_since_us == 0) {
        s_soft_over_since_us = now_us;
    }
    bool over_hard = fill_ema > 0 && (uint32_t)fill_ema > target + s_trim_hard_band_ms * pl_pcm_bytes_per_ms();
    // now_us - s_soft_over_since_us is 0 on the very tick over_soft first
    // becomes true (s_soft_over_since_us was just set to now_us above), so
    // with the default hold_ms=0 this is >= true immediately -- the
    // bit-identical-to-today case the doc comment above promises.
    bool soft_trip = over_soft && (now_us - s_soft_over_since_us) >= (uint64_t)s_trim_hold_ms * 1000u;

    if ((over_hard || soft_trip) && (now_us - s_ctx.last_resync_us) > PL_PCM_TRIM_MIN_INTERVAL_US) {
        pl_a2dp_resync_request(now_us);
    }
}

// APPLY phase -- runs wherever the tail owner is: core1's RUNNING branch
// under ON, inline on core0 right after decide under OFF. The applier is
// s_trim_ack_seq's ONLY writer, so this compare-then-write is race-free
// with no lock even though core0 also reads s_trim_ack_seq (in complete()).
static void pl_a2dp_resync_apply(void) {
    uint32_t req = s_trim_req_seq;
    if (req == s_trim_ack_seq) {
        return;
    }
    // pl_pcm_trim_to returns a FRAME count already (pcm_ring.h's own doc
    // comment: "Returns the number of whole frames dropped"), same units
    // as samples_owed (see samples_owed's doc comment: "PCM SAMPLE-FRAMES,
    // not SBC-encoded frames") -- no unit conversion needed below.
    uint32_t dropped_frames = pl_pcm_trim_to(pl_pcm_target_fill_bytes());
    s_trim_dropped = dropped_frames;

    // Bead pico-link-rzqd (Ada's design, comment on the bead, 2026-09-23),
    // FIX B, BOTH builds: a tx stall grows the ring AND samples_owed
    // together (the credit clock keeps accruing while the ring backs up
    // behind a full tx queue), the trim above cuts the ring back to
    // target, but left samples_owed untouched the stale credit then
    // drained the freshly-trimmed ring right back down toward empty --
    // credit_clamp_events climbing at each episode was the symptom. The
    // dropped PCM was never going to be played, so it must never still be
    // owed either -- subtract it here, floored at 0 (a resync can
    // legitimately drop more than samples_owed if the ring grew from
    // priming cushion, not credit, so this is not a can't-happen clamp).
    //
    // No lock needed: this function is the tail owner in both builds --
    // core1's RUNNING branch under ON (called from pl_a2dp_core1_entry),
    // core0's own IRQ under OFF (called inline from the media-timer
    // handler) -- and samples_owed's only other writer,
    // pl_a2dp_accrue_credit, runs in that SAME context in both builds (see
    // pl_a2dp_core1_entry's loop under ON, the ifndef'd call site in the
    // media-timer handler under OFF). Single-writer, not concurrent-writer
    // -- see this function's own doc comment above for the identical
    // argument already made for s_trim_ack_seq.
    s_ctx.samples_owed -= (dropped_frames < s_ctx.samples_owed) ? dropped_frames : s_ctx.samples_owed;

    __dmb(); // release: publish dropped before the ack that lets core0's complete() observe it
    s_trim_ack_seq = req;
}

// Media-timer COMPLETE phase, BOTH builds: folds the applier's dropped
// count into the cumulative resync_drops/resync_events counters and
// reseeds the EMA from the POST-trim fill, LAST -- fhf's ordering lesson,
// now a cross-core release/acquire pair instead of an in-IRQ ordering
// (core1 stores dropped, dmb, ack; core0 loads ack, dmb, fb_reset reads
// pl_pcm_fill_bytes -- acquire). All words aligned 32-bit, no tear.
static void pl_a2dp_resync_complete(void) {
    uint32_t ack = s_trim_ack_seq;
    if (ack == s_ctx.trim_seen_ack) {
        return;
    }
    __dmb(); // acquire: order the ack read above before consuming s_trim_dropped and reseeding the EMA below
    s_ctx.trim_seen_ack = ack;
    s_ctx.resync_drops += s_trim_dropped;
    s_ctx.resync_events++;
    // Bead pico-link-8pp1.1, design sec 5: "max single trim" -- the
    // high-water mark alongside resync_drops's running sum.
    if (s_trim_dropped > s_ctx.max_trim_frames) {
        s_ctx.max_trim_frames = s_trim_dropped;
    }
    pl_drain_servo_reset();
}

#ifdef PL_ENCODER_ON_CORE1
// === CORE1: the LDAC encoder (bead pico-link-nli.4, epic pico-link-nli,
// design of record .planning/decisions/2026-09-03-ldac-encoder-on-core1.md
// sec 2/4). Everything below this point until the matching #endif runs on
// core1, or is core0's half of the handshake that talks to it. Nothing
// outside this section (and the two `#ifdef`s already threaded through
// pl_a2dp_seal_head/pl_a2dp_fill above) is aware core1 exists.
//
// THE FIVE INVARIANTS THIS SECTION MUST HOLD, at every call site below:
// no Rust, no alloc, no interrupts-off (never save_and_disable_interrupts),
// no pl_log, no bt.c ring push. A sixth, structural one: no BTstack call
// (a2dp_source_*, pl_persist_*) -- covered by construction, since this
// section never calls any of those; the ones that were needed
// (request_can_send_now) moved to core0's media timer instead (see
// pl_a2dp_seal_head's doc comment and the "send kick" in
// pl_a2dp_media_timer_handler below).

typedef enum {
    PL_ENC_STATE_IDLE = 0,
    PL_ENC_STATE_RUNNING,
    PL_ENC_STATE_DRAINING,
} pl_enc_state_t;

// Written ONLY by core0 (this file's packet-handler transition points),
// read ONLY by core1 (pl_a2dp_core1_entry's loop) -- design sec 4.2's
// IDLE -> RUNNING -> DRAINING -> IDLE state machine, the one authoritative
// signal for whether core1 may touch any fill/seal-side shared field.
// `volatile`: read every core1 loop iteration; written from an execution
// context the compiler has no visibility into.
static volatile pl_enc_state_t s_enc_state = PL_ENC_STATE_IDLE;

// Written ONLY by core1, read ONLY by core0. true whenever core1 has
// observed a non-RUNNING state and is therefore NOT touching any fill/seal
// field -- core0's DRAINING transition spins on this (bounded) before it
// touches rtp_next/the tx ring/pl_pcm_reset/codec state. Starts true: core1
// has not launched yet, so there is nothing to quiesce.
static volatile bool s_enc_quiesced = true;

// Bumped once per core1 loop iteration that completes, whether or not that
// iteration actually encoded anything -- proves LOOP progress, the same
// "still alive", not-throughput contract every other pl_wdt_kick producer
// already has (watchdog_sup.h's module doc). Read by core0's media timer,
// which feeds PL_WDT_ENCODER from it -- core1 must NEVER call pl_wdt_kick()
// itself (that would be a cross-core call into a module whose state
// core1 does not own, and is not one of the two things -- flash-lockout
// registration and the fill loop -- this core exists to do).
static volatile uint32_t s_enc_heartbeat;

// Diagnostics: how many times core0's bounded quiesce wait
// (pl_a2dp_core1_quiesce_and_wait) actually hit its timeout instead of
// observing s_enc_quiesced in time. NOT fatal (contrast the flash lockout's
// END timeout, ADR sec 7.1) -- see that function's doc comment for why
// proceeding anyway, logged via this counter, is the correct response for
// a cooperative software flag rather than a latched SDK handshake.
static volatile uint32_t s_enc_quiesce_timeouts;

// Cooperative poll bound for the quiesce handshake -- NOT the flash
// lockout's own 20ms IRQ-serviced budget (flash_lockout.c's
// PL_FLASH_LOCKOUT_TIMEOUT_US): that one is bounded by interrupt latency
// regardless of what core1's thread-mode loop is doing, because core1
// never disables interrupts (invariant 3) and the lockout's SIO FIFO IRQ
// preempts it either way. This bound instead waits for a plain volatile
// flag that core1 only updates between iterations of its own C loop, so it
// needs enough margin for one in-flight encode() call plus a queue-full
// seal to finish unwinding -- LDAC HQ's measured in-situ encode cost is
// 1495-1517us (ADR sec 11.0); 5ms is generous headroom above any single
// frame.
#define PL_A2DP_QUIESCE_TIMEOUT_US (5u * 1000u)

// PL_A2DP_CORE1_FILL_BUDGET_US (2ms, defined near PL_A2DP_MAX_ENCODE_DWELL_US
// above pl_a2dp_fill) leaves 3ms of headroom under this 5ms budget for an
// in-flight fill() call to finish once its own cap trips -- see that
// macro's doc comment for the full reasoning.

// Non-blocking follow-up from pico-link-nli.4's code review: previously
// PL_A2DP_CORE1_FILL_BUDGET_US was a bare magic number with no compile-time
// tie to the numbers that make 2ms safe. PL_A2DP_WORST_CASE_ENCODE_US_MAX
// mirrors the largest worst_case_encode_us across the codec table
// (codec_ldac.c's 2000; codec_sbc.c's is 800) -- duplicated here
// deliberately, not `#include`d from a shared constant, so this assert
// fails loudly at compile time if a future codec's worst case grows
// without anyone re-checking this budget. The quantity being bounded is
// pl_a2dp_fill's true worst-case dwell once its own 2ms cap trips: the cap
// is checked only between units (a2dp.c's stop_core1_budget site), so one
// more worst-case encode can still complete after the cap fires -- see
// PL_A2DP_CORE1_FILL_BUDGET_US's own doc comment above.
// f1rf.12 budget: 2000 (cap) + 2000 (LDAC) + 300 (DSP) + 600 (decimator, see
// decim96.h; LDAC at 48 kHz off a 96 kHz ring is the one combo that stacks
// them) = 4900 us < 5000. Margin is deliberately thin: do not raise any term
// without raising PL_A2DP_QUIESCE_TIMEOUT_US (a cooperative-flag poll, not
// the flash lockout's 20 ms IRQ-serviced budget).
#define PL_A2DP_WORST_CASE_ENCODE_US_MAX 2000u
// Bead pico-link-ryw.1, design sec 1.3: "The DSP MUST be added to
// dwell_us. Otherwise a call's real duration exceeds what the quiesce
// _Static_assert claims." dsp.h's PL_DSP_WORST_CASE_US (300) is that
// term -- one more worst-case DSP block, same "checked only between
// units" reasoning as PL_A2DP_WORST_CASE_ENCODE_US_MAX above (the
// in-flight unit's DSP call can still be running when the 2ms cap trips
// between units).
_Static_assert(
    PL_A2DP_CORE1_FILL_BUDGET_US + PL_A2DP_WORST_CASE_ENCODE_US_MAX + PL_DSP_WORST_CASE_US + PL_A2DP_DECIM_WORST_CASE_US <
        PL_A2DP_QUIESCE_TIMEOUT_US,
    "PL_A2DP_CORE1_FILL_BUDGET_US plus one more worst-case encode call plus one more worst-case "
    "DSP block plus one more worst-case decimator block must stay under PL_A2DP_QUIESCE_TIMEOUT_US, or core0's quiesce handshake can time "
    "out against a fill() call that is still legitimately finishing, not a wedged core1"
);
// Bead pico-link-f1rf.16.2: the same budget with the interpolator as the active converter
// (48 kHz host into a 96 kHz LDAC codec). The two converters are exclusive, so each gets
// its own assert rather than a sum. Worst real combination: 2000 (cap) + 2000 (LDAC) +
// 300 (DSP) + 500 (interp48, see interp48.h; measured window max 379) = 4800 < 5000.
_Static_assert(
    PL_A2DP_CORE1_FILL_BUDGET_US + PL_A2DP_WORST_CASE_ENCODE_US_MAX + PL_DSP_WORST_CASE_US + PL_A2DP_INTERP_WORST_CASE_US <
        PL_A2DP_QUIESCE_TIMEOUT_US,
    "PL_A2DP_CORE1_FILL_BUDGET_US plus one more worst-case encode call plus one more worst-case "
    "DSP block plus one more worst-case interpolator block must stay under PL_A2DP_QUIESCE_TIMEOUT_US"
);

// core1's own credit-clock tick source (design sec 4.1 change 1): a
// core1-private time_us_64() delta, replacing the media timer's role.
// Plain static, not part of s_ctx -- core0 never reads or writes this.
static uint64_t s_enc_last_tick_us;

// Bead pico-link-rzqd (Ada's design, comment on the bead, 2026-09-23), FIX
// A: core1-local edge flag for "was the previous loop iteration RUNNING".
// Plain static, not part of s_ctx, single-writer/single-reader (core1's
// own loop only) -- same locality as s_enc_last_tick_us above. See
// pl_a2dp_core1_entry's RUNNING branch for why this exists: without it,
// the first RUNNING iteration after a stream start OR a resume books the
// entire WFE-parked idle gap as accrued credit (s_enc_last_tick_us was
// last written before the park), which the windup clamp (fill/4+128) then
// lets drain the whole primed ring into the 7 tx slots in one shot --
// exactly the on-arm ring-collapse this bead's soak caught.
static bool s_enc_was_running;

// The core1 thread-mode entry point (multicore_launch_core1's target).
// Registers as the flash lockout's victim FIRST (flash_lockout.h) -- core0
// flash writes must never assume core1 is safely parked before this call
// has run -- and never returns (design sec 4.2: core1 is launched once at
// boot and never reset).
static void pl_a2dp_core1_entry(void) {
    pl_flash_lockout_core1_init();
    // Bead pico-link-ryw.1, design sec 1.2: FPSCR.FZ, once, before this
    // core ever runs the DSP kernel -- see pl_dsp_rt_core1_init's doc
    // comment.
    pl_dsp_rt_core1_init();
    s_enc_last_tick_us = time_us_64();
#ifdef PL_CORE1_COMPOSE
    st7789_c1_mark_ready();
#endif

    for (;;) {
#ifdef PL_DEBUG_REMOTE
        pl_stktest_core1_poll(); // pico-link-fl24.4: STKTEST 1 recurses here until MSPLIM faults
#endif
        // Bare volatile read of a naturally-aligned enum: cannot tear on
        // this architecture, and a one-iteration-late observation of a
        // state change is harmless -- the safety boundary is the quiesce
        // handshake below (s_enc_quiesced), not the timeliness of this
        // read.
        pl_enc_state_t state = s_enc_state;
        if (state != PL_ENC_STATE_RUNNING) {
            // Not running: touch NOTHING shared beyond the two flags below,
            // then park in WFE instead of bare-spinning (bead pico-link-1n4.3
            // / ADR sec 12.4's F2 -- measured on hardware at 6.28M spins/s and
            // 73M added XIP accesses/s for zero work, F0). Interrupts stay
            // enabled for the entire life of this function (invariant 3), so
            // WFE is NOT an interrupts-disabled wait: the multicore lockout
            // handler (and any future doorbell) keeps being serviced exactly
            // as before, waking this core the same way any IRQ always does.
            //
            // RACE-FREE BY CONSTRUCTION, not by luck: WFE/SEV share one
            // architectural event flag per core, and SEV -- per hardware/
            // sync.h's own doc comment -- "sends an event to both cores".
            // The flag latches independently of instruction ordering: if
            // pl_a2dp_core1_arm_running()'s __sev() (the only place that
            // transitions this core out of non-RUNNING, see that function)
            // fires ANY time between this core's last state re-check and its
            // WFE retiring -- including strictly before this loop iteration
            // even started -- the flag is already set and WFE returns
            // immediately without sleeping. There is no window in which a
            // state change can be missed: either this core observes RUNNING
            // on its next volatile read (state was already updated), or it
            // was still non-RUNNING when read but the pending/latched event
            // wakes the WFE right after, and the very next loop iteration
            // re-reads state and finds RUNNING. Nothing here is edge-
            // triggered on the SEV call itself; only the state variable is
            // ever branched on, so a "lost" event costs at most one extra,
            // harmless WFE wake -- it can never cost a missed transition.
            s_enc_quiesced = true;
            s_enc_heartbeat++;
            // Bead pico-link-rzqd, FIX A: core1-local edge flag -- cleared
            // on every non-RUNNING iteration so the NEXT RUNNING iteration
            // (whether a fresh stream or a resume) is recognised as the
            // entry edge below. See that branch's doc comment for why.
            s_enc_was_running = false;
#ifdef PL_CORE1_COMPOSE
            // No encoder to starve while not RUNNING: finish the whole posted
            // blit job (pico-link-naq0). The synthetic encoder stand-in, when on,
            // is polled first, as the real encoder would be.
            {
                bool busy = false;
#ifdef PL_CORE1_COMPOSE_SYNTH
                busy = st7789_c1_synth_poll();
#endif
                busy |= st7789_c1_step();
                if (busy) {
                    continue;
                }
            }
#endif
            __wfe();
            continue;
        }
        s_enc_quiesced = false;

        // Bead pico-link-quzf: this is the tail owner under ON -- APPLY
        // the resync trim here, before credit accrual/fill, so a trim that
        // fires this iteration is reflected in pl_pcm_read's very next
        // call. See pl_a2dp_resync_apply's doc comment above.
        pl_a2dp_resync_apply();

        uint64_t now = time_us_64();

#if defined(PL_DEBUG_REMOTE) && defined(PL_ENCODER_ON_CORE1)
        // Bead pico-link-quzf, "Debug injection under ON": the SKIPTICKS
        // one-shot's core1-side latch. s_dbg_core1_skip_seq is written by
        // pl_a2dp_debug_skip_media_ticks() (thread context, debug_remote.c)
        // -- core1 keeps its own last-seen copy and, on change, latches an
        // absolute deadline from THIS iteration's now, converting the
        // request's tick-count into a wall-clock window once, here, rather
        // than re-deriving it from a possibly-stale s_enc_last_tick_us.
        // While inside the window this core skips BOTH accrue_credit and
        // fill -- discarding the credit is deliberate (see
        // pl_a2dp_debug_skip_media_ticks's doc comment): core1 drains
        // faster than real time, so crediting through the skip would let
        // it silently absorb the injected surplus itself and the trim
        // might never be needed. s_enc_last_tick_us and the heartbeat still
        // advance so the NEXT real tick's elapsed_us and PL_WDT_ENCODER
        // stay correct -- only the fill/accrual work is skipped, not the
        // loop's own liveness bookkeeping. No WFE: nobody would SEV this
        // core out of it.
        static uint32_t s_dbg_core1_seen_skip_seq;
        static uint64_t s_dbg_core1_skip_until;
        uint32_t skip_seq_now = s_dbg_core1_skip_seq;
        if (skip_seq_now != s_dbg_core1_seen_skip_seq) {
            s_dbg_core1_seen_skip_seq = skip_seq_now;
            s_dbg_core1_skip_until = now + s_dbg_core1_skip_us;
        }
        if (now < s_dbg_core1_skip_until) {
            s_enc_last_tick_us = now;
            s_enc_heartbeat++;
            continue;
        }
#endif

        // Bead pico-link-rzqd, FIX A: on the entry edge into RUNNING (fresh
        // stream start, via pl_a2dp_core1_arm_running's samples_owed=0
        // reset, OR resume out of a WFE park -- s_enc_was_running was
        // cleared on every non-RUNNING iteration above), reset the clock
        // and skip THIS iteration's accrual instead of crediting the
        // WFE-parked idle gap. pl_a2dp_fill() below still runs -- with
        // samples_owed at whatever arm_running left it (0 on a fresh
        // stream), so it correctly trips stop_credit rather than draining
        // the ring. The very next iteration accrues normally, from this
        // freshly-reset s_enc_last_tick_us. A flash lockout pause is dropped
        // the same way, but keeps DSP state (core1_tick_logic.h).
        bool entering_running = !s_enc_was_running;
        s_enc_was_running = true;
        if (entering_running) {
            // Bead pico-link-ryw.1, design sec 1.2: "zeroed on the
            // entering-RUNNING edge" -- covers both a fresh stream start
            // and a resume, same edge as the clock reset just below.
            pl_dsp_rt_reset_state();
            // Bead pico-link-f1rf.5: and the decimator's history (a stale tail
            // from before a pause/renegotiation/headphone switch must not
            // leak into the new stream).
#if defined(PL_HIRES_USB) && PL_HIRES_USB
            pl_dsp_rt_decim96_reset(&s_decim96);
            pl_dsp_rt_interp48_reset(&s_interp48);
#endif
        }
        uint32_t elapsed_us = pl_core1_tick_elapsed_us(&s_enc_last_tick_us, now, entering_running);
        if (elapsed_us != 0) {
            pl_a2dp_accrue_credit(elapsed_us);
        }
        pl_a2dp_fill();
#ifdef PL_CORE1_COMPOSE
        // Cooperative sharing (ADR 2026-09-03; design 14.3 seam 3): an encoder
        // block that was due has just run in pl_a2dp_fill; otherwise spend this
        // iteration on at most ONE compose strip (0.7-0.85 ms), so encoder
        // jitter is bounded by one strip against the 170 ms ring.
        (void)st7789_c1_step();
#endif

        s_enc_heartbeat++;
    }
}

// Core1 stack: a plain .bss array, not the SDK SCRATCH_X .stack1_dummy (pico-link-0zr:
// core0's old 48 KiB stack overlapped SCRATCH_X). PICO_STACK_SIZE is now 0x4000 so the
// overlap is gone; MSPLIM guards this array's base (multicore_launch_core1_with_stack).
static uint32_t s_core1_stack[1024] __attribute__((aligned(8)));

// Backstop for the class of bug this array fixes, since the ld script
// itself provides none (its only stack ASSERT compares heap against main
// RAM, not core0's stack against core1's -- see the doc comment above).
// Checks the ARRANGEMENT WE ACTUALLY LANDED ON: does s_core1_stack, above,
// overlap core0's real stack range [__StackBottom, __StackTop)? It does
// NOT check __StackOneTop/__StackOneBottom (the SCRATCH_X slot the linker
// still reserves for a core1 stack that no longer lives there) -- those
// linker symbols are unaffected by moving core1's stack to .bss, so a
// check against them would report the pre-existing (harmless, because
// unused) SCRATCH_X collision on every single boot rather than the live
// one this fix actually addresses. If core0's stack budget
// (PICO_STACK_SIZE, CMakeLists.txt) or this array's placement/size ever
// changes such that they collide, this must catch it -- so it is
// unconditional (NOT #ifndef NDEBUG-gated), matching persist.c's
// pl_persist_check_no_firmware_collision() precedent: a plain assert()
// would be silently elided by CMAKE_BUILD_TYPE unset -> NDEBUG defined
// (pico-sdk's forced-Release default), which is exactly the build type
// most likely to be flashed for a real hardware soak.
static void pl_a2dp_assert_core1_stack_no_overlap(void) {
    extern uint32_t __StackBottom;
    extern uint32_t __StackTop;
    uintptr_t core0_lo = (uintptr_t)&__StackBottom;
    uintptr_t core0_hi = (uintptr_t)&__StackTop;
    uintptr_t core1_lo = (uintptr_t)s_core1_stack;
    uintptr_t core1_hi = (uintptr_t)s_core1_stack + sizeof(s_core1_stack);
    if (core1_lo < core0_hi && core0_lo < core1_hi) {
        pl_log(
            "FATAL: core1 stack [0x%08lx, 0x%08lx) overlaps core0's stack range [0x%08lx, 0x%08lx) "
            "-- see a2dp.c's s_core1_stack doc comment (bead pico-link-0zr) -- halting\r\n",
            (unsigned long)core1_lo, (unsigned long)core1_hi, (unsigned long)core0_lo, (unsigned long)core0_hi
        );
        while (true) {
            tight_loop_contents();
        }
    }
}

// Launches core1 into pl_a2dp_core1_entry(). Call once, after cyw43/BTstack
// init (design sec 8's G3 bead description) -- core1 then runs forever;
// there is no corresponding "stop core1" function (design sec 4.2).
void pl_a2dp_launch_core1(void) {
    pl_a2dp_assert_core1_stack_no_overlap();
    multicore_launch_core1_with_stack(pl_a2dp_core1_entry, s_core1_stack, sizeof(s_core1_stack));
}

// Core0's half of the quiesce handshake (design sec 4.2). Sets DRAINING and
// spins, bounded, for core1 to leave the fill body. MUST be called before
// any of the STREAM_SUSPENDED/STREAM_RELEASED/SIGNALING_CONNECTION_RELEASED
// handlers below touch rtp_next/the tx ring (pl_a2dp_tx_flush)/pl_pcm_reset/
// codec state -- mirroring the exact reasoning pl_a2dp_tx_flush's own doc
// comment already gives for why those call sites are safe. A timeout here
// is counted, not fatal (see s_enc_quiesce_timeouts's doc comment): the
// caller still completes its own transition regardless, because holding a
// stream-teardown open forever on a maybe-wedged core1 would trade a
// bounded, logged race for an unbounded hang -- s_enc_heartbeat/
// PL_WDT_ENCODER remains the real backstop if core1 is genuinely dead.
static void pl_a2dp_core1_quiesce_and_wait(void) {
    __dmb(); // publish-after-write: order any of THIS caller's own prior writes before the state change core1 observes
    s_enc_state = PL_ENC_STATE_DRAINING;
    uint64_t deadline = time_us_64() + PL_A2DP_QUIESCE_TIMEOUT_US;
    while (!s_enc_quiesced) {
        if (time_us_64() >= deadline) {
            s_enc_quiesce_timeouts++;
            break;
        }
    }
    __dmb(); // read-after-acquire: order the s_enc_quiesced read above before this caller's own shared-state writes that follow
}

// Core0's half of arming core1 for a fresh stream (design sec 4.2): resets
// the credit-clock fields core1 owns, THEN publishes RUNNING -- core1 only
// starts reading/writing them once it observes RUNNING (pl_a2dp_core1_entry
// above), so this publish-after-write ordering is what makes the reset
// race-free without needing any cooperation from core1 itself.
static void pl_a2dp_core1_arm_running(void) {
    s_ctx.samples_owed = 0;
    s_ctx.samples_owed_rem_us = 0;
    // Bead pico-link-quzf, "Cancel at stream (re)arm -- REQUIRED": drop any
    // resync request left outstanding across SUSPEND/RELEASE by declaring
    // it already-seen, so pl_a2dp_resync_apply() never fires it on this
    // fresh stream's first RUNNING iteration (STREAM_STARTED does its own
    // trim to the priming target). Safe here because core1 is quiesced: it only applies while
    // RUNNING, and every path into this function passed through a quiesce
    // or boot IDLE first (pl_a2dp_core1_quiesce_and_wait's doc comment).
    s_trim_req_seq = s_trim_ack_seq;
    s_ctx.trim_seen_ack = s_trim_ack_seq;
    __dmb();
    s_enc_state = PL_ENC_STATE_RUNNING;
    // Wake core1 out of the WFE it parks in while non-RUNNING (bead
    // pico-link-1n4.3). __sev() is unconditional and cheap -- if core1 is
    // not currently asleep (e.g. still unwinding a prior DRAINING
    // iteration) this is a harmless no-op event, never a correctness
    // requirement; the state read in pl_a2dp_core1_entry's loop is what
    // core1 actually acts on. See that loop's WFE comment for why the two
    // together are race-free.
    __sev();
}

// Diagnostics for G3/G5's reporter -- see s_enc_quiesce_timeouts's doc
// comment. Zero in a healthy run.
uint32_t pl_a2dp_encoder_quiesce_timeouts(void) {
    return s_enc_quiesce_timeouts;
}
#endif // PL_ENCODER_ON_CORE1

// The sink refused the auto-pause: no retry until the host plays again.
static bool s_auto_pause_rejected;

static uint8_t s_hold_mask;     // PL_A2DP_HOLD_* bits, see pl_a2dp_media_hold
static bool s_hold_resume;      // media was priming/streaming when held
// The sink refused SUSPEND during this hold: do not ask again.
static bool s_hold_suspend_rejected;
// START sent, not yet answered: the stream may still go live.
static bool s_start_pending;

// ---- Bead pico-link-f1rf.16.2 (H1): runtime ring-rate switch -----------------
// The host changed its USB sample rate (48 <-> 96 kHz). The codec rate is fixed for
// the connection and no Bluetooth restart happens (design 2026-12-17-hires-as-setting
// sec 3): only the PCM ring's rate and the converter in front of the codec change.
//
// s_rate_reprime: 0 = nothing; 2 = the ring is switched and core1 is parked until the
// ring is back at the priming cushion (the media tick re-arms it). (1 is unused: the
// flag is published LAST so a tick that preempts the apply never re-arms early.)
static volatile uint8_t s_rate_reprime;
static volatile uint64_t s_rate_apply_us;        // apply start, for the gap
static volatile bool s_rate_report_pending;      // a switch finished; the service logs it
static volatile uint32_t s_rate_report_idle_ms;  // apply -> first post-switch USB packet
static volatile uint32_t s_rate_report_prime_ms; // first packet -> primed
static volatile uint64_t s_rate_first_pkt_us;    // 0 = no packet seen since the apply
static volatile uint32_t s_rate_apply_pkts;      // pl_usb_audio_packet_count() at the apply
static volatile uint32_t s_rate_reprime_timeouts; // re-prime gave up waiting for fill (host silent)
// Past PL_A2DP_RATE_REPRIME_TIMEOUT_US (rate_switch_logic.h) the re-prime stops waiting and
// re-arms anyway, so a host that went quiet right after the switch ends in the ordinary
// starved/auto-pause path instead of a parked core1.

static const char *pl_a2dp_rate_path_name(pl_rate_path_t p) {
    switch (p) {
    case PL_RATE_PATH_DIRECT:
        return "direct";
    case PL_RATE_PATH_DECIM_96_48:
        return "decim96";
    case PL_RATE_PATH_INTERP_48_96:
        return "interp48";
    default:
        return "none";
    }
}

// Superloop (core0 thread context) only. Applies a host rate change that
// pl_usb_audio_rate_take() returned. Producer side is already dropping
// (rate_switch_logic.h); this quiesces the consumer, flushes, switches, resets
// the rate-dependent state and re-primes.
static void pl_a2dp_apply_ring_rate(uint32_t hz) {
    const uint64_t t0 = time_us_64();
    s_rate_reprime = 0;
    // A live stream is the only case with a consumer running and a cushion to rebuild.
    const bool live = s_ctx.codec != NULL && s_ctx.state == PL_A2DP_MEDIA_STREAMING;
#ifdef PL_ENCODER_ON_CORE1
    if (live) {
        pl_a2dp_core1_quiesce_and_wait();
        s_enc_state = PL_ENC_STATE_IDLE; // parked until the media tick re-arms it below
    }
#endif
    s_ctx.flush_frames += pl_pcm_reset(); // counted discard: the old-rate audio
    {
        // Interrupts off: under PL_ENCODER_ON_CORE1=OFF the fill runs in a core0 IRQ, and
        // the converter reset must not interleave with the ring's mask change anywhere.
        const uint32_t irq = save_and_disable_interrupts();
        (void)pl_pcm_set_rate_hz(hz);
#if defined(PL_HIRES_USB) && PL_HIRES_USB
        pl_dsp_rt_decim96_reset(&s_decim96);
        pl_dsp_rt_interp48_reset(&s_interp48);
#endif
        restore_interrupts(irq);
    }
    pl_drain_servo_reset();
    pl_host_clock_ref_bus_reset();
    if (s_ctx.codec != NULL) {
        // Same derivation as STREAM_ESTABLISHED, at the new ring rate.
        const uint32_t one_packet_bytes =
            pl_a2dp_codec_to_ring_frames(s_ctx.frames_per_packet * (uint32_t)s_ctx.frame.pcm_frames_per_encoded_frame) *
            PL_PCM_FRAME_BYTES;
        s_ctx.priming_target_bytes = pl_pcm_priming_target_bytes(one_packet_bytes);
        pl_pcm_set_target_fill_bytes(s_ctx.priming_target_bytes);
    }
    s_ctx.silent_ticks = 0;
    s_ctx.last_packet_count = pl_usb_audio_packet_count();
    s_ctx.last_packet_change_us = time_us_64();
    s_rate_apply_us = t0;
    s_rate_report_idle_ms = 0;
    s_rate_report_prime_ms = 0;
    s_rate_apply_pkts = s_ctx.last_packet_count;
    s_rate_first_pkt_us = 0;
    if (live) {
        s_rate_reprime = 2; // last: the media tick may now re-arm core1 once the ring has refilled
    } else {
        s_rate_report_pending = true; // nothing to re-prime: report straight away
    }
}

// Superloop, every iteration, any build. Cheap when idle (two volatile reads).
void pl_a2dp_rate_service(void) {
    uint32_t seq = 0;
    const uint32_t hz = pl_usb_audio_rate_take(&seq);
    if (hz != 0u) {
        pl_a2dp_apply_ring_rate(hz);
        pl_usb_audio_rate_done(seq, hz); // re-opens the USB push path at the new rate
    }
    if (s_rate_report_pending) {
        s_rate_report_pending = false;
        pl_usb_audio_rate_note_gap(s_rate_report_idle_ms, s_rate_report_prime_ms);
        pl_a2dp_rate_log("switch");
    }
}

void pl_a2dp_rate_log(const char *why) {
    pl_usb_audio_rate_stats_t st;
    pl_usb_audio_rate_stats(&st);
    pl_log(
        "a2dp: ratesw %s ring=%lu codec=%lu path=%s switches=%lu same=%lu rejected=%lu drops=%lu gap_ms=%lu max_gap_ms=%lu "
        "host_idle_ms=%lu max_host_idle_ms=%lu fw_prime_ms=%lu max_fw_prime_ms=%lu "
        "reprime=%u reprime_timeouts=%lu rate_mismatch=%lu\r\n",
        why, (unsigned long)pl_pcm_rate_hz(), (unsigned long)pl_a2dp_codec_rate_or_default(),
        pl_a2dp_rate_path_name(pl_rate_path(pl_pcm_rate_hz(), pl_a2dp_codec_rate_or_default())), (unsigned long)st.switches,
        (unsigned long)st.same_rate, (unsigned long)st.rejected, (unsigned long)st.drops, (unsigned long)st.last_gap_ms,
        (unsigned long)st.max_gap_ms, (unsigned long)st.last_host_idle_ms, (unsigned long)st.max_host_idle_ms,
        (unsigned long)st.last_fw_prime_ms, (unsigned long)st.max_fw_prime_ms, (unsigned)s_rate_reprime, (unsigned long)s_rate_reprime_timeouts,
        (unsigned long)st.rate_mismatch
    );
}

static void pl_a2dp_media_timer_handler(btstack_timer_source_t *ts) {
    btstack_run_loop_set_timer(ts, PL_A2DP_AUDIO_TIMEOUT_MS);
    btstack_run_loop_add_timer(ts);

    // Bead pico-link-ufh: proves the A2DP media timer is ticking. Enabled
    // only while streaming (see the STREAM_STARTED/SUSPENDED/RELEASED/
    // SIGNALING_CONNECTION_RELEASED handlers below) -- a single volatile
    // increment, not a pl_log call, so this does not violate this file's
    // IRQ-context contract above.
    pl_wdt_kick(PL_WDT_MEDIA);

    // Bead pico-link-pbv: measure the REAL interval between calls to this
    // handler, not the nominal PL_A2DP_AUDIO_TIMEOUT_MS -- no pl_log,
    // matches usb_pump.c's own worst_interval_us pattern for exactly this
    // class of measurement. The SAME elapsed_us also drives credit-pacing
    // accrual below (s_ctx.samples_owed's doc comment) -- one
    // time_us_64() delta, two consumers.
    uint64_t pbv_now_us = time_us_64();
    if (s_ctx.last_tick_us != 0) {
        uint32_t elapsed_us = (uint32_t)(pbv_now_us - s_ctx.last_tick_us);
        // Bead pico-link-85v (D4): stash for pl_a2dp_fill's duty-bound
        // derivation -- same elapsed_us, no new time_us_64() call.
        s_ctx.last_tick_elapsed_us = elapsed_us;
        if (elapsed_us > s_ctx.worst_tick_interval_us) {
            s_ctx.worst_tick_interval_us = elapsed_us;
        }

#ifndef PL_ENCODER_ON_CORE1
        // Bead pico-link-nli.4 (G3), design sec 4.1 change 1: under
        // PL_ENCODER_ON_CORE1 the credit clock is accrued by core1 itself,
        // from its own time_us_64() delta -- see pl_a2dp_core1_entry in the
        // CORE1 section above. Calling it again here would double-accrue.
        pl_a2dp_accrue_credit(elapsed_us);
#endif
    }
    s_ctx.last_tick_us = pbv_now_us;
    s_ctx.tick_count++;

    // Bead pico-link-pbv round 2 (C2-5): track whether the HOST is actually
    // still sending PCM, independent of our own drain state -- the only
    // input the auto-pause below may act on. A tick where the packet count
    // hasn't moved doesn't by itself mean silence (packets arrive faster
    // than 10ms ticks); host_silent only latches true once nothing has
    // arrived for over 200ms, or the streaming alt-setting itself dropped.
    uint32_t current_packet_count = pl_usb_audio_packet_count();
    if (current_packet_count != s_ctx.last_packet_count) {
        s_ctx.last_packet_count = current_packet_count;
        s_ctx.last_packet_change_us = pbv_now_us;
    }
    bool host_silent =
        !pl_usb_audio_streaming() || (s_ctx.last_packet_change_us != 0 && (pbv_now_us - s_ctx.last_packet_change_us) > 200000u);
    // Bead pico-link-9eq2.3.2: stash for fault.c's thread-context
    // evaluator -- see s_ctx.host_silent's own doc comment above. Plain
    // assignment, no new time_us_64() call, no new formula.
    s_ctx.host_silent = host_silent;
    if (!host_silent) {
        s_auto_pause_rejected = false;
    }

    // Bead pico-link-f1rf.16.2: a re-prime only means anything while STREAMING (a suspend,
    // release or a fresh establish re-arms core1 through its own path).
    if (s_rate_reprime != 0 && s_ctx.state != PL_A2DP_MEDIA_STREAMING) {
        s_rate_reprime = 0;
    }
    if (s_ctx.state == PL_A2DP_MEDIA_PRIMING) {
        if (s_hold_mask != 0) {
            return;
        }
        // Bead pico-link-pbv round 2 (C2-4): prime to the structurally
        // derived cushion (s_ctx.priming_target_bytes, computed at
        // STREAM_ESTABLISHED), not the bare setpoint -- see that field's
        // doc comment.
        if (pl_pcm_fill_bytes() >= s_ctx.priming_target_bytes) {
            if (a2dp_source_start_stream(s_ctx.a2dp_cid, s_ctx.local_seid) == ERROR_CODE_SUCCESS) {
                s_start_pending = true;
            }
            // A2DP_SUBEVENT_STREAM_STARTED flips state to STREAMING.
        }
        return;
    }
    if (s_ctx.state != PL_A2DP_MEDIA_STREAMING) {
        return;
    }

    // Bead pico-link-f1rf.16.2: after a host rate switch core1 is parked until the ring is
    // back at the priming cushion (the 30 ms cushion; the host's own stream restart before it is host-owned), then re-armed exactly as a fresh stream
    // start does: credit zeroed, outstanding trim cancelled. No pl_log here (IRQ context):
    // the superloop reports through s_rate_report_*.
    if (s_rate_reprime == 2) {
        const bool primed = pl_pcm_fill_bytes() >= s_ctx.priming_target_bytes;
        if (s_rate_first_pkt_us == 0u && pl_usb_audio_packet_count() != s_rate_apply_pkts) {
            s_rate_first_pkt_us = pbv_now_us;
        }
        const bool gave_up = (pbv_now_us - s_rate_apply_us) > PL_A2DP_RATE_REPRIME_TIMEOUT_US;
        if (primed || gave_up) {
            s_rate_reprime = 0;
            if (gave_up && !primed) {
                s_rate_reprime_timeouts++;
            }
            // No packet ever seen (give-up): the whole wait is host idle.
            const uint64_t first = (s_rate_first_pkt_us != 0u) ? s_rate_first_pkt_us : pbv_now_us;
            s_rate_report_idle_ms = (uint32_t)((first - s_rate_apply_us) / 1000u);
            s_rate_report_prime_ms = (uint32_t)((pbv_now_us - first) / 1000u);
            s_rate_report_pending = true;
#ifdef PL_ENCODER_ON_CORE1
            pl_a2dp_core1_arm_running();
#else
            s_ctx.samples_owed = 0;
            s_ctx.samples_owed_rem_us = 0;
#endif
        } else {
            if (!host_silent) {
                s_ctx.silent_ticks = 0;
            }
#ifndef PL_ENCODER_ON_CORE1
            return; // core0 IS the filler under OFF: stay out of the ring until primed
#endif
        }
    }

#ifdef PL_ENCODER_ON_CORE1
    // Bead pico-link-quzf: COMPLETE phase, at the top of the STREAMING
    // part of this handler, before decide -- consumes whatever core1's
    // APPLY finished on a prior core1 iteration (at most one 2ms fill cap
    // plus one encode, ~4ms, then this tick's ~11ms). See
    // pl_a2dp_resync_complete's doc comment above.
    pl_a2dp_resync_complete();
#endif

    // Bead pico-link-7jol.3, design sec 2/3: the LDAC ABR controller's
    // DECIDE phase. Runs on core0's media-timer IRQ in BOTH build modes
    // (pl_a2dp_tx_count() is already read from this handler under core1
    // mode at the send-kick check below, so this signal side is core1-safe
    // by the same argument -- design sec 6.1). Only ever WRITES a target
    // rung via pl_codec_ldac_request_rung (one volatile word); the APPLY
    // side lives in pl_codec_ldac_apply_pending_tuning, called from
    // pl_a2dp_fill in whichever context owns the encoder (sec 6.2).
    //
    // Bead pico-link-ge8s: the q_ema EMA itself now runs whenever an LDAC
    // stream is up (codec_id check below), Adaptive or pinned -- it is a
    // cheap shift-and-add, and running it unconditionally is what let this
    // bead's own investigation measure the tx queue's real resting depth
    // at a PINNED rung (a fixed HQ/SQ/MQ selection never runs the DECIDE
    // step logic below, so without this the report has nothing to show
    // for a pinned quality). The step logic (down/up requests) stays
    // Adaptive-only, gated separately just below.
    bool ldac_stream_up = (s_ctx.codec != NULL) && (s_ctx.codec->codec_id == PL_CODEC_ID_LDAC);
    if (!host_silent && ldac_stream_up) {
        // Q8 fixed point (units of 1/256 of a tx-queue slot). Shift 4 =>
        // tau ~= 16 ticks ~= 160ms (design sec 2.2, same discipline as
        // fhf's fb_fill_ema: EMA, never raw -- raw tx_count sawtooths by a
        // full packet between the seal and the can_send_now grant).
        uint32_t tx_count_now = pl_a2dp_tx_count();
        s_ctx.abr_q_ema += (((int32_t)tx_count_now * 256) - s_ctx.abr_q_ema) >> 4;

        // Bead pico-link-jphl: any NEW queue-full since the snapshot
        // restarts the up-dwell clean-window clock, independent of
        // whether a step is about to fire this tick. This is what makes
        // the up-step reachable again after a queue-full that isn't
        // immediately followed by a down-step.
        if (s_ctx.stop_queue_full != s_ctx.abr_qfull_snapshot) {
            s_ctx.abr_qfull_snapshot = s_ctx.stop_queue_full;
            s_ctx.abr_up_clean_since_us = pbv_now_us;
        }
    }

    // Gating (sec 2.4): streaming (already established above),
    // !host_silent (a paused host must not be stepped toward MQ on its
    // way to auto-pause -- same reasoning as the fhf trim's own
    // host_silent skip below), and the active row must be LDAC in
    // Adaptive mode (pl_codec_ldac_is_adaptive() -- no codec-identity
    // branch for the step logic itself; this queries declared state, not
    // codec_id -- the q_ema measurement above already used codec_id, for
    // a different reason: it must also run while PINNED).
    if (!host_silent && ldac_stream_up && pl_codec_ldac_is_adaptive()) {
        uint32_t tx_count_now = pl_a2dp_tx_count();
        int32_t applied_rung = pl_codec_ldac_applied_rung();
        bool past_settle = (pbv_now_us - s_ctx.abr_last_step_us) > PL_LDAC_ABR_SETTLE_US;

        if (s_ctx.abr_q_ema >= PL_LDAC_ABR_Q_HI && past_settle && applied_rung < pl_codec_ldac_floor_rung()) {
            // Step down (toward robustness): design sec 3.2. Bead
            // pico-link-d42g: the cap moved from the physical ladder rail
            // (PL_LDAC_ADAPTIVE_LADDER_RUNGS - 1) to the configured
            // Adaptive floor -- codec_ldac.c's apply-phase clamp is the
            // second, independent enforcement point (design sec 4).
            pl_codec_ldac_request_rung(applied_rung + 1);
            s_ctx.abr_last_step_us = pbv_now_us;
            // Reseed LAST, from the post-decision reading -- fhf's
            // ordering lesson (sec 3.3): the EMA holds a stale pre-step
            // value for ~5 tau after the operating point moves, and an
            // ungated second evaluation would step again on a reading
            // that no longer exists.
            s_ctx.abr_q_ema = (int32_t)tx_count_now * 256;
            s_ctx.abr_qfull_snapshot = s_ctx.stop_queue_full;
            s_ctx.abr_up_clean_since_us = pbv_now_us;
        } else if (s_ctx.abr_q_ema >= PL_LDAC_ABR_Q_HI && past_settle && applied_rung >= pl_codec_ldac_floor_rung()) {
            // Bead pico-link-d42g (design sec 4): congested AND already at
            // (or somehow past) the configured floor -- this counter
            // directly measures this bead's own trigger condition. Rate-
            // limited to once per SETTLE, exactly like a real step, and
            // with NO q_ema reseed (design sec 4: "no q_ema reseed") --
            // there was no step, so the EMA is not stale.
            s_ctx.abr_floor_hits++;
            s_ctx.abr_last_step_us = pbv_now_us;
        } else if (s_ctx.abr_q_ema <= PL_LDAC_ABR_Q_LO && applied_rung > 0 &&
                   (pbv_now_us - s_ctx.abr_up_clean_since_us) > PL_LDAC_ABR_UP_DWELL_US) {
            // Step up (toward quality): design sec 3.2 -- gated on a
            // provably clean dwell window (sec 2.3's veto: the rail
            // tripwire must not have fired even once across the ENTIRE
            // up-dwell, not just "recently"). pico-link-jphl: that window
            // is now measured from the last queue-full (abr_up_clean_
            // since_us), not from the last step -- see that field's doc
            // comment.
            pl_codec_ldac_request_rung(applied_rung - 1);
            s_ctx.abr_last_step_us = pbv_now_us;
            s_ctx.abr_q_ema = (int32_t)tx_count_now * 256;
            s_ctx.abr_qfull_snapshot = s_ctx.stop_queue_full;
            s_ctx.abr_up_clean_since_us = pbv_now_us;
        }
    }
    // NO pl_log anywhere in this block -- same IRQ-context contract as the
    // fhf trim immediately below (pico-link-0d2's lesson). All reporting
    // happens in pl_a2dp_report, at thread context.

    // Bead pico-link-quzf: hysteresis-banded discrete resync, DECIDE phase,
    // BOTH builds -- see pl_a2dp_resync_decide's doc comment above (just
    // before the CORE1 section) for the trip condition (unchanged from
    // fhf) and why it now also refuses while a request is outstanding. NO
    // pl_log -- this file's module doc forbids it in the hot path, and it
    // killed the ISO-OUT endpoint once already (pico-link-0d2). All
    // reporting for this mechanism happens in pl_a2dp_report, at thread
    // context.
    pl_a2dp_resync_decide(pbv_now_us, host_silent);

#ifndef PL_ENCODER_ON_CORE1
    // Bead pico-link-quzf: under OFF, core0 IS the tail owner (this same
    // IRQ is what pl_pcm_read runs from, via pl_a2dp_fill below) -- so
    // APPLY and COMPLETE both run inline, back to back with decide, in the
    // same tick. This is exactly today's (fhf's) behaviour: decide, apply,
    // reseed, all in one handler invocation, no regression.
    pl_a2dp_resync_apply();
    pl_a2dp_resync_complete();

    // Bead pico-link-85v (D1): the old "only fill if not already waiting
    // on a grant" gate is GONE -- that was the actual ceiling mechanism
    // (a tick with sbc_ready_to_send still true did no filling at all).
    // pl_a2dp_fill now self-manages sealing and re-arming
    // request_can_send_now as slots fill, so it is simply called every
    // tick regardless of any pending grant.
#ifdef PL_DEBUG_REMOTE
    // Bead pico-link-fhf, test A: consume one tick of the debug skip
    // one-shot HERE, at the drain call site -- everything else in this
    // handler (tick bookkeeping, credit accrual, the resync trim check
    // above) still runs normally; only the drain itself goes idle, which
    // is what lets the ring gain fill at the full 192 B/ms rate.
    if (s_debug_skip_media_ticks > 0) {
        s_debug_skip_media_ticks--;
    } else {
        pl_a2dp_fill();
    }
#else
    pl_a2dp_fill();
#endif
#else
    // Bead pico-link-nli.4 (G3), design sec 5: core1 fills and seals; this
    // handler's job shrinks to the "send kick" -- if a slot is pending and
    // we don't already have an outstanding request, ask BTstack for one.
    // pl_a2dp_seal_head() (core1) no longer calls
    // a2dp_source_stream_endpoint_request_can_send_now itself (that would
    // be a BTstack call from core1, forbidden) -- this is where that
    // request now originates instead. send_requested is plain (not
    // volatile): under this build it is written/read ONLY from core0 (this
    // check, and pl_a2dp_send_media_packet's own re-arm) -- see
    // pl_a2dp_seal_head's doc comment.
    if (pl_a2dp_tx_count() > 0 && !s_ctx.send_requested) {
        s_ctx.send_requested = true;
        a2dp_source_stream_endpoint_request_can_send_now(s_ctx.a2dp_cid, s_ctx.local_seid);
    }

    // Bead pico-link-nli.4 (G3): feed PL_WDT_ENCODER from core1's heartbeat
    // advancing, never from core1 calling pl_wdt_kick() itself (invariant:
    // core1 must not call into a module whose state it does not own -- see
    // s_enc_heartbeat's doc comment in the CORE1 section above). A plain
    // compare-and-kick, same "prove forward progress" contract as every
    // other subsystem.
    static uint32_t s_last_seen_enc_heartbeat;
    uint32_t heartbeat_now = s_enc_heartbeat;
    if (heartbeat_now != s_last_seen_enc_heartbeat) {
        s_last_seen_enc_heartbeat = heartbeat_now;
        pl_wdt_kick(PL_WDT_ENCODER);
    }
#endif

    // design sec 3.5 case 2: host silent -> not a fault. Auto-pause once,
    // wait for SUSPENDED, then re-prime (see the SUSPENDED case below).
    //
    // Bead pico-link-pbv round 2 (C2-5): gated on host_silent (computed
    // above from the actual USB packet-arrival signal), NOT merely on our
    // own silent_ticks/starved bookkeeping -- round 1 conflated "the host
    // stopped sending" (a real pause) with "our drain outran the ring" (an
    // internal fault) and its remedy (suspend, silent flush, re-prime) was
    // a ~300ms audible dropout that MANUFACTURED the oscillation this bead
    // exists to fix. Starvation while the host is still streaming is
    // already a counted bug signal (underrun_events, incremented in
    // pl_a2dp_fill_sbc_buffer on every starved tick regardless of this
    // branch) -- it must never become a state transition.
    if (s_ctx.silent_ticks >= PL_A2DP_HOST_SILENT_TICKS && !s_ctx.pause_requested && !s_auto_pause_rejected && host_silent) {
        s_ctx.pause_requested = true;
        s_ctx.auto_resume = true;
        a2dp_source_pause_stream(s_ctx.a2dp_cid, s_ctx.local_seid);
    }
}

// Bead pico-link-chc3, ADA DESIGN v2, design rule 4: thin wrappers around
// every connect-lifecycle emit a2dp.c owns -- each takes the EVENT'S OWN
// cid and suppresses iff `cancel_cid != 0 && cid == cancel_cid`. Scoped to
// exactly the cid being cancelled (never global -- v1's global
// `attempt_live` gate is what F1/F6 in the design's v2 "Findings" showed
// silently killed every incoming/remote-initiated session). `seq` is
// `session_seq` for post-signaling emits or `attempt.seq` for pre-signaling
// failures and bt.c's own switch-step pushes -- callers decide which. Not
// applied to pl_bt_push_link_state_disconnected/pl_bt_push_link_state (the
// SIGNALING_CONNECTION_RELEASED teardown path) -- those are genuine link-
// state transitions, not attempt-lifecycle events, and firing one extra
// (idempotent) Idle after a cancel's own immediate LinkStateChanged(Idle)
// (D6) is harmless. Rule 5 (conclusion): emitting ConnectSucceeded/Failed
// for `attempt.seq` sets `attempt.phase = ATT_NONE` -- `session_seq` keeps
// its own value regardless, since the session it names may outlive the
// attempt that created it.
static bool pl_a2dp_cid_is_cancelled(uint16_t cid) {
    return s_ctx.cancel_cid != 0 && cid == s_ctx.cancel_cid;
}

static void pl_a2dp_conclude_attempt_if_owner(uint16_t seq) {
    if (seq != 0 && seq == s_ctx.attempt.seq && s_ctx.attempt.phase != PL_A2DP_ATT_NONE) {
        s_ctx.attempt.phase = PL_A2DP_ATT_NONE;
    }
}

static void pl_a2dp_emit_connect_step(uint32_t step, uint16_t cid, uint16_t seq) {
    if (pl_a2dp_cid_is_cancelled(cid)) {
        s_ctx.events_suppressed++;
        return;
    }
    pl_bt_push_connect_step(step, seq);
}

// Reports `step` for the local attempt if it is further than the last one.
static void pl_a2dp_advance_connect_step(uint32_t step) {
    if (s_ctx.attempt.phase == PL_A2DP_ATT_IN_FLIGHT && pl_connect_step_advance(&s_ctx.attempt.step, step)) {
        pl_a2dp_emit_connect_step(step, s_ctx.attempt.cid, s_ctx.attempt.seq);
    }
}

void pl_a2dp_on_authentication_started(const uint8_t *addr) {
    if (memcmp(s_ctx.attempt.addr, addr, 6) == 0) {
        pl_a2dp_advance_connect_step(PL_CONNECT_STEP_PAIRING);
    }
}

static void pl_a2dp_emit_connect_failed(const uint8_t *addr, uint32_t reason, uint16_t cid, uint16_t seq) {
    if (pl_a2dp_cid_is_cancelled(cid)) {
        s_ctx.events_suppressed++;
        return;
    }
    pl_bt_push_connect_failed(addr, reason, seq);
    pl_a2dp_conclude_attempt_if_owner(seq);
}

static void pl_a2dp_emit_codec_changed(const uint8_t *addr, const char *name, uint8_t name_len, uint32_t nominal_bitrate_bps, uint32_t sample_rate_hz, uint16_t cid) {
    if (pl_a2dp_cid_is_cancelled(cid)) {
        s_ctx.events_suppressed++;
        return;
    }
    pl_bt_push_codec_changed(addr, name, name_len, nominal_bitrate_bps, sample_rate_hz);
}

static void pl_a2dp_emit_link_state_connected(uint16_t cid) {
    if (pl_a2dp_cid_is_cancelled(cid)) {
        s_ctx.events_suppressed++;
        return;
    }
    pl_bt_push_link_state_connected();
}

static void pl_a2dp_emit_connect_succeeded(const uint8_t *addr, bool degraded, uint16_t cid, uint16_t seq) {
    if (pl_a2dp_cid_is_cancelled(cid)) {
        s_ctx.events_suppressed++;
        return;
    }
    pl_bt_push_connect_succeeded(addr, degraded, seq);
    pl_a2dp_conclude_attempt_if_owner(seq);
}

// Bead pico-link-cz0.5.6: factored out of the SBC_CONFIGURATION handler so
// OTHER_CONFIGURATION (LDAC, and any future vendor row) can share it --
// table lookup by local_seid, row->init(), and the settle/announce tail
// (pl_bt_push_connect_step/_codec_changed). Callers own decoding their own
// subevent's raw fields into the row-specific `cfg`/`cfg_len` shape first;
// this function is generic across whatever that shape turns out to be.
_Static_assert(PL_CODEC_ROWS_MAX <= MAX_NR_AVDTP_STREAM_ENDPOINTS, "one stream endpoint per codec row");

// Degraded: a better codec than the live one was offered by the remote.
static bool pl_a2dp_codec_degraded(void) {
    // Getting the codec the user chose is not a downgrade.
    if (s_ctx.codec != NULL && s_ctx.codec->codec_id == s_ctx.discovered.pinned_codec_id) {
        return false;
    }
    for (size_t i = 0; i <= s_ctx.discovered.first_offered_row && i < PL_CODEC_COUNT; i++) {
        if (PL_CODECS[i] == s_ctx.codec) {
            return false;
        }
    }
    return true;
}

static void pl_a2dp_finish_codec_negotiation(uint8_t local_seid, const uint8_t *cfg, uint8_t cfg_len) {
    // Bead pico-link-chc3, ADA DESIGN v2, design C2/rule 4: SBC_CONFIGURATION/
    // OTHER_CONFIGURATION completing for the cid a cancel is tearing down
    // (design's S4 -- "AVDTP signalling OPENED, discovery/get-capabilities
    // in flight", cleanly abortable) -- don't init the codec, don't emit
    // (the emit wrappers below would already no-op, but init() has side
    // effects on `row->state` this function has no business running once
    // the user walked away), and tear the stream down instead of leaving it
    // to negotiate further. cid-scoped, not global: an unrelated session's
    // codec negotiation must not be touched.
    if (pl_a2dp_cid_is_cancelled(s_ctx.a2dp_cid)) {
        pl_log("a2dp: codec negotiation completing after cancel -- tearing down (cid=0x%02x)\r\n", s_ctx.a2dp_cid);
        s_ctx.cancels_late_success++;
        a2dp_source_disconnect(s_ctx.a2dp_cid);
        return;
    }
    // Table lookup by local_seid -- written generically (S1 had one row;
    // S4/pico-link-cz0.5.6 adds a second). No call site here assumes SBC
    // is the only possible row.
    pl_codec_t *row = NULL;
    for (size_t i = 0; i < PL_CODEC_COUNT; i++) {
        if (PL_CODECS[i]->local_seid == local_seid) {
            row = PL_CODECS[i];
            break;
        }
    }

    // Bead pico-link-7jol.3, design sec 11.2: re-apply the per-device
    // ldac_quality pin on EVERY connection, here, immediately before
    // row->init() -- this is the seam persist.h's own doc comment names
    // as safe from this exact context ("a pin set now is visible to
    // a2dp.c's next connection attempt immediately"), and it was
    // documented but never wired before this bead. connect_addr is
    // already populated (pl_a2dp_establish_stream_now, well before this
    // handler runs). Unconditional and codec-identity-free: a never-
    // remembered address reads back false and we pass 0 (unset), and
    // pl_codec_ldac_set_quality is a safe no-op if the negotiated row
    // turns out not to be LDAC (design sec 11.2's SBC-fallback case) --
    // it only ever primes state that ONLY pl_codec_ldac_init reads.
    uint8_t pinned_codec_id_unused;
    uint8_t ldac_quality = 0;
    pl_persist_get_device_settings(s_ctx.connect_addr, &pinned_codec_id_unused, &ldac_quality);
    pl_codec_ldac_set_quality(ldac_quality);

    if (row == NULL || !row->init(row->state, cfg, cfg_len, &s_ctx.format, &s_ctx.frame)) {
        pl_log("a2dp: codec init FAILED for local_seid %u\r\n", local_seid);
        pl_a2dp_emit_connect_failed(s_ctx.connect_addr, PL_FAILURE_REASON_NO_A2DP_SINK, s_ctx.a2dp_cid, s_ctx.session_seq);
        return;
    }
    s_ctx.codec = row;
    s_ctx.local_seid = local_seid;
    {
        // Bead pico-link-f1rf.5: the fill loop converts ring -> codec rate per
        // pl_rate_path (decim96 for 96 -> 48 kHz). Only a pair with no converter
        // is a problem; that stays LOUD, never silent.
        const pl_rate_path_t path = pl_rate_path(pl_pcm_rate_hz(), s_ctx.format.sample_rate_hz);
        if (path == PL_RATE_PATH_DECIM_96_48) {
            pl_log("a2dp: ring %lu Hz -> codec %lu Hz via 96->48 decimator\r\n", (unsigned long)pl_pcm_rate_hz(),
                   (unsigned long)s_ctx.format.sample_rate_hz);
        } else if (path == PL_RATE_PATH_INTERP_48_96) {
            pl_log("a2dp: ring %lu Hz -> codec %lu Hz via 48->96 interpolator\r\n", (unsigned long)pl_pcm_rate_hz(),
                   (unsigned long)s_ctx.format.sample_rate_hz);
        } else if (path == PL_RATE_PATH_UNSUPPORTED) {
            pl_log(
                "a2dp: WARNING codec rate %lu != ring rate %lu, no converter -- audio would be wrong\r\n",
                (unsigned long)s_ctx.format.sample_rate_hz, (unsigned long)pl_pcm_rate_hz()
            );
        }
    }
    pl_log(
        "a2dp: codec=%s sample_rate=%lu pcm_frames_per_frame=%u frame_bytes=%u nominal_bitrate=%lu\r\n",
        row->display_name, (unsigned long)s_ctx.format.sample_rate_hz, s_ctx.frame.pcm_frames_per_encoded_frame,
        s_ctx.frame.encoded_frame_bytes, (unsigned long)s_ctx.frame.nominal_bitrate_bps
    );
    if (s_ctx.session_seq == s_ctx.attempt.seq) {
        s_ctx.attempt.step = PL_CONNECT_STEP_NEGOTIATING_CODEC;
    }
    pl_a2dp_emit_connect_step(PL_CONNECT_STEP_NEGOTIATING_CODEC, s_ctx.a2dp_cid, s_ctx.session_seq);

    // Bead pico-link-1v5: tells the Home hero which codec is now live and
    // at what nominal bitrate, so it stops reading "NO LINK" once a
    // device is actually connected. Never called from the media timer
    // path (s_ctx.frame is already fully populated by row->init above, so
    // this reads only settled state).
    pl_a2dp_emit_codec_changed(s_ctx.connect_addr, row->display_name, (uint8_t)strlen(row->display_name), s_ctx.frame.nominal_bitrate_bps, s_ctx.format.sample_rate_hz, s_ctx.a2dp_cid);
}

static void pl_a2dp_media_timer_arm(void) {
    btstack_run_loop_remove_timer(&s_ctx.media_timer); // safe even if not currently added
    btstack_run_loop_set_timer_handler(&s_ctx.media_timer, pl_a2dp_media_timer_handler);
    btstack_run_loop_set_timer(&s_ctx.media_timer, PL_A2DP_AUDIO_TIMEOUT_MS);
    btstack_run_loop_add_timer(&s_ctx.media_timer);
    s_ctx.timer_armed = true;
}

// Bead pico-link-648: maps a raw HCI status byte from
// A2DP_SUBEVENT_SIGNALING_CONNECTION_ESTABLISHED's failure case to the
// closest-justified ConnectFailureReason -- previously every non-SUCCESS
// status was collapsed into PL_FAILURE_REASON_REJECTED, throwing away
// information ConnectFailureReason already models. Only maps codes with an
// unambiguous match to an existing category; everything else stays
// REJECTED rather than inventing a new one (explicit instruction: "do not
// invent categories for codes you cannot justify").
static uint32_t pl_a2dp_failure_reason_for_status(uint8_t status) {
    switch (status) {
        case ERROR_CODE_PAGE_TIMEOUT:
        case ERROR_CODE_CONNECTION_TIMEOUT:
            // No response within the connection window -- exactly
            // PL_FAILURE_REASON_TIMEOUT's own definition.
            return PL_FAILURE_REASON_TIMEOUT;
        case ERROR_CODE_PIN_OR_KEY_MISSING:
            // The remote has no link key on record for us (or vice versa)
            // -- a fresh SSP/pairing dialog is needed, which this product
            // cannot drive without on-screen text entry. Matches
            // PL_FAILURE_REASON_NEEDS_PIN's own non-retryable semantics.
            return PL_FAILURE_REASON_NEEDS_PIN;
        case ERROR_CODE_ACL_CONNECTION_ALREADY_EXISTS:
            // NOT a remote rejection -- this is BTstack's/the controller's
            // OWN local HCI-level bookkeeping reporting a conflict (see
            // persist.c's pico-link-648 investigation notes and hci.c's
            // own hci_handle_connection_failed, which discards our local
            // connection tracking with no recovery path). Matches
            // PL_FAILURE_REASON_RADIO_ERROR's own definition: "The
            // radio/HCI layer itself reported an error (not a per-device
            // remote-side rejection)".
            return PL_FAILURE_REASON_RADIO_ERROR;
        default:
            return PL_FAILURE_REASON_REJECTED;
    }
}

// Bead pico-link-648. Extracted from pl_a2dp_connect() (below) so the 0x0b
// retry handler can reissue establish_stream WITHOUT resetting the retry
// window, which is what bounds the retries.
static void pl_a2dp_establish_stream_now(const uint8_t *addr) {
    bd_addr_t local_addr;
    memcpy(local_addr, addr, 6);
    // Bead pico-link-0cq2: writes `pending_addr` (the ATTEMPT), not
    // `connect_addr` (the COMMITTED session) -- see `pl_a2dp_ctx_t`'s doc
    // comment on both fields for why. `connect_addr` is committed from
    // this only on a real SIGNALING_CONNECTION_ESTABLISHED success.
    memcpy(s_ctx.pending_addr, addr, 6);

    // Bead pico-link-cz0.6 (M5 persistence), design point 4: "forced flush
    // ... BEFORE arming a stream" -- this is that call site. Runs in the
    // cyw43/BTstack background IRQ (pico-link-ouw's deferred-queue
    // consumer), so this only flags urgency -- the actual write (if any is
    // pending) happens on the superloop's next iteration, in thread
    // context, once it's confirmed safe. A no-op if nothing is pending.
    pl_persist_request_urgent_flush();

    uint8_t status = a2dp_source_establish_stream(local_addr, &s_ctx.a2dp_cid);
    if (status != ERROR_CODE_SUCCESS) {
        pl_log("a2dp: establish_stream rejected, status=0x%02x\r\n", status);
        pl_a2dp_emit_connect_failed(addr, PL_FAILURE_REASON_RADIO_ERROR, s_ctx.attempt.cid, s_ctx.attempt.seq);
        return;
    }
    // The out-param above just wrote the real avdtp cid for this attempt.
    s_ctx.attempt.cid = s_ctx.a2dp_cid;
    // Only queued so far: paging, pairing and signaling are still to come.
    // Also restarts the steps for the 0x0b retry.
    s_ctx.attempt.step = PL_CONNECT_STEP_CONNECTING;
    pl_a2dp_emit_connect_step(PL_CONNECT_STEP_CONNECTING, s_ctx.attempt.cid, s_ctx.attempt.seq);
}

// Bead pico-link-648: cancels any pending 0x0b retry. Safe to call even
// when nothing is armed (btstack_run_loop_remove_timer is a no-op on a
// timer that isn't currently added -- same idiom as
// pl_a2dp_media_timer_arm above). Called on a fresh connect() (a new
// attempt supersedes any stale retry from a previous one), on a
// successful SIGNALING_CONNECTION_ESTABLISHED, on user disconnect, and on
// SIGNALING_CONNECTION_RELEASED -- so a stale timer can never fire into a
// live or torn-down session.
static void pl_a2dp_reconnect_retry_cancel(void) {
    if (!s_ctx.reconnect_retry_armed) {
        return;
    }
    btstack_run_loop_remove_timer(&s_ctx.reconnect_retry_timer);
    s_ctx.reconnect_retry_armed = false;
}

static void pl_a2dp_reconnect_retry_handler(btstack_timer_source_t *ts) {
    (void)ts;
    s_ctx.reconnect_retry_armed = false;
    pl_log("a2dp: 0x0b retry firing, reissuing establish_stream\r\n");
    // Bead pico-link-0cq2: reissues against the ATTEMPT's own address --
    // `connect_addr` may by now hold a different, already-COMMITTED
    // session's address (see `pl_a2dp_ctx_t`'s doc comment).
    pl_a2dp_establish_stream_now(s_ctx.pending_addr);
}

static void pl_a2dp_reconnect_retry_set(uint32_t delay_ms) {
    btstack_run_loop_remove_timer(&s_ctx.reconnect_retry_timer); // safe even if not currently added
    btstack_run_loop_set_timer_handler(&s_ctx.reconnect_retry_timer, pl_a2dp_reconnect_retry_handler);
    btstack_run_loop_set_timer(&s_ctx.reconnect_retry_timer, delay_ms);
    btstack_run_loop_add_timer(&s_ctx.reconnect_retry_timer);
    s_ctx.reconnect_retry_armed = true;
}

// Arms the next 0x0b retry. False once the schedule is spent: report it.
static bool pl_a2dp_reconnect_retry_arm(uint8_t status) {
    uint32_t now = btstack_run_loop_get_time_ms();
    if (!s_ctx.reconnect_window_open) {
        s_ctx.reconnect_window_open = true;
        s_ctx.reconnect_window_start_ms = now;
    }
    uint32_t elapsed = now - s_ctx.reconnect_window_start_ms;
    uint32_t delay = pl_acl_retry_delay_ms(elapsed, pl_bt_supervision_slots());
    if (delay == 0) {
        pl_log("a2dp: 0x0b still after %lu ms -- giving up\r\n", (unsigned long)elapsed);
        return false;
    }
    pl_log("a2dp: 0x0b (ACL connection already exists) -- retry in %lu ms (%lu ms so far)\r\n",
           (unsigned long)delay, (unsigned long)elapsed);
    pl_a2dp_reconnect_retry_set(delay);
    s_ctx.reconnect_retry_armed_status = status;
    return true;
}

void pl_a2dp_on_acl_up(const uint8_t *addr) {
    if (s_ctx.reconnect_retry_armed && memcmp(s_ctx.pending_addr, addr, 6) == 0) {
        pl_log("a2dp: ACL up while waiting to retry -- proceeding\r\n");
        pl_a2dp_reconnect_retry_set(PL_ACL_RETRY_AFTER_INBOUND_MS);
    }
}

// Bead pico-link-4vb.2 (bug 3): cancels the wizard-dismiss timer if it's
// currently armed -- same idiom as pl_a2dp_reconnect_retry_cancel above
// (safe to call unconditionally; a no-op when nothing is armed). Called on
// every path that tears down or restarts the session before the timer's
// own delay elapses, so a stale dismiss can never fire into a screen it no
// longer applies to: SIGNALING_CONNECTION_RELEASED/STREAM_RELEASED (bug
// 3.5's disconnect handling), and a fresh connect() attempt superseding
// whatever came before it.
static void pl_a2dp_wizard_dismiss_timer_cancel(void) {
    if (!s_ctx.wizard_dismiss_armed) {
        return;
    }
    btstack_run_loop_remove_timer(&s_ctx.wizard_dismiss_timer);
    s_ctx.wizard_dismiss_armed = false;
}

// Bead pico-link-sfw6, design `.planning/design/2026-09-25-device-switch-
// break-before-make.md` sec 2: bt.c calls this the instant a switch starts
// (before gap_disconnect on A's ACL). Bead pico-link-drqr: any attempt still
// in flight is preempted -- cancelled exactly as a user cancel would, so its
// late events are suppressed and a late success is torn down (D3). Neither of
// A's own timers may fire into B's session either.
void pl_a2dp_prepare_switch(void) {
    if (s_ctx.attempt.phase == PL_A2DP_ATT_IN_FLIGHT) {
        pl_a2dp_cancel_connect(PL_SEQ_ANY);
    }
    pl_a2dp_reconnect_retry_cancel();
    pl_a2dp_wizard_dismiss_timer_cancel();
}

bool pl_a2dp_attempt_in_flight(void) {
    // Live only while the current cid is its own, or its 0x0b retry is armed.
    return s_ctx.attempt.phase == PL_A2DP_ATT_IN_FLIGHT &&
        (s_ctx.reconnect_retry_armed || (s_ctx.attempt.cid != 0 && s_ctx.a2dp_cid == s_ctx.attempt.cid));
}

// Bead pico-link-drqr -- see a2dp.h's doc comment.
bool pl_a2dp_adopt_in_flight(const uint8_t *addr, uint16_t seq) {
    if (!pl_a2dp_attempt_in_flight() || memcmp(s_ctx.attempt.addr, addr, 6) != 0) {
        return false;
    }
    pl_log("a2dp: connect to the device already being connected -- adopting attempt, seq=%u\r\n", (unsigned)seq);
    bool signaling_up = s_ctx.session_established && s_ctx.session_seq == s_ctx.attempt.seq;
    if (signaling_up) {
        s_ctx.session_seq = seq;
    }
    s_ctx.attempt.seq = seq;
    // The new owner learns where the attempt already is. A pending 0x0b
    // retry will page again, so it is back at the start.
    uint32_t step = s_ctx.reconnect_retry_armed ? PL_CONNECT_STEP_CONNECTING : s_ctx.attempt.step;
    pl_a2dp_emit_connect_step(step, s_ctx.attempt.cid, seq);
    return true;
}

// Bead pico-link-chc3, ADA DESIGN v2 rule 2 -- see a2dp.h's doc comment for
// the full contract.
bool pl_a2dp_adopt_if_connected(const uint8_t *addr, uint16_t seq) {
    if (!s_ctx.session_established || pl_a2dp_cid_is_cancelled(s_ctx.a2dp_cid) || memcmp(s_ctx.connect_addr, addr, 6) != 0) {
        return false;
    }
    pl_log("a2dp: connect to already-connected device -- adopting session, seq=%u\r\n", (unsigned)seq);
    s_ctx.session_seq = seq;
    if (s_ctx.connect_succeeded_pushed) {
        // The stream already reached STREAM_ESTABLISHED and announced
        // itself once (under whatever seq owned it then, possibly 0) --
        // this new attempt needs its OWN terminal event, cid-scoped
        // suppression still applies defensively.
        pl_a2dp_emit_connect_succeeded(
            s_ctx.connect_addr, pl_a2dp_codec_degraded(), s_ctx.a2dp_cid, seq
        );
    }
    // If the stream hasn't reached STREAM_ESTABLISHED yet, the normal
    // in-flight success emit (pl_a2dp_emit_connect_succeeded's call site in
    // the STREAM_ESTABLISHED handler) will carry `session_seq`, now `seq`,
    // when it lands -- nothing further to do here.
    return true;
}

// Bead pico-link-sfw6: true once the AVDTP/AVRCP session has fully
// quiesced (a2dp_cid cleared by STREAM_RELEASED/SIGNALING_CONNECTION_
// RELEASED, design sec 2) and no cancel is still waiting to be serviced --
// bt.c's switch heartbeat pages B only once this holds AND no HCI connection
// is left, so a slot that's merely free at the HCI layer but still
// mid-AVDTP-teardown can't race a fresh establish_stream.
bool pl_a2dp_session_idle(void) {
    return s_ctx.a2dp_cid == 0 && !s_ctx.cancel_disconnect_pending;
}

static void pl_a2dp_wizard_dismiss_timer_handler(btstack_timer_source_t *ts) {
    (void)ts;
    s_ctx.wizard_dismiss_armed = false;
    pl_bt_push_wizard_auto_dismiss();
}

// Arms the one-shot PL_A2DP_WIZARD_DISMISS_DELAY_MS timer -- see this
// field's doc comment on pl_a2dp_ctx_t. Called right after a
// ConnectSucceeded push (STREAM_ESTABLISHED below); core's own guard on
// Event::WizardAutoDismiss (only acts on a plain, non-degraded success)
// makes it safe to arm this unconditionally rather than branching on
// `degraded` here too.
static void pl_a2dp_wizard_dismiss_timer_arm(void) {
    btstack_run_loop_remove_timer(&s_ctx.wizard_dismiss_timer); // safe even if not currently added
    btstack_run_loop_set_timer_handler(&s_ctx.wizard_dismiss_timer, pl_a2dp_wizard_dismiss_timer_handler);
    btstack_run_loop_set_timer(&s_ctx.wizard_dismiss_timer, PL_A2DP_WIZARD_DISMISS_DELAY_MS);
    btstack_run_loop_add_timer(&s_ctx.wizard_dismiss_timer);
    s_ctx.wizard_dismiss_armed = true;
}

// Bead pico-link-chc3, review fix-first: cancels the bounded teardown-
// timeout fallback -- see cancel_teardown_armed's doc comment on
// pl_a2dp_ctx_t. Safe to call unconditionally (same idiom as every other
// *_timer_cancel in this file). Called the instant SIGNALING_CONNECTION_
// RELEASED confirms the teardown this timer was guarding actually
// completed.
static void pl_a2dp_cancel_teardown_timer_cancel(void) {
    if (!s_ctx.cancel_teardown_armed) {
        return;
    }
    btstack_run_loop_remove_timer(&s_ctx.cancel_teardown_timer);
    s_ctx.cancel_teardown_armed = false;
}

// Bead pico-link-chc3, review fix-first: fires only if neither the RELEASED
// nor the ESTABLISHED-failure completion path (pl_a2dp_cancel_teardown_done
// below) showed up within PL_A2DP_CANCEL_TEARDOWN_TIMEOUT_MS of a cancel's
// own deferred a2dp_source_disconnect (pl_a2dp_service_cancel). Closes
// cancel_disconnect_pending (best-effort recovery); a connect waiting on a
// session that never goes away is failed by bt.c's switch deadline. Kept as
// ITS OWN counter (cancel_teardown_timeouts) rather than folded into
// cancel_done_released/_prefail -- it staying 0 is what proves this fallback
// is never actually needed on healthy hardware, a claim the ADA DESIGN v2
// hardware plan reads directly.
static void pl_a2dp_cancel_teardown_timeout_handler(btstack_timer_source_t *ts) {
    (void)ts;
    s_ctx.cancel_teardown_armed = false;
    s_ctx.cancel_teardown_timeouts++;
    pl_log(
        "a2dp: cancel teardown timeout (RELEASED never arrived), forcing recovery, cid=0x%04x\r\n",
        (unsigned)s_ctx.cancel_cid
    );
    s_ctx.cancel_disconnect_pending = false;
}

// Bead pico-link-chc3, review fix-first: arms the one-shot bounded fallback
// above. Called only from pl_a2dp_cancel_connect, exactly where
// cancel_disconnect_pending itself is set true (there's a real deferred
// disconnect for this timer to bound).
static void pl_a2dp_cancel_teardown_timer_arm(void) {
    btstack_run_loop_remove_timer(&s_ctx.cancel_teardown_timer); // safe even if not currently added
    btstack_run_loop_set_timer_handler(&s_ctx.cancel_teardown_timer, pl_a2dp_cancel_teardown_timeout_handler);
    btstack_run_loop_set_timer(&s_ctx.cancel_teardown_timer, PL_A2DP_CANCEL_TEARDOWN_TIMEOUT_MS);
    btstack_run_loop_add_timer(&s_ctx.cancel_teardown_timer);
    s_ctx.cancel_teardown_armed = true;
}

// Bead pico-link-chc3, ADA DESIGN v2 rule 7: the shared teardown-completion
// path -- disarms the bounded fallback above. Called from THREE places:
// A2DP_SUBEVENT_SIGNALING_CONNECTION_RELEASED (the normal case,
// `prefail=false`), the A2DP_SUBEVENT_SIGNALING_CONNECTION_ESTABLISHED
// failure branch when `cid == cancel_cid` (F3's fix -- a pre-OPEN
// avdtp_disconnect never emits RELEASED at all, so this is the ONLY
// completion signal that case ever gets, `prefail=true`), and from
// pl_a2dp_service_cancel when a2dp_source_disconnect itself reports the
// connection was already gone (`prefail=true`, same "no RELEASED coming"
// reasoning). Must not start a new connect: the first two callers are inside
// BTstack's own event emit, before it has freed the dying AVDTP connection
// (pool of one). bt.c's switch heartbeat does that. `cancel_cid` is
// deliberately left untouched -- it is sticky by design (see pl_a2dp_ctx_t's
// doc comment).
static void pl_a2dp_cancel_teardown_done(bool prefail) {
    s_ctx.cancel_disconnect_pending = false;
    pl_a2dp_cancel_teardown_timer_cancel();
    if (prefail) {
        s_ctx.cancel_done_prefail++;
    } else {
        s_ctx.cancel_done_released++;
    }
}

static void pl_a2dp_packet_handler(uint8_t packet_type, uint16_t channel, uint8_t *packet, uint16_t size) {
    (void)channel;
    (void)size;
    if (packet_type != HCI_EVENT_PACKET) {
        return;
    }
    if (hci_event_packet_get_type(packet) != HCI_EVENT_A2DP_META) {
        return;
    }

    switch (hci_event_a2dp_meta_get_subevent_code(packet)) {
        case A2DP_SUBEVENT_SIGNALING_CONNECTION_ESTABLISHED: {
            uint8_t status = a2dp_subevent_signaling_connection_established_get_status(packet);
            uint16_t cid = a2dp_subevent_signaling_connection_established_get_a2dp_cid(packet);
            if (status != ERROR_CODE_SUCCESS) {
                pl_log("a2dp: signaling connection FAILED status=0x%02x\r\n", status);
                s_ctx.a2dp_cid = 0;
                s_ctx.session_established = false;
                // Bead pico-link-chc3, ADA DESIGN v2 F3/rule 7: this is the
                // teardown-completion point for a pre-OPEN cancel -- BTstack
                // never emits SIGNALING_CONNECTION_RELEASED for a connection
                // that was disconnected before it reached OPENED
                // (avdtp_disconnect's default arm instead cascades
                // synchronously into exactly this failure event). Without
                // this call the cancel's 3s bounded timer was the only path
                // that ever disarmed, which is F3's whole "3/3 cancels hit
                // cid=0x0000 after a 3s timeout" bug.
                if (pl_a2dp_cid_is_cancelled(cid)) {
                    pl_a2dp_cancel_teardown_done(true);
                    // Nothing else may act on a cancelled attempt's failure,
                    // the 0x0b retry below included.
                    s_ctx.events_suppressed++;
                    break;
                }
                // Bead pico-link-648: 0x0b means the stale ACL from before
                // a reboot is still up on the headset's side -- see this
                // field's doc comment on pl_a2dp_ctx_t. Retry until the
                // schedule runs out, then fall through to the normal failure
                // report below, same as every other status.
                if (status == ERROR_CODE_ACL_CONNECTION_ALREADY_EXISTS && pl_a2dp_reconnect_retry_arm(status)) {
                    break;
                }
                // Bead pico-link-0cq2: reports failure against the
                // ATTEMPT's own address, and -- critically -- does NOT
                // touch `s_ctx.connect_addr`: at this point signaling
                // never succeeded, so any already-COMMITTED session
                // (e.g. device A, mid-stream) is untouched and must stay
                // addressable as itself. ADA DESIGN v2 rule 4: tagged with
                // `attempt.seq` (pre-signaling failure), cid-scoped
                // suppression via `cid` (the real avdtp cid the packet
                // itself carries, not `s_ctx.a2dp_cid` which was just
                // zeroed above).
                //
                // Code review, bead `pico-link-chc3`: `s_ctx.attempt.seq`
                // is only meaningful while the attempt is actually
                // IN_FLIGHT -- once concluded (ATT_NONE), the field is
                // stale and can
                // still hold a nonzero seq from whichever attempt last
                // occupied it. Emitting that stale seq risks tagging an
                // unrelated failure as belonging to a since-concluded (or
                // unrelated) attempt, which core's `attempt_seq_
                // matches` would then wrongly accept or reject. Emit the
                // real seq only while this failure's cid could plausibly
                // BE that attempt (IN_FLIGHT); otherwise 0, core's
                // documented "nothing to attribute" sentinel.
                pl_a2dp_emit_connect_failed(
                    s_ctx.pending_addr,
                    pl_a2dp_failure_reason_for_status(status),
                    cid,
                    s_ctx.attempt.phase == PL_A2DP_ATT_IN_FLIGHT ? s_ctx.attempt.seq : 0
                );
                break;
            }
            // A real success cancels any retry that might still be armed
            // (shouldn't happen -- the retry path re-issues on the same
            // pending_addr -- but a fresh connect() racing a stale timer
            // is exactly the "cannot fire into a live session" case this
            // bead's acceptance criteria calls out).
            pl_a2dp_reconnect_retry_cancel();
            // Bead pico-link-4vb.2: a fresh connect() attempt supersedes
            // whatever the previous session left armed/pushed -- same
            // reasoning as the reconnect-retry cancel just above.
            pl_a2dp_wizard_dismiss_timer_cancel();
            // Bead pico-link-chc3, ADA DESIGN v2 F5/rule 3: `connect_addr`
            // is the EVENT's own bd_addr, not `pending_addr` (the last
            // LOCAL attempt's address, wrong -- and all-zero at cold boot --
            // for an incoming/remote-initiated session, F5's pre-existing
            // bug). Every path below this point (codec configuration/
            // renegotiation, AVRCP connect, live quality apply,
            // post-signaling failure pushes) reads `connect_addr`, which
            // from here on is this newly-established session's address.
            {
                bd_addr_t event_addr;
                a2dp_subevent_signaling_connection_established_get_bd_addr(packet, event_addr);
                memcpy(s_ctx.connect_addr, event_addr, 6);
            }
            s_ctx.connect_succeeded_pushed = false;
            s_ctx.a2dp_cid = cid;
            pl_hfp_batt_on_a2dp_connected(s_ctx.connect_addr);
            // ADA DESIGN v2 rule 3: this session belongs to the local
            // attempt iff one is IN_FLIGHT and either its cid or its addr
            // matches what just established -- otherwise it's a remote/
            // incoming session (F1) and `session_seq` stays 0, exactly the
            // "not core's attempt" sentinel core's fold treats a
            // ConnectSucceeded{seq:0} as "a session appeared".
            if (s_ctx.attempt.phase == PL_A2DP_ATT_IN_FLIGHT &&
                (cid == s_ctx.attempt.cid || memcmp(s_ctx.connect_addr, s_ctx.attempt.addr, 6) == 0)) {
                s_ctx.session_seq = s_ctx.attempt.seq;
                s_ctx.attempt.cid = cid;
            } else {
                s_ctx.session_seq = 0;
                s_ctx.remote_sessions++;
                pl_log("a2dp: signaling connected with no matching local attempt -- remote session, cid=0x%04x\r\n", cid);
            }
            // Defensive (design: "should not occur"): a cid the current
            // cancel already targeted somehow reaching ESTABLISHED success
            // anyway. cid-scoped, not global -- tear down only this cid.
            if (pl_a2dp_cid_is_cancelled(cid)) {
                pl_log("a2dp: ESTABLISHED for cid already being cancelled -- tearing down defensively, cid=0x%04x\r\n", cid);
                a2dp_source_disconnect(cid);
                break;
            }
            s_ctx.session_established = true;
            if (s_ctx.session_seq != 0) {
                pl_a2dp_advance_connect_step(PL_CONNECT_STEP_SETTING_UP_AUDIO);
            }
            // Fresh discovery pass starting -- clear any capability bits
            // left over from a previous connection attempt.
            memset(&s_ctx.discovered, 0, sizeof(s_ctx.discovered));
            pl_log("a2dp: signaling connected, cid=0x%02x\r\n", cid);
            // T3 (pico-link-4v2.3) finding, verified on hardware: a2dp.h's
            // module doc assumed "many real sinks open an AVRCP channel
            // unprompted right after A2DP connects" and this file never
            // called avrcp_connect() itself. Against Andreas's own
            // headphones that assumption is FALSE -- A2DP connected and
            // streamed fine for 30+ seconds with no AVRCP_SUBEVENT_
            // CONNECTION_ESTABLISHED ever arriving, which also explains
            // pico-link-wnk (HID media keys, direction B's AVRCP_SUBEVENT_
            // OPERATION path, not working on this headset -- same missing
            // channel). Initiate it ourselves; if the sink also opens it
            // independently, avrcp_connect() on an already-connecting/
            // connected cid returns a benign non-success status here and
            // s_avrcp_cid is still set exactly once, from the
            // CONNECTION_ESTABLISHED event handler below (single source of
            // truth, unchanged).
            {
                uint16_t requested_avrcp_cid = 0;
                uint8_t avrcp_connect_status = avrcp_connect(s_ctx.connect_addr, &requested_avrcp_cid);
                pl_log(
                    "avrcp: connect requested status=0x%02x requested_cid=%u\r\n", avrcp_connect_status,
                    requested_avrcp_cid
                );
            }
            break;
        }

        case A2DP_SUBEVENT_SIGNALING_MEDIA_CODEC_SBC_CAPABILITY: {
            uint16_t cid = a2dp_subevent_signaling_media_codec_sbc_capability_get_a2dp_cid(packet);
            if (cid != s_ctx.a2dp_cid) {
                break;
            }
            // First offering remote SEP wins -- see s_ctx.discovered's doc
            // comment.
            if (!s_ctx.discovered.sbc_offered) {
                s_ctx.discovered.sbc_offered = true;
                s_ctx.discovered.sbc_remote_seid = a2dp_subevent_signaling_media_codec_sbc_capability_get_remote_seid(packet);
                s_ctx.discovered.sbc_sampling_frequency_bitmap =
                    a2dp_subevent_signaling_media_codec_sbc_capability_get_sampling_frequency_bitmap(packet);
                s_ctx.discovered.sbc_channel_mode_bitmap =
                    a2dp_subevent_signaling_media_codec_sbc_capability_get_channel_mode_bitmap(packet);
                s_ctx.discovered.sbc_block_length_bitmap =
                    a2dp_subevent_signaling_media_codec_sbc_capability_get_block_length_bitmap(packet);
                s_ctx.discovered.sbc_subbands_bitmap = a2dp_subevent_signaling_media_codec_sbc_capability_get_subbands_bitmap(packet);
                s_ctx.discovered.sbc_allocation_method_bitmap =
                    a2dp_subevent_signaling_media_codec_sbc_capability_get_allocation_method_bitmap(packet);
                s_ctx.discovered.sbc_min_bitpool_value = a2dp_subevent_signaling_media_codec_sbc_capability_get_min_bitpool_value(packet);
                s_ctx.discovered.sbc_max_bitpool_value = a2dp_subevent_signaling_media_codec_sbc_capability_get_max_bitpool_value(packet);
            }
            break;
        }

#ifdef PL_DIAG_AAC_BENCH
        case A2DP_SUBEVENT_SIGNALING_MEDIA_CODEC_MPEG_AAC_CAPABILITY:
            pl_aac_bench_note_sink_cap(
                a2dp_subevent_signaling_media_codec_mpeg_aac_capability_get_object_type_bitmap(packet),
                a2dp_subevent_signaling_media_codec_mpeg_aac_capability_get_sampling_frequency_bitmap(packet),
                a2dp_subevent_signaling_media_codec_mpeg_aac_capability_get_channels_bitmap(packet),
                a2dp_subevent_signaling_media_codec_mpeg_aac_capability_get_bit_rate(packet),
                a2dp_subevent_signaling_media_codec_mpeg_aac_capability_get_vbr(packet));
            break;
#endif

        case A2DP_SUBEVENT_SIGNALING_MEDIA_CODEC_OTHER_CAPABILITY: {
            // Bead pico-link-cz0.5.6 (LDAC L3): BTstack's generic
            // catch-all for any AVDTP_CODEC_NON_A2DP SEP the remote
            // offers -- raw bytes only (no BTstack-native decode exists
            // for vendor codecs, unlike SBC above). Identify LDAC by
            // matching the wire's own vendor_id/vendor_codec_id against a
            // PL_CODECS row's declared identity -- a DATA-DRIVEN match
            // against the table, not a codec-identity branch (same "wire
            // fact, not business logic" reasoning a2dp.c's
            // avdtp_codec_type dispatch already relies on elsewhere in
            // this file); a remote offering some OTHER vendor codec we
            // have no row for simply matches nothing and is ignored.
            uint16_t cid = a2dp_subevent_signaling_media_codec_other_capability_get_a2dp_cid(packet);
            if (cid != s_ctx.a2dp_cid) {
                break;
            }
            uint16_t info_len = a2dp_subevent_signaling_media_codec_other_capability_get_media_codec_information_len(packet);
            const uint8_t *info = a2dp_subevent_signaling_media_codec_other_capability_get_media_codec_information(packet);
            // Probe log (pico-link-2tc2.2): every vendor SEP, before any filtering.
            {
                static const char hex_digits[] = "0123456789abcdef";
                char hex[3 * 24 + 1];
                size_t n = 0;
                for (uint16_t i = 0; info != NULL && i < info_len && i < 24; i++) {
                    hex[n++] = ' ';
                    hex[n++] = hex_digits[info[i] >> 4];
                    hex[n++] = hex_digits[info[i] & 0x0f];
                }
                hex[n] = '\0';
                uint32_t log_vendor = 0;
                uint16_t log_codec = 0;
                if (info != NULL && info_len >= 6) {
                    log_vendor = (uint32_t)info[0] | ((uint32_t)info[1] << 8) | ((uint32_t)info[2] << 16) |
                                 ((uint32_t)info[3] << 24);
                    log_codec = (uint16_t)((uint32_t)info[4] | ((uint32_t)info[5] << 8));
                }
                pl_log("a2dp: vendor cap seid=%u vendor=0x%08lx codec=0x%04x len=%u info=%s\r\n",
                       (unsigned)a2dp_subevent_signaling_media_codec_other_capability_get_remote_seid(packet),
                       (unsigned long)log_vendor, (unsigned)log_codec, (unsigned)info_len, hex);
            }
            pl_codec_record_vendor_sep(
                PL_CODECS, PL_CODEC_COUNT, s_ctx.discovered.vendor,
                a2dp_subevent_signaling_media_codec_other_capability_get_remote_seid(packet), info, info_len
            );
            break;
        }

        case A2DP_SUBEVENT_SIGNALING_CAPABILITIES_COMPLETE: {
            uint16_t cid = a2dp_subevent_signaling_capabilities_complete_get_a2dp_cid(packet);
            if (cid != s_ctx.a2dp_cid) {
                break;
            }

            // Preference-ordered table walk (design sec 4.3,
            // .planning/design/2026-08-30-ldac.md Q2/Q5): PL_CODECS is
            // sorted by preference with SBC permanently last as the
            // mandatory fallback floor (codec_table.h:97-99). Pick the
            // first row the remote also offered and hand it to BTstack's
            // matching a2dp_source_set_config_* -- which call depends on
            // avdtp_codec_type, an AVDTP wire-level fact, not a
            // codec-identity business-logic branch of the kind
            // codec_table.c forbids. Only SBC is wired today; L3 adds an
            // AVDTP_CODEC_NON_A2DP arm here for LDAC.
            bool matched = false;
            s_ctx.discovered.first_offered_row = pl_codec_first_offered_row(
                PL_CODECS, PL_CODEC_COUNT, s_ctx.discovered.vendor, AVDTP_CODEC_SBC, s_ctx.discovered.sbc_offered
            );
            uint8_t offered_mask = pl_codec_offered_mask(
                PL_CODECS, PL_CODEC_COUNT, s_ctx.discovered.vendor, AVDTP_CODEC_SBC, s_ctx.discovered.sbc_offered
            );
            pl_persist_note_codecs(s_ctx.connect_addr, offered_mask);
            uint8_t pin = PL_CODEC_ID_AUTOMATIC;
            uint8_t unused_quality = 0;
            pl_persist_get_device_settings(s_ctx.connect_addr, &pin, &unused_quality);
            s_ctx.discovered.pinned_codec_id = pin;
            pl_log("a2dp: codec choice pin=%u offered=0x%02x\r\n", (unsigned)pin, (unsigned)offered_mask);
            // The pinned row is tried first; the normal order follows, so a
            // pin the remote lacks falls back to Automatic. Step 0 of the
            // walk is that row (or nothing).
            pl_codec_t *forced = pl_codec_table_find_by_id(pin);
#ifdef PL_DIAG_FORCE_CODEC_ID
            forced = pl_codec_table_find_by_id(PL_DIAG_FORCE_CODEC_ID);
            pl_log("a2dp: DIAG forced codec id=%u (%s)\r\n", (unsigned)PL_DIAG_FORCE_CODEC_ID,
                   forced != NULL ? forced->display_name : "no such row");
#endif
            for (size_t step = 0; step <= PL_CODEC_COUNT; step++) {
                pl_codec_t *row = step == 0 ? forced : PL_CODECS[step - 1];
                if (row == NULL || (step > 0 && row == forced)) {
                    continue;
                }
                if (row->avdtp_codec_type == AVDTP_CODEC_SBC) {
                    if (!s_ctx.discovered.sbc_offered) {
                        continue;
                    }
                    avdtp_stream_endpoint_t *local_ep = avdtp_get_stream_endpoint_for_seid(row->local_seid);
                    if (local_ep == NULL) {
                        pl_log("a2dp: no local stream endpoint for local_seid %u\r\n", row->local_seid);
                        continue;
                    }
                    avdtp_configuration_sbc_t configuration;
                    configuration.sampling_frequency =
                        avdtp_choose_sbc_sampling_frequency(local_ep, s_ctx.discovered.sbc_sampling_frequency_bitmap);
                    configuration.channel_mode = avdtp_choose_sbc_channel_mode(local_ep, s_ctx.discovered.sbc_channel_mode_bitmap);
                    configuration.block_length = avdtp_choose_sbc_block_length(local_ep, s_ctx.discovered.sbc_block_length_bitmap);
                    configuration.subbands = avdtp_choose_sbc_subbands(local_ep, s_ctx.discovered.sbc_subbands_bitmap);
                    configuration.allocation_method =
                        avdtp_choose_sbc_allocation_method(local_ep, s_ctx.discovered.sbc_allocation_method_bitmap);
                    configuration.max_bitpool_value = avdtp_choose_sbc_max_bitpool_value(local_ep, s_ctx.discovered.sbc_max_bitpool_value);
                    configuration.min_bitpool_value = avdtp_choose_sbc_min_bitpool_value(local_ep, s_ctx.discovered.sbc_min_bitpool_value);

                    uint8_t status = a2dp_source_set_config_sbc(cid, row->local_seid, s_ctx.discovered.sbc_remote_seid, &configuration);
                    if (status != ERROR_CODE_SUCCESS) {
                        pl_log("a2dp: set_config_sbc FAILED status=0x%02x\r\n", status);
                        continue;
                    }
                    matched = true;
                    break;
                } else if (row->avdtp_codec_type == AVDTP_CODEC_NON_A2DP) {
                    // The row decides whether it accepts the remote and what
                    // to send; nothing here is codec-specific.
                    size_t index = 0;
                    while (index < PL_CODEC_COUNT && PL_CODECS[index] != row) {
                        index++;
                    }
                    if (index >= PL_CODEC_COUNT || row->select_config == NULL || !s_ctx.discovered.vendor[index].offered) {
                        continue;
                    }
                    const pl_codec_remote_sep_t *sep = &s_ctx.discovered.vendor[index];
                    const uint8_t *config = NULL;
                    uint8_t config_len = row->select_config(sep->info, sep->info_len, &config);
                    if (config_len == 0) {
                        pl_log("a2dp: remote %s capabilities not acceptable, skipping\r\n", row->display_name);
                        continue;
                    }
                    uint8_t status = a2dp_source_set_config_other(cid, row->local_seid, sep->remote_seid, config, config_len);
                    if (status != ERROR_CODE_SUCCESS) {
                        pl_log("a2dp: set_config_other FAILED status=0x%02x\r\n", status);
                        continue;
                    }
                    matched = true;
                    break;
                }
                // Future rows fall through here until their own
                // set_config_* arm exists.
            }

            if (!matched) {
                // Fail LOUDLY, not silently: under ENABLE_A2DP_EXPLICIT_CONFIG
                // the state machine parks at A2DP_DISCOVERY_DONE waiting for
                // us -- a no-suitable-codec path that just breaks means the
                // stream silently never configures (the pico-link-r44 failure
                // shape).
                pl_log("a2dp: NO SUITABLE CODEC offered by remote, cid=0x%02x -- stream will not configure\r\n", cid);
                pl_a2dp_emit_connect_failed(s_ctx.connect_addr, PL_FAILURE_REASON_NO_A2DP_SINK, cid, s_ctx.session_seq);
            }
            break;
        }

        case A2DP_SUBEVENT_SIGNALING_MEDIA_CODEC_SBC_CONFIGURATION: {
            uint16_t cid = a2dp_subevent_signaling_media_codec_sbc_configuration_get_a2dp_cid(packet);
            if (cid != s_ctx.a2dp_cid) {
                break;
            }
            uint8_t local_seid = a2dp_subevent_signaling_media_codec_sbc_configuration_get_local_seid(packet);
            s_ctx.remote_seid = a2dp_subevent_signaling_media_codec_sbc_configuration_get_remote_seid(packet);

            // Decode into this row's own private negotiated-config shape
            // (codec_sbc.h's pl_codec_sbc_negotiated_t) -- SBC-subevent-
            // specific decode logic belongs here (this IS the one SBC
            // subevent handler S1 registers), not a codec-identity switch
            // in the sense design sec 4.2 forbids (that rule is about
            // a2dp.c's dispatch/table logic, not this necessarily-SBC-
            // shaped event decode). Field mapping mirrors
            // a2dp_source_demo.c's identical decode exactly, including
            // allocation_method's -1 adjustment (AVDTP wire value ->
            // btstack_sbc_allocation_method_t).
            pl_codec_sbc_negotiated_t cfg;
            cfg.num_channels = a2dp_subevent_signaling_media_codec_sbc_configuration_get_num_channels(packet);
            cfg.sampling_frequency = (int)a2dp_subevent_signaling_media_codec_sbc_configuration_get_sampling_frequency(packet);
            cfg.block_length = a2dp_subevent_signaling_media_codec_sbc_configuration_get_block_length(packet);
            cfg.subbands = a2dp_subevent_signaling_media_codec_sbc_configuration_get_subbands(packet);
            cfg.min_bitpool_value = a2dp_subevent_signaling_media_codec_sbc_configuration_get_min_bitpool_value(packet);
            cfg.max_bitpool_value = a2dp_subevent_signaling_media_codec_sbc_configuration_get_max_bitpool_value(packet);

            avdtp_channel_mode_t channel_mode =
                (avdtp_channel_mode_t)a2dp_subevent_signaling_media_codec_sbc_configuration_get_channel_mode(packet);
            uint8_t allocation_method = a2dp_subevent_signaling_media_codec_sbc_configuration_get_allocation_method(packet);
            cfg.allocation_method = (uint8_t)(allocation_method - 1);
            switch (channel_mode) {
                case AVDTP_CHANNEL_MODE_JOINT_STEREO:
                    cfg.channel_mode = SBC_CHANNEL_MODE_JOINT_STEREO;
                    break;
                case AVDTP_CHANNEL_MODE_STEREO:
                    cfg.channel_mode = SBC_CHANNEL_MODE_STEREO;
                    break;
                case AVDTP_CHANNEL_MODE_DUAL_CHANNEL:
                    cfg.channel_mode = SBC_CHANNEL_MODE_DUAL_CHANNEL;
                    break;
                case AVDTP_CHANNEL_MODE_MONO:
                    cfg.channel_mode = SBC_CHANNEL_MODE_MONO;
                    break;
                default:
                    cfg.channel_mode = SBC_CHANNEL_MODE_STEREO;
                    break;
            }

            pl_a2dp_finish_codec_negotiation(local_seid, (const uint8_t *)&cfg, sizeof(cfg));
            break;
        }

        case A2DP_SUBEVENT_SIGNALING_MEDIA_CODEC_OTHER_CONFIGURATION: {
            // Bead pico-link-cz0.5.6 (LDAC L3): the vendor-codec
            // counterpart of SBC_CONFIGURATION above -- forwarded by
            // BTstack's own a2dp.c:754-759, raw bytes only (no
            // BTstack-native decode for vendor codecs). The row picked by
            // local_seid decodes them in its init().
            uint16_t cid = a2dp_subevent_signaling_media_codec_other_configuration_get_a2dp_cid(packet);
            if (cid != s_ctx.a2dp_cid) {
                break;
            }
            uint8_t local_seid = a2dp_subevent_signaling_media_codec_other_configuration_get_local_seid(packet);
            s_ctx.remote_seid = a2dp_subevent_signaling_media_codec_other_configuration_get_remote_seid(packet);

            uint16_t info_len = a2dp_subevent_signaling_media_codec_other_configuration_get_media_codec_information_len(packet);
            const uint8_t *info = a2dp_subevent_signaling_media_codec_other_configuration_get_media_codec_information(packet);
            // The length is the remote's own; the event copy is truncated
            // (30 B), so never let a row read past the packet.
            if (info_len > size - 13) {
                info_len = (uint16_t)(size - 13);
            }
            if (info == NULL || info_len < PL_CODEC_VENDOR_IDENTITY_LEN || info_len > UINT8_MAX) {
                pl_log("a2dp: OTHER_CONFIGURATION bad length (%u bytes)\r\n", (unsigned)info_len);
                pl_a2dp_emit_connect_failed(s_ctx.connect_addr, PL_FAILURE_REASON_NO_A2DP_SINK, cid, s_ctx.session_seq);
                break;
            }
            pl_a2dp_finish_codec_negotiation(local_seid, info, (uint8_t)info_len);
            break;
        }

        case A2DP_SUBEVENT_SIGNALING_CAPABILITIES_DONE:
        case A2DP_SUBEVENT_SIGNALING_DELAY_REPORTING_CAPABILITY:
            // Not acted on (no explicit negotiation -- the original a2dp
            // pipeline design sec 4.1) but harmless to receive; no logging
            // (would flood at signalling time) beyond what BTstack's own
            // ENABLE_LOG_INFO already does.
            break;

        case A2DP_SUBEVENT_SIGNALING_DELAY_REPORT:
            // Bead pico-link-8pp1.1, design sec 1's instrument gap: "AVDTP
            // delay reports are received and ignored". S1 stores the
            // sink's own stated buffer for pl_a2dp_report to print -- still
            // not acted on (sizing anything from it is out of scope here),
            // just no longer silently dropped. Thread context does not
            // reach this handler (it's the same IRQ-context packet handler
            // as every other A2DP_SUBEVENT_* case in this switch), so this
            // is the same single-writer/thread-context-reader discipline as
            // resync_drops etc above.
            s_ctx.last_delay_100us = a2dp_subevent_signaling_delay_report_get_delay_100us(packet);
            s_ctx.have_delay_report = true;
            break;

        case A2DP_SUBEVENT_STREAM_ESTABLISHED: {
            uint8_t status = a2dp_subevent_stream_established_get_status(packet);
            if (status != ERROR_CODE_SUCCESS) {
                pl_log("a2dp: stream establish FAILED status=0x%02x\r\n", status);
                // Bead pico-link-648, measured on hardware: BTstack's
                // a2dp_source layer cascades the SAME underlying failure
                // that just came through
                // A2DP_SUBEVENT_SIGNALING_CONNECTION_ESTABLISHED into this
                // higher-level completion event too, synchronously, same
                // call stack. If we just armed a 0x0b retry for that
                // failure, don't ALSO tell the UI it failed -- that would
                // flash a failure screen for an attempt we're still
                // retrying. reconnect_retry_armed is only true here in
                // that exact window (it's cleared before this handler can
                // run again for a genuinely new attempt). Bead pico-link-cz0.6
                // code review: also require THIS status to match the one
                // that armed the retry -- a genuinely different failure
                // landing in that same ~1.5s window must still be reported,
                // not silently absorbed into the 0x0b suppression.
                if (s_ctx.reconnect_retry_armed && status == s_ctx.reconnect_retry_armed_status) {
                    pl_log("a2dp: suppressing UI failure push -- 0x0b retry already armed for this attempt\r\n");
                    break;
                }
                // The event's own cid, not `s_ctx.a2dp_cid`: BTstack
                // cascades a cancelled pre-OPEN attempt into here after the
                // failure branch above has already zeroed that field.
                pl_a2dp_emit_connect_failed(
                    s_ctx.connect_addr, PL_FAILURE_REASON_REJECTED,
                    a2dp_subevent_stream_established_get_a2dp_cid(packet), s_ctx.session_seq
                );
                break;
            }
            // Bead pico-link-chc3, design C2 (D3): a STREAM_ESTABLISHED
            // success that lands after the user already cancelled this
            // attempt (the S5 race the design's per-stage abort table
            // calls out -- an endpoint mid-open when the cancel's teardown
            // was queued can still complete into OPENED). Discard AND tear
            // the stream down -- this is D3, the single most important
            // rule in the design doc: silently dropping the event while
            // leaving the stream up would leave audio flowing to a
            // headphone the user walked away from. Must run before ANY of
            // the codec/priming/persist state below is touched.
            if (pl_a2dp_cid_is_cancelled(s_ctx.a2dp_cid)) {
                pl_log("a2dp: STREAM_ESTABLISHED after cancel -- late success, tearing down (cid=0x%02x)\r\n", s_ctx.a2dp_cid);
                s_ctx.cancels_late_success++;
                a2dp_source_disconnect(s_ctx.a2dp_cid);
                break;
            }
            s_ctx.local_seid = a2dp_subevent_stream_established_get_local_seid(packet);
            int mtu = a2dp_max_media_payload_size(s_ctx.a2dp_cid, s_ctx.local_seid);
#ifdef PL_ENCODER_ON_CORE1
            // Bead pico-link-nli.4 (G3), G4 review fix: a defensive quiesce
            // BEFORE touching any shared field below, INCLUDING
            // max_media_payload_size itself -- it is read on every
            // pl_a2dp_fill() call (pl_a2dp_usable_payload), so writing it
            // ahead of this quiesce (the original, incorrect ordering)
            // could race a still-RUNNING core1 mid-read of it. By the time
            // a FRESH connection reaches STREAM_ESTABLISHED, any prior
            // session's SIGNALING_CONNECTION_RELEASED handler should
            // already have quiesced and idled core1, so this is normally a
            // same-cycle no-op (s_enc_quiesced already true). Kept
            // unconditional rather than assumed, per pl_a2dp_tx_flush's own
            // doc comment reasoning: every call site that touches these
            // fields must be provably safe, not merely usually safe.
            pl_a2dp_core1_quiesce_and_wait();
#endif
            s_ctx.max_media_payload_size = btstack_min(mtu, (int)PL_A2DP_PAYLOAD_SLOT_BYTES - 1);
            // Bead pico-link-nrm: warn only -- refusing the stream or falling
            // back to another codec is an undecided product call.
            if (!pl_a2dp_self_packet_fits(
                    s_ctx.max_media_payload_size, s_ctx.frame.header_bytes, s_ctx.frame.max_self_packet_bytes
                )) {
                pl_log(
                    "a2dp: WARNING SINK MTU TOO SMALL for %s: packets up to %u bytes, sink takes %d -- "
                    "expect silence and rising pkt_fail\r\n",
                    s_ctx.codec != NULL ? s_ctx.codec->display_name : "?",
                    (unsigned)(s_ctx.frame.header_bytes + s_ctx.frame.max_self_packet_bytes),
                    s_ctx.max_media_payload_size
                );
            }
            // Bead pico-link-85v (D6): flush the tx ring here too -- a
            // stale payload surviving into a new stream is an audible
            // artefact (a burst of the previous track with a stale RTP
            // timestamp). rtp_next resets to 0 (unlike SUSPEND, which
            // preserves it for auto-resume).
            pl_a2dp_tx_flush();
            s_ctx.rtp_next = 0;
            s_ctx.silent_ticks = 0;
            s_ctx.pause_requested = false;

            // Bead pico-link-pbv (C3, round 1): frames_per_packet --
            // computed from what was ACTUALLY negotiated (this
            // connection's real payload size), not a guessed-at fixed
            // number. Round 2 (C2-1/C2-4) reuses this same value for the
            // credit clamp and the priming-cushion derivation below;
            // round 2 also RETIRES the dwell_cap/frames_per_tick_cap half
            // of round 1's computation -- pl_a2dp_fill now bounds dwell
            // with a real TIME check (D4), not a frame-count proxy for
            // one. Round 3 (R3-4): divide by pl_a2dp_usable_payload's
            // corrected capacity, not the raw negotiated size -- see that
            // helper's doc comment for why using the uncorrected size here
            // was a latent off-by-one that R3-1 would have turned active.
            //
            // Bead pico-link-i6zn: for a self-packetising row
            // (encoded_frame_bytes == 0), there is no fixed frame size to
            // divide by -- the old `: 1u` fallback below fired on EVERY
            // LDAC connection, undersizing the priming cushion and the
            // tx-queue-depth check by 2x (HQ) to 6x (MQ), see codec_table.h's
            // self_packetising_frames_per_packet doc comment. Use the
            // codec row's own honest value when it has one; the bare `1u`
            // is now only the doubly-defensive case where a self-
            // packetising row forgot to set it (should never happen --
            // warn loudly, pico-link-r44's lesson, never silently clamp).
            if (s_ctx.frame.encoded_frame_bytes > 0) {
                s_ctx.frames_per_packet = btstack_max(
                    1u,
                    pl_a2dp_usable_payload(
                        s_ctx.max_media_payload_size, s_ctx.frame.header_bytes, s_ctx.frame.max_payload_bytes
                    ) /
                        s_ctx.frame.encoded_frame_bytes
                );
            } else if (s_ctx.frame.self_packetising_frames_per_packet > 0) {
                s_ctx.frames_per_packet = s_ctx.frame.self_packetising_frames_per_packet;
            } else {
                pl_log(
                    "a2dp: WARNING self-packetising codec did not report "
                    "self_packetising_frames_per_packet -- falling back to 1, "
                    "priming cushion will be undersized\r\n"
                );
                s_ctx.frames_per_packet = 1u;
            }

            // Bead pico-link-85v (D2): recompute the live tx-queue-depth
            // requirement from what was ACTUALLY negotiated, and warn
            // loudly (never silently clamp -- pico-link-r44 lesson) if it
            // would exceed the compile-time PL_A2DP_TX_QUEUE_SLOTS.
            // B_tick = ceil(PL_A2DP_MAX_ENCODE_DWELL_US /
            //               (worst_case_encode_us * frames_per_packet)),
            // required = 1 (head) + 2*B_tick (sealed this tick + unsent
            // from last tick).
            if (s_ctx.frame.worst_case_encode_us > 0 && s_ctx.frames_per_packet > 0) {
                uint32_t denom = s_ctx.frame.worst_case_encode_us * s_ctx.frames_per_packet;
                uint32_t b_tick = (PL_A2DP_MAX_ENCODE_DWELL_US + denom - 1) / denom; // ceil
                uint32_t required_slots = 1u + 2u * b_tick;
                // Bead pico-link-nli.3 (G2): the usable ceiling is
                // SLOTS - 1, not SLOTS -- one slot is permanently
                // reserved so pl_a2dp_tx_count()'s masked head-tail
                // derivation can disambiguate empty from full (see
                // pcm_ring.c's byte-ring discipline, applied here to
                // the slot ring). Comparing against the raw SLOTS
                // count would silently pass a queue that is actually
                // one slot too small.
                if (required_slots > PL_A2DP_TX_QUEUE_SLOTS - 1u) {
                    pl_log(
                        "a2dp: WARNING tx queue depth %u required but only %u usable of %u compiled in "
                        "(b_tick=%lu frames_per_packet=%lu worst_case_encode_us=%lu)\r\n",
                        (unsigned)required_slots, (unsigned)(PL_A2DP_TX_QUEUE_SLOTS - 1u),
                        (unsigned)PL_A2DP_TX_QUEUE_SLOTS, (unsigned long)b_tick,
                        (unsigned long)s_ctx.frames_per_packet, (unsigned long)s_ctx.frame.worst_case_encode_us
                    );
                }
            }

            // Bead pico-link-pbv round 2 (C2-4): the priming cushion is
            // DERIVED from the negotiated media packet size -- see
            // pl_pcm_priming_target_bytes (pcm_ring.h). No tick-jitter term:
            // this stream's media timer has not ticked yet, so any measured
            // worst tick here belongs to the previous stream and inflated
            // the target by ~10ms on every reconnect (pico-link-f7np).
            // Codec-rate frames per packet, converted to RING bytes: the
            // cushion is a depth of the ring (bead pico-link-f1rf.3).
            uint32_t one_packet_bytes =
                pl_a2dp_codec_to_ring_frames(s_ctx.frames_per_packet * (uint32_t)s_ctx.frame.pcm_frames_per_encoded_frame) *
                PL_PCM_FRAME_BYTES;
            s_ctx.priming_target_bytes = pl_pcm_priming_target_bytes(one_packet_bytes);

            // Bead pico-link-fhf (orchestrator decision on Ada's design
            // sec 7): unify the three consumers of "the target" onto one
            // runtime setpoint, set from the already-clamped, already-
            // derived priming cushion computed above. Before this, the
            // feedback loop (usb_audio.c) and the resync trim (this file's
            // media-timer handler) both regulated against the bare
            // PL_PCM_TARGET_FILL_BYTES macro while PRIMING landed the ring
            // on this larger derived cushion -- the controller then spent
            // ~15s silently walking the ring back down, destroying the
            // cushion its own derivation just built. Setting the runtime
            // setpoint here makes all three agree on the value PRIMING
            // actually achieved.
            pl_pcm_set_target_fill_bytes(s_ctx.priming_target_bytes);

            // Signalling context, not the media hot path -- pl_log is
            // fine here (see this file's module doc). Startup-only line,
            // not rate-limited: fires once per stream, same as the
            // "stream established"/"codec=" lines already here.
            pl_log(
                "a2dp: frames_per_packet=%lu priming_target_bytes=%lu (one_packet_bytes=%lu)\r\n",
                (unsigned long)s_ctx.frames_per_packet, (unsigned long)s_ctx.priming_target_bytes,
                (unsigned long)one_packet_bytes
            );
            if (one_packet_bytes > s_ctx.priming_target_bytes) {
                pl_log(
                    "a2dp: WARNING priming_target_bytes capped at %lu, below one media packet (%lu)\r\n",
                    (unsigned long)s_ctx.priming_target_bytes, (unsigned long)one_packet_bytes
                );
            }

            // Bead pico-link-pbv (C1): without this, the ~31KB already
            // sitting in the ring from before this connection (or from a
            // reflash-then-reconnect cycle during testing) never drains --
            // once the credit clock makes drain rate exactly equal supply
            // rate by construction, the controller's own +/-500ppm
            // authority (design sec 2.1) is the ONLY thing that can ever
            // reduce fill, and 500ppm of 192 B/ms is ~0.096 B/ms: clearing
            // a 31KB head start would take on the order of 280 SECONDS.
            // pl_pcm_reset() before PRIMING starts is the fix -- see
            // pcm_ring.h's doc comment; consumer-side, safe to call here.
            // Bead pico-link-pbv round 2 (C2-6): count the discard.
            s_ctx.flush_frames += pl_pcm_reset();

            pl_log("a2dp: stream established, max_media_payload_size=%d\r\n", s_ctx.max_media_payload_size);

            // Bead pico-link-cz0.6 follow-up (Andreas's ruling, 2026-09-01):
            // persist the device record HERE, synchronously, before
            // priming proceeds -- not staged in RAM for a quiet window
            // that may never come. This is the fix for the ordering
            // defect the code review's Finding 1 fix left open: this
            // handler runs on the cyw43/BTstack background async_context
            // (same context BTstack's own put_link_key uses), so calling
            // straight into persist.c here is already safe -- see
            // pl_persist_save_device_now's doc comment (persist.h) for the
            // full rationale and its one carve-out (USB audio already
            // live, pico-link-lmf). Must run BEFORE the PRIMING transition
            // below, or pl_a2dp_streaming() would already read true and
            // the write would be no different from the deferred path this
            // ruling exists to bypass.
            // The codec is already negotiated here, and this write happens
            // anyway, so the seen-LDAC bit costs no extra flash write.
            // Bead pico-link-f1rf.6: remember that these headphones advertise LDAC at 96 kHz,
            // from their own capabilities, whatever USB mode or rate this link runs at.
            const bool ldac_negotiated = s_ctx.codec != NULL && s_ctx.codec->codec_id == PL_CODEC_ID_LDAC;
            if (ldac_negotiated) {
                for (size_t i = 0; i < PL_CODEC_COUNT; i++) {
                    if (PL_CODECS[i]->codec_id == PL_CODEC_ID_LDAC && s_ctx.discovered.vendor[i].offered &&
                        pl_ldac_remote_has_96k(s_ctx.discovered.vendor[i].info, s_ctx.discovered.vendor[i].info_len)) {
                        pl_persist_note_ldac_96k(s_ctx.connect_addr);
                        break;
                    }
                }
            }
            pl_persist_save_device_now(s_ctx.connect_addr, ldac_negotiated);

            // Bead pico-link-4vb.2 (bug 2): the link is fully up here --
            // codec configured, AVDTP media channel open -- so this, not
            // A2DP_SUBEVENT_STREAM_STARTED below, is where
            // ConnectSucceeded/LinkState(Connected) belong. STREAM_STARTED
            // requires the HOST to begin streaming audio (it fires from
            // TinyUSB's own alt-setting activation, entirely outside our
            // control), so gating success on it left the wizard stuck on
            // "Negotiating codec" until Andreas pressed play on the host.
            // s_ctx.codec is guaranteed non-NULL here: it's set by
            // pl_a2dp_finish_codec_negotiation during the codec
            // configuration subevent(s), which BTstack always delivers
            // before STREAM_ESTABLISHED. connect_succeeded_pushed guards
            // against a double push both if STREAM_ESTABLISHED itself
            // somehow re-fires for the same stream and if STREAM_STARTED
            // later arrives (see that case below, which no longer pushes
            // at all) -- reset to false only at the next fresh
            // SIGNALING_CONNECTION_ESTABLISHED (a genuinely new attempt).
            if (!s_ctx.connect_succeeded_pushed) {
                s_ctx.connect_succeeded_pushed = true;
                pl_a2dp_emit_link_state_connected(s_ctx.a2dp_cid);
                pl_a2dp_emit_connect_succeeded(s_ctx.connect_addr, pl_a2dp_codec_degraded(), s_ctx.a2dp_cid, s_ctx.session_seq);

                // Bead pico-link-4vb.2 (bug 3): PL_EVENT_TAG_WIZARD_AUTO_DISMISS
                // had no producer anywhere in firmware -- core already
                // handles the event (pops the wizard back to Home on a
                // plain, non-degraded success) but nothing ever sent it.
                // Arm a couple-second one-shot timer here; degraded
                // success also gets this timer armed (harmless -- core's
                // own guard on Event::WizardAutoDismiss ignores it unless
                // the wizard is showing a plain success).
                pl_a2dp_wizard_dismiss_timer_arm();
            }

            // design sec 3.5 case 3: prime before starting -- see this
            // file's PL_A2DP_MEDIA_PRIMING doc comment.
            s_start_pending = false;
            s_ctx.state = PL_A2DP_MEDIA_PRIMING;
            pl_a2dp_media_timer_arm();
            break;
        }

        case A2DP_SUBEVENT_STREAM_STARTED:
            // Bead pico-link-chc3, design C2: the host can begin streaming
            // (TinyUSB's own alt-setting activation, entirely outside our
            // control) in the narrow window between a real STREAM_ESTABLISHED
            // success and a cancel the user presses right after -- the cid
            // this session owns is `cancel_cid` by then even though this
            // event still reports success at the AVDTP layer. Same D3
            // treatment as STREAM_ESTABLISHED above: tear down, touch
            // nothing else. STREAM_STARTED also fires on every resume after
            // an ordinary pause (design rule 4's own note), which is
            // exactly why this must be cid-scoped, not a global flag.
            if (pl_a2dp_cid_is_cancelled(s_ctx.a2dp_cid)) {
                pl_log("a2dp: STREAM_STARTED after cancel -- late success, tearing down (cid=0x%02x)\r\n", s_ctx.a2dp_cid);
                s_ctx.cancels_late_success++;
                a2dp_source_disconnect(s_ctx.a2dp_cid);
                break;
            }
            // Bead pico-link-ufh: PL_WDT_MEDIA is only meaningful while
            // actually streaming -- enabling it re-bases its deadline, so a
            // stream that was idle/priming beforehand is never judged stale
            // against history from before real streaming began.
            pl_wdt_set_enabled(PL_WDT_MEDIA, true);
#ifdef PL_ENCODER_ON_CORE1
            // Bead pico-link-nli.4 (G3): PL_WDT_ENCODER shares PL_WDT_MEDIA's
            // lifecycle -- meaningful only while actually streaming.
            pl_wdt_set_enabled(PL_WDT_ENCODER, true);
#endif
            // Bead pico-link-1015: the ring kept filling through the AVDTP
            // START round trip -- cut that overshoot back to the priming
            // target here, before anything is played. core0 may move the
            // tail only because the stream is not yet draining (core1 is
            // quiesced until arm_running below), hence the state check.
            // Counted in flush_frames, not resync_drops: it is a stream-
            // boundary discard.
            uint32_t start_trim_frames = 0;
            if (s_ctx.state != PL_A2DP_MEDIA_STREAMING) {
                start_trim_frames = pl_pcm_trim_to(s_ctx.priming_target_bytes);
                s_ctx.flush_frames += start_trim_frames;
            }
            s_ctx.state = PL_A2DP_MEDIA_STREAMING;
            s_start_pending = false;
            s_ctx.silent_ticks = 0;
            s_ctx.pause_requested = false;
            // Bead pico-link-pbv (C4): the credit-pacing clock starts
            // fresh exactly at the instant real streaming begins -- any
            // accrual from IDLE/PRIMING ticks (harmless, unconditional --
            // see the media timer handler's doc comment) is discarded
            // here rather than carried forward as a false backlog that
            // would let the very first ticks of streaming burst ahead of
            // real time.
#ifdef PL_ENCODER_ON_CORE1
            // Bead pico-link-nli.4 (G3), design sec 4.2: resets
            // samples_owed/samples_owed_rem_us THEN publishes RUNNING (with
            // a __dmb() between) so core1 never observes RUNNING before the
            // reset has landed -- see pl_a2dp_core1_arm_running's doc
            // comment. Replaces the plain reset below.
            pl_a2dp_core1_arm_running();
#else
            s_ctx.samples_owed = 0;
            s_ctx.samples_owed_rem_us = 0;
#endif
            // Bead pico-link-r44: reset the tick-jitter high-water mark
            // exactly at the instant real streaming begins, same reasoning
            // as the credit-clock reset above -- the report must show this
            // stream's worst tick, not a prior stream's. Diagnostic only:
            // the priming target no longer reads it (pico-link-f7np).
            s_ctx.worst_tick_interval_us = 0;
            // Bead pico-link-85v (D7): high-water marks reset at
            // STREAM_STARTED, same reasoning as worst_tick_interval_us
            // above (pico-link-r44 lesson: a high-water mark that never
            // resets poisons later derivations).
            s_ctx.tx_depth_max = 0;
            s_ctx.dwell_max_us = 0;
            s_ctx.dwell_over_bound = 0;
            // Bead pico-link-7jol.3, design sec 5.2: no carried-over ABR
            // controller state across a stream boundary, ever -- q_ema
            // reseeded cold, dwell timers cleared so the first tick's
            // evaluation can't read a stale settle/dwell window from a
            // previous stream.
            s_ctx.abr_q_ema = 0;
            s_ctx.abr_last_step_us = 0;
            s_ctx.abr_qfull_snapshot = s_ctx.stop_queue_full;
            s_ctx.abr_up_clean_since_us = 0;
            // Bead pico-link-fhf: reset resync_events and last_resync_us
            // at the same instant, same reasoning as the other high-water/
            // clock resets above -- a trim from a PRIOR stream must not
            // gate or be double-counted against this one's test window.
            // resync_drops itself stays a since-boot cumulative counter,
            // same as flush_frames and ovr_frames, so it is NOT reset here
            // -- the conservation check sums it across the whole session.
            s_ctx.resync_events = 0;
            s_ctx.last_resync_us = 0;
            // Bead pico-link-8pp1.1: same "a stall from a PRIOR stream must
            // not poison this one's test window" reasoning, for S1's new
            // high-water marks -- resync_drops's own precedent just above
            // (a cumulative counter is NOT reset; a high-water mark IS).
            // last_delay_100us/have_delay_report are deliberately NOT reset
            // here: the sink reports its buffer at signalling time, which
            // can predate this STREAM_STARTED, and a fresh connection's
            // negotiation happens again before this point regardless.
            s_ctx.max_grant_gap_us = 0;
            s_ctx.stall_episodes = 0;
            s_ctx.stall_gap_over_20ms = 0;
            s_ctx.stall_gap_over_50ms = 0;
            s_ctx.stall_gap_over_100ms = 0;
            s_ctx.fill_ema_peak_bytes = 0;
            s_ctx.max_trim_frames = 0;
            s_last_grant_us = 0;
            s_last_grant_us32 = 0;
            s_soft_over_since_us = 0;
            pl_pcm_overflow_trim_reset(&s_overflow_trim, pl_pcm_overrun_frames());
#ifndef PL_ENCODER_ON_CORE1
            // Bead pico-link-quzf, "Cancel at stream (re)arm": the OFF-
            // build twin of pl_a2dp_core1_arm_running's cancel above --
            // core0 IS the tail owner under OFF, so there is no separate
            // arm function to put this in; it lives right here, next to
            // the other STREAM_STARTED resets. Same reasoning: a request
            // outstanding across SUSPEND/RELEASE must never be applied
            // against this fresh stream's priming cushion.
            s_trim_req_seq = s_trim_ack_seq;
            s_ctx.trim_seen_ack = s_trim_ack_seq;
#endif
            //
            // Bead pico-link-pbv round 2 (C2-5): (re)establish the
            // host-silence baseline exactly at the instant real streaming
            // begins, same reasoning as the credit-clock reset above --
            // any packet-count/timestamp state from before this stream
            // (or from PRIMING) must not be read as "the host just went
            // silent".
            s_ctx.last_packet_count = pl_usb_audio_packet_count();
            s_ctx.last_packet_change_us = time_us_64();
            // Bead pico-link-pbv round 2 (C2-9): seed the feedback loop's
            // EMA to the actual current fill and reset the windowed
            // fill_min -- see pl_drain_servo_reset's doc comment.
            pl_drain_servo_reset();
            pl_log("a2dp: stream started (start_trim_frames=%lu)\r\n", (unsigned long)start_trim_frames);
            // The headset (or a start in flight) went live under an inquiry.
            pl_bt_on_stream_started();
            // Bead pico-link-4vb.2 (bug 2): ConnectSucceeded/LinkState
            // (Connected) moved to A2DP_SUBEVENT_STREAM_ESTABLISHED above
            // -- the link is fully up well before the host actually
            // starts streaming audio, and gating success on THIS event
            // left the wizard stuck on "Negotiating codec" until the host
            // played something. Nothing to push here any more;
            // connect_succeeded_pushed (set at STREAM_ESTABLISHED) is what
            // stops a stray second push if this event fires for the same
            // stream.
            break;

        case A2DP_SUBEVENT_STREAM_SUSPENDED:
            pl_wdt_set_enabled(PL_WDT_MEDIA, false);
#ifdef PL_ENCODER_ON_CORE1
            pl_wdt_set_enabled(PL_WDT_ENCODER, false);
            // Bead pico-link-nli.4 (G3): quiesce core1 BEFORE touching the
            // tx ring/PCM ring below -- see pl_a2dp_core1_quiesce_and_wait's
            // doc comment. Whether this transition lands in PRIMING
            // (auto-resume) or IDLE, core1 must not run again until the
            // next STREAM_STARTED explicitly re-arms it.
            pl_a2dp_core1_quiesce_and_wait();
            s_enc_state = PL_ENC_STATE_IDLE;
#endif
            pl_log("a2dp: stream suspended (auto_resume=%d)\r\n", s_ctx.auto_resume ? 1 : 0);
            // Bead pico-link-9eq2.3.2, design §6.2: captured BEFORE the
            // state/reset writes below overwrite what this transition is
            // dropping FROM. A suspend that catches us mid-stream, with the
            // host genuinely still sending (not our own auto-pause), is a
            // real link loss -- an auto-pause-driven suspend (host_silent)
            // is expected behaviour and must not count.
            if (s_ctx.state == PL_A2DP_MEDIA_STREAMING && !s_ctx.host_silent
                && s_hold_mask == 0 // else it is our own suspend
            ) {
                s_ctx.link_lost_events++;
            }
            // Bead pico-link-85v (D6): flush the tx ring -- rtp_next is
            // deliberately PRESERVED here (not reset) so auto-resume
            // continues one timeline, unlike ESTABLISHED/RELEASED below.
            pl_a2dp_tx_flush();
            s_ctx.silent_ticks = 0;
            s_ctx.pause_requested = false;
            s_start_pending = false;
            // Bead pico-link-pbv round 2 (C2-6): count the discard.
            s_ctx.flush_frames += pl_pcm_reset();
            s_ctx.state = s_ctx.auto_resume ? PL_A2DP_MEDIA_PRIMING : PL_A2DP_MEDIA_IDLE;
            s_ctx.auto_resume = false;
            // Bead pico-link-cz0.6 (M5 persistence), design point 4: "flush
            // on stream stop" -- only a real stop (state is now IDLE, not a
            // PRIMING auto-resume) counts as one. Flag-only, see
            // pl_a2dp_connect's call site above for why.
            if (s_ctx.state == PL_A2DP_MEDIA_IDLE) {
                pl_persist_request_urgent_flush();
            }
            break;

        case A2DP_SUBEVENT_STREAM_RELEASED:
            pl_wdt_set_enabled(PL_WDT_MEDIA, false);
#ifdef PL_ENCODER_ON_CORE1
            pl_wdt_set_enabled(PL_WDT_ENCODER, false);
            // Bead pico-link-nli.4 (G3): quiesce before rtp_next/tx-ring/
            // PCM-ring resets below, same reasoning as STREAM_SUSPENDED
            // above. Defensive against SUSPENDED not having already run
            // (e.g. a direct establish->release edge) -- a no-op if core1
            // is already quiesced.
            pl_a2dp_core1_quiesce_and_wait();
            s_enc_state = PL_ENC_STATE_IDLE;
#endif
            pl_log("a2dp: stream released\r\n");
            // Bead pico-link-9eq2.3.2, design §6.2: same capture-before-
            // mutate as STREAM_SUSPENDED above.
            if (s_ctx.state == PL_A2DP_MEDIA_STREAMING && !s_ctx.host_silent) {
                s_ctx.link_lost_events++;
            }
            s_ctx.state = PL_A2DP_MEDIA_IDLE;
            s_start_pending = false;
            s_ctx.codec = NULL;
            if (s_ctx.timer_armed) {
                btstack_run_loop_remove_timer(&s_ctx.media_timer);
                s_ctx.timer_armed = false;
            }
            // Bead pico-link-85v (D6): flush the tx ring; rtp_next resets
            // (same as ESTABLISHED -- this timeline is over).
            pl_a2dp_tx_flush();
            s_ctx.rtp_next = 0;
            // Bead pico-link-pbv round 2 (C2-6): count the discard.
            s_ctx.flush_frames += pl_pcm_reset();
            // Bead pico-link-cz0.6 (M5 persistence): stream stop, see the
            // STREAM_SUSPENDED case above.
            pl_persist_request_urgent_flush();
            break;

        case A2DP_SUBEVENT_SIGNALING_CONNECTION_RELEASED: {
            uint16_t released_cid = a2dp_subevent_signaling_connection_released_get_a2dp_cid(packet);
            pl_wdt_set_enabled(PL_WDT_MEDIA, false);
#ifdef PL_ENCODER_ON_CORE1
            pl_wdt_set_enabled(PL_WDT_ENCODER, false);
            // Bead pico-link-nli.4 (G3): quiesce before this handler's own
            // tx-ring/rtp_next/PCM-ring resets below, same reasoning as
            // STREAM_SUSPENDED/STREAM_RELEASED above. Defensive against
            // this being the FIRST teardown event to fire for a given
            // session (e.g. the ACL simply dropping before a clean
            // SUSPENDED/RELEASED pair) -- a no-op if already quiesced.
            pl_a2dp_core1_quiesce_and_wait();
            s_enc_state = PL_ENC_STATE_IDLE;
#endif
            pl_log("a2dp: signaling connection released\r\n");
            // Only the LIVE session's release may clear the battery: a stale
            // release for a previous device must not push 0xFF over the new
            // device's state (read before a2dp_cid is cleared below).
            if (released_cid == s_ctx.a2dp_cid) {
                pl_hfp_batt_on_a2dp_released();
            }
            // Bead pico-link-drqr: released mid-setup, no other event will
            // conclude this attempt. Read before session_seq is cleared.
            bool ended_attempt = s_ctx.attempt.phase == PL_A2DP_ATT_IN_FLIGHT &&
                (released_cid == s_ctx.attempt.cid || s_ctx.session_seq == s_ctx.attempt.seq);
            // Bead pico-link-648: belt-and-suspenders -- if a retry was
            // still armed when the signaling connection went away some
            // other way, don't let it fire into whatever comes next.
            pl_a2dp_reconnect_retry_cancel();
            // Bead pico-link-4vb.2 (bug 3): a stale dismiss timer must
            // never fire after the session it belonged to is gone.
            pl_a2dp_wizard_dismiss_timer_cancel();
            // Bead pico-link-4vb.5 (Andreas: "it doesn't seem like the
            // home page detects when I turn off my headphones"):
            // PL_LINK_STATE_IDLE had no producer for a real disconnect --
            // BtModel.link_state stayed Connected forever and Home kept
            // showing a live link to hardware that was switched off. This
            // is the authoritative "the A2DP session is over" point
            // (unlike STREAM_SUSPENDED/STREAM_RELEASED, which also fire on
            // an ordinary pause/auto-resume and must NOT read as a
            // disconnect -- see the STREAM_RELEASED case above, left
            // untouched deliberately). pl_bt_push_link_state_disconnected
            // also clears BtModel::connected_codec on the core side (see
            // App::set_link_state's doc comment) the same way the
            // existing non-Connected handling already does, so no
            // separate codec-clear push is needed here.
            pl_bt_push_link_state_disconnected();
            // Bead pico-link-9eq2.3.2, design §6.2: same capture-before-
            // mutate as STREAM_SUSPENDED/STREAM_RELEASED above -- an ACL
            // dropping out from under a live stream is exactly what this
            // key exists to name.
            if (s_ctx.state == PL_A2DP_MEDIA_STREAMING && !s_ctx.host_silent) {
                s_ctx.link_lost_events++;
            }
            s_ctx.connect_succeeded_pushed = false;
            s_ctx.a2dp_cid = 0;
            s_ctx.session_seq = 0;
            s_ctx.session_established = false;
            s_ctx.codec = NULL;
            s_ctx.state = PL_A2DP_MEDIA_IDLE;
            s_start_pending = false;
            // Bead pico-link-85v (D6): this handler flushed NOTHING before
            // this bead -- not even the PCM ring. Flush both here, same as
            // ESTABLISHED/RELEASED.
            pl_a2dp_tx_flush();
            s_ctx.rtp_next = 0;
            s_ctx.flush_frames += pl_pcm_reset();
            if (s_ctx.timer_armed) {
                btstack_run_loop_remove_timer(&s_ctx.media_timer);
                s_ctx.timer_armed = false;
            }
            // Bead pico-link-cz0.6 (M5 persistence): stream stop, see the
            // STREAM_SUSPENDED case above.
            pl_persist_request_urgent_flush();
            // Bead pico-link-chc3, ADA DESIGN v2 rule 7: only if THIS
            // RELEASED belongs to the cid a cancel is tearing down --
            // cid-scoped, not "any RELEASED clears the pending cancel" (v1's
            // bug: an unrelated session releasing must not complete it).
            if (s_ctx.cancel_cid != 0 && released_cid == s_ctx.cancel_cid) {
                pl_a2dp_cancel_teardown_done(false);
            }
            if (ended_attempt) {
                pl_a2dp_emit_connect_failed(
                    s_ctx.attempt.addr, PL_FAILURE_REASON_REJECTED, released_cid, s_ctx.attempt.seq
                );
            }
            break;
        }

        case A2DP_SUBEVENT_COMMAND_REJECTED:
            if (a2dp_subevent_command_rejected_get_a2dp_cid(packet) == s_ctx.a2dp_cid &&
                a2dp_subevent_command_rejected_get_signal_identifier(packet) == AVDTP_SI_START) {
                s_start_pending = false;
                break;
            }
            if (a2dp_subevent_command_rejected_get_a2dp_cid(packet) != s_ctx.a2dp_cid ||
                a2dp_subevent_command_rejected_get_signal_identifier(packet) != AVDTP_SI_SUSPEND) {
                break;
            }
            pl_log("a2dp: sink rejected SUSPEND\r\n");
            // No STREAM_SUSPENDED will follow, so undo the request here.
            s_ctx.pause_requested = false;
            s_ctx.auto_resume = false;
            s_auto_pause_rejected = true;
            // A voice start or a scan then ends on its hold timeout.
            s_hold_suspend_rejected = s_hold_mask != 0;
            break;

        case A2DP_SUBEVENT_STREAMING_CAN_SEND_MEDIA_PACKET_NOW:
            pl_a2dp_send_media_packet();
            break;

        default:
            break;
    }
}

void pl_a2dp_init(struct PlUi *ui) {
    // Events flow to Rust through bt.c's existing MPSC ring
    // (pl_bt_push_connect_step/_succeeded/_failed/_link_state_connected,
    // see bt.h) -- `ui` isn't touched directly here. Accepted anyway for
    // signature symmetry with pl_bt_init and in case a future stage (S2's
    // CodecChanged, design sec 6.1) needs it.
    (void)ui;

    l2cap_init();

    a2dp_source_init();
    a2dp_source_register_packet_handler(&pl_a2dp_packet_handler);

    // Design finding 1.1 (.planning/design/2026-09-02-device-page-seam.md
    // sec 1.1, bead pico-link-ay0.1): codec_id is a PINNED per-row identity,
    // persisted to flash -- never the array index above, which is the
    // negotiation preference order and is designed to change. This is the
    // cheapest possible guard against the one mistake (a new row shipped
    // with codec_id 0, or reusing an id already claimed by another row)
    // that would otherwise silently repoint every device that pinned the
    // colliding id at the wrong codec, with a valid CRC and no way to
    // detect it. Halts (like this file's other "must never happen" guards,
    // e.g. persist.c's flash-collision check) rather than limping on with a
    // codec table that cannot be trusted.
    for (size_t i = 0; i < PL_CODEC_COUNT; i++) {
        if (PL_CODECS[i]->codec_id == PL_CODEC_ID_AUTOMATIC) {
            pl_log(
                "a2dp: FATAL codec row \"%s\" has codec_id 0 (PL_CODEC_ID_AUTOMATIC is reserved, never a "
                "table row) -- halting\r\n",
                PL_CODECS[i]->display_name
            );
            while (true) {
                tight_loop_contents();
            }
        }
        for (size_t j = i + 1; j < PL_CODEC_COUNT; j++) {
            if (PL_CODECS[j]->codec_id == PL_CODECS[i]->codec_id) {
                pl_log(
                    "a2dp: FATAL duplicate codec_id %u shared by \"%s\" and \"%s\" -- halting\r\n",
                    (unsigned)PL_CODECS[i]->codec_id, PL_CODECS[i]->display_name, PL_CODECS[j]->display_name
                );
                while (true) {
                    tight_loop_contents();
                }
            }
        }
    }

    pl_codec_ldac_advertise_rate();
    for (size_t i = 0; i < PL_CODEC_COUNT; i++) {
        pl_codec_t *row = PL_CODECS[i];
        avdtp_stream_endpoint_t *ep = a2dp_source_create_stream_endpoint(
            AVDTP_AUDIO, row->avdtp_codec_type, row->capabilities, row->capabilities_len, row->configuration,
            row->configuration_len
        );
        if (ep == NULL) {
            pl_log("a2dp: FAILED to create stream endpoint for %s\r\n", row->display_name);
            continue;
        }
        // 48000 to match usb_audio.c's only offered UAC2 rate (M3 scope) --
        // avoids a resample step neither side of this pipeline implements.
        avdtp_set_preferred_sampling_frequency(ep, 48000);
        row->local_seid = avdtp_local_seid(ep);
        avdtp_source_register_delay_reporting_category(row->local_seid);
    }

    avrcp_init();
    avrcp_register_packet_handler(&pl_a2dp_avrcp_packet_handler);
    avrcp_target_init();
    avrcp_target_register_packet_handler(&pl_a2dp_avrcp_target_packet_handler);
    avrcp_controller_init();
    avrcp_controller_register_packet_handler(&pl_a2dp_avrcp_controller_packet_handler);

    sdp_init();

    // Bead pico-link-6cd0.7: HFP AG SLC for battery level (no-op on CYW43).
    pl_hfp_batt_init();

    memset(s_sdp_a2dp_source_buf, 0, sizeof(s_sdp_a2dp_source_buf));
    a2dp_source_create_sdp_record(
        s_sdp_a2dp_source_buf, sdp_create_service_record_handle(), AVDTP_SOURCE_FEATURE_MASK_PLAYER, NULL, NULL
    );
    pl_sdp_register("A2DP source", s_sdp_a2dp_source_buf, sizeof(s_sdp_a2dp_source_buf));

    memset(s_sdp_avrcp_target_buf, 0, sizeof(s_sdp_avrcp_target_buf));
    avrcp_target_create_sdp_record(
        s_sdp_avrcp_target_buf, sdp_create_service_record_handle(), AVRCP_FEATURE_MASK_CATEGORY_PLAYER_OR_RECORDER, NULL,
        NULL
    );
    pl_sdp_register("AVRCP target", s_sdp_avrcp_target_buf, sizeof(s_sdp_avrcp_target_buf));

    memset(s_sdp_avrcp_controller_buf, 0, sizeof(s_sdp_avrcp_controller_buf));
    avrcp_controller_create_sdp_record(
        s_sdp_avrcp_controller_buf, sdp_create_service_record_handle(), AVRCP_FEATURE_MASK_CATEGORY_MONITOR_OR_AMPLIFIER,
        NULL, NULL
    );
    pl_sdp_register("AVRCP controller", s_sdp_avrcp_controller_buf, sizeof(s_sdp_avrcp_controller_buf));

    memset(s_sdp_device_id_buf, 0, sizeof(s_sdp_device_id_buf));
    device_id_create_sdp_record(
        s_sdp_device_id_buf, sdp_create_service_record_handle(), DEVICE_ID_VENDOR_ID_SOURCE_BLUETOOTH,
        BLUETOOTH_COMPANY_ID_BLUEKITCHEN_GMBH, 1, 1
    );
    pl_sdp_register("Device ID", s_sdp_device_id_buf, sizeof(s_sdp_device_id_buf));

    gap_set_local_name("Pico Link 00:00:00:00:00:00");
    // Bead pico-link-oevr: gap_discoverable_control(1) used to live here
    // (copied from a2dp_source_demo.c, never turned off) -- deleted.
    // bt.c's pl_bt_update_scan_mode is now the sole owner of
    // connectable/discoverable scan state; a source has no reason to be
    // inquiry-discoverable (Q3 of the bead's DESIGN comment), and this
    // function runs before pl_bt_init's own explicit scan-mode call
    // anyway, so this line would just be overwritten.
    // Audio/Video, Rendering -- matches a2dp_source_demo.c's own
    // gap_set_class_of_device(0x200408) exactly (design sec 9/bead spec).
    gap_set_class_of_device(0x200408);

    pl_log("a2dp: init OK, %u codec row(s) registered\r\n", (unsigned)PL_CODEC_COUNT);
}

bool pl_a2dp_streaming(void) {
    return s_ctx.state != PL_A2DP_MEDIA_IDLE;
}

// Bead pico-link-9eq2.3.2, design §7.2/§5.6.1: unlike pl_a2dp_streaming()
// above (true for PRIMING too), fault.c needs the EXACT
// PL_A2DP_MEDIA_STREAMING condition its gating trap specifies -- faults
// measured during PRIMING (still filling the cushion, no real drain rate
// yet) would be meaningless, same reasoning as the trim/ABR gates already
// in this file.
bool pl_a2dp_media_streaming(void) {
    return s_ctx.state == PL_A2DP_MEDIA_STREAMING;
}

// Bead pico-link-9eq2.3.2, design §5.6.2: exposes the media-timer
// handler's own host_silent latch (s_ctx.host_silent's doc comment above)
// to fault.c's thread-context evaluator.
bool pl_a2dp_host_silent(void) {
    return s_ctx.host_silent;
}

// --- Bead pico-link-9eq2.3.2, design §7.2: plain getters over existing
// s_ctx counters, added for fault.c. Same pattern as every getter in this
// file -- a single aligned-word read, thread-context safe, no locking. ---

uint32_t pl_a2dp_underrun_events(void) {
    return s_ctx.underrun_events;
}

// Bead pico-link-rzqd: exposes starved_us for pl_a2dp_report. See that
// field's doc comment on pl_a2dp_ctx_t.
uint32_t pl_a2dp_starved_us(void) {
    return s_ctx.starved_us;
}

uint32_t pl_a2dp_resync_events(void) {
    return s_ctx.resync_events;
}

uint32_t pl_a2dp_resync_drops(void) {
    return s_ctx.resync_drops;
}

uint32_t pl_a2dp_stop_queue_full(void) {
    return s_ctx.stop_queue_full;
}

uint32_t pl_a2dp_dwell_max_us(void) {
    return s_ctx.dwell_max_us;
}

uint32_t pl_a2dp_link_lost_events(void) {
    return s_ctx.link_lost_events;
}

uint32_t pl_a2dp_stop_dwell(void) {
    return s_ctx.stop_dwell;
}

uint32_t pl_a2dp_credit_clamp_events(void) {
    return s_ctx.credit_clamp_events;
}

// Bead pico-link-7jol.5. See a2dp.h's doc comment.
bool pl_a2dp_is_connected_ldac(const uint8_t addr[6]) {
    return s_ctx.state != PL_A2DP_MEDIA_IDLE && s_ctx.codec == &pl_codec_ldac && memcmp(s_ctx.connect_addr, addr, 6) == 0;
}

// Bead pico-link-7jol.5. See a2dp.h's doc comment on pl_a2dp_poll_ldac_
// bitrate for the push-only-on-change discipline this mirrors from
// pl_a2dp_poll_levels.
bool pl_a2dp_media_hold(uint8_t holder, bool hold) {
    uint8_t mask = hold ? (uint8_t)(s_hold_mask | holder) : (uint8_t)(s_hold_mask & ~holder);
    if (mask != 0 && s_hold_mask == 0) {
        s_hold_resume = s_ctx.state != PL_A2DP_MEDIA_IDLE;
    }
    if (mask == 0 && s_hold_mask != 0) {
        // The timer is only armed while the stream is still established.
        if (s_hold_resume && s_ctx.state == PL_A2DP_MEDIA_IDLE && s_ctx.timer_armed) {
            s_ctx.state = PL_A2DP_MEDIA_PRIMING;
        }
        if (s_ctx.state == PL_A2DP_MEDIA_PRIMING) {
            s_ctx.flush_frames += pl_pcm_reset(); // drop what piled up while held
        }
    }
    s_hold_mask = mask;
    if (mask == 0) {
        s_hold_suspend_rejected = false;
    }
    if (!hold) {
        return true;
    }
    if (s_ctx.state != PL_A2DP_MEDIA_STREAMING) {
        return !(s_ctx.state == PL_A2DP_MEDIA_PRIMING && s_start_pending);
    }
    if (!s_ctx.pause_requested && !s_hold_suspend_rejected) {
        uint8_t status = a2dp_source_pause_stream(s_ctx.a2dp_cid, s_ctx.local_seid);
        if (status == ERROR_CODE_SUCCESS) {
            s_ctx.pause_requested = true;
            s_ctx.auto_resume = true; // SUSPENDED goes back to PRIMING
        }
    }
    return false;
}

void pl_a2dp_poll_ldac_bitrate(struct PlUi *ui) {
    static uint32_t s_last_pushed_kbps;
    static bool s_last_pushed_valid;

    if (s_ctx.codec != &pl_codec_ldac) {
        // Not the live codec (disconnected, or fell back to SBC) -- reset
        // the dedupe state so THIS codec's first reading on a later LDAC
        // session is never suppressed as "unchanged" against a stale
        // value from a previous one.
        s_last_pushed_valid = false;
        return;
    }
    uint32_t kbps = pl_codec_ldac_current_kbps();
    if (s_last_pushed_valid && kbps == s_last_pushed_kbps) {
        return;
    }
    s_last_pushed_kbps = kbps;
    s_last_pushed_valid = true;
    struct PlEvent event = {
        .version = PL_EVENT_ABI_VERSION,
        .tag = PL_EVENT_TAG_LDAC_BITRATE_CHANGED,
        .payload = {.ldac_bitrate_changed = {.kbps = kbps}},
    };
    pl_ui_push_event(ui, event);
}

// See a2dp.h. Same push-only-on-change shape as pl_a2dp_poll_ldac_bitrate.
void pl_a2dp_poll_stream_status(struct PlUi *ui) {
    static uint32_t s_last_rate;
    static uint8_t s_last_usb, s_last_a2dp;
    static bool s_pushed;

    uint8_t usb = pl_usb_audio_streaming() ? 1u : 0u;
    uint32_t rate = pl_usb_audio_sample_rate();
    // Exactly STREAMING: PRIMING also covers an auto-paused stream waiting
    // for the host, which sends nothing.
    uint8_t a2dp = pl_a2dp_media_streaming() ? 1u : 0u;
    if (s_pushed && usb == s_last_usb && rate == s_last_rate && a2dp == s_last_a2dp) {
        return;
    }
    s_pushed = true;
    s_last_usb = usb;
    s_last_rate = rate;
    s_last_a2dp = a2dp;
    struct PlEvent event = {
        .version = PL_EVENT_ABI_VERSION,
        .tag = PL_EVENT_TAG_STREAM_STATUS_CHANGED,
        .payload = {.stream_status = {
            .usb_sample_rate_hz = rate,
            .usb_bits_per_sample = CFG_TUD_AUDIO_FUNC_1_RESOLUTION_RX,
            .usb_streaming = usb,
            .a2dp_streaming = a2dp,
        }},
    };
    pl_ui_push_event(ui, event);
}

void pl_a2dp_connect(const uint8_t *addr, uint16_t seq) {
    // Bead pico-link-648: a fresh top-level connect attempt gets its own
    // retry window, and supersedes any retry still armed from a previous
    // attempt (e.g. the user backed out and reconnected inside it).
    pl_a2dp_reconnect_retry_cancel();
    s_ctx.reconnect_window_open = false;
    // Bead pico-link-chc3 (C1), ADA DESIGN v2 rule 1: a fresh attempt is
    // IN_FLIGHT by construction -- this is what un-suppresses every
    // pl_a2dp_emit_* wrapper above for it (cid still 0 until
    // pl_a2dp_establish_stream_now's out-param writes it). attempt_epoch is
    // instrumentation only (see the field's doc comment on pl_a2dp_ctx_t);
    // nothing branches on its value.
    s_ctx.attempt.phase = PL_A2DP_ATT_IN_FLIGHT;
    memcpy(s_ctx.attempt.addr, addr, 6);
    s_ctx.attempt.seq = seq;
    s_ctx.attempt.cid = 0;
    s_ctx.attempt_epoch++;
    pl_a2dp_establish_stream_now(addr);
}

// Bead pico-link-chc3, design C3, ADA DESIGN v2 rule 6: abort -- see
// a2dp.h's doc comment for the full contract. Bookkeeping only (D4): no
// BTstack call here except arming the deferred teardown for
// pl_a2dp_service_cancel to act on next heartbeat. The target is identified
// by `seq`, not address. `seq == 0` means core had no attempt to cancel
// (should not happen -- core never emits CancelConnect without one -- but a
// defensive no-op, not a crash). `PL_SEQ_ANY` (bt.c's debug bypass, and
// pl_a2dp_prepare_switch's preemption) matches whatever is IN_FLIGHT; it
// never matches `session_seq` (H4's note in the design doc) -- a
// concluded/live session can only be cancelled by its own real seq.
bool pl_a2dp_cancel_connect(uint16_t seq) {
    if (seq == 0) {
        pl_log("a2dp: cancel_connect with seq=0, ignoring\r\n");
        return false;
    }
    if (s_ctx.attempt.phase == PL_A2DP_ATT_IN_FLIGHT && (seq == PL_SEQ_ANY || seq == s_ctx.attempt.seq)) {
        // Match 1: the normal case -- a real attempt is out, arm its
        // teardown scoped to the cid it owns.
        pl_log(
            "a2dp: cancel_connect -- attempt_epoch=%lu cid=0x%04x seq=%u\r\n", (unsigned long)s_ctx.attempt_epoch,
            s_ctx.attempt.cid, (unsigned)s_ctx.attempt.seq
        );
        s_ctx.cancel_cid = s_ctx.attempt.cid;
        s_ctx.attempt.phase = PL_A2DP_ATT_NONE;
        s_ctx.cancels_requested++;
        if (s_ctx.cancel_cid != 0) {
            s_ctx.cancel_disconnect_pending = true;
            pl_a2dp_cancel_teardown_timer_arm();
        }
        pl_a2dp_reconnect_retry_cancel();
        pl_a2dp_wizard_dismiss_timer_cancel();
        return true;
    }
    if (s_ctx.a2dp_cid != 0 && s_ctx.session_seq != 0 && seq == s_ctx.session_seq) {
        // Match 2: the S5 late-success race core hasn't seen yet -- a
        // session already reached ESTABLISHED (owned by `seq`) before this
        // cancel arrived. PL_SEQ_ANY deliberately does NOT match here (see
        // this function's own doc comment) -- only the session's own real
        // seq can cancel an already-live session.
        pl_log(
            "a2dp: cancel_connect -- cancelling live session seq=%u cid=0x%04x\r\n", (unsigned)s_ctx.session_seq,
            s_ctx.a2dp_cid
        );
        s_ctx.cancel_cid = s_ctx.a2dp_cid;
        s_ctx.cancels_requested++;
        s_ctx.cancel_disconnect_pending = true;
        pl_a2dp_cancel_teardown_timer_arm();
        return true;
    }
    // Neither matched: stale/duplicate -- nothing live matches this seq.
    s_ctx.cancels_stale++;
    pl_log("a2dp: cancel_connect stale/no-op, seq=%u\r\n", (unsigned)seq);
    return false;
}

// Bead pico-link-chc3, design C4: services a cancel armed by
// pl_a2dp_cancel_connect above. See a2dp.h's doc comment for context/
// latency. A same-tick no-op when nothing is pending.
void pl_a2dp_service_cancel(void) {
    if (!s_ctx.cancel_disconnect_pending) {
        return;
    }
    if (s_ctx.a2dp_cid == 0) {
        // The session already tore itself down some other way (e.g. the
        // sink hung up first, or its own establish failed) between the
        // cancel and this tick -- nothing left to disconnect. Whatever
        // event actually tore it down (RELEASED, or the ESTABLISHED-failure
        // branch) already ran pl_a2dp_cancel_teardown_done itself; this is
        // just a direct no-op close of the flag/timer for the case neither
        // of those fired either (e.g. a2dp_cid was already 0 for some other
        // reason entirely).
        s_ctx.cancel_disconnect_pending = false;
        pl_a2dp_cancel_teardown_timer_cancel();
        return;
    }
    pl_log("a2dp: servicing pending cancel, disconnecting cid=0x%04x\r\n", s_ctx.cancel_cid);
    uint8_t status = a2dp_source_disconnect(s_ctx.cancel_cid);
    s_ctx.cancel_disconnect_pending = false;
    if (status != ERROR_CODE_SUCCESS) {
        // ADA DESIGN v2 rule 7: a2dp_source_disconnect itself reported the
        // connection already gone (e.g. ERROR_CODE_UNKNOWN_CONNECTION_
        // IDENTIFIER) -- no RELEASED is coming for this cid, so this IS the
        // completion signal, same as the pre-OPEN ESTABLISHED-failure case.
        pl_log("a2dp: cancel disconnect reported status=0x%02x -- already gone, completing teardown now\r\n", status);
        pl_a2dp_cancel_teardown_done(true);
    }
}

void pl_a2dp_disconnect(void) {
    // Bead pico-link-648: a user-initiated disconnect must not let a
    // pending 0x0b retry fire later and reopen a session the user just
    // closed.
    if (s_ctx.reconnect_retry_armed && s_ctx.attempt.phase == PL_A2DP_ATT_IN_FLIGHT) {
        // Waiting to retry: no BTstack event is coming to conclude it.
        pl_a2dp_emit_connect_failed(s_ctx.pending_addr, PL_FAILURE_REASON_RADIO_ERROR, s_ctx.attempt.cid,
                                    s_ctx.attempt.seq);
    }
    pl_a2dp_reconnect_retry_cancel();
    if (s_ctx.a2dp_cid == 0) {
        pl_log("a2dp: disconnect requested, no active a2dp_cid, no-op\r\n");
        return;
    }
    uint8_t status = a2dp_source_disconnect(s_ctx.a2dp_cid);
    pl_log("a2dp: disconnect requested, a2dp_cid=0x%04x status=0x%02x\r\n", s_ctx.a2dp_cid, status);
}

#ifdef PL_DEBUG_REMOTE
#ifndef PL_ENCODER_ON_CORE1
// Bead pico-link-fhf, test A. Thread-context write (debug_remote.c's
// poll, superloop) to the single aligned word the media-timer IRQ
// decrements -- see s_debug_skip_media_ticks's doc comment above. A
// second call before the first one-shot has drained simply overwrites
// the remaining count rather than adding to it, same "last write wins"
// semantics as every other thread-to-IRQ debug knob in this file.
void pl_a2dp_debug_skip_media_ticks(uint32_t ticks) {
    s_debug_skip_media_ticks = ticks;
}
#else
// Bead pico-link-quzf, "Debug injection under ON". Under OFF, SKIPTICKS
// gates pl_a2dp_fill() directly (above) -- but under ON, pl_a2dp_fill()
// runs on core1 and this write happens on core0's thread context, so this
// is the two-word seq handoff core1's loop (pl_a2dp_core1_entry) consumes
// instead: write the duration in microseconds THEN bump the seq (dmb
// between so a reader that observes the new seq also observes the new
// duration), same publish-after-write discipline as the resync trim's
// s_trim_req_seq. Without this, SKIPTICKS was a no-op under ON (the
// original bug this bead exists to fix -- see the design doc's "Debug
// injection under ON" section): a test that cannot fail is not a test.
void pl_a2dp_debug_skip_media_ticks(uint32_t ticks) {
    s_dbg_core1_skip_us = ticks * PL_A2DP_AUDIO_TIMEOUT_MS * 1000u;
    __dmb();
    s_dbg_core1_skip_seq++;
}
#endif
#endif

// Bead pico-link-pvsy. Last wedge-poll sample, for the report line.
static pl_bt_wedge_state_t s_wedge;
static volatile bool s_wedge_acl, s_wedge_buf_reserved, s_wedge_can_send;
static volatile uint32_t s_wedge_blocked_ms;
static volatile uint32_t s_wedge_rx_at_start;

void pl_a2dp_wedge_poll(uint64_t now_us) {
    bool buf_reserved;
    bool acl_can_send;
    pl_bt_wedge_input_t in = {
        .streaming = s_ctx.state == PL_A2DP_MEDIA_STREAMING,
        .inquiring = pl_bt_inquiry_active(),
        .tx_queued = pl_a2dp_tx_count(),
        .acl_present = pl_bt_acl_probe(&buf_reserved, &acl_can_send),
        .grants = s_ctx.grants,
        .supervision_slots = pl_bt_supervision_slots(),
    };
    in.buf_reserved = buf_reserved;
    in.acl_can_send = acl_can_send;
    bool wedged = pl_bt_wedge_step(&s_wedge, now_us, &in);
    s_wedge_acl = in.acl_present;
    s_wedge_buf_reserved = buf_reserved;
    s_wedge_can_send = acl_can_send;
    s_wedge_blocked_ms = pl_bt_wedge_blocked_ms(&s_wedge);
    if (s_wedge.since_us == now_us) {
        s_wedge_rx_at_start = pl_bt_rx_events();
    }
    if (!wedged) {
        return;
    }
    char msg[160];
    int n = snprintf(
        msg, sizeof(msg), "buf_reserved=%d acl_can_send=%d send_req=%d tx=%lu grants=%lu rx_while_blocked=%lu sup_ms=%lu",
        (int)buf_reserved, (int)acl_can_send, (int)s_ctx.send_requested, (unsigned long)in.tx_queued,
        (unsigned long)in.grants, (unsigned long)(pl_bt_rx_events() - s_wedge_rx_at_start),
        (unsigned long)pl_bt_supervision_ms(in.supervision_slots)
    );
    if (n < 0) {
        n = 0;
    } else if ((size_t)n >= sizeof(msg)) {
        n = (int)sizeof(msg) - 1;
    }
    pl_panic_record_bt_wedge(s_wedge_blocked_ms, msg, (uintptr_t)n);
}

void pl_a2dp_report(uint32_t report_dt_us, uint32_t fault_fill_min_bytes) {
    // Bead pico-link-pbv round 2 (C2-11): every rate the reader computes
    // from two report lines (enc_frames/s, tick rate, etc) MUST divide by
    // the real interval since the last report, not an assumed 1s -- round
    // 1's "354/s" and "375 +/- 2" were compared across an interval nobody
    // had actually measured.
    //
    // Bead pico-link-okx (D11): report_dt_us is now a PARAMETER, computed
    // ONCE in main.c's superloop and shared with pl_usb_pump_report --
    // this function used to run its own independent ~1s rate-limit clock,
    // so every sof_isr/s-vs-packets/s-vs-enc_frames_total/s comparison this
    // bead's discriminator needs divided two different unsynchronized
    // ~1.02s windows. NOT cosmetic -- worth ~1 percent by construction. 0
    // on the very first call (no prior sample to diff against).
    const char *codec_name = s_ctx.codec != NULL ? s_ctx.codec->display_name : "none";
    // Bead pico-link-fhf: fill's denominator is the RUNTIME setpoint
    // (pl_pcm_target_fill_bytes), not the PL_PCM_TARGET_FILL_BYTES macro --
    // STREAM_ESTABLISHED sets the runtime value from the priming cushion
    // (typically higher than the macro for SBC), and this diagnostic ratio
    // must read against whatever the pipeline is actually regulating to,
    // same reasoning as the trim block and usb_audio.c's feedback loop.
    pl_log(
        "a2dp: codec=%s bitrate=%lu fill=%lu/%lu ovr_frames=%lu und=%lu report_dt_us=%lu\r\n", codec_name,
        (unsigned long)s_ctx.frame.nominal_bitrate_bps, (unsigned long)pl_pcm_fill_bytes(),
        (unsigned long)pl_pcm_target_fill_bytes(), (unsigned long)pl_pcm_overrun_frames(),
        (unsigned long)s_ctx.underrun_events, (unsigned long)report_dt_us
    );
    pl_log(
        "a2dp: enc_max_us=%lu pkt_sent=%lu pkt_fail=%lu misaligned=%lu\r\n", (unsigned long)s_ctx.enc_max_us,
        (unsigned long)s_ctx.pkt_sent, (unsigned long)s_ctx.pkt_fail, (unsigned long)pl_pcm_misaligned()
    );
    // Bead pico-link-chc3 (C6), ADA DESIGN v2 point 8: falsifiable
    // cancel-connect counters -- cumulative, never reset. cancels_late_success
    // == 0 proves nothing about whether the design's S5 race exists unless
    // cancels_requested is also nonzero (see a2dp.h's doc comment on
    // pl_a2dp_cancel_connect). cancel_teardown_timeouts (review fix-first) is
    // the same discipline for the bounded RELEASED/ESTABLISHED-failure-
    // never-arrived fallback -- it should stay 0 on healthy hardware (the
    // F3 fix, cancel_done_prefail, is what should be nonzero instead for a
    // pre-OPEN cancel). cancel_done_released/cancel_done_prefail/
    // cancels_stale/remote_sessions are v2's own new falsifiers: a nonzero
    // remote_sessions with the link showing Connected is what proves F1
    // (incoming connections) is fixed; cancels_stale staying low relative to
    // cancels_requested is what proves F2 (attempt never concluded) is fixed.
    pl_log(
        "a2dp: cancels_requested=%lu cancels_late_success=%lu events_suppressed=%lu attempt_epoch=%lu "
        "cancel_teardown_timeouts=%lu\r\n",
        (unsigned long)s_ctx.cancels_requested, (unsigned long)s_ctx.cancels_late_success,
        (unsigned long)s_ctx.events_suppressed, (unsigned long)s_ctx.attempt_epoch,
        (unsigned long)s_ctx.cancel_teardown_timeouts
    );
    pl_log(
        "a2dp: cancel_done_released=%lu cancel_done_prefail=%lu cancels_stale=%lu remote_sessions=%lu\r\n",
        (unsigned long)s_ctx.cancel_done_released, (unsigned long)s_ctx.cancel_done_prefail,
        (unsigned long)s_ctx.cancels_stale, (unsigned long)s_ctx.remote_sessions
    );
    // Bead pico-link-nli.9 (P1): enc_mean_us/enc_win_max_us are WINDOWED --
    // snapshot and reset here, same read-resets-the-window discipline as
    // usb_audio.c's fill_min (see that function's doc comment). Snapshot
    // count/sum together before resetting either, so a producer write
    // between the two reads can only widen this window's mean slightly,
    // never divide by a count that doesn't match the sum it's paired with
    // in the log line (both are read once, into locals, before any reset).
    {
        uint32_t enc_count_now = s_ctx.enc_count;
        uint32_t enc_sum_now = s_ctx.enc_sum_us;
        uint32_t enc_win_max_now = s_ctx.enc_win_max_us;
        s_ctx.enc_count = 0;
        s_ctx.enc_sum_us = 0;
        s_ctx.enc_win_max_us = 0;
        uint32_t enc_mean_us = enc_count_now > 0 ? enc_sum_now / enc_count_now : 0;
        pl_log(
            "a2dp: enc_mean_us=%lu enc_win_max_us=%lu enc_count=%lu\r\n", (unsigned long)enc_mean_us,
            (unsigned long)enc_win_max_now, (unsigned long)enc_count_now
        );
    }
    // Bead pico-link-ryw.1, design sec 1.3: "Add windowed dsp_mean_us,
    // dsp_win_max_us and dsp_clip to pl_a2dp_report." Same
    // read-resets-the-window discipline as the enc_* block above --
    // pl_dsp_report_window() owns the snapshot-then-reset itself (dsp.c).
    {
        uint32_t dsp_mean_us = 0;
        uint32_t dsp_win_max_us = 0;
        uint32_t dsp_clip = 0;
        pl_dsp_report_window(&dsp_mean_us, &dsp_win_max_us, &dsp_clip);
        pl_log(
            "a2dp: dsp_mean_us=%lu dsp_win_max_us=%lu dsp_clip=%lu\r\n", (unsigned long)dsp_mean_us,
            (unsigned long)dsp_win_max_us, (unsigned long)dsp_clip
        );
    }
#if defined(PL_HIRES_USB) && PL_HIRES_USB
    // Bead pico-link-f1rf.5: decimator cost window, only while decimating.
    if (s_decim_count != 0) {
        uint32_t n = s_decim_count;
        uint32_t mean = s_decim_sum_us / n;
        uint32_t mx = s_decim_win_max_us;
        s_decim_sum_us = 0;
        s_decim_count = 0;
        s_decim_win_max_us = 0;
        pl_log(
            "a2dp: decim96_mean_us=%lu decim96_win_max_us=%lu calls=%lu\r\n", (unsigned long)mean, (unsigned long)mx,
            (unsigned long)n
        );
    }
#endif
#if defined(PL_HIRES_USB) && PL_HIRES_USB
    // Bead pico-link-f1rf.16.2: interpolator cost window (48 kHz host into a 96 kHz codec).
    if (s_interp_count != 0) {
        uint32_t n = s_interp_count;
        uint32_t mean = s_interp_sum_us / n;
        uint32_t mx = s_interp_win_max_us;
        s_interp_sum_us = 0;
        s_interp_count = 0;
        s_interp_win_max_us = 0;
        pl_log(
            "a2dp: interp48_mean_us=%lu interp48_win_max_us=%lu calls=%lu (declared worst %u)\r\n", (unsigned long)mean,
            (unsigned long)mx, (unsigned long)n, (unsigned)PL_INTERP48_WORST_CASE_US
        );
    }
#endif
    // Cumulative, never reset -- compute deltas between two consecutive
    // report lines (report_dt_us apart) to get real tick rate (tick_count
    // delta) and enc_frames RATE (enc_frames_total delta, the pbv
    // acceptance criterion: must read 375 +/- 2 per second in steady
    // state). worst_tick_interval_us is the worst single interval seen
    // since streaming started (never reset, so a spike stays visible even
    // if the average recovers) -- also falsifier #1 (pico-link-pbv): must
    // stay below 2000us for the 0xC0 USB worker's own report
    // (pl_usb_pump_report), a DIFFERENT counter than this one; if IT rises
    // above 2000us after this fix ships, the priority-preemption model
    // this fix relies on (usb_pump.c:20-22, worker at 0xC0 preempts this
    // file's 0xFF encode loop) is wrong and the change should be reverted.
    pl_log(
        "a2dp: tick_count=%lu worst_tick_interval_us=%lu enc_frames_total=%lu\r\n", (unsigned long)s_ctx.tick_count,
        (unsigned long)s_ctx.worst_tick_interval_us, (unsigned long)s_ctx.enc_frames_total
    );
    // Bead pico-link-pbv round 2 instrumentation. fill_ema/fill_min come
    // from usb_audio.c's feedback task (its own ~1ms sampling of
    // pl_pcm_fill_bytes(), far finer-grained than this file's ~11ms tick)
    // -- see design sec 2.1 for why the EMA, not raw fill, is the correct
    // thing to evaluate the pass criterion against; fill_min is now a
    // WINDOWED minimum, reset by this very read (C2-9). Round 3 (R3-2):
    // credit_clamped_samples/credit_clamp_events replace round 2's
    // floor-divided credit_clamped -- the real "am I behind real time"
    // observable, now exact (feeds the A3-3 conservation identity
    // directly, no truncation). flush_frames (C2-6) and resync_drops
    // together with enc_frames_total/ovr_frames feed the conservation
    // check. See Ada's design-round-3 bead comment for the full
    // acceptance criteria (A3-1..A3-8) and falsifiers (F3-1..F3-5).
    // resync_events (pico-link-fhf) is the discrete-trim COUNT alongside
    // resync_drops's frame count -- the injection test's pass criterion
    // needs both: exactly one event distinguishes a correct single cut
    // from a double-cut bug that resync_drops alone can't reveal.
    //
    // Bead pico-link-9eq2.3.2, design §5.6.5: fill_min used to be read
    // here directly via pl_usb_audio_fill_min() -- but that accessor is
    // DESTRUCTIVE ON READ (it resets the windowed minimum), and fault.c's
    // evaluator now also needs it every window. Two readers would steal
    // each other's windows and both produce garbage (the exact "two
    // readers on one channel" failure class this project already paid for
    // once on the CDC tty). fault.c is now the SOLE caller; main.c passes
    // its cached value in here as `fault_fill_min_bytes` instead.
    pl_log(
        "a2dp: frames_per_packet=%lu credit_clamped_samples=%lu credit_clamp_events=%lu flush_frames=%lu "
        "resync_drops=%lu resync_events=%lu fill_ema=%ld fill_min=%lu\r\n",
        (unsigned long)s_ctx.frames_per_packet, (unsigned long)s_ctx.credit_clamped_samples,
        (unsigned long)s_ctx.credit_clamp_events, (unsigned long)s_ctx.flush_frames, (unsigned long)s_ctx.resync_drops,
        (unsigned long)s_ctx.resync_events, (long)pl_drain_servo_fill_ema(), (unsigned long)fault_fill_min_bytes
    );
    // Bead pico-link-ycm2.7.1, design sec 6's acceptance criteria: servo_ppm
    // is the live correction pl_a2dp_accrue_credit is currently applying
    // (sign convention: positive = draining faster, ring running high);
    // servo_learned_ppm is the carried steady-state snapshot (design sec
    // 2b's "Required details").
    //
    // Bead pico-link-ycm2.7.1.1: host_ppm is the INDEPENDENT measurement --
    // host SOF rate against this board's own timer, touching neither
    // pcm_ring nor the servo (see host_clock_ref.h's module doc for the
    // full reasoning). It reads PL_HOST_CLOCK_PPM_NOT_READY
    // (INT32_MIN, prints as a conspicuously implausible large negative
    // number) until the first ~10s window completes. Same sign
    // convention as servo_ppm/servo_learned_ppm by construction -- a
    // healthy servo's servo_learned_ppm should converge to approximately
    // +host_ppm (design sec 6's +/-20ppm agreement bar), NOT -host_ppm;
    // see host_clock_ref.h for why the signs line up directly instead of
    // needing a flip.
    pl_log(
        "a2dp: servo_ppm=%ld servo_learned_ppm=%ld host_ppm=%ld\r\n",
        (long)pl_drain_servo_ppm(), (long)pl_drain_servo_learned_ppm(), (long)pl_host_clock_ref_ppm()
    );
    // Bead pico-link-7jol.3, design sec 7: the LDAC ABR controller's
    // observability line. quality_requested and quality_applied are
    // reported as DISTINCT values (bead trap #4) -- a stuck walk shows up
    // as a persistent divergence between them, never silently.
    // abr_bitrate_bps is the APPLIED rate (ldacBT_get_bitrate's ground
    // truth, via s_ctx.frame.nominal_bitrate_bps's own doc comment on
    // "ask the library"), NOT re-derived from the rung counter -- reads 0
    // for a non-LDAC/non-Adaptive stream, which is a legitimate reading,
    // not a fault.
    // Bead pico-link-ge8s: live_kbps added (pl_codec_ldac_current_kbps,
    // reads 0 for a non-LDAC stream) -- the detective's trap on this same
    // bead is that the OTHER bitrate field further down this function
    // (s_ctx.frame.nominal_bitrate_bps) is the static negotiated value,
    // not live; this field is the one to read when measuring ABR/pinned
    // rungs by ear against the console.
    // Bead pico-link-d42g (design sec 4): abr_floor_rung is the configured
    // cap (pl_codec_ldac_floor_rung, default 4/330kbps); abr_floor_hits is
    // this bead's own trigger observable -- "sitting at the floor and
    // still congested" -- distinct from abr_rail_hits (the PHYSICAL ladder
    // rail, rung 8, which the floor now sits in front of for every value
    // below 198kbps).
    pl_log(
        "a2dp: abr_adaptive=%d quality_requested=%ld quality_applied=%ld abr_steps_down=%lu abr_steps_up=%lu "
        "abr_rail_hits=%lu abr_apply_fail=%lu abr_q_ema=%ld.%02ld live_kbps=%lu abr_floor_rung=%ld "
        "abr_floor_hits=%lu\r\n",
        (int)pl_codec_ldac_is_adaptive(), (long)pl_codec_ldac_requested_rung(), (long)pl_codec_ldac_applied_rung(),
        (unsigned long)pl_codec_ldac_abr_steps_down(), (unsigned long)pl_codec_ldac_abr_steps_up(),
        (unsigned long)pl_codec_ldac_abr_rail_hits(), (unsigned long)pl_codec_ldac_abr_apply_fail(),
        (long)(s_ctx.abr_q_ema >> 8), (long)(((s_ctx.abr_q_ema & 0xFF) * 100) >> 8),
        (unsigned long)pl_codec_ldac_current_kbps(), (long)pl_codec_ldac_floor_rung(),
        (unsigned long)s_ctx.abr_floor_hits
    );
    // Bead pico-link-pbv round 2 (C2-2), retuned by pico-link-85v: stop-
    // reason breakdown for pl_a2dp_fill's loop. stop_dwell must read 0 in
    // a healthy run (falsifier: the real dwell-safety bound, not the
    // credit clock, would be the actual limiter). stop_credit dominating
    // is the expected healthy reading (most ticks fire faster than one
    // SBC frame's worth of real time). stop_queue_full is the new ceiling
    // tripwire (replacing stop_packet_full_hot) -- must read 0 for SBC;
    // see that field's doc comment on pl_a2dp_ctx_t.
    // Bead pico-link-9eq2.3.2, code review fix: fb_rail_ticks (design
    // sec 6.1) had a consumer only in fault.c's own delta evaluation --
    // nothing printed its absolute value, so it was unreachable by any
    // human or console reader, which defeats its stated purpose ("the
    // single most valuable missing counter in the firmware", "belongs in
    // pl_a2dp_report's output regardless" of this bead). Added here,
    // alongside the other quiet counters already on this line.
    pl_log(
        "a2dp: stop_credit=%lu stop_queue_full=%lu stop_ring_empty=%lu stop_dwell=%lu fill_short_read=%lu "
        "fb_rail_ticks=%lu starved_us=%lu\r\n",
        (unsigned long)s_ctx.stop_credit, (unsigned long)s_ctx.stop_queue_full, (unsigned long)s_ctx.stop_ring_empty,
        (unsigned long)s_ctx.stop_dwell, (unsigned long)s_ctx.fill_short_read, (unsigned long)pl_drain_servo_rail_ticks(),
        (unsigned long)s_ctx.starved_us
    );
#if !PL_BOARD_HAS_CYW43
    // Bead pico-link-6r79.4: HCI UART utilisation (cumulative; diff two
    // lines for rate). Link capacity ~92160 B/s per direction at 921600 baud.
    {
        uint32_t txb, rxb, txby, rxby;
        pl_hci_uart_stats(&txb, &rxb, &txby, &rxby);
        pl_log(
            "a2dp: uart_tx_blocks=%lu uart_rx_blocks=%lu uart_tx_bytes=%lu uart_rx_bytes=%lu ldac_cap_kbps=%d\r\n",
            (unsigned long)txb, (unsigned long)rxb, (unsigned long)txby, (unsigned long)rxby, (int)PL_BT_LDAC_MAX_KBPS
        );
    }
#endif
    // Bead pico-link-quzf, design doc "Before CMakeLists.txt:322 flips
    // OFF -> ON" step 1: quiesce_timeouts and the flash lockout timeout
    // counters existed with NO call site in this reporter -- nli.9's "both
    // 0" acceptance criterion was unreadable; an unprinted counter reads
    // as zero whether or not it actually is. quiesce_timeouts is
    // meaningful only where there is a second core to quiesce (ON); the
    // flash lockout counters are printed in BOTH builds (they read a
    // harmless zero on a single-core boot -- flash_lockout.h's own doc
    // comment) so the same log-parsing tooling works unchanged across
    // both arms of the A/B soak.
    pl_log(
        "a2dp: quiesce_timeouts=%lu flash_lockout_timeout_count=%lu flash_lockout_active_count=%lu\r\n",
#ifdef PL_ENCODER_ON_CORE1
        (unsigned long)pl_a2dp_encoder_quiesce_timeouts(),
#else
        0ul,
#endif
        (unsigned long)pl_flash_lockout_timeout_count(), (unsigned long)pl_flash_lockout_active_count()
    );
    // Bead pico-link-cz0.5.8 (Ada's step 4): stop_dwell is documented two
    // comments up as "must read 0 in a healthy run" -- it was, all session,
    // and nobody diffed it against a healthy baseline. stop_dwell is
    // cumulative and never reset (see the comment on the tick_count log
    // above), so a real, sustained dwell-cap trip shows as a nonzero DELTA
    // between consecutive report windows, not a one-off blip -- track the
    // last reported value here and warn loudly, same shape as the D2
    // tx-queue-depth check above (never let a real safety-trip go silent).
    static uint32_t s_last_stop_dwell;
    uint32_t stop_dwell_now = s_ctx.stop_dwell;
    if (stop_dwell_now != s_last_stop_dwell) {
        pl_log(
            "a2dp: WARNING stop_dwell rose by %lu this report window (total=%lu) -- the "
            "dwell-safety backstop tripped; encode is NOT finishing inside its credit "
            "budget and pl_a2dp_fill is being force-stopped by PL_A2DP_MAX_ENCODE_DWELL_US, "
            "not by the credit clock. See a2dp.c:609's doc comment.\r\n",
            (unsigned long)(stop_dwell_now - s_last_stop_dwell), (unsigned long)stop_dwell_now
        );
    }
    s_last_stop_dwell = stop_dwell_now;
#ifdef PL_ENCODER_ON_CORE1
    // Bead pico-link-nli.4 (G3), G4 review hardening: same "never let a
    // safety-trip go silent" treatment for stop_core1_budget -- see
    // PL_A2DP_CORE1_FILL_BUDGET_US's doc comment. A rise here means a
    // single fill() call actually approached the quiesce timeout's
    // margin -- worth investigating, but the cap itself did its job by
    // returning promptly rather than overrunning.
    // f1rf.12: a cap trip alone is NOT an anomaly -- it is the normal way a
    // backlog (after a flash write, USB burst or scheduling gap) is retired
    // 2 ms at a time, and the decimator's extra per-unit cost makes it
    // routine at a 96 kHz ring. Info line for the trips, WARNING only when a
    // call overran cap + one worst-case unit (dwell_over_bound), which is
    // what actually erodes the quiesce margin.
    static uint32_t s_last_stop_core1_budget;
    static uint32_t s_last_dwell_over_bound;
    uint32_t stop_core1_budget_now = s_ctx.stop_core1_budget;
    uint32_t over_now = s_ctx.dwell_over_bound;
    // Counters reset at STREAM_STARTED: resync instead of printing a wrapped delta.
    if (over_now < s_last_dwell_over_bound) {
        s_last_dwell_over_bound = over_now;
    }
    if (stop_core1_budget_now < s_last_stop_core1_budget) {
        s_last_stop_core1_budget = stop_core1_budget_now;
    }
    if (stop_core1_budget_now != s_last_stop_core1_budget) {
        pl_log(
            "a2dp: core1_budget_trips +%lu (total=%lu) -- 2 ms fill cap retired a backlog; normal\r\n",
            (unsigned long)(stop_core1_budget_now - s_last_stop_core1_budget), (unsigned long)stop_core1_budget_now
        );
    }
    if (over_now != s_last_dwell_over_bound) {
        pl_log(
            "a2dp: WARNING dwell_over_bound rose by %lu (total=%lu, dwell_max_us=%lu) -- a fill() call ran past "
            "cap + one worst-case unit; check quiesce timeouts (pl_a2dp_encoder_quiesce_timeouts).\r\n",
            (unsigned long)(over_now - s_last_dwell_over_bound), (unsigned long)over_now,
            (unsigned long)s_ctx.dwell_max_us
        );
    }
    s_last_stop_core1_budget = stop_core1_budget_now;
    s_last_dwell_over_bound = over_now;
#endif
    // Bead pico-link-85v (D7): the new drain-side counters. payloads_sealed
    // vs pkt_sent (above) is the single most important split -- equal
    // means fill-limited (healthy); sealed > sent means send-limited (read
    // grants below for why). tx_depth_max == PL_A2DP_TX_QUEUE_SLOTS - 1
    // means D2's depth is marginal. grants/s vs pkt_sent/s separates
    // "grants are slow" (ACL-credit-bound) from "we did not ask" (a re-arm
    // bug), and is the number that decides whether LDAC HQ's 140
    // packets/s is reachable at all. spurious_grants > 0 only around
    // SUSPEND/reconnect is healthy (D6); mid-stream is a bug.
    // dwell_max_us is the high-water this tick's dwell reached -- a zero
    // stop_dwell with no dwell_max_us reported is not evidence the
    // backstop has margin.
    pl_log(
        "a2dp: payloads_sealed=%lu tx_depth_max=%lu grants=%lu spurious_grants=%lu dwell_max_us=%lu\r\n",
        (unsigned long)s_ctx.payloads_sealed, (unsigned long)s_ctx.tx_depth_max, (unsigned long)s_ctx.grants,
        (unsigned long)s_ctx.spurious_grants, (unsigned long)s_ctx.dwell_max_us
    );
    // Bead pico-link-8b7: OUT-meter push rate. level_push_count is
    // cumulative -- divide its delta between two report lines by
    // report_dt_us to get the real Event::LevelsChanged rate hero.rs
    // actually sees. Healthy/expected: ~4/s (250ms interval),
    // skip_interval dominating skip_empty.
    pl_log(
        "a2dp: level_push_count=%lu level_push_skip_empty=%lu level_push_skip_interval=%lu\r\n",
        (unsigned long)s_ctx.level_push_count, (unsigned long)s_ctx.level_push_skip_empty,
        (unsigned long)s_ctx.level_push_skip_interval
    );
    // Bead pico-link-8pp1.1, design sec 5: S1's stall/trim instrumentation
    // -- stall episodes/max gap/histogram (grant-gap proxy for "was the
    // radio congested"), fill_ema peak, max single trim size. Printed
    // every report window, same cumulative-since-STREAM_STARTED convention
    // as tx_depth_max/dwell_max_us above (all reset at STREAM_STARTED, see
    // that handler's comment).
    // Bead pico-link-pvsy: the stored figures only move when a grant arrives.
    // Fold in the still-open gap (while there is something to send) so they
    // keep climbing through a stall. Printed values only.
    uint32_t last_grant = s_last_grant_us32;
    bool streaming = s_ctx.state == PL_A2DP_MEDIA_STREAMING;
    // Read the clock after the stamp so a grant in between cannot underflow.
    uint32_t grant_age_us = (streaming && last_grant != 0) ? time_us_32() - last_grant : 0u;
    uint32_t open_gap_us = pl_a2dp_tx_count() > 0 ? grant_age_us : 0u;
    uint32_t max_gap_us = s_ctx.max_grant_gap_us > open_gap_us ? s_ctx.max_grant_gap_us : open_gap_us;
    pl_log(
        "a2dp: stall_episodes=%lu max_grant_gap_us=%lu stall_gap_over_20ms=%lu stall_gap_over_50ms=%lu "
        "stall_gap_over_100ms=%lu fill_ema_peak_bytes=%lu max_trim_frames=%lu\r\n",
        (unsigned long)(s_ctx.stall_episodes + (open_gap_us > 20000u)), (unsigned long)max_gap_us,
        (unsigned long)(s_ctx.stall_gap_over_20ms + (open_gap_us > 20000u)),
        (unsigned long)(s_ctx.stall_gap_over_50ms + (open_gap_us > 50000u)),
        (unsigned long)(s_ctx.stall_gap_over_100ms + (open_gap_us > 100000u)),
        (unsigned long)s_ctx.fill_ema_peak_bytes, (unsigned long)s_ctx.max_trim_frames
    );
    // grant_age_ms=-1: not streaming, or no grant yet this stream. buf/can_send/
    // acl/blocked_ms are the last 100 ms wedge-poll sample.
    pl_log(
        "a2dp: path grant_age_ms=%ld buf_reserved=%d acl=%d acl_can_send=%d send_req=%d tx=%lu bt_rx=%lu "
        "blocked_ms=%lu sup_ms=%lu\r\n",
        (streaming && last_grant != 0) ? (long)(grant_age_us / 1000u) : -1L, (int)s_wedge_buf_reserved,
        (int)s_wedge_acl, (int)s_wedge_can_send, (int)s_ctx.send_requested, (unsigned long)pl_a2dp_tx_count(),
        (unsigned long)pl_bt_rx_events(), (unsigned long)s_wedge_blocked_ms,
        (unsigned long)pl_bt_supervision_ms(pl_bt_supervision_slots())
    );
    // Bead pico-link-8pp1.1: the trim policy currently in effect (design
    // sec 5: arms need this in the log to know which one a given stretch
    // of the capture belongs to) and the sink's own AVDTP delay report, if
    // one has ever arrived -- design sec 1's instrument gap, now readable
    // instead of silently dropped.
#ifdef PL_DEBUG_REMOTE
    uint32_t trim_hold_ms;
    uint32_t trim_hard_band_ms;
    pl_a2dp_debug_trim_policy(&trim_hold_ms, &trim_hard_band_ms);
#else
    // Bead pico-link-8pp1.1: the policy still exists (and still defaults to
    // bit-identical-to-today) outside PL_DEBUG_REMOTE builds -- only the
    // live-switch getters/setters are debug-only. Report it directly.
    uint32_t trim_hold_ms = s_trim_hold_ms;
    uint32_t trim_hard_band_ms = s_trim_hard_band_ms;
#endif
    if (s_ctx.have_delay_report) {
        pl_log(
            "a2dp: trim_hold_ms=%lu trim_hard_band_ms=%lu sink_delay_100us=%lu\r\n", (unsigned long)trim_hold_ms,
            (unsigned long)trim_hard_band_ms, (unsigned long)s_ctx.last_delay_100us
        );
    } else {
        pl_log(
            "a2dp: trim_hold_ms=%lu trim_hard_band_ms=%lu sink_delay_100us=none\r\n", (unsigned long)trim_hold_ms,
            (unsigned long)trim_hard_band_ms
        );
    }
    // Bead pico-link-oevr, hardware verification: page-scan ownership now
    // lives in bt.c (pl_bt_update_scan_mode) -- print its current state and
    // transition count here so a hardware round can read scan state
    // directly instead of inferring it from blueutil probes alone.
    // connectable=1 discoverable=0 whenever no ACL is up; connectable=0
    // once one is.
    // Bead pico-link-pigd: rejected_inbound counts HCI_EVENT_CONNECTION_REQUESTs
    // declined by bt.c's pl_bt_connection_filter because the remote address
    // has no stored pairing -- see that function's doc comment for the
    // accept rule (persist.c record AND BTstack link key both present).
    pl_log(
        "bt: scan_connectable=%d scan_discoverable=0 scan_mode_changes=%lu rejected_inbound=%lu\r\n",
        (int)pl_bt_scan_connectable(), (unsigned long)pl_bt_scan_mode_changes(),
        (unsigned long)pl_bt_rejected_inbound_count()
    );
    pl_log(
        "bt: collision_ignored=%lu orphan_acl=%lu orphan_cleared=%lu local_acl_exists=%lu\r\n",
        (unsigned long)pl_hci_collision_ignored, (unsigned long)pl_bt_orphan_acl_count(),
        (unsigned long)pl_bt_orphan_cleared_count(), (unsigned long)pl_bt_local_acl_exists_count()
    );
    pl_log(
        "bt: scan_gave_up=%lu scan_interrupted=%lu\r\n",
        (unsigned long)pl_bt_scan_gave_up(), (unsigned long)pl_bt_scan_interrupted()
    );
}

// Bead pico-link-auh, section 1: see a2dp.h's doc comment on this
// function. seq is this function's own monotonic counter -- it exists
// purely as the missed-publish detector (A2 in Ada's design comment's
// acceptance criteria): a hardware capture with a gap in seq means a
// publish cycle was skipped, not that the console dropped a line (this
// slot cannot be dropped by pl_log_ring.c -- see pl_prio.h).
void pl_a2dp_publish_counters(void) {
    static uint32_t s_seq;
    s_seq++;
    pl_prio_publish(
        0,
        "ctr s=%010lu u=%010lu t=%010lu e=%010lu p=%010lu d=%010lu c=%010lu o=%010lu",
        (unsigned long)s_seq,
        (unsigned long)(time_us_64() / 1000),
        (unsigned long)s_ctx.tick_count,
        (unsigned long)s_ctx.enc_frames_total,
        (unsigned long)s_ctx.pkt_sent,
        (unsigned long)s_ctx.stop_dwell,
        (unsigned long)s_ctx.stop_credit,
        (unsigned long)pl_pcm_overrun_frames() // NOT a s_ctx field -- see pl_a2dp_report's ovr_frames= line above
    );
}
