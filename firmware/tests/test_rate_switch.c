// Bead pico-link-f1rf.16.2 (H1): host test for the runtime ring-rate switch's
// pure state (rate_switch_logic.h) and for the REAL pcm_ring.c changing rate
// mid-life (the old "boot only" contract is gone). Links pcm_ring.c unmodified.
//   mkdir -p /tmp/hostinc/hardware
//   printf 'static inline void __dmb(void) { __sync_synchronize(); }\n' > /tmp/hostinc/hardware/sync.h
//   cc -std=c11 -O2 -Wall -Wextra -I firmware/src -I /tmp/hostinc firmware/tests/test_rate_switch.c firmware/src/pcm_ring.c -o /tmp/test_rate_switch && /tmp/test_rate_switch
#include <assert.h>
#include <stdio.h>
#include <string.h>

#include "pcm_ring.h"
#include "rate_switch_logic.h"

static void push_frames(uint32_t frames, uint8_t seed) {
    uint8_t buf[1024];
    while (frames > 0) {
        uint32_t n = frames > 256u ? 256u : frames;
        for (uint32_t i = 0; i < n * PL_PCM_FRAME_BYTES; i++) buf[i] = (uint8_t)(seed + i);
        pl_pcm_push(buf, n * PL_PCM_FRAME_BYTES);
        frames -= n;
    }
}

int main(void) {
    // ---- latch / take / done ----
    pl_rate_sw_t sw;
    memset(&sw, 0, sizeof(sw));
    pl_rate_sw_init(&sw, 48000);
    uint32_t seq = 0;
    assert(!pl_rate_sw_switching(&sw) && pl_rate_sw_take(&sw, &seq) == 0);

    // the rate the ring is already at is a no-op (hosts resend SET_CUR constantly)
    assert(!pl_rate_sw_latch(&sw, 48000) && sw.same_rate == 1 && !pl_rate_sw_switching(&sw));
    // not a supported rate: counted, ignored, never opens a switch
    assert(!pl_rate_sw_latch(&sw, 44100) && !pl_rate_sw_latch(&sw, 0) && !pl_rate_sw_latch(&sw, 192000));
    assert(sw.rejected == 3 && !pl_rate_sw_switching(&sw));

    // 48 -> 96: switching opens at the latch, take returns the rate, done closes it
    assert(pl_rate_sw_latch(&sw, 96000) && pl_rate_sw_switching(&sw));
    assert(pl_rate_sw_take(&sw, &seq) == 96000);
    assert(pl_rate_sw_switching(&sw)); // still dropping until done
    pl_rate_sw_done(&sw, seq, 96000);
    assert(!pl_rate_sw_switching(&sw) && sw.cur_hz == 96000 && sw.switches == 1);
    assert(pl_rate_sw_take(&sw, &seq) == 0);

    // a latch of the new current rate is now the no-op
    assert(!pl_rate_sw_latch(&sw, 96000) && sw.same_rate == 2);

    // a second change arriving WHILE the first is being applied is not lost
    assert(pl_rate_sw_latch(&sw, 48000));
    uint32_t seq1 = 0;
    assert(pl_rate_sw_take(&sw, &seq1) == 48000);
    assert(pl_rate_sw_latch(&sw, 96000)); // host flipped again mid-apply
    pl_rate_sw_done(&sw, seq1, 48000);
    assert(pl_rate_sw_switching(&sw)); // newer latch keeps the push path closed
    uint32_t seq2 = 0;
    assert(pl_rate_sw_take(&sw, &seq2) == 96000 && seq2 != seq1);
    pl_rate_sw_done(&sw, seq2, 96000);
    assert(!pl_rate_sw_switching(&sw) && sw.cur_hz == 96000 && sw.switches == 3);

    // change and change back before the superloop ran: retired without a switch
    assert(pl_rate_sw_latch(&sw, 48000) && pl_rate_sw_latch(&sw, 96000));
    const uint32_t before = sw.switches;
    assert(pl_rate_sw_take(&sw, &seq) == 0);
    assert(!pl_rate_sw_switching(&sw) && sw.switches == before);

    pl_rate_sw_note_gap(&sw, 800, 31);
    pl_rate_sw_note_gap(&sw, 400, 12);
    assert(sw.last_gap_ms == 412 && sw.max_gap_ms == 831);
    assert(sw.last_host_idle_ms == 400 && sw.max_host_idle_ms == 800);
    assert(sw.last_fw_prime_ms == 12 && sw.max_fw_prime_ms == 31);
    // The give-up timeout must clear the measured macOS restart (0.8 s) with wide margin.
    assert(PL_A2DP_RATE_REPRIME_TIMEOUT_US == 3000000u);
    assert(PL_A2DP_RATE_REPRIME_TIMEOUT_US > 3u * 844000u);

    // ---- the real pcm_ring changing rate while live ----
    assert(pl_pcm_rate_hz() == 48000 && pl_pcm_capacity_bytes() == PL_PCM_RING_CAPACITY_48K);
    push_frames(1000, 1);
    assert(pl_pcm_fill_bytes() == 4000);
    // the switch sequence: flush (counted), then set the rate
    assert(pl_pcm_reset() == 1000);
    assert(pl_pcm_set_rate_hz(96000));
    assert(pl_pcm_rate_hz() == 96000 && pl_pcm_bytes_per_ms() == 384 && pl_pcm_capacity_bytes() == PL_PCM_RING_CAPACITY_96K);
    assert(pl_pcm_fill_bytes() == 0 && pl_pcm_floor_target_bytes() == 30u * 384u);
    // usable at the new size: more than the 48 kHz capacity fits, and it reads back
    push_frames(10000, 7); // 40000 B > 32 KiB
    assert(pl_pcm_fill_bytes() == 40000 && pl_pcm_overrun_frames() == 0);
    uint8_t rd[4096];
    assert(pl_pcm_read(rd, sizeof(rd)) == sizeof(rd) && rd[0] == 7 && rd[1] == 8);
    // back to 48 kHz with data still queued: the flush + set empties it, wraps cleanly
    assert(pl_pcm_reset() == (40000 - 4096) / 4);
    assert(pl_pcm_set_rate_hz(48000));
    assert(pl_pcm_rate_hz() == 48000 && pl_pcm_capacity_bytes() == PL_PCM_RING_CAPACITY_48K && pl_pcm_fill_bytes() == 0);
    assert(pl_pcm_floor_target_bytes() == 5760);
    push_frames(3000, 3);
    assert(pl_pcm_fill_bytes() == 12000 && pl_pcm_read(rd, 4) == 4 && rd[0] == 3);
    // an unsupported rate changes nothing
    assert(!pl_pcm_set_rate_hz(44100) && pl_pcm_rate_hz() == 48000 && pl_pcm_fill_bytes() == 11996);

    puts("ok");
    return 0;
}
