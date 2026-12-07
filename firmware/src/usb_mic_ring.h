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

#define PL_MIC_RING_SAMPLES 1024u  // 64 ms, power of two
#define PL_MIC_TARGET_SAMPLES 240u // 15 ms: the MEAN fill the servo holds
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
#define PL_MIC_TRIM_SAMPLES 640u   // above this, drop OLDEST back to the prime fill
#define PL_MIC_BAND_SAMPLES 32u    // servo deadband around the target
#define PL_MIC_FRAME_NOMINAL 16u   // samples per 1 ms USB frame
#define PL_MIC_FRAME_MAX 17u
#define PL_MIC_GAIN_UNITY 32768

typedef struct {
    int16_t buf[PL_MIC_RING_SAMPLES];
    _Atomic uint32_t head; // free-running, producer
    _Atomic uint32_t tail; // free-running, consumer
    bool primed;
    int32_t fill_ema_q8;
    uint32_t underruns; // consumer: ran dry while primed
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
