// USB microphone function (bead pico-link-1q4u.5, design
// .planning/design/2026-12-07-hd-voice.md sec 1/3.3). Descriptor: TinyUSB's
// TUD_AUDIO_MIC_ONE_CH_DESCRIPTOR, or PL_UAC1_MIC_DESCRIPTOR when
// the class is UAC1 (usb_descriptors.c; .planning/design/2026-12-14-uac1-mic.md). Sample
// ring and IN packet sizing: usb_mic_ring.c.
#include "usb_audio.h"
#include "usb_mic.h"

#include <stdint.h>
#include <string.h>

// --- Bead pico-link-1q4u.11, THE FIX: arming from true USB ISR context ----
// Written from inside the patched audio_device.c (sdk-patches/07), which runs
// in USBCTRL_IRQ. pl_usb_mic_isr_loads counts frames loaded on that ISR path,
// so "the re-arm actually moved" is measured rather than assumed;
// pl_usb_mic_arm_fail counts the usbd_edpt_xfer failure that makes patch 07
// hand the completion back to the old task-context path (one lost frame --
// see the patch's comment for why that is the correct recovery). Defined
// outside the PL_USB_MIC guard so the patched SDK links either way.
volatile uint32_t pl_usb_mic_isr_loads;
volatile uint32_t pl_usb_mic_arm_fail;

#if PL_USB_MIC

#include <math.h>

#include "hardware/irq.h"
#include "pico/time.h"

#include "uac_req_logic.h"
#include "usb_class.h"
#include "usb_descriptors.h"
#include "usb_mic_ring.h"

// Speaker is audio function 0, mic function 1: TinyUSB numbers them in
// descriptor order.
#define PL_MIC_FUNC 1u

// Entity IDs fixed by TUD_AUDIO_MIC_ONE_CH_DESCRIPTOR (PL_UAC1_MIC_DESCRIPTOR
// keeps them; it has no clock). They overlap the speaker's; requests are told
// apart by interface number first.
#define MIC_ENTITY_INPUT_TERMINAL 0x01
#define MIC_ENTITY_FEATURE_UNIT   0x02
#define MIC_ENTITY_CLOCK          0x04

// Volume units are 1/256 dB (UAC1 and UAC2 alike).
#define MIC_VOL_MIN (-30 * 256)
#define MIC_VOL_MAX 0
#define MIC_VOL_RES 256

static pl_mic_ring_t s_ring; // zero-initialised is a valid empty ring
static volatile bool s_open;
static int8_t s_mute[2];     // master, channel 1
static int16_t s_volume[2];
static volatile int32_t s_gain_q15 = PL_MIC_GAIN_UNITY;
static volatile uint32_t s_opens;
static volatile uint32_t s_frames;
// Feature Unit requests answered since boot (not reset on open: a host reads
// the range at attach, before the first alt 1).
static volatile uint32_t s_fu_get;
static volatile uint32_t s_fu_set;

// --- Bead pico-link-1q4u.11: delivery instrumentation ---------------------
// WHY: Tess measured intermittent capture on 29bff44 with underruns/trimmed/
// dropped all 0 (n=5 recordings, 20 s each). Re-deriving from her WAVs: in
// every broken recording EVERY zero-run ends exactly on a 512-sample boundary
// (n=207/212/202/207, 100%), the 1 kHz tone resumes EXACTLY in phase across
// the zero fill, and run lengths are 1..47 samples and CONSTANT for seconds at
// a time. So macOS is zero-filling the tail of its own 32 ms HAL buffer and no
// device sample is lost -- the device's packets are arriving LATE relative to
// the host's read deadline, in multi-second episodes. Nothing in this firmware
// could see that. These counters can. Reset on every open.
#define PL_MIC_EP_IDX 13u // ((0x86 & 0x0f) << 1) | 1 -- rp2040_usb.c patch arrays
extern volatile unsigned int pl_ep_double_arm_count[32];
extern volatile unsigned int pl_ep_inactive_xfer_count[32];

static volatile uint32_t s_sof_open;
static volatile uint32_t s_sof_got;
static volatile uint32_t s_sof_miss_avail;
static volatile uint32_t s_sof_miss_unavail;
static volatile uint32_t s_sof_last_frames;
static volatile uint32_t s_gap_late;
static volatile uint32_t s_gap_late2;
static volatile uint32_t s_gap_max_us;
static volatile uint32_t s_pkt15;
static volatile uint32_t s_pkt17;
static volatile uint32_t s_fill_min;
static volatile uint32_t s_fill_max;
static volatile uint32_t s_fast_skips;
static volatile uint32_t s_da_base; // pl_ep_double_arm_count[13] at open
static volatile uint32_t s_cum_sof;
static volatile uint32_t s_cum_ma;
static volatile uint32_t s_cum_mu;
static volatile uint32_t s_unarmed_runs;
static volatile uint32_t s_unarmed_max;
static volatile uint32_t s_unarmed_cur;
static volatile uint32_t s_u_le5;
static volatile uint32_t s_u_le50;
static volatile uint32_t s_u_gt50;
static volatile uint32_t s_u_first;
static volatile uint32_t s_u_with_fs;
static volatile uint32_t s_u_no_fs;
static volatile uint32_t s_u_gap_us;
static volatile uint32_t s_fs_at_last_load;
static volatile uint32_t s_ix_base; // pl_ep_inactive_xfer_count[13] at open
static uint64_t s_last_load_us;
static volatile uint32_t s_isr_loads_base;

// The mic ring's consumer side now runs in USBCTRL_IRQ (patch 07), so
// pl_usb_mic_set_alt -- which runs in tud_task() context, and can therefore
// be preempted by that ISR -- must NOT write the ring's tail itself. It
// requests the flush here instead and the ISR consumer performs it before
// its next pull, keeping the ring strictly single-producer/single-consumer.
static volatile uint8_t s_flush_req;

static void mic_counters_reset(void) {
    s_sof_open = 0;
    s_sof_got = 0;
    s_sof_miss_avail = 0;
    s_sof_miss_unavail = 0;
    s_sof_last_frames = s_frames;
    s_gap_late = 0;
    s_gap_late2 = 0;
    s_gap_max_us = 0;
    s_pkt15 = 0;
    s_pkt17 = 0;
    s_fill_min = 0xffffffffu;
    s_fill_max = 0;
    s_fast_skips = 0;
    s_da_base = pl_ep_double_arm_count[PL_MIC_EP_IDX];
    s_ix_base = pl_ep_inactive_xfer_count[PL_MIC_EP_IDX];
    s_isr_loads_base = pl_usb_mic_isr_loads;
    s_unarmed_cur = 0;
    s_u_first = 0;
    s_last_load_us = 0;
}

void pl_usb_mic_sof_isr(bool ep_in_armed) {
    if (!s_open) {
        return;
    }
    s_sof_open++;
    s_cum_sof++;
    uint32_t f = s_frames;
    if (f != s_sof_last_frames) {
        s_sof_got++;
    } else if (ep_in_armed) {
        s_sof_miss_avail++;
        s_cum_ma++;
    } else {
        s_sof_miss_unavail++;
        s_cum_mu++;
    }
    // Runs of consecutive SOFs with EP 0x86 unarmed: one run is one chance for
    // the host's IN token to go unanswered, which is what the host reports as
    // a transaction error (0xe00002ed) and then resets the engine over.
    if (!ep_in_armed) {
        s_unarmed_cur++;
        if (s_unarmed_cur == 1u) {
            s_unarmed_runs++;
            if (s_sof_open <= 5u) {
                s_u_le5++;
            } else if (s_sof_open <= 50u) {
                s_u_le50++;
            } else {
                s_u_gt50++;
            }
            if (s_u_first == 0u) {
                s_u_first = s_sof_open;
            }
            if (s_fast_skips != s_fs_at_last_load) {
                s_u_with_fs++;
            } else {
                s_u_no_fs++;
            }
            uint64_t ll = s_last_load_us;
            s_u_gap_us = (ll != 0u) ? (uint32_t)(time_us_64() - ll) : 0u;
        }
        if (s_unarmed_cur > s_unarmed_max) {
            s_unarmed_max = s_unarmed_cur;
        }
    } else {
        s_unarmed_cur = 0;
    }
    s_sof_last_frames = f;
}

void pl_usb_mic_note_fast_skip(void) {
    if (s_open) {
        s_fast_skips++;
    }
}

#ifdef PL_DEBUG_REMOTE
static volatile uint32_t s_tone_hz;
static uint64_t s_tone_t0_us; // 0 = restart the time base
static uint64_t s_tone_produced;
static float s_tone_phase;
#endif

static void update_gain(void) {
    if (s_mute[0] || s_mute[1]) {
        s_gain_q15 = 0;
        return;
    }
    float db = (float)(s_volume[0] + s_volume[1]) / 256.0f;
    s_gain_q15 = (int32_t)(powf(10.0f, db / 20.0f) * (float)PL_MIC_GAIN_UNITY + 0.5f);
}

bool pl_usb_mic_open(void) {
    return s_open && tud_ready();
}

size_t pl_usb_mic_write(const int16_t *samples, size_t n) {
#ifdef PL_DEBUG_REMOTE
    if (s_tone_hz != 0) {
        return 0;
    }
#endif
    if (!pl_usb_mic_open()) {
        return 0;
    }
    return pl_mic_ring_write(&s_ring, samples, n);
}

void pl_usb_mic_stats(PlUsbMicStats *out) {
    *out = (PlUsbMicStats){
        .opens = s_opens,
        .frames = s_frames,
        .underruns = s_ring.underruns,
        .trimmed = s_ring.trimmed,
        .dropped = s_ring.dropped,
        .open = pl_usb_mic_open(),
        .muted = (s_mute[0] || s_mute[1]),
        .sof_open = s_sof_open,
        .sof_got = s_sof_got,
        .sof_miss_avail = s_sof_miss_avail,
        .sof_miss_unavail = s_sof_miss_unavail,
        .gap_late = s_gap_late,
        .gap_late2 = s_gap_late2,
        .gap_max_us = s_gap_max_us,
        .pkt15 = s_pkt15,
        .pkt17 = s_pkt17,
        .fill_min = (s_fill_min == 0xffffffffu) ? 0u : s_fill_min,
        .fill_max = s_fill_max,
        .double_arm = pl_ep_double_arm_count[PL_MIC_EP_IDX] - s_da_base,
        .inactive = pl_ep_inactive_xfer_count[PL_MIC_EP_IDX] - s_ix_base,
        .fast_skips = s_fast_skips,
        .cum_sof = s_cum_sof,
        .cum_miss_avail = s_cum_ma,
        .cum_miss_unavail = s_cum_mu,
        .unarmed_runs = s_unarmed_runs,
        .unarmed_max = s_unarmed_max,
        .unarmed_at_le5 = s_u_le5,
        .unarmed_at_le50 = s_u_le50,
        .unarmed_at_gt50 = s_u_gt50,
        .unarmed_first = s_u_first,
        .unarmed_with_fs = s_u_with_fs,
        .unarmed_no_fs = s_u_no_fs,
        .unarmed_gap_us = s_u_gap_us,
        .isr_loads = pl_usb_mic_isr_loads - s_isr_loads_base,
        .arm_fail = pl_usb_mic_arm_fail,
        .fu_get = s_fu_get,
        .fu_set = s_fu_set,
    };
}

void pl_usb_mic_bus_reset(void) {
    s_open = false;
#if CFG_FIFO_MUTEX
    // The mic's IN FIFO is written from USBCTRL_IRQ (sdk-patches/07) and, on
    // alt-1 open, from tud_task(), which that IRQ preempts. TinyUSB gives it a
    // write mutex taken with an infinite timeout: the ISR would spin forever
    // on a lock held by the code it interrupted. Remove it. Masking the IRQ
    // instead would need another SDK patch around audiod_tx_done_cb, and the
    // mutex protects nothing: the task path only loads while the endpoint is
    // unarmed. Called from tud_mount_cb, so before any alt-1 open; the
    // setting survives bus resets.
    tu_fifo_t *ff = tud_audio_n_get_ep_in_ff(PL_MIC_FUNC);
    if (ff != NULL) {
        tu_fifo_config_mutex(ff, NULL, NULL);
    }
#endif
}

void pl_usb_mic_set_alt(uint8_t alt) {
    // Bead pico-link-1q4u.11: this runs in tud_task() context, but the ring's
    // consumer (tud_audio_tx_done_pre_load_cb) now runs in USBCTRL_IRQ --
    // which preempts this. Flushing here would write the ring's tail from two
    // contexts at once, so the flush is REQUESTED and the ISR consumer does
    // it. The first frame of an alt-1 open is loaded by audiod_set_interface
    // before this runs; it is silence (see the pre-load callback).
    s_flush_req = 1;
    s_open = (alt != 0);
    if (alt != 0) {
        s_opens++;
        s_ring.underruns = 0;
        s_ring.trimmed = 0;
        s_ring.dropped = 0;
        mic_counters_reset();
    }
}

#ifdef PL_DEBUG_REMOTE
void pl_usb_mic_set_test_tone(uint32_t hz) {
    s_tone_t0_us = 0;
    s_tone_hz = hz;
}
#endif

void pl_usb_mic_tick(void) {
#ifdef PL_DEBUG_REMOTE
    uint32_t hz = s_tone_hz;
    if (hz == 0 || !pl_usb_mic_open()) {
        s_tone_t0_us = 0;
        return;
    }
    uint64_t now = time_us_64();
    if (s_tone_t0_us == 0) {
        s_tone_t0_us = now;
        s_tone_produced = 0;
    }
    uint64_t due = (now - s_tone_t0_us) * PL_USB_MIC_SAMPLE_RATE / 1000000u;
    if (due - s_tone_produced > PL_MIC_RING_SAMPLES) {
        s_tone_produced = due - 120u; // long stall: do not replay it
    }
    const float two_pi = 6.28318530718f;
    const float step = two_pi * (float)hz / (float)PL_USB_MIC_SAMPLE_RATE;
    while (due - s_tone_produced >= 120u) {
        int16_t burst[120];
        for (size_t i = 0; i < 120u; i++) {
            burst[i] = (int16_t)(8192.0f * sinf(s_tone_phase));
            s_tone_phase += step;
            if (s_tone_phase >= two_pi) {
                s_tone_phase -= two_pi;
            }
        }
        (void)pl_mic_ring_write(&s_ring, burst, 120u);
        s_tone_produced += 120u;
    }
#endif
}

// Called by TinyUSB after each IN packet completes (and once when alt 1
// opens): load the next 1 ms frame. TinyUSB then sends exactly what is in the
// endpoint FIFO (CFG_TUD_AUDIO_EP_IN_FLOW_CONTROL is 0).
bool tud_audio_tx_done_pre_load_cb(uint8_t rhport, uint8_t func_id, uint8_t ep_in, uint8_t cur_alt_setting) {
    (void)rhport;
    (void)ep_in;
    (void)cur_alt_setting;
    if (func_id != PL_MIC_FUNC) {
        return true;
    }
#if PL_USB_MIC_XFER_ISR
    // The USB ISR is the ring's only consumer. A task-context load (alt-1
    // open, or the retry after a failed arm) can be preempted by it, so it
    // sends a silent frame and leaves the ring alone.
    if (__get_current_exception() != VTABLE_FIRST_IRQ + USBCTRL_IRQ) {
        static const int16_t silence[PL_MIC_FRAME_NOMINAL];
        (void)tud_audio_n_write(PL_MIC_FUNC, silence, (uint16_t)sizeof(silence));
        s_frames++;
        return true;
    }
#endif
    // Bead pico-link-1q4u.11: the ring flush pl_usb_mic_set_alt asked for,
    // performed here so the ring's tail is only ever written by this one
    // consumer -- which, since sdk-patches/07, is a USB ISR.
    if (s_flush_req) {
        s_flush_req = 0;
        pl_mic_ring_flush(&s_ring);
    }

    // Bead pico-link-1q4u.11: the gap between consecutive loads IS the
    // delivery instrument. One load per 1 ms USB frame is the healthy case, so
    // a gap over ~1.5 ms means a frame went by with nothing armed. With the
    // ISR re-arm (patch 07) the measured maximum is ~1.02-1.15 ms and l1/l2
    // are 0; before it, 1.4-2.2 ms with l1 up to 21.
    uint64_t now = time_us_64();
    if (s_last_load_us != 0) {
        uint32_t gap = (uint32_t)(now - s_last_load_us);
        if (gap > s_gap_max_us) {
            s_gap_max_us = gap;
        }
        if (gap > 2500u) {
            s_gap_late2++;
        } else if (gap > 1500u) {
            s_gap_late++;
        }
    }
    s_last_load_us = now;
    s_fs_at_last_load = s_fast_skips;

    uint32_t fill = atomic_load_explicit(&s_ring.head, memory_order_relaxed) -
                    atomic_load_explicit(&s_ring.tail, memory_order_relaxed);
    if (fill < s_fill_min) {
        s_fill_min = fill;
    }
    if (fill > s_fill_max) {
        s_fill_max = fill;
    }

    int16_t frame[PL_MIC_FRAME_MAX];
    size_t n = pl_mic_ring_pull_frame(&s_ring, frame);
    if (n == PL_MIC_FRAME_NOMINAL - 1u) {
        s_pkt15++;
    } else if (n == PL_MIC_FRAME_NOMINAL + 1u) {
        s_pkt17++;
    }
    pl_mic_apply_gain(frame, n, s_gain_q15);
    (void)tud_audio_n_write(PL_MIC_FUNC, frame, (uint16_t)(n * sizeof(frame[0])));
    s_frames++;
    return true;
}

bool pl_usb_mic_get_req(uint8_t rhport, tusb_control_request_t const *p_request) {
    audio_control_request_t const *request = (audio_control_request_t const *)p_request;

    // Clock and connector are UAC2 only: the UAC1 descriptor has no clock
    // entity and no terminal controls, so these requests never arrive there.
    if (!pl_usb_is_uac1() && request->bEntityID == MIC_ENTITY_CLOCK) {
        if (request->bControlSelector == AUDIO_CS_CTRL_SAM_FREQ && request->bRequest == AUDIO_CS_REQ_CUR) {
            audio_control_cur_4_t cur = {(int32_t)tu_htole32(PL_USB_MIC_SAMPLE_RATE)};
            return tud_audio_buffer_and_schedule_control_xfer(rhport, p_request, &cur, sizeof(cur));
        }
        if (request->bControlSelector == AUDIO_CS_CTRL_SAM_FREQ && request->bRequest == AUDIO_CS_REQ_RANGE) {
            audio_control_range_4_n_t(1) range = {.wNumSubRanges = tu_htole16(1)};
            range.subrange[0].bMin = (int32_t)PL_USB_MIC_SAMPLE_RATE;
            range.subrange[0].bMax = (int32_t)PL_USB_MIC_SAMPLE_RATE;
            range.subrange[0].bRes = 0;
            return tud_audio_buffer_and_schedule_control_xfer(rhport, p_request, &range, sizeof(range));
        }
        if (request->bControlSelector == AUDIO_CS_CTRL_CLK_VALID && request->bRequest == AUDIO_CS_REQ_CUR) {
            audio_control_cur_1_t valid = {.bCur = 1};
            return tud_audio_buffer_and_schedule_control_xfer(rhport, p_request, &valid, sizeof(valid));
        }
        return false;
    }

    // The stock descriptor declares a readable connector control.
    if (!pl_usb_is_uac1() && request->bEntityID == MIC_ENTITY_INPUT_TERMINAL &&
        request->bControlSelector == AUDIO_TE_CTRL_CONNECTOR) {
        audio_desc_channel_cluster_t cluster = {.bNrChannels = 1, .bmChannelConfig = (audio_channel_config_t)0, .iChannelNames = 0};
        return tud_audio_buffer_and_schedule_control_xfer(rhport, p_request, &cluster, sizeof(cluster));
    }

    if (request->bEntityID != MIC_ENTITY_FEATURE_UNIT ||
        !pl_uac_fu_channel_ok(pl_usb_is_uac1(), request->bChannelNumber, 1)) {
        return false;
    }
    uint8_t ch = request->bChannelNumber;
    pl_uac_op_t op = pl_uac_classify(pl_usb_is_uac1(), true, request->bRequest);
    bool served = false;
    if (request->bControlSelector == AUDIO_FU_CTRL_MUTE && op == PL_UAC_OP_GET_CUR) {
        audio_control_cur_1_t cur = {.bCur = s_mute[ch]};
        served = tud_audio_buffer_and_schedule_control_xfer(rhport, p_request, &cur, sizeof(cur));
    } else if (request->bControlSelector == AUDIO_FU_CTRL_VOLUME && op == PL_UAC_OP_GET_RANGE) {
        audio_control_range_2_n_t(1) range = {
            .wNumSubRanges = tu_htole16(1),
            .subrange[0] = {.bMin = tu_htole16((int16_t)MIC_VOL_MIN), .bMax = tu_htole16(MIC_VOL_MAX), .bRes = tu_htole16(MIC_VOL_RES)},
        };
        served = tud_audio_buffer_and_schedule_control_xfer(rhport, p_request, &range, sizeof(range));
    } else if (request->bControlSelector == AUDIO_FU_CTRL_VOLUME) {
        int16_t value;
        if (pl_uac_fu_volume_value(op, s_volume[ch], MIC_VOL_MIN, MIC_VOL_MAX, MIC_VOL_RES, &value)) {
            audio_control_cur_2_t cur = {.bCur = tu_htole16(value)};
            served = tud_audio_buffer_and_schedule_control_xfer(rhport, p_request, &cur, sizeof(cur));
        }
    }
    if (served) {
        s_fu_get++;
    }
    return served;
}

bool pl_usb_mic_set_req(uint8_t rhport, tusb_control_request_t const *p_request, uint8_t const *buf) {
    (void)rhport;
    audio_control_request_t const *request = (audio_control_request_t const *)p_request;
    // Only the feature unit is settable.
    if (request->bEntityID != MIC_ENTITY_FEATURE_UNIT ||
        !pl_uac_fu_channel_ok(pl_usb_is_uac1(), request->bChannelNumber, 1) ||
        pl_uac_classify(pl_usb_is_uac1(), false, request->bRequest) != PL_UAC_OP_SET_CUR) {
        return false;
    }
    uint8_t ch = request->bChannelNumber;
    if (request->bControlSelector == AUDIO_FU_CTRL_MUTE && request->wLength == sizeof(audio_control_cur_1_t)) {
        s_mute[ch] = ((audio_control_cur_1_t const *)buf)->bCur;
    } else if (request->bControlSelector == AUDIO_FU_CTRL_VOLUME && request->wLength == sizeof(audio_control_cur_2_t)) {
        int16_t v = ((audio_control_cur_2_t const *)buf)->bCur;
        s_volume[ch] = v < MIC_VOL_MIN ? MIC_VOL_MIN : (v > MIC_VOL_MAX ? MIC_VOL_MAX : v);
    } else {
        return false;
    }
    s_fu_set++;
    update_gain();
    return true;
}

#else // !PL_USB_MIC -- API stays, nothing is enumerated.

bool pl_usb_mic_open(void) {
    return false;
}

size_t pl_usb_mic_write(const int16_t *samples, size_t n) {
    (void)samples;
    (void)n;
    return 0;
}

void pl_usb_mic_stats(PlUsbMicStats *out) {
    memset(out, 0, sizeof(*out));
}

void pl_usb_mic_bus_reset(void) {
}

void pl_usb_mic_tick(void) {
}

void pl_usb_mic_sof_isr(bool ep_in_armed) {
    (void)ep_in_armed;
}

void pl_usb_mic_note_fast_skip(void) {
}

#ifdef PL_DEBUG_REMOTE
void pl_usb_mic_set_test_tone(uint32_t hz) {
    (void)hz;
}
#endif

#endif // PL_USB_MIC
