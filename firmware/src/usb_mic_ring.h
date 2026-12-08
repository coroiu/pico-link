// USB mic sample ring + IN packet servo (bead pico-link-1q4u.5, design
// .planning/design/2026-12-07-hd-voice.md sec 3.3). Pure C, no SDK or TinyUSB
// dependency: host-tested by tests/test_usb_mic_ring.c.
//
// 16 kHz mono 16-bit. Single producer (whoever calls pl_mic_ring_write) and
// single consumer (the USB IN completion path, one call per 1 ms frame). The
// producer owns `head`, the consumer owns `tail` and everything else except
// `dropped`.
#ifndef PICO_LINK_USB_MIC_RING_H
#define PICO_LINK_USB_MIC_RING_H

#include <stdatomic.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define PL_MIC_RING_SAMPLES 2048u  // 128 ms, power of two
// Bead pico-link-1q4u.10. 15 ms was not enough to survive ONE concealed mSBC
// frame, and the soak proved it: over 78 mic-open 1 s windows, every window
// with plc > 0 had mic underruns (40/43) and every window with plc == 0 had
// none (35/35). A bad SCO packet costs the producer twice -- btstack's
// bluedroid decoder delivers no PCM for it (btstack_sbc_bluedroid.c:
// insert_missing_frames only runs at the top of the next packet's loop) and
// the next on_rx then takes 5.6 ms instead of 0.69 ms (measured rxmax, n=43
// windows) before it delivers the catch-up. That is a 120-sample hole plus
// ~90 samples of late delivery, against a trough margin of 240 - 60 = 180.
// The host model in tests/test_usb_mic_ring.c reproduces it: 29 underruns in
// 30 s for one isolated bad frame per second. 30 ms covers an isolated AND a
// doubled bad frame with 117 samples to spare, and costs 15 ms of uplink
// latency that nobody monitors locally.
#define PL_MIC_TARGET_SAMPLES 480u // 30 ms: the MEAN fill the servo holds
#define PL_MIC_BURST_SAMPLES 120u  // producer granularity: one 7.5 ms mSBC frame
// Bead pico-link-1q4u.11. The producer writes a whole PL_MIC_BURST_SAMPLES
// burst at once while the consumer takes ~16 per 1 ms frame, so the fill is a
// sawtooth whose MEAN sits half a burst below wherever priming left it.
// Priming at the target parked that mean at target - 60, below the servo's
// lower band edge, so the servo spent the first second clawing it back with
// 15-sample packets (measured: 44 short packets, 0 long, in the first second,
// host model in firmware/tests/test_usb_mic_ring.c). Prime half a burst high
// instead: the mean lands on the target and the servo has nothing to correct.
// A short packet is not free -- see this constant's commit message.
#define PL_MIC_PRIME_SAMPLES (PL_MIC_TARGET_SAMPLES + PL_MIC_BURST_SAMPLES / 2u)
// Above this, drop OLDEST back to the prime fill. It must clear a catch-up
// burst (the decoder can deliver 5 frames at once after a loss run) above the
// target, or a loss run would be punished with a trim on top of the loss.
#define PL_MIC_TRIM_SAMPLES 1200u
#define PL_MIC_BAND_SAMPLES 32u    // servo deadband around the target
#define PL_MIC_DRY_REPRIME_FRAMES 64u // dry this long -> the producer is gone
#define PL_MIC_FRAME_NOMINAL 16u   // samples per 1 ms USB frame
#define PL_MIC_FRAME_MAX 17u
#define PL_MIC_GAIN_UNITY 32768

typedef struct {
    int16_t buf[PL_MIC_RING_SAMPLES];
    _Atomic uint32_t head; // free-running, producer
    _Atomic uint32_t tail; // free-running, consumer
    bool primed;
    int32_t fill_ema_q8;
    uint32_t dry_frames; // consumer: consecutive frames that ran dry
    uint32_t underruns;  // consumer: frames padded because the ring ran dry
    uint32_t trimmed;   // consumer: stale samples discarded
    uint32_t dropped;   // producer: samples refused, ring full
} pl_mic_ring_t;

void pl_mic_ring_init(pl_mic_ring_t *r);

// Producer. Returns the number of samples accepted.
size_t pl_mic_ring_write(pl_mic_ring_t *r, const int16_t *samples, size_t n);

// Consumer. Discards everything buffered and re-primes.
void pl_mic_ring_flush(pl_mic_ring_t *r);

// Consumer. Produces the next 1 ms USB frame: returns 15, 16 or 17 and fills
// that many samples. Always produces a frame -- zeros while unfed/priming.
size_t pl_mic_ring_pull_frame(pl_mic_ring_t *r, int16_t out[PL_MIC_FRAME_MAX]);

// Scales samples by a Q15 gain (PL_MIC_GAIN_UNITY = 0 dB, 0 = mute).
void pl_mic_apply_gain(int16_t *samples, size_t n, int32_t gain_q15);

#endif // PICO_LINK_USB_MIC_RING_H
