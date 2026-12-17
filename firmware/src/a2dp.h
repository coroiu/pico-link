// Pico Link firmware -- M4 S1: A2DP source (bead pico-link-cz0.5.2, design
// .planning/design/2026-08-29-a2dp-source-pipeline.md). This header is the
// seam bt.c/main.c use; everything AVDTP/A2DP/AVRCP-specific stays inside
// a2dp.c.
//
// Why AVRCP is plumbed even though S1 doesn't act on transport controls:
// design sec 9 sizes MAX_NR_L2CAP_CHANNELS/MAX_NR_L2CAP_SERVICES for
// "AVDTP signalling + AVDTP media + AVRCP + SDP" and calls out "four
// service records" -- matching a2dp_source_demo.c's own SDP setup (A2DP
// Source, AVRCP Target, AVRCP Controller, Device ID). Many real sinks
// (headphones) open an AVRCP channel unprompted right after A2DP connects;
// registering the service (even with handlers that only log, not act on
// play/pause/volume) avoids that channel establishment failing against an
// unregistered PSM on first real-hardware pairing. Acting on AVRCP
// transport controls is out of scope for S1 -- deferred, not implemented.
#ifndef PL_A2DP_H
#define PL_A2DP_H

#include "board.h"
#include "btstack.h"
#include "connect_step_logic.h"

#include "pico_link_ui.h"

// Registers A2DP Source + AVRCP Target/Controller + Device ID SDP records,
// creates one AVDTP stream endpoint per codec_table.c row (S1: SBC only),
// and sets the class of device to 0x200408 (Audio/Video, Rendering --
// matches a2dp_source_demo.c). `ui` is retained (not copied) for the
// lifetime of the firmware -- every A2DP/AVRCP callback after this call
// pushes state into it via bt.c's event ring (pl_bt_push_connect_step/
// pl_bt_push_connect_succeeded, see bt.h).
//
// Must be called once, after cyw43_arch_init() has succeeded and BEFORE
// hci_power_control(HCI_POWER_ON) (i.e. from inside pl_bt_init(), before
// its own hci_power_control call) -- SDP/AVDTP/AVRCP registration has to
// be in place before the radio powers on and BTstack starts accepting
// signalling from a peer.
void pl_a2dp_init(struct PlUi *ui);

#ifdef PL_ENCODER_ON_CORE1
// Bead pico-link-nli.4 (G3, epic pico-link-nli): launches core1 into the
// LDAC encoder loop (a2dp.c's CORE1 section). Call once, from main.c, after
// cyw43_arch_init()/pl_bt_init() have succeeded (design sec 8) -- core1
// then runs forever; there is no corresponding "stop" call (design sec
// 4.2). Behind PL_ENCODER_ON_CORE1 so a build with this flag off never
// links pico_multicore's launch path or touches core1 at all -- the
// single-core behaviour this epic started from is one CMake flag away.
void pl_a2dp_launch_core1(void);

// Diagnostics: how many times core0's bounded quiesce wait
// (a stream-teardown handshake with core1) actually timed out instead of
// observing core1 park in time. Zero in a healthy run -- see
// a2dp.c's s_enc_quiesce_timeouts doc comment for the full mechanism.
uint32_t pl_a2dp_encoder_quiesce_timeouts(void);
#endif

// ADA DESIGN v2 (bead pico-link-chc3): the debug-only sentinel core never
// produces (core's own attempt-seq counter, `bump_attempt_seq`, skips both
// 0 and this value on wrap). Used only by bt.c's PL_DEBUG_REMOTE
// CANCELCONNECT bypass (and a2dp.c's own preemption) to mean "cancel
// whatever is IN_FLIGHT" when there is no real core-allocated seq to
// target -- see
// pl_a2dp_cancel_connect's doc comment for the match rules, including why
// this deliberately never matches a live `session_seq`.
#define PL_SEQ_ANY ((uint16_t)0xFFFFu)

// Testability follow-up (bead pico-link-chc3, code review 2026-09-27): a
// C-only debug-seq range that core's `bump_attempt_seq` never allocates
// into, reserved for bt.c's PL_DEBUG_REMOTE CONNECT bypass so it can tag its
// attempt with a real, distinct seq instead of colliding with `PL_SEQ_ANY`
// (the collision that made H4 -- a stale CANCELCONNECT against an
// already-live debug session -- untestable: both were 0xFFFF, so Match 2's
// `seq == session_seq` legitimately fired ANY==ANY). `bump_attempt_seq`
// additionally skips this whole range on wrap so a real core-driven attempt
// can never land here either. `..MAX` is exclusive of `PL_SEQ_ANY` itself.
#define PL_A2DP_DEBUG_SEQ_MIN ((uint16_t)0xFF00u)
#define PL_A2DP_DEBUG_SEQ_MAX ((uint16_t)0xFFFEu) // inclusive; PL_SEQ_ANY is 0xFFFF

// Initiates an A2DP source connection to `addr` -- wraps
// a2dp_source_establish_stream() and pushes
// Event::ConnectStepChanged(SettingUpAudio). Called from bt.c's
// PL_COMMAND_TAG_CONNECT handler, thread context (the superloop, via
// pl_bt_poll_commands) -- a2dp_source_establish_stream() itself is safe to
// call from thread context, matching a2dp_source_demo.c's own call sites
// (both its GAP_EVENT_INQUIRY_RESULT handler in IRQ context and its
// stdin_process command handler in thread context call it directly).
// `seq` (ADA DESIGN v2) is the core-allocated `ConnectAttempt::seq` this
// connect belongs to, 0 for the PL_DEBUG_REMOTE bypass (which has no core
// attempt at all) -- threaded through to every connect-lifecycle event this
// attempt produces, and back through core's own fold (see
// PlConnectSucceededPayload's doc comment in pico_link_ui.h).
void pl_a2dp_connect(const uint8_t *addr, uint16_t seq);

// Tears down the current A2DP source connection, if any -- wraps
// a2dp_source_disconnect(s_ctx.a2dp_cid). No-ops (logs only) when
// a2dp_cid is 0, i.e. there is no active connection to tear down. Debug-only
// entry point (bead pico-link-nb6): called from bt.c's
// PL_BT_PENDING_DISCONNECT case in pl_bt_pending_service, IRQ context --
// a2dp_source_disconnect() is safe to call there, matching every other
// a2dp_source_* call already made from that same deferred-queue consumer's
// context class (see pl_a2dp_connect's doc comment on thread-context calls;
// this one runs on the IRQ side of the same queue instead). Not reachable
// from the product-facing FFI yet -- that is pico-link-44w, deliberately out
// of scope here.
void pl_a2dp_disconnect(void);

// Bead pico-link-chc3, ADA DESIGN v2, design
// `.planning/design/2026-08-30-cancel-connect.md` "v2" section, rule 6:
// abort, identified by `seq` (the `ConnectAttempt::seq` core wants
// cancelled), not address -- v1 identified the target by a global flag, which
// F1/F6 in the design's "Findings" showed silently killed unrelated
// (incoming/remote) sessions. Plain bookkeeping only, no BTstack call here
// (D4) except arming the deferred teardown for pl_a2dp_service_cancel
// (below) to act on next heartbeat. Match order: an IN_FLIGHT attempt with
// this seq arms a cid-scoped teardown; a live session (`session_seq`) with
// this exact seq (never `PL_SEQ_ANY`) is the S5 late-success race; anything
// else is stale/duplicate, counted, not a bug. `seq == 0` is a defensive
// no-op -- core never emits this without a real attempt. Returns true iff
// something was cancelled. Run-loop/IRQ context only, matching every other
// pl_a2dp_* mutator in this header.
bool pl_a2dp_cancel_connect(uint16_t seq);

// Bead pico-link-chc3 (C4): services a pending cancel armed by
// pl_a2dp_cancel_connect above -- if one is outstanding and there is still a
// live a2dp_cid, tears it down with a2dp_source_disconnect (D1: the only
// BTstack call that does anything useful at any stage, valid from the
// instant establish_stream returned). Called once per tick from bt.c's
// pl_bt_wdt_heartbeat_handler, right after pl_bt_pending_service -- same
// IRQ/run-loop context pl_a2dp_prepare_switch below already runs in. A
// same-cycle no-op when nothing is pending (checked every tick regardless,
// same idiom as pl_bt_switch_service).
void pl_a2dp_service_cancel(void);

// Bead pico-link-sfw6, design sec 2: cancels any in-flight connect attempt
// (bead pico-link-drqr: last choice wins) and the 0x0b retry and
// wizard-dismiss timers, so nothing of A's can reach the switch attempt
// that's about to start. Called from bt.c's pl_bt_connect_or_switch,
// run-loop/IRQ context, right before gap_disconnect tears down A's ACL.
void pl_a2dp_prepare_switch(void);

// An ACL came up with `addr` (either side paged). While a 0x0b retry is waiting
// for that address, this brings it forward. Run-loop context.
void pl_a2dp_on_acl_up(const uint8_t *addr);

// True while a connect attempt is paging/negotiating (or waiting on its one
// 0x0b retry). Run-loop/IRQ context.
bool pl_a2dp_attempt_in_flight(void);

// Bead pico-link-drqr: if the in-flight attempt already targets `addr`,
// re-tags it with `seq` and re-announces its step instead of aborting a page
// only to repeat it. Returns true iff it adopted. Run-loop/IRQ context.
bool pl_a2dp_adopt_in_flight(const uint8_t *addr, uint16_t seq);

// Bead pico-link-chc3, ADA DESIGN v2 rule 2 (fixes F6): if a session to
// `addr` is already up (signaling established, not being cancelled), adopts it --
// sets `session_seq = seq` and, if the stream already reached
// STREAM_ESTABLISHED (connect_succeeded_pushed), immediately re-emits
// ConnectSucceeded{seq} so core's new attempt gets its own terminal event;
// otherwise the normal in-flight success emit will carry `seq` when it
// lands. NO disconnect either way -- this is what stops a Connect to the
// device we're already connected to from tearing the session down and
// re-paging it (the pre-existing bug a headset that pages us before core's
// own auto-reconnect runs hits every cold boot). Returns true iff it
// adopted (caller -- pl_bt_connect_or_switch -- must not fall through to
// the switch/plain-connect decision when this returns true). Called from
// bt.c's pl_bt_connect_or_switch, run-loop/IRQ context, before any switch
// decision is made.
bool pl_a2dp_adopt_if_connected(const uint8_t *addr, uint16_t seq);

// Bead pico-link-sfw6: true once the AVDTP/AVRCP session has fully
// quiesced (a2dp_cid == 0) and no cancel is waiting to be serviced. Called
// from bt.c's switch heartbeat, alongside its HCI-connection check, to decide
// when it's safe to page the switch target. Run-loop/IRQ context.
bool pl_a2dp_session_idle(void);

// Bead pico-link-cz0.6 (M5 persistence): true whenever the media pipeline is
// PRIMING or STREAMING (i.e. not IDLE) -- part of persist.c's "NO flash
// write while streaming" gate alongside pl_usb_audio_streaming(). PRIMING is
// included deliberately, not just STREAMING: it is the run-up to a stream
// actually starting, and a flash blackout during it risks the same missed
// ISO-OUT re-arm STREAMING itself must avoid. Thread-context safe to call
// (reads one enum field, no BTstack call).
bool pl_a2dp_streaming(void);

// Once-per-second instrumentation snapshot -- design sec 7's
// "a2dp: codec=... bitrate=... fill=... ovr_frames=... und=... enc_max_us=...
// pkt_sent=... pkt_fail=... misaligned=..." report line. Call from the
// superloop, thread context (this function itself does no BTstack calls,
// only pl_log and plain counter reads).
//
// Bead pico-link-okx (D11): report_dt_us is the real elapsed microseconds
// since the previous call, computed ONCE in main.c's superloop and shared
// with pl_usb_pump_report -- this function no longer rate-limits itself;
// the caller decides when a second has elapsed. Pass 0 on the very first
// call. See pl_usb_pump_report's doc comment (usb_pump.h) for why this
// isn't cosmetic.
//
// Bead pico-link-9eq2.3.2, design §5.6.5: fault_fill_min_bytes is fault.c's
// CACHED value of drain_servo.c's destructive-on-read
// pl_drain_servo_fill_min() (renamed from usb_audio.c's pl_usb_audio_
// fill_min() by bead pico-link-ycm2.7.1, which moved the PI controller
// that maintains it) -- fault.c is now that accessor's sole caller (a
// second reader would steal windows from the first, producing garbage for
// both), so this function's own former direct call is replaced by this
// parameter. Call site: main.c, which reads pl_fault_last_fill_min()
// (fault.c calls pl_drain_servo_fill_min() itself, once, earlier in the
// same 1Hz block) and passes the result straight through -- see fault.h's
// module doc for why fault.h itself is not included here.
void pl_a2dp_report(uint32_t report_dt_us, uint32_t fault_fill_min_bytes);

// Bead pico-link-auh, section 1: publishes slot 0 ("ctr") of the
// non-starvable priority channel (pl_prio.h) from s_ctx's cumulative
// counters -- tick_count, enc_frames_total, pkt_sent, stop_dwell,
// stop_credit, ovr_frames -- plus a monotonically-incrementing seq and
// uptime_ms. This is the LDAC PL_A2DP_MAX_ENCODE_DWELL_US (a2dp.c:149)
// falsifier's data source: unlike the verbose "a2dp:" lines pl_a2dp_report
// above emits (which pl_log_ring_drain() may shed under load), this slot
// is overwrite-in-place and cannot be dropped -- see pl_prio.h's module
// doc. Call once a second, at the same shared-report point as
// pl_a2dp_report() (main.c). Does NOT replace pl_a2dp_report()'s verbose
// lines -- both stay.
void pl_a2dp_publish_counters(void);

// Bead pico-link-nli.5 (G4, design sec 5): reads the seqlock snapshot
// pl_a2dp_publish_levels() (a2dp.c) writes, and if a new sample has landed
// since the last call, pushes Event::LevelsChanged through `ui` directly
// (thread context, no ring). Call once per superloop iteration, AFTER
// pl_ui_tick(ui, frame_start_us) -- see pl_a2dp_poll_levels's own doc
// comment in a2dp.c for why the ordering matters (it's what closes
// pico-link-8b7's staleness-at-birth bug at the root). A no-op, cheap and
// safe to call even before any stream has ever started (the seqlock's `0`
// sentinel is read as "nothing yet").
void pl_a2dp_poll_levels(struct PlUi *ui);

// Bead pico-link-7jol.5, design `.planning/design/2026-09-07-ldac-quality-
// selector.md` §6: pushes Event::LdacBitrateChanged through `ui` whenever
// the connected codec is LDAC and codec_ldac.c's live-kbps cache has
// changed since the last push (same push-only-on-change discipline as
// pl_a2dp_poll_levels, no seqlock needed here since the cache is one
// volatile word). Call once per superloop iteration, anywhere after
// pl_ui_tick -- order relative to pl_a2dp_poll_levels does not matter,
// this event carries no clock-dependent field. A no-op while the
// connected codec isn't LDAC (and resets its own dedupe state then, so a
// later LDAC session's first reading is never suppressed as "unchanged").
void pl_a2dp_poll_ldac_bitrate(struct PlUi *ui);

// Bead pico-link-f1rf.3: the codec stream rate in Hz (what the DSP and the
// encoder run at), 48000 until a codec has negotiated. main.c passes it to
// pl_ui_take_dsp_program. Single aligned word read, any context.
uint32_t pl_a2dp_codec_rate_hz(void);

// Bead pico-link-f1rf.16.2 (H1): runtime ring-rate switch. Superloop, every iteration:
// applies a host sample-rate change latched by usb_audio.c (quiesce core1, flush the
// ring, switch the ring rate, reset converter/servo/clock-ref, re-prime ~30 ms) and
// logs the result. No Bluetooth restart. Cheap when idle.
void pl_a2dp_rate_service(void);
// One `a2dp: ratesw <why> ring=.. codec=.. path=.. switches=.. drops=.. gap_ms=..` line
// (the counters that prove the switch). Thread context only (pl_log).
void pl_a2dp_rate_log(const char *why);

// Pushes StreamStatusChanged (USB input format, A2DP media state) when either
// changes. Thread context, once per superloop iteration.
void pl_a2dp_poll_stream_status(struct PlUi *ui);

// Bead pico-link-7jol.5: is `addr` the currently connected device AND is
// LDAC its live codec? Gates bt.c's SET_DEVICE_LDAC_QUALITY command
// handler's live-apply path (pl_codec_ldac_pin_now) -- a pick for a
// different device, or for the connected device while it's actually
// fallen back to SBC, only stages the flash write; it must not reach for
// the LDAC encoder at all. Thread-context safe to call (reads two plain
// fields, no BTstack call, same class as pl_a2dp_streaming above).
bool pl_a2dp_is_connected_ldac(const uint8_t addr[6]);

// T3 (pico-link-4v2.3), design sec 9 (host -> headphones over AVRCP):
// consumes volume.c's outbound AVRCP latch and, if a connection exists and
// no SET_ABSOLUTE_VOLUME is already awaiting a response, sends one via
// avrcp_controller_set_absolute_volume. Call once per
// pl_bt_wdt_heartbeat_handler tick (bt.c) -- MUST run on the cyw43
// background IRQ (0xFF), the only context permitted to call BTstack
// (pico-link-ouw); do not call this from the superloop. `now_us` is the
// caller's time_us_64(), used for the in-flight timeout.
void pl_a2dp_avrcp_volume_service(uint64_t now_us);

// The attempt's peer is being authenticated (link key, SSP or PIN request
// for `addr`): reports PAIRING if the attempt has not got further. Run-loop
// context only, like every other call into this module from bt.c.
void pl_a2dp_on_authentication_started(const uint8_t *addr);

// --- Bead pico-link-9eq2.3.2, design `.planning/design/2026-09-07-audio-
// fault-model.md` §7.2: the seam fault.c evaluates against. Plain getters
// over s_ctx fields, same convention as pl_a2dp_streaming/pl_a2dp_is_
// connected_ldac above -- a single aligned-word read, thread-context safe,
// no locking. fault.h is the ONLY consumer; nothing else in the tree
// should call these. ---

// The exact PL_A2DP_MEDIA_STREAMING condition -- NOT pl_a2dp_streaming()
// above, which is also true during PRIMING. Faults are meaningless before
// real drain begins (design §5.6.1).
bool pl_a2dp_media_streaming(void);

// The media-timer handler's own host_silent latch, stashed every tick --
// design §5.6.2 ("a paused host must not be reported as under-supplying").
bool pl_a2dp_host_silent(void);

uint32_t pl_a2dp_underrun_events(void);
// Bead pico-link-rzqd: cumulative microseconds in COMPLETED starvation
// episodes -- see the underrun_events/starved_us doc comments in a2dp.c.
uint32_t pl_a2dp_starved_us(void);
uint32_t pl_a2dp_resync_events(void);
uint32_t pl_a2dp_resync_drops(void);
uint32_t pl_a2dp_stop_queue_full(void);
uint32_t pl_a2dp_dwell_max_us(void);
uint32_t pl_a2dp_link_lost_events(void);
uint32_t pl_a2dp_stop_dwell(void);
uint32_t pl_a2dp_credit_clamp_events(void);

// Bead pico-link-8pp1.4: ALWAYS-COMPILED setter/getter for the resync
// trim's hold/hard-band policy -- see a2dp.c's s_trim_hold_ms/
// s_trim_hard_band_ms doc comment for the single-writer discipline and
// default-preserving clamp. hold_ms/hard_band_ms are both in milliseconds
// (the setter converts hard_band_ms to bytes internally). Thread-context
// caller only: persist.c's boot init (pl_persist_init, before the
// superloop starts) and bt.c's PL_BT_PENDING_SET_CUSHION_POLICY drain
// (async_context), plus (when PL_DEBUG_REMOTE is on) debug_remote.c's
// poll -- never an IRQ.
void pl_a2dp_set_trim_policy(uint32_t hold_ms, uint32_t hard_band_ms);

// Reads back the policy pl_a2dp_set_trim_policy last set (or the
// compiled-in default, bit-identical to pre-8pp1.1 behaviour, if it was
// never called) -- both units milliseconds, same as the setter. Thread-
// context caller only, same contract as the setter above.
void pl_a2dp_trim_policy(uint32_t *hold_ms, uint32_t *hard_band_ms);

// Bead pico-link-8pp1.4 (S3): applies a `pico_link_core::audio::
// CushionPolicy` wire byte (0=unset/1=Low/2=Stable, 3 reserved) as its
// named hold_ms/hard_band_ms pair -- see a2dp.c's doc comment for the
// single source of truth this centralizes. Thread-context caller only
// (persist.c's boot init, bt.c's PL_BT_PENDING_SET_CUSHION_POLICY drain).
void pl_a2dp_set_cushion_policy(uint8_t policy_wire);

// Who is keeping A2DP media suspended (bits, so holders cannot release each
// other): SCO (voice.c, hfp_loopback.c) and a GAP inquiry (bt.c).
#define PL_A2DP_HOLD_VOICE 0x01u
#define PL_A2DP_HOLD_SCAN 0x02u

// While any holder holds, the stream is paused and not (re)started; when the
// last one releases, the normal priming path restarts it, even if the headset
// suspended it itself meanwhile. Holding returns true once no media is
// streaming or starting. Run-loop context only; call repeatedly while holding.
bool pl_a2dp_media_hold(uint8_t holder, bool hold);

static inline bool pl_a2dp_voice_hold(bool hold) {
    return pl_a2dp_media_hold(PL_A2DP_HOLD_VOICE, hold);
}

// Bead pico-link-pvsy: samples the outbound path and reboots the board if it
// is wedged (bt_wedge_logic.h). Run-loop context only; call every heartbeat.
void pl_a2dp_wedge_poll(uint64_t now_us);

#ifdef PL_DEBUG_REMOTE
// Bead pico-link-fhf, test A (injection). One-shot: the NEXT `ticks` calls
// to the media timer handler skip pl_a2dp_fill()'s drain entirely, so the
// ring gains fill at the full 192 B/ms rate for that duration with no
// restoring force -- proving the hysteresis-banded resync trim actually
// fires (a soak alone can pass by doing nothing; see the bead's design
// comment sec 5). Consumed at the top of the drain step in the media-timer
// IRQ handler, same consumer context pl_pcm_trim_to() itself requires --
// no SPSC violation, no push from the wrong side. Thread-context caller
// only (debug_remote.c's poll, superloop). Compiled only when
// PL_DEBUG_REMOTE is set; entirely absent from a shipping build.
void pl_a2dp_debug_skip_media_ticks(uint32_t ticks);

// Bead pico-link-8pp1.1, design sec 5: the CDC "TRIM POLICY" knob -- thin
// wrappers over the always-compiled pl_a2dp_set_trim_policy/
// pl_a2dp_trim_policy above (bead pico-link-8pp1.4). Thread-context caller
// only (debug_remote.c's poll, superloop). Compiled only when
// PL_DEBUG_REMOTE is set.
void pl_a2dp_debug_set_trim_policy(uint32_t hold_ms, uint32_t hard_band_ms);
void pl_a2dp_debug_trim_policy(uint32_t *hold_ms, uint32_t *hard_band_ms);
#endif

#endif // PL_A2DP_H
