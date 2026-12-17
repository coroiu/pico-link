// Pico Link firmware -- M3: UAC2 speaker application logic.
//
// Own code, not derived from any vendored example (the descriptor and
// class-driver plumbing IS derived -- see usb_descriptors.h/c's provenance
// notes; this file is just the small amount of glue TinyUSB's audio class
// driver needs from the application: draining the OUT FIFO, answering
// clock/volume/mute control requests, and counting bytes for verification).
#ifndef PICO_LINK_USB_AUDIO_H
#define PICO_LINK_USB_AUDIO_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// Call every main-loop iteration, after tud_task(). Drains whatever PCM the
// host has written into the OUT FIFO so far (non-blocking) and advances
// pl_usb_audio_pcm_bytes_total.
void pl_usb_audio_task(void);

// Bead pico-link-ycm2.7.2: pl_usb_audio_feedback_task (step 1's
// pinned-nominal feedback value, pre-dating the feedback endpoint's
// removal) is GONE -- there is no feedback endpoint to feed any more. The
// rate-matching PI loop lives in drain_servo.h/.c, steering the A2DP credit
// clock; usb_pump.c's 0xC0 worker calls pl_drain_servo_tick() directly.

// True once the host has selected the streaming alternate setting (alt 1)
// on the audio streaming interface -- i.e. audio is actually flowing, not
// just enumerated.
bool pl_usb_audio_streaming(void);

// Bead pico-link-dag6.1: the USB personality swap drops the D+ pull-up, which
// raises no UNPLUGGED/umount event, so `streaming` (cleared only by SET_INTERFACE
// alt 0) would stay stale and block deferred flash writes (persist.h). Called by
// usb_presence.c with pl_usb_mutex held.
void pl_usb_audio_detach_reset(void);

// Cumulative bytes of PCM received from the host since boot. Free-running;
// main.c prints the delta over a fixed window to report a measured byte/frame
// rate, per this bead's acceptance criteria (not merely "it enumerated").
uint32_t pl_usb_audio_pcm_bytes_total(void);

// ---- Bead pico-link-f1rf.16.2 (H1): runtime ring-rate switch ----
// Design .planning/design/2026-12-17-hires-as-setting.md sec 3; pure state in
// rate_switch_logic.h. H2 (descriptors) routes UAC2 clock SET_CUR and the UAC1
// sampling-frequency control into pl_usb_audio_host_rate_changed() (bead f1rf.16.3:
// both are wired, and only when 96 kHz is offered); the debug-remote RATESW command
// injects a switch through the same entry.
//
// Seed with the boot ring rate (main(), right after pl_pcm_set_rate_hz).
void pl_usb_audio_rate_init(uint32_t applied_hz);
// IRQ-safe latch: the host selected sample rate `hz` (48000 / 96000; anything else
// is counted and ignored). Latches only; the superloop applies it. From the latch
// until the apply finishes, received packets are dropped. True when a switch is
// now pending.
bool pl_usb_audio_host_rate_changed(uint32_t hz);
// Superloop: the pending rate and its sequence number, or 0. Pair with _done().
uint32_t pl_usb_audio_rate_take(uint32_t *seq);
void pl_usb_audio_rate_done(uint32_t seq, uint32_t hz);
// A switch finished re-priming `gap_ms` after its latch (a2dp.c).
void pl_usb_audio_rate_note_gap(uint32_t host_idle_ms, uint32_t fw_prime_ms);

typedef struct {
    uint32_t switches;    // rate changes applied since boot
    uint32_t same_rate;   // latches that named the rate already applied
    uint32_t rejected;    // latches naming a rate other than 48000 / 96000
    uint32_t drops;       // USB packets dropped while a switch was pending
    uint32_t last_gap_ms; // latch -> re-primed, last switch
    uint32_t max_gap_ms;
    uint32_t last_host_idle_ms; // apply -> first post-switch packet (host-owned)
    uint32_t max_host_idle_ms;
    uint32_t last_fw_prime_ms; // first packet -> primed (firmware)
    uint32_t max_fw_prime_ms;
    uint32_t rate_mismatch; // packets whose size says the other rate than the ring (f1rf.16.3)
    bool switching;
} pl_usb_audio_rate_stats_t;
void pl_usb_audio_rate_stats(pl_usb_audio_rate_stats_t *out);

// The currently negotiated sample rate (Hz): 48000 until the host SETs one (UAC2
// clock or UAC1 endpoint), then whatever it set -- the honest thing to report
// rather than a compile-time constant.
uint32_t pl_usb_audio_sample_rate(void);

// Cumulative count of tud_audio_rx_done_pre_read_cb firings -- one per
// received isochronous OUT packet, BEFORE pl_usb_audio_task's drain loop
// reads the bytes out. Bead pico-link-tfj instrumentation: distinguishes
// "packets never arriving at all" from "packets arriving but the software
// FIFO not draining fast enough" (see pl_usb_pump_report).
uint32_t pl_usb_audio_packet_count(void);

// --- Instrumentation (bead pico-link-icb probe 2) ---
// These answer whether SET_INTERFACE (for ANY interface) or any audio
// control-entity request ever reaches this firmware at all, before
// packet_count==0 / streaming==false is trusted as evidence the host
// never selected the streaming alt-setting. All are plain integer
// counters updated from callbacks that already run inside the 0xC0
// worker IRQ (see usb_pump.h) -- no formatting happens in that context;
// pl_usb_pump_report reads and prints them from outside it.

// Cumulative count of tud_audio_set_itf_cb firings, for ANY interface
// number -- not just ITF_NUM_AUDIO_STREAMING.
uint32_t pl_usb_audio_set_itf_calls(void);

// The interface number (wIndex low byte) from the most recent
// SET_INTERFACE the class driver routed to tud_audio_set_itf_cb.
uint8_t pl_usb_audio_last_set_itf(void);

// The alternate setting (wValue low byte) from the most recent
// SET_INTERFACE the class driver routed to tud_audio_set_itf_cb.
uint8_t pl_usb_audio_last_set_alt(void);

// Cumulative count of feature_unit_get_request calls (UAC2_ENTITY_FEATURE_UNIT
// GET, any control selector/request).
uint32_t pl_usb_audio_fu_get_calls(void);

// Cumulative count of feature_unit_set_request calls (UAC2_ENTITY_FEATURE_UNIT
// SET, any control selector/request).
uint32_t pl_usb_audio_fu_set_calls(void);

// --- Instrumentation (bead pico-link-icb probe 3, revision 2 of the fix) ---
// Same rules as above: plain counters, updated from callbacks that already
// run inside the 0xC0 worker IRQ; formatting happens only in
// pl_usb_pump_report, outside that context.

// Cumulative count of tud_audio_set_itf_cb firings specifically for
// ITF_NUM_AUDIO_STREAMING with alt == 1 -- the streaming alt setting being
// selected. This is the primary pass criterion for revision 2 of the fix:
// pl_usb_audio_set_itf_calls() alone cannot distinguish "some SET_INTERFACE
// arrived" from "the streaming alt setting was actually chosen".
uint32_t pl_usb_audio_set_itf_alt1_calls(void);

// Cumulative count of clock_set_request calls (UAC2_ENTITY_CLOCK SET, any
// control selector/request) -- answers whether macOS ever sets the sample
// rate, separate from whether it merely reads it.
uint32_t pl_usb_audio_clock_set_calls(void);

// Cumulative count of clock_get_request calls answering AUDIO_CS_CTRL_SAM_FREQ
// / AUDIO_CS_REQ_CUR specifically (split out of the former combined
// clock_get counter).
uint32_t pl_usb_audio_clk_get_freq_cur(void);

// Cumulative count of clock_get_request calls answering AUDIO_CS_CTRL_SAM_FREQ
// / AUDIO_CS_REQ_RANGE specifically.
uint32_t pl_usb_audio_clk_get_freq_range(void);

// Cumulative count of clock_get_request calls answering AUDIO_CS_CTRL_CLK_VALID
// specifically.
uint32_t pl_usb_audio_clk_get_valid(void);

// Bead pico-link-ycm2.7.2: pl_usb_audio_fb_done (tud_audio_fb_done_cb's
// counter, itself replacing pl_usb_audio_fb_sends()/
// tud_audio_feedback_interval_isr -- pico-link-pbv/pico-link-6vv C2-8) is
// REMOVED -- there is no feedback endpoint or feedback transfer to count
// any more.

// --- Instrumentation (bead pico-link-okx D7/D9) ---
// rx_bytes_total: cumulative n_bytes_received summed over every completed
// ISO-OUT packet (tud_audio_rx_done_pre_read_cb), including short ones.
// rx_short_packets: count of those packets where n_bytes_received !=
// pl_pcm_bytes_per_ms() (one full 1ms 16-bit/stereo packet; 192 at 48kHz) -- a genuinely
// host-reduced send, as opposed to a whole packet going missing.
uint32_t pl_usb_audio_rx_bytes_total(void);
uint32_t pl_usb_audio_rx_short_packets(void);

// Cumulative count of SET_INTERFACE(streaming, alt=1) calls that found
// usbd_edpt_busy(EP1 OUT) already true -- the precondition for the
// EP1-OUT double-arm panic (rp2040_usb.c:108), captured non-fatally at the
// one transition point besides the steady-state worker tick where an arm
// is attempted.
uint32_t pl_usb_audio_ep_out_busy_at_alt1_entry(void);

// Bead pico-link-ycm2.7.1: the fill-EMA/fill-min/reset accessors that used
// to live here (pl_usb_audio_fb_fill_ema/_fill_min/_fb_reset/_fb_rail_ticks)
// moved to drain_servo.h as pl_drain_servo_fill_ema/_fill_min/_reset/
// _rail_ticks -- the PI controller that produced them moved there too (see
// usb_audio.c's doc comment on pl_usb_audio_feedback_task).

// --- Bead pico-link-4v2.1 (VT1, volume-sync risk gate) ---
// debug_remote.c's "VOL GET"/"VOL WATCH" console commands read these to
// measure what macOS actually sends to the feature unit, per
// .planning/design/2026-09-02-volume-sync.md sec 9 (T1). All are plain
// reads of state already written from the 0xC0 worker IRQ callbacks above
// -- safe to call from thread context, same convention as every other
// accessor in this header.

// Current stored volume (raw UAC2 units, i.e. the range this device
// declares: bMin=-12700, bMax=0, bRes=100 -- 128 steps, a bijection with
// AVRCP's 0..127 domain, design sec 5/VT2) for channel `ch` (0 = master,
// 1..N = per-channel). Returns 0 if `ch` is out of range. NOTE: this
// header previously documented bMin=-12800/bRes=256 (51 steps); that was
// the PRE-VT2 range and is stale -- see usb_audio.c's GET_RANGE comment
// for the current declared range, which is authoritative.
int16_t pl_usb_audio_fu_volume(uint8_t ch);

// Bead pico-link-rmp (VT4a.1): directly overwrites the stored feature-unit
// volume for channel `ch`, bypassing the normal FU SET request path --
// i.e. simulates the DEVICE deciding a new volume (as VT4/AVRCP will),
// not the host writing one. Does not itself notify the host; pair with
// pl_usb_audio_send_fu_status_interrupt() to make macOS re-read it. No-op
// if `ch` is out of range. `raw` is clamped to the declared GET_RANGE
// (-12700..0); out-of-range values would make GET_CUR report something
// GET_RANGE says is impossible, which is exactly the kind of
// self-contradictory device state this bead is trying to avoid asking
// macOS to react to.
void pl_usb_audio_fu_set_volume(uint8_t ch, int16_t raw);

// Current stored mute flag (host's raw bCur: 0 or 1, per
// audio_control_cur_1_t) for channel `ch`. Returns 0 if `ch` is out of
// range.
int8_t pl_usb_audio_fu_mute(uint8_t ch);

// Highest channel index this device's feature unit accepts (master + N
// audio channels) -- i.e. valid `ch` for the two accessors above is
// 0..pl_usb_audio_fu_channel_count()-1.
uint8_t pl_usb_audio_fu_channel_count(void);

// Enables/disables "VOL WATCH" mode. Does not itself log anything --
// debug_remote.c's poll (thread context, once per superloop iteration)
// checks this flag and, when set, watches pl_usb_audio_fu_set_calls() for
// changes and publishes the current fu_volume[]/fu_mute[] snapshot via
// pl_prio.h's non-starvable slot 4 when it does. See usb_audio.c's doc
// comment on s_watch_enabled for why logging directly from this file's
// 0xC0 IRQ callbacks via pl_log() was tried first and rejected (measured
// unreliable under log-ring congestion).
void pl_usb_audio_set_watch(bool enabled);
bool pl_usb_audio_watch_enabled(void);

// --- Bead pico-link-2ue (VT4a): UAC2 status interrupt endpoint risk gate ---
// debug_remote.c's "VOL INT" console command calls this directly (thread
// context) to send ONE feature-unit-volume-changed status packet on the AC
// interrupt endpoint and observe whether macOS reacts (its own output
// slider moving, and/or a GET_CUR/GET_RANGE follow-up bumping
// pl_usb_audio_fu_get_calls()). Does NOT take pl_usb_lock_try() itself --
// its only caller (pl_debug_remote_poll()) already holds pl_usb_mutex for
// its whole body, and pl_usb_mutex is non-recursive, so a second
// mutex_try_enter() from the same thread context would deadlock-by-false
// every time (measured on this bead's first revision). A future caller
// OUTSIDE that locked region must take the lock itself first. Returns
// false if TinyUSB rejected the send (endpoint not ready / already has a
// transfer pending) -- never blocks.
bool pl_usb_audio_send_fu_status_interrupt(void);

// Cumulative count of pl_usb_audio_send_fu_status_interrupt() calls that
// TinyUSB actually accepted (tud_audio_int_n_write() returned true), for
// "VOL INT" to report back to the console.
uint32_t pl_usb_audio_int_sent(void);

// Cumulative count of tud_audio_int_done_cb firings -- confirms the status
// packet was actually transmitted on the wire, not just accepted into
// TinyUSB's endpoint buffer.
uint32_t pl_usb_audio_int_done(void);

// --- USB microphone (bead pico-link-1q4u.5, implemented in usb_mic.c) ---
// The host sees a second UAC2 function (interfaces 8/9): 16 kHz mono 16-bit.
// The API exists in every build; with PL_USB_MIC=0 (no mic enumerated) it is
// inert: never open, accepts nothing.
//
// Feeding contract: ONE producer, any core 0 context (thread or IRQ), never
// blocks. Write 16 kHz samples as they arrive (mSBC frames of 120 are fine);
// the USB side primes at 15 ms, tracks the producer's clock with 15/16/17
// sample frames, and drops the oldest audio past 40 ms. When nothing feeds it
// the host receives zeros. Host mute/gain is applied on this side.
#define PL_USB_MIC_SAMPLE_RATE 16000u

// True while the host has the mic's streaming alt setting open (an app is
// recording) and the bus is up.
bool pl_usb_mic_open(void);

// Returns samples accepted. 0 when the mic is not open (the audio is simply
// discarded -- nothing stale is queued for the next recording) or while the
// debug test tone owns the ring.
size_t pl_usb_mic_write(const int16_t *samples, size_t n);

typedef struct {
    uint32_t opens;     // times the host selected alt 1
    uint32_t frames;    // IN packets loaded
    uint32_t underruns; // ran dry while fed
    uint32_t trimmed;   // stale samples discarded
    uint32_t dropped;   // samples refused, ring full
    bool open;
    bool muted;         // host mute

    // --- Bead pico-link-1q4u.11: DELIVERY instrumentation -----------------
    // Everything above this line is ring-level and reads 0 during the
    // intermittent-capture failure (measured by Tess, n=5 recordings). The
    // failure is in packet DELIVERY TIMING, which nothing above can see, so
    // these exist. All of them are zeroed on every alt-1 open EXCEPT opens,
    // so one recording == one clean window.
    uint32_t sof_open;    // SOF interrupts seen while alt 1 was selected (denominator)
    uint32_t sof_got;     // SOFs where a new IN packet had been loaded since the previous SOF
    uint32_t sof_miss_avail;   // no load AND the EP 0x86 buffer was still armed -> host did not poll
    uint32_t sof_miss_unavail; // no load AND the buffer was NOT armed -> WE lost the frame
    uint32_t gap_late;    // inter-load gaps > 1500 us: one USB frame skipped
    uint32_t gap_late2;   // inter-load gaps > 2500 us: two or more frames skipped
    uint32_t gap_max_us;  // worst inter-load gap
    uint32_t pkt15;       // servo emitted a 15-sample frame
    uint32_t pkt17;       // servo emitted a 17-sample frame (pkt16 = frames - pkt15 - pkt17)
    uint32_t fill_min;    // ring fill at load time, minimum
    uint32_t fill_max;    // ring fill at load time, maximum
    uint32_t double_arm;  // rp2040_usb.c arm-over-armed races on EP 0x86 IN (patch 01)
    uint32_t inactive;    // stale completions on EP 0x86 IN (patch 02)
    uint32_t fast_skips;  // usb_pump.c: XFER_COMPLETE-pended tud_task() skipped, pl_usb_mutex held

    // --- Bead pico-link-1q4u.11 round 2: CUMULATIVE, never reset by an open -
    // WHY: measured 2026-12-07, the host's own words -- IOUSBHostFamily logs
    // "AppleUSBIORequest::complete: ... endpoint 0x86: status 0xe00002ed
    // (transaction error)" and AppleUSBAudioStream::processRead resets the
    // engine for any status outside {Success, Underrun, Overrun, Aborted}.
    // The reset ABORTS the pipe and re-selects alt 1, so every counter above
    // is zeroed by the very event we are trying to see. These are not.
    uint32_t cum_sof;          // SOFs while alt 1, all opens
    uint32_t cum_miss_avail;   // sof_miss_avail, all opens
    uint32_t cum_miss_unavail; // sof_miss_unavail, all opens: frames where EP 0x86 could not answer
    uint32_t unarmed_runs;     // maximal runs of consecutive unarmed SOFs
    uint32_t unarmed_max;      // longest such run, in SOFs
    // WHERE in the open the unarmed frames fall. If they sit in the first few
    // SOFs after alt 1 they are a STREAM-START race (and every engine reset
    // re-opens alt 1, so the failure is self-sustaining); if they are spread
    // they are steady-state re-arm latency. Cumulative, all opens.
    uint32_t unarmed_at_le5;   // unarmed SOF with sof_open <= 5
    uint32_t unarmed_at_le50;  // 5 < sof_open <= 50
    uint32_t unarmed_at_gt50;  // sof_open > 50
    uint32_t unarmed_first;    // sof_open of the first unarmed SOF of THIS open (0 = none)
    // WHY the re-arm was late. At each unarmed-run start: had
    // pl_usb_pump_worker_irq dropped a completion-pended run (fast_skips)
    // since the last load? Cumulative. ug = us since the last load at the
    // most recent unarmed SOF, i.e. the re-arm latency at the moment of
    // failure.
    uint32_t unarmed_with_fs;
    uint32_t unarmed_no_fs;
    uint32_t unarmed_gap_us;
    // Bead pico-link-1q4u.11, THE FIX: frames loaded from true USB ISR
    // context this open (sdk-patches/07) -- should equal `frames` once the
    // open is past its first frame, and reads 0 if the patch is missing or
    // PL_USB_MIC_XFER_ISR is off. arm_fail is cumulative since boot (the
    // usbd_edpt_xfer failure that falls back to the task-context path).
    uint32_t isr_loads;
    uint32_t arm_fail;
    // Feature Unit GET and SET requests answered since boot (bead
    // pico-link-a74u): a stalled or never-sent request leaves them at 0.
    uint32_t fu_get;
    uint32_t fu_set;
} PlUsbMicStats;
void pl_usb_mic_stats(PlUsbMicStats *out);

#ifdef PL_DEBUG_REMOTE
// Feeds a -12 dBFS sine of `hz` into the mic (0 = off), in 120-sample bursts
// paced by the local clock, i.e. the way SCO audio will arrive.
void pl_usb_mic_set_test_tone(uint32_t hz);
#endif

#endif // PICO_LINK_USB_AUDIO_H
