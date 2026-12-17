// Pico Link firmware -- M3: UAC2 speaker application logic.
//
// Own code (see usb_audio.h's provenance note -- the callback SHAPES here
// mirror what every TinyUSB UAC2 example does, since these callback
// signatures are dictated by TinyUSB's audio class driver, but the bodies
// are written fresh for this project's minimal M3 scope: one fixed format,
// no I2S/LDAC consumer yet -- draining the FIFO into a scratch buffer and
// counting bytes IS the "consumer" for this milestone, matching the bead's
// scope boundary (audio arriving and being verifiably correct, not fed
// anywhere yet).

#include <string.h>

#include "device/usbd_pvt.h" // usbd_edpt_busy -- bead pico-link-okx D9
#include "tusb.h"

#include "pcm_ring.h"
#include "rate_switch_logic.h"
#include "uac1_status_logic.h"
#include "uac_req_logic.h"
#include "usb_class.h"
#include "usb_audio.h"
#include "usb_descriptors.h"
#include "usb_mic.h"
#include "volume.h" // pl_volume_notify_host_raw -- T3 (pico-link-4v2.3)

// EP1 OUT, the isochronous audio endpoint -- matches usb_descriptors.c's
// EPNUM_AUDIO_OUT and usb_pump.c's PL_EP_AUDIO_OUT (bead pico-link-okx D9).
#define PL_EP_AUDIO_OUT 0x01u

//--------------------------------------------------------------------+
// State
//--------------------------------------------------------------------+
// Bead pico-link-f1rf.4: the one rate this boot's class offers (48000, or 96000
// in the Hi-res class). `current_sample_rate` is 0 until the host SETs one, and
// reads as the class rate until then.
static uint32_t current_sample_rate;

// Bead pico-link-f1rf.16.2: the runtime ring-rate switch's latch/serve state
// (rate_switch_logic.h). Seeded by pl_usb_audio_rate_init() once main() has set
// the boot ring rate; until then cur_hz is 0 and every latch is a real change.
static pl_rate_sw_t s_rate_sw;
// Bead pico-link-f1rf.16.3: rate_mismatch diagnostic (see uac_req_logic.h):
// packets whose size says the other rate than the ring is at.
static volatile uint32_t s_rate_mismatch;

// +1 for the master channel (channel 0), per UAC2 feature unit convention.
static int8_t fu_mute[CFG_TUD_AUDIO_FUNC_1_N_CHANNELS_RX + 1];
static int16_t fu_volume[CFG_TUD_AUDIO_FUNC_1_N_CHANNELS_RX + 1];

static volatile bool streaming = false;
static volatile uint32_t pcm_bytes_total = 0;
static volatile uint32_t packet_count = 0;

// Bead pico-link-4v2.1 (VT1, volume-sync risk gate): "VOL WATCH" toggle.
// Plain volatile flag, no locking -- the only writer is debug_remote.c's
// thread-context console handler. The reader is ALSO thread context
// (debug_remote.c's poll, once per superloop iteration -- see that file):
// logging from inside this file's 0xC0 IRQ callbacks via pl_log() was
// tried first and measured unreliable under this firmware's background
// log-ring congestion (log_drops in the tens of thousands within seconds
// of boot, pl_prio.h's module doc measured the same thing for other
// counters). Polling fu_set_calls()'s counter from thread context and
// publishing through pl_prio.h's spare slot 4 (thread-context-only by
// that module's own contract) is the reliable path -- see debug_remote.c.
static volatile bool s_watch_enabled = false;

// --- Instrumentation (bead pico-link-icb probe 2): lightweight integer
// counters only -- no printf/vsnprintf here, this file's callbacks run
// inside the 0xC0 worker IRQ via tud_task() (pl_usb_pump_worker_irq).
// Answers whether SET_INTERFACE (for ANY interface, matching or not) or
// any audio control-entity request ever arrives at all, before trusting
// packet_count==0 as evidence the streaming alt-setting was never
// selected. See pl_usb_pump_report for where these get surfaced.
static volatile uint32_t s_set_itf_calls;
static volatile uint8_t s_last_set_itf; // last wIndex low byte seen, any interface
static volatile uint8_t s_last_set_alt; // last wValue low byte seen, any interface
static volatile uint32_t s_fu_get_calls;
static volatile uint32_t s_fu_set_calls;

// --- Instrumentation (bead pico-link-icb probe 3, revision 2 of the fix):
// same rules as above -- plain volatile increments only, no formatting in
// this file's callbacks (they run inside the 0xC0 worker IRQ). These prove
// (a) the streaming alt setting 1 is actually selected, not just that SOME
// SET_INTERFACE arrived, and (b) that the feedback endpoint fixed in this
// revision is actually being serviced once alt 1 opens.
static volatile uint32_t s_set_itf_alt1_calls; // SET_INTERFACE(ITF_NUM_AUDIO_STREAMING, 1) specifically -- primary pass criterion
static volatile uint32_t s_clock_set_calls;    // clock_set_request calls -- does macOS ever set the rate?
static volatile uint32_t s_clk_get_freq_cur;   // clock_get_request, AUDIO_CS_CTRL_SAM_FREQ / AUDIO_CS_REQ_CUR
static volatile uint32_t s_clk_get_freq_range; // clock_get_request, AUDIO_CS_CTRL_SAM_FREQ / AUDIO_CS_REQ_RANGE
static volatile uint32_t s_clk_get_valid;      // clock_get_request, AUDIO_CS_CTRL_CLK_VALID
// Bead pico-link-ycm2.7.2: s_fb_done/tud_audio_fb_done_cb/
// tud_audio_feedback_params_cb are REMOVED here -- there is no feedback
// endpoint at all any more (design comment on pico-link-ycm2.7, sec 3/4),
// so there is nothing for a feedback-transfer-completed counter to count.
// The prior history (s_fb_sends/tud_audio_feedback_interval_isr found
// structurally dead by Ada, then tud_audio_fb_done_cb added as the
// replacement "is the host consuming our feedback" signal -- bead
// pico-link-pbv/pico-link-6vv C2-8) is moot now that the feedback mechanism
// itself is gone.

// --- Instrumentation (bead pico-link-okx D7/D9). Plain volatile increments
// only, same rule as everything else in this file's callbacks (0xC0 worker
// IRQ context via tud_task()). ---
static volatile uint32_t s_rx_bytes_total; // D7: sum of n_bytes_received, EVERY packet -- feeds the sof_isr/packets/rx_bytes conservation table
static volatile uint32_t s_rx_short_packets; // D7: packets where n_bytes_received != pl_pcm_bytes_per_ms() (one full 1ms 16-bit/stereo packet at the ring rate; 192 at 48kHz)
static volatile uint32_t s_ep_out_busy_at_alt1_entry; // D9: usbd_edpt_busy(EP1 OUT) was already true the moment alt 1 was selected -- non-fatal capture of the panic precondition

// --- Instrumentation (bead pico-link-2ue, VT4a): UAC2 status interrupt EP
// risk gate. Plain counters, same convention as the rest of this file.
static volatile uint32_t s_int_sent;  // tud_audio_int_n_write() accepted the send
static volatile uint32_t s_int_done;  // tud_audio_int_done_cb fired -- confirmed on the wire

//--------------------------------------------------------------------+
// Clock entity (UAC2_ENTITY_CLOCK)
//--------------------------------------------------------------------+
static bool clock_get_request(uint8_t rhport, audio_control_request_t const *request) {
    if (request->bControlSelector == AUDIO_CS_CTRL_SAM_FREQ) {
        if (request->bRequest == AUDIO_CS_REQ_CUR) {
            s_clk_get_freq_cur++;
            audio_control_cur_4_t cur = {(int32_t)tu_htole32(pl_usb_audio_sample_rate())};
            return tud_audio_buffer_and_schedule_control_xfer(rhport, (tusb_control_request_t const *)request, &cur, sizeof(cur));
        }
        if (request->bRequest == AUDIO_CS_REQ_RANGE) {
            s_clk_get_freq_range++;
            // One subrange {48000} without the 96 kHz setting (byte for byte what shipped),
            // two {48000}, {96000} with it (bead pico-link-f1rf.16.3).
            const uint16_t n = pl_usb_hires_offered() ? 2u : 1u;
            audio_control_range_4_n_t(2) range = {.wNumSubRanges = tu_htole16(n)};
            for (uint16_t i = 0; i < n; i++) {
                const int32_t hz = i == 0 ? (int32_t)pl_usb_uac_rate_hz() : 96000;
                range.subrange[i].bMin = tu_htole32(hz);
                range.subrange[i].bMax = tu_htole32(hz);
                range.subrange[i].bRes = 0;
            }
            return tud_audio_buffer_and_schedule_control_xfer(rhport, (tusb_control_request_t const *)request, &range,
                                                              (uint16_t)(sizeof(uint16_t) + n * sizeof(range.subrange[0])));
        }
    } else if (request->bControlSelector == AUDIO_CS_CTRL_CLK_VALID && request->bRequest == AUDIO_CS_REQ_CUR) {
        s_clk_get_valid++;
        audio_control_cur_1_t cur_valid = {.bCur = 1};
        return tud_audio_buffer_and_schedule_control_xfer(rhport, (tusb_control_request_t const *)request, &cur_valid, sizeof(cur_valid));
    }
    return false;
}

static bool clock_set_request(uint8_t rhport, audio_control_request_t const *request, uint8_t const *buf) {
    (void)rhport;
    s_clock_set_calls++;
    if (request->bRequest != AUDIO_CS_REQ_CUR || request->bControlSelector != AUDIO_CS_CTRL_SAM_FREQ) {
        return false;
    }
    if (request->wLength != sizeof(audio_control_cur_4_t)) {
        return false;
    }
    // With the 96 kHz setting on, 48000 and 96000 are on offer: both are accepted and latched
    // into the ring-rate switch, anything else STALLs. Without it the class offers 48000 only
    // and nothing is latched (uac_req_logic.h pl_uac_speaker_rate_set).
    const uint32_t rate = (uint32_t)((audio_control_cur_4_t const *)buf)->bCur;
    const pl_uac_rate_act_t act = pl_uac_speaker_rate_set(pl_usb_hires_offered(), false, rate);
    if (act == PL_UAC_RATE_STALL) {
        return false;
    }
    current_sample_rate = rate;
    if (act == PL_UAC_RATE_ACCEPT_LATCH) {
        (void)pl_usb_audio_host_rate_changed(rate);
    }
    return true;
}

//--------------------------------------------------------------------+
// Feature unit entity (UAC2_ENTITY_FEATURE_UNIT) -- mute/volume
//--------------------------------------------------------------------+
static bool feature_unit_reply(uint8_t rhport, audio_control_request_t const *request, void *data, uint16_t len) {
    return tud_audio_buffer_and_schedule_control_xfer(rhport, (tusb_control_request_t const *)request, data, len);
}

static bool feature_unit_get_request(uint8_t rhport, audio_control_request_t const *request) {
    s_fu_get_calls++;
    uint8_t ch = request->bChannelNumber;
    if (!pl_uac_fu_channel_ok(pl_usb_is_uac1(), ch, CFG_TUD_AUDIO_FUNC_1_N_CHANNELS_RX)) {
        return false;
    }
    pl_uac_op_t op = pl_uac_classify(pl_usb_is_uac1(), true, request->bRequest);
    if (request->bControlSelector == AUDIO_FU_CTRL_MUTE && op == PL_UAC_OP_GET_CUR) {
        audio_control_cur_1_t cur = {.bCur = fu_mute[ch]};
        return feature_unit_reply(rhport, request, &cur, sizeof(cur));
    }
    if (request->bControlSelector == AUDIO_FU_CTRL_VOLUME) {
        // Bead pico-link-4v2.2 (VT2), design sec 5: bMin=-12700,
        // bRes=100 gives exactly 127 steps, a BIJECTION with AVRCP's
        // 0..127 absolute-volume domain (volume.c's canonical
        // domain), which is what makes the domain round-trip
        // idempotent (design sec 4.1's termination proof depends on
        // it). Was bMin=-12800/bRes=256 (51 steps against AVRCP's 128
        // -- non-bijective). This is a class-specific GET_RANGE
        // response value, not part of the enumeration descriptor blob
        // in usb_descriptors.h -- same byte length, same interface
        // layout, no alt-setting change, so it carries none of that
        // file's enumeration/alt-setting risk history. VT1
        // (pico-link-4v2.1) measured macOS sending bCur as an exact
        // multiple of whatever bRes we declare with no off-grid
        // values against the OLD range, which is the load-bearing
        // assumption behind this change -- see that bead's RESULTS
        // comment. UAC2 answers one RANGE; UAC1 asks for MIN, MAX and
        // RES separately (uac_req_logic.h's constants).
        if (op == PL_UAC_OP_GET_RANGE) {
            audio_control_range_2_n_t(1) range = {
                .wNumSubRanges = tu_htole16(1),
                .subrange[0] = {.bMin = tu_htole16((int16_t)PL_UAC_VOLUME_MIN), .bMax = tu_htole16(PL_UAC_VOLUME_MAX), .bRes = tu_htole16(PL_UAC_VOLUME_RES)},
            };
            return feature_unit_reply(rhport, request, &range, sizeof(range));
        }
        int16_t value;
        if (!pl_uac_fu_volume_value(op, fu_volume[ch], PL_UAC_VOLUME_MIN, PL_UAC_VOLUME_MAX,
                                    PL_UAC_VOLUME_RES, &value)) {
            return false;
        }
        audio_control_cur_2_t cur = {.bCur = tu_htole16(value)};
        return feature_unit_reply(rhport, request, &cur, sizeof(cur));
    }
    return false;
}

static bool feature_unit_set_request(uint8_t rhport, audio_control_request_t const *request, uint8_t const *buf) {
    (void)rhport;
    s_fu_set_calls++;
    uint8_t ch = request->bChannelNumber;
    if (!pl_uac_fu_channel_ok(pl_usb_is_uac1(), ch, CFG_TUD_AUDIO_FUNC_1_N_CHANNELS_RX) ||
        pl_uac_classify(pl_usb_is_uac1(), false, request->bRequest) != PL_UAC_OP_SET_CUR) {
        return false;
    }
    if (request->bControlSelector == AUDIO_FU_CTRL_MUTE && request->wLength == sizeof(audio_control_cur_1_t)) {
        fu_mute[ch] = ((audio_control_cur_1_t const *)buf)->bCur;
        return true;
    }
    if (request->bControlSelector == AUDIO_FU_CTRL_VOLUME && request->wLength == sizeof(audio_control_cur_2_t)) {
        fu_volume[ch] = ((audio_control_cur_2_t const *)buf)->bCur;
        // T3 (pico-link-4v2.3), design sec 2/9: the real host->volume.c
        // edge. Only channel 0 (master) -- VT4a.1 (pico-link-rmp) measured
        // macOS writing fu_volume[0] on a host slider move, never a
        // per-channel index; volume.c's canonical value is a single
        // number, not per-channel. This callback runs inside
        // tud_task()/pl_usb_pump_worker_irq, the 0xC0 worker IRQ
        // (design sec 2's context table) -- pl_volume_notify_host_raw is
        // IRQ-safe by contract (volume.h).
        if (ch == 0) {
            pl_volume_notify_host_raw(fu_volume[0]);
        }
        return true;
    }
    return false;
}

//--------------------------------------------------------------------+
// TinyUSB audio class driver entry points
//--------------------------------------------------------------------+
bool tud_audio_get_req_entity_cb(uint8_t rhport, tusb_control_request_t const *p_request) {
    audio_control_request_t const *request = (audio_control_request_t const *)p_request;
#if PL_USB_MIC
    // Entity IDs are per function: route by interface before looking at them.
    if (request->bInterface == ITF_NUM_MIC_CONTROL) {
        return pl_usb_mic_get_req(rhport, p_request);
    }
#endif
    pl_usb_class_note_audio_request(); // speaker function: a trial's commit signal
    if (request->bEntityID == UAC2_ENTITY_CLOCK) {
        return clock_get_request(rhport, request);
    }
    if (request->bEntityID == UAC2_ENTITY_FEATURE_UNIT) {
        return feature_unit_get_request(rhport, request);
    }
    return false;
}

bool tud_audio_set_req_entity_cb(uint8_t rhport, tusb_control_request_t const *p_request, uint8_t *buf) {
    audio_control_request_t const *request = (audio_control_request_t const *)p_request;
#if PL_USB_MIC
    if (request->bInterface == ITF_NUM_MIC_CONTROL) {
        return pl_usb_mic_set_req(rhport, p_request, buf);
    }
#endif
    pl_usb_class_note_audio_request();
    if (request->bEntityID == UAC2_ENTITY_FEATURE_UNIT) {
        return feature_unit_set_request(rhport, request, buf);
    }
    if (request->bEntityID == UAC2_ENTITY_CLOCK) {
        return clock_set_request(rhport, request, buf);
    }
    return false;
}

// UAC1 puts the sample rate on the streaming endpoint. Without the 96 kHz setting we
// declare one rate per endpoint and no control, so a conforming host never asks;
// answer anyway, with the rate of the endpoint asked about (wIndex low byte). With it
// the speaker endpoint declares the sampling-frequency control and two rates: GET_CUR
// answers the live rate, SET_CUR accepts 48000/96000 and latches into the ring-rate
// switch (bead pico-link-f1rf.16.3); the mic stays 16000. In UAC2 mode both return
// false, as TinyUSB's weak defaults do.
_Static_assert(PL_UAC_MIC_SAMPLE_RATE == PL_USB_MIC_SAMPLE_RATE, "one mic sample rate");
bool tud_audio_get_req_ep_cb(uint8_t rhport, tusb_control_request_t const *p_request) {
    if (!pl_usb_is_uac1()) {
        return false;
    }
    pl_usb_class_note_audio_request();
    uint32_t rate = pl_uac1_ep_rate_cur(TU_U16_LOW(p_request->wIndex), pl_usb_audio_sample_rate());
    if (rate == 0 || p_request->bRequest != 0x81 || TU_U16_HIGH(p_request->wValue) != 0x01) {
        return false;
    }
    uint8_t hz[3] = {(uint8_t)rate, (uint8_t)(rate >> 8), (uint8_t)(rate >> 16)};
    return tud_audio_buffer_and_schedule_control_xfer(rhport, p_request, hz, sizeof(hz));
}

bool tud_audio_set_req_ep_cb(uint8_t rhport, tusb_control_request_t const *p_request, uint8_t *buf) {
    (void)rhport;
    if (!pl_usb_is_uac1()) {
        return false;
    }
    pl_usb_class_note_audio_request();
    const uint8_t ep = TU_U16_LOW(p_request->wIndex);
    if (ep == PL_UAC_SPEAKER_EP) {
        uint32_t rate;
        if (!pl_uac1_ep_freq_parse(p_request->bRequest, TU_U16_HIGH(p_request->wValue), p_request->wLength, buf, &rate)) {
            return false;
        }
        const pl_uac_rate_act_t act = pl_uac_speaker_rate_set(pl_usb_hires_offered(), true, rate);
        if (act == PL_UAC_RATE_STALL) {
            return false;
        }
        current_sample_rate = rate;
        if (act == PL_UAC_RATE_ACCEPT_LATCH) {
            (void)pl_usb_audio_host_rate_changed(rate);
        }
        return true;
    }
    return pl_uac1_ep_freq_set_ok(p_request->bRequest, TU_U16_HIGH(p_request->wValue), p_request->wLength, buf,
                                  pl_uac1_ep_rate(ep));
}

bool tud_audio_set_itf_cb(uint8_t rhport, tusb_control_request_t const *p_request) {
    (void)rhport;
    uint8_t itf = tu_u16_low(tu_le16toh(p_request->wIndex));
    uint8_t alt = tu_u16_low(tu_le16toh(p_request->wValue));
    // Record regardless of match -- bead pico-link-icb probe 2 needs to
    // know whether SET_INTERFACE arrives for ANY interface at all, not
    // just the one we expect.
    s_set_itf_calls++;
    s_last_set_itf = itf;
    s_last_set_alt = alt;
#if PL_USB_MIC
    if (itf == ITF_NUM_MIC_STREAMING) {
        pl_usb_mic_set_alt(alt);
    }
#endif
    if (itf == ITF_NUM_AUDIO_STREAMING) {
        streaming = (alt != 0);
        if (alt == 1) {
            // Bead pico-link-icb revision 2, primary pass criterion: this is
            // specifically the streaming alt setting being selected, not
            // just any SET_INTERFACE for any interface (s_set_itf_calls
            // above already covers that broader question).
            s_set_itf_alt1_calls++;
            // Bead pico-link-okx D9: non-fatal capture of the panic
            // precondition (rp2040_usb.c:108's "ep %02X was already
            // available", guarded by if (ep->active) in
            // hw_endpoint_xfer_start) at the one other site besides the
            // steady-state worker tick where an arm is attempted -- alt-1
            // entry itself. Andreas's crashed board and Ruby's earlier
            // round-3 panic both happened at/near this transition.
            if (usbd_edpt_busy(rhport, PL_EP_AUDIO_OUT)) {
                s_ep_out_busy_at_alt1_entry++;
            }
        }
    }
    return true;
}

bool tud_audio_set_itf_close_EP_cb(uint8_t rhport, tusb_control_request_t const *p_request) {
    (void)rhport;
    uint8_t itf = tu_u16_low(tu_le16toh(p_request->wIndex));
    uint8_t alt = tu_u16_low(tu_le16toh(p_request->wValue));
    if (itf == ITF_NUM_AUDIO_STREAMING && alt == 0) {
        streaming = false;
    }
    return true;
}

// Bead pico-link-ycm2.7.2: tud_audio_feedback_params_cb and
// tud_audio_fb_done_cb are REMOVED -- there is no feedback endpoint (see
// usb_descriptors.h) so TinyUSB never calls either; with
// CFG_TUD_AUDIO_ENABLE_FEEDBACK_EP 0 they would not even compile (both are
// behind that #if in audio_device.c/h). Their history: M3 shipped
// AUDIO_FEEDBACK_METHOD_FIFO_COUNT, fatal once a real PCM consumer existed
// (bead pico-link-cz0.5.2); that became AUDIO_FEEDBACK_METHOD_DISABLED plus
// an application-computed tud_audio_fb_set() (design sec 2.1); step 1 of
// this bead (pico-link-ycm2.7.1) moved the rate-matching math to
// drain_servo.c and pinned the feedback value to a constant nominal rate;
// step 2 (this bead) deletes the feedback mechanism entirely.

// Fires once per received isochronous OUT packet, before this file's own
// drain loop below reads the bytes out -- see usb_audio.h's doc comment
// on pl_usb_audio_packet_count. Called by TinyUSB's audio class driver
// from inside tud_task(), i.e. from within the bd pico-link-tfj 0xC0
// worker IRQ.
bool tud_audio_rx_done_pre_read_cb(uint8_t rhport, uint16_t n_bytes_received, uint8_t func_id, uint8_t ep_out, uint8_t cur_alt_setting) {
    (void)rhport;
    (void)func_id;
    (void)ep_out;
    (void)cur_alt_setting;
    packet_count++;
    // Bead pico-link-okx D7: was previously discarded here. 192 bytes = 48
    // stereo 16-bit sample-frames = one full 1ms UAC2 packet at 48kHz --
    // see the bead's CORRECTION 2 for why "short packets" (macOS reducing
    // its own send size) and "missing whole packets" (an unarmed endpoint)
    // are mutually exclusive explanations this counter tells apart.
    s_rx_bytes_total += n_bytes_received;
    // Bead pico-link-f1rf.3: one nominal 1 ms packet at the ring rate
    // (192 B at 48 kHz, 384 at 96 kHz), not a literal.
    if (pl_rate_sw_switching(&s_rate_sw)) {
        // f1rf.16.2: this packet is dropped (pl_usb_audio_task below), and its
        // size means nothing against the ring's rate while that rate moves.
        s_rate_sw.drops++;
    } else {
        if (n_bytes_received != pl_pcm_bytes_per_ms()) {
            s_rx_short_packets++;
        }
        if (pl_uac_packet_rate_mismatch(n_bytes_received, pl_pcm_rate_hz())) {
            s_rate_mismatch++;
        }
    }
    return true;
}

//--------------------------------------------------------------------+
// Application-facing API
//--------------------------------------------------------------------+
// Bead pico-link-tfj: called from the 0xC0 worker IRQ
// (pl_usb_pump_worker_irq), right after tud_task(), instead of once per
// superloop iteration -- the drain has to keep pace with the ~1ms re-arm
// deadline, not the render loop's frame time. See usb_pump.h's module doc.
void pl_usb_audio_task(void) {
    uint16_t avail = tud_audio_available();
    if (avail == 0) {
        return;
    }
    static uint8_t scratch[256];
    while (avail > 0) {
        uint16_t chunk = avail > sizeof(scratch) ? (uint16_t)sizeof(scratch) : avail;
        uint16_t n = tud_audio_read(scratch, chunk);
        pcm_bytes_total += n;
        if (pl_rate_sw_switching(&s_rate_sw)) {
            // Bead pico-link-f1rf.16.2: a ring-rate switch is pending or being
            // applied (the packets belong to the old rate, the new one, or a mix).
            // Drain the FIFO so it does not back up, push nothing: the ring is
            // flushed by the switch anyway, and the producer must not touch it
            // while core0 changes its mask under it. Counted per packet in
            // tud_audio_rx_done_pre_read_cb.
            if (n < chunk) {
                break;
            }
            avail = tud_audio_available();
            continue;
        }
        // Feed the USB<->Bluetooth PCM ring so a future consumer (M4's A2DP
        // media timer) can drain it -- nothing drains it yet in M3, see
        // pl_pcm_push's doc comment on frame-granular drop-when-full.
        pl_pcm_push(scratch, n);
        if (n < chunk) {
            break;
        }
        avail = tud_audio_available();
    }
}

// Bead pico-link-ycm2.7.2: pl_usb_audio_feedback_task and
// PL_FB_NOMINAL_Q16 are REMOVED. Step 1 (pico-link-ycm2.7.1) had already
// moved the real rate-matching math to drain_servo.c and left this function
// pinning the feedback value to a constant nominal rate so pacing
// regressions would show up separately from enumeration; now that the
// feedback endpoint itself is gone (design sec 4), there is nothing left
// for it to pin -- tud_audio_fb_set no longer exists with
// CFG_TUD_AUDIO_ENABLE_FEEDBACK_EP 0. usb_pump.c no longer calls this.

void pl_usb_audio_detach_reset(void) {
    streaming = false;
}

bool pl_usb_audio_streaming(void) {
    return streaming;
}

uint32_t pl_usb_audio_pcm_bytes_total(void) {
    return pcm_bytes_total;
}

// ---- Bead pico-link-f1rf.16.2: runtime ring-rate switch (see usb_audio.h) ----
void pl_usb_audio_rate_init(uint32_t applied_hz) {
    pl_rate_sw_init(&s_rate_sw, applied_hz);
}

bool pl_usb_audio_host_rate_changed(uint32_t hz) {
    return pl_rate_sw_latch(&s_rate_sw, hz);
}

uint32_t pl_usb_audio_rate_take(uint32_t *seq) {
    return pl_rate_sw_take(&s_rate_sw, seq);
}

void pl_usb_audio_rate_done(uint32_t seq, uint32_t hz) {
    pl_rate_sw_done(&s_rate_sw, seq, hz);
}

void pl_usb_audio_rate_note_gap(uint32_t host_idle_ms, uint32_t fw_prime_ms) {
    pl_rate_sw_note_gap(&s_rate_sw, host_idle_ms, fw_prime_ms);
}

void pl_usb_audio_rate_stats(pl_usb_audio_rate_stats_t *out) {
    out->switches = s_rate_sw.switches;
    out->same_rate = s_rate_sw.same_rate;
    out->rejected = s_rate_sw.rejected;
    out->drops = s_rate_sw.drops;
    out->last_gap_ms = s_rate_sw.last_gap_ms;
    out->max_gap_ms = s_rate_sw.max_gap_ms;
    out->last_host_idle_ms = s_rate_sw.last_host_idle_ms;
    out->max_host_idle_ms = s_rate_sw.max_host_idle_ms;
    out->last_fw_prime_ms = s_rate_sw.last_fw_prime_ms;
    out->max_fw_prime_ms = s_rate_sw.max_fw_prime_ms;
    out->rate_mismatch = s_rate_mismatch;
    out->switching = pl_rate_sw_switching(&s_rate_sw);
}

uint32_t pl_usb_audio_sample_rate(void) {
    return current_sample_rate != 0u ? current_sample_rate : pl_usb_uac_rate_hz();
}

uint32_t pl_usb_audio_packet_count(void) {
    return packet_count;
}

uint32_t pl_usb_audio_set_itf_calls(void) {
    return s_set_itf_calls;
}

uint8_t pl_usb_audio_last_set_itf(void) {
    return s_last_set_itf;
}

uint8_t pl_usb_audio_last_set_alt(void) {
    return s_last_set_alt;
}

uint32_t pl_usb_audio_fu_get_calls(void) {
    return s_fu_get_calls;
}

uint32_t pl_usb_audio_fu_set_calls(void) {
    return s_fu_set_calls;
}

uint32_t pl_usb_audio_set_itf_alt1_calls(void) {
    return s_set_itf_alt1_calls;
}

uint32_t pl_usb_audio_clock_set_calls(void) {
    return s_clock_set_calls;
}

uint32_t pl_usb_audio_clk_get_freq_cur(void) {
    return s_clk_get_freq_cur;
}

uint32_t pl_usb_audio_clk_get_freq_range(void) {
    return s_clk_get_freq_range;
}

uint32_t pl_usb_audio_clk_get_valid(void) {
    return s_clk_get_valid;
}

uint32_t pl_usb_audio_rx_bytes_total(void) {
    return s_rx_bytes_total;
}

uint32_t pl_usb_audio_rx_short_packets(void) {
    return s_rx_short_packets;
}

uint32_t pl_usb_audio_ep_out_busy_at_alt1_entry(void) {
    return s_ep_out_busy_at_alt1_entry;
}

// Bead pico-link-4v2.1 (VT1, volume-sync risk gate).
int16_t pl_usb_audio_fu_volume(uint8_t ch) {
    if (ch >= CFG_TUD_AUDIO_FUNC_1_N_CHANNELS_RX + 1) {
        return 0;
    }
    return fu_volume[ch];
}

int8_t pl_usb_audio_fu_mute(uint8_t ch) {
    if (ch >= CFG_TUD_AUDIO_FUNC_1_N_CHANNELS_RX + 1) {
        return 0;
    }
    return fu_mute[ch];
}

// Bead pico-link-rmp (VT4a.1). See usb_audio.h's doc comment.
void pl_usb_audio_fu_set_volume(uint8_t ch, int16_t raw) {
    if (ch >= CFG_TUD_AUDIO_FUNC_1_N_CHANNELS_RX + 1) {
        return;
    }
    if (raw < PL_UAC_VOLUME_MIN) {
        raw = PL_UAC_VOLUME_MIN;
    }
    if (raw > PL_UAC_VOLUME_MAX) {
        raw = PL_UAC_VOLUME_MAX;
    }
    fu_volume[ch] = raw;
}

uint8_t pl_usb_audio_fu_channel_count(void) {
    return CFG_TUD_AUDIO_FUNC_1_N_CHANNELS_RX + 1;
}

void pl_usb_audio_set_watch(bool enabled) {
    s_watch_enabled = enabled;
}

bool pl_usb_audio_watch_enabled(void) {
    return s_watch_enabled;
}

//--------------------------------------------------------------------+
// UAC2 status interrupt endpoint (bead pico-link-2ue, VT4a risk gate)
//--------------------------------------------------------------------+
// Fires once the interrupt EP transfer this file scheduled has actually
// gone out on the wire -- confirms the packet was sent, not just accepted
// into TinyUSB's buffer. Called from inside the 0xC0 worker IRQ (TinyUSB's
// device task), same context as every other weak-callback override in this
// file -- plain volatile increment only.
void tud_audio_int_done_cb(uint8_t rhport) {
    (void)rhport;
    s_int_done++;
}

bool pl_usb_audio_send_fu_status_interrupt(void) {
    // UAC1 (bead pico-link-53wk.9): the 2-byte status word of spec 3.7.2.2
    // naming the feature unit. TinyUSB's tud_audio_int_n_write() only knows
    // the 6-byte UAC2 message (and always transfers the whole 6-byte buffer),
    // so the word goes out through usbd_edpt_xfer() on the endpoint the
    // driver already opened from the AC descriptor (audiod_open scans for
    // any IN interrupt endpoint, either class). Its completion still runs
    // audiod_xfer_cb -> tud_audio_int_done_cb below. Same locking rule as
    // the UAC2 branch: the caller holds pl_usb_mutex.
    if (pl_usb_is_uac1()) {
        // mounted == audiod_open ran, i.e. the endpoint exists in the DCD;
        // an xfer on an unopened endpoint is not safe.
        if (!tud_audio_n_mounted(0)) {
            return false;
        }
        static uint8_t s_uac1_status[PL_UAC1_STATUS_LEN] TU_ATTR_ALIGNED(4);
        uint8_t const ep = PL_EPNUM_AUDIO_INT;
        // Fails while a previous word is still in flight (a spinning knob):
        // the caller retries next frame, so the host gets the final level.
        if (!usbd_edpt_claim(0, ep)) {
            return false;
        }
        pl_uac1_status_word_entity(UAC2_ENTITY_FEATURE_UNIT, s_uac1_status);
        if (!usbd_edpt_xfer(0, ep, s_uac1_status, sizeof(s_uac1_status))) {
            usbd_edpt_release(0, ep);
            return false;
        }
        s_int_sent++;
        return true;
    }
    // NO pl_usb_lock_try() here -- this is called ONLY from
    // debug_remote.c's pl_debug_remote_poll(), which already holds
    // pl_usb_mutex for its ENTIRE body (see that file's "Held for the
    // WHOLE poll" doc comment). pl_usb_mutex is pico-sdk's plain
    // (non-recursive) mutex_t: a second mutex_try_enter() from the same
    // thread context without an intervening exit fails every time, not
    // just under real contention -- this file's first revision did exactly
    // that and every call reported accepted=0 (measured, this bead). The
    // outer lock already excludes the 0xC0 worker for the duration of this
    // call, so re-entering it here would only ever deadlock-by-false, not
    // add safety. If a future caller invokes this from OUTSIDE the console
    // poll's locked region, it must take pl_usb_lock_try() itself first.
    //
    // UAC2 spec 6.1 "Interrupt Data Message Format": bInfo=0 (device
    // originated), bAttribute=AUDIO_CS_REQ_CUR ("current value of the
    // addressed Control has changed"). wValue selects the control on the
    // feature unit: channel 0 (master) + AUDIO_FU_CTRL_VOLUME. wIndex
    // identifies WHERE: low byte is the interface number (the audio
    // control interface owns this endpoint), high byte is the entity ID
    // that changed (UAC2_ENTITY_FEATURE_UNIT) -- this is what tells the
    // host WHICH unit/control to re-GET, per spec.
    audio_interrupt_data_t status = {
        .bInfo = 0,
        .bAttribute = (uint8_t)AUDIO_CS_REQ_CUR,
        .wValue_cn_or_mcn = 0, // master channel
        .wValue_cs = AUDIO_FU_CTRL_VOLUME,
        .wIndex_ep_or_int = ITF_NUM_AUDIO_CONTROL,
        .wIndex_entity_id = UAC2_ENTITY_FEATURE_UNIT,
    };
    bool sent = tud_audio_int_n_write(0, &status);
    if (sent) {
        s_int_sent++;
    }
    return sent;
}

uint32_t pl_usb_audio_int_sent(void) {
    return s_int_sent;
}

uint32_t pl_usb_audio_int_done(void) {
    return s_int_done;
}
