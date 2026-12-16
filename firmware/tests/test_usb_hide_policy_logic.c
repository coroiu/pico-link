// Bead pico-link-dag6.4: the hide/show policy timelines.
//
// Build + run:
//   cc -std=c11 -I firmware/src firmware/tests/test_usb_hide_policy_logic.c \
//      -o /tmp/test_usb_hide_policy_logic && /tmp/test_usb_hide_policy_logic
#include <assert.h>
#include <stdio.h>

#include "usb_hide_policy_logic.h"

#define S 1000000ull

typedef struct {
    pl_hidepol_t p;
    pl_hidepol_in_t in;
} sim_t;

static pl_hidepol_action_t tick(sim_t *s, uint64_t now) {
    return pl_hidepol_decide(&s->p, &s->in, now);
}
// Tick and, like the firmware, apply an accepted action instantly.
static pl_hidepol_action_t step(sim_t *s, uint64_t now) {
    pl_hidepol_action_t a = tick(s, now);
    if (a != PL_HIDEPOL_NONE) {
        s->in.hidden = a == PL_HIDEPOL_HIDE;
        pl_hidepol_swap_started(&s->p, now);
    }
    return a;
}
static sim_t make(bool enabled) {
    sim_t s = {0};
    pl_hidepol_init(&s.p, 0);
    s.in.enabled = enabled;
    return s;
}

int main(void) {
    // Setting off: never hides, however long no headphones.
    {
        sim_t s = make(false);
        for (uint64_t t = 0; t < 600 * S; t += S) assert(step(&s, t) == PL_HIDEPOL_NONE);
        assert(!s.in.hidden);
    }
    // Boot, no headphones: card shown, hides 30 s after boot, not before.
    {
        sim_t s = make(true);
        assert(step(&s, 0) == PL_HIDEPOL_NONE);
        assert(step(&s, 29 * S) == PL_HIDEPOL_NONE);
        assert(step(&s, 30 * S) == PL_HIDEPOL_HIDE);
        assert(s.in.hidden);
        assert(step(&s, 31 * S) == PL_HIDEPOL_NONE); // hidden stays hidden
        // Headphones connect: show immediately (dwell passed).
        s.in.link_connected = true;
        assert(step(&s, 40 * S) == PL_HIDEPOL_SHOW);
        assert(!s.in.hidden);
    }
    // Boot with headphones connecting inside 30 s: never hides.
    {
        sim_t s = make(true);
        assert(step(&s, 10 * S) == PL_HIDEPOL_NONE);
        s.in.link_connected = true;
        for (uint64_t t = 11 * S; t < 200 * S; t += S) assert(step(&s, t) == PL_HIDEPOL_NONE);
        // Disconnect: hides 30 s after the disconnect, not after boot.
        s.in.link_connected = false;
        assert(step(&s, 200 * S) == PL_HIDEPOL_NONE);
        assert(step(&s, 229 * S) == PL_HIDEPOL_NONE);
        assert(step(&s, 230 * S) == PL_HIDEPOL_HIDE);
    }
    // Reconnect blip inside the delay: no swap, and the timer restarts.
    {
        sim_t s = make(true);
        s.in.link_connected = true;
        assert(step(&s, 100 * S) == PL_HIDEPOL_NONE);
        s.in.link_connected = false;
        assert(step(&s, 101 * S) == PL_HIDEPOL_NONE);
        assert(step(&s, 120 * S) == PL_HIDEPOL_NONE);
        s.in.link_connected = true; // back at 125 s
        assert(step(&s, 125 * S) == PL_HIDEPOL_NONE);
        s.in.link_connected = false; // gone again at 126 s
        assert(step(&s, 126 * S) == PL_HIDEPOL_NONE);
        assert(step(&s, 155 * S) == PL_HIDEPOL_NONE); // 29 s since the second drop
        assert(step(&s, 156 * S) == PL_HIDEPOL_HIDE);
    }
    // Blip while hidden: show on connect, then hides again 30 s after it ends,
    // never faster than one swap per 5 s.
    {
        sim_t s = make(true);
        assert(step(&s, 30 * S) == PL_HIDEPOL_HIDE);
        s.in.link_connected = true;
        assert(step(&s, 31 * S) == PL_HIDEPOL_NONE); // dwell: 1 s since the hide
        assert(step(&s, 34 * S) == PL_HIDEPOL_NONE);
        assert(step(&s, 35 * S) == PL_HIDEPOL_SHOW);
        s.in.link_connected = false;
        assert(step(&s, 36 * S) == PL_HIDEPOL_NONE);
        assert(step(&s, 65 * S) == PL_HIDEPOL_NONE);
        assert(step(&s, 66 * S) == PL_HIDEPOL_HIDE);
    }
    // The 5 s limit also holds back a hide: after a show, hide is never inside 5 s
    // (the 30 s delay already guarantees it; check the limiter on its own).
    {
        sim_t s = make(true);
        s.p.have_swap = true;
        s.p.last_swap_us = 29 * S;
        assert(step(&s, 30 * S) == PL_HIDEPOL_NONE);
        assert(step(&s, 33 * S) == PL_HIDEPOL_NONE);
        assert(step(&s, 34 * S) == PL_HIDEPOL_HIDE);
    }
    // Trial uncommitted: never hide; hides once it commits (timer already past).
    {
        sim_t s = make(true);
        s.in.trial_pending = true;
        for (uint64_t t = 0; t < 120 * S; t += S) assert(step(&s, t) == PL_HIDEPOL_NONE);
        assert(!s.in.hidden);
        s.in.trial_pending = false;
        assert(step(&s, 120 * S) == PL_HIDEPOL_HIDE);
    }
    // Voice mode counts as connected, even when the A2DP link flag is down.
    {
        sim_t s = make(true);
        s.in.voice_active = true;
        for (uint64_t t = 0; t < 200 * S; t += S) assert(step(&s, t) == PL_HIDEPOL_NONE);
        s.in.voice_active = false; // call ends: 30 s from now
        assert(step(&s, 200 * S) == PL_HIDEPOL_NONE);
        assert(step(&s, 229 * S) == PL_HIDEPOL_NONE);
        assert(step(&s, 230 * S) == PL_HIDEPOL_HIDE);
    }
    // Setting turned off while hidden: show at once (dwell permitting).
    {
        sim_t s = make(true);
        assert(step(&s, 30 * S) == PL_HIDEPOL_HIDE);
        s.in.enabled = false;
        assert(step(&s, 31 * S) == PL_HIDEPOL_NONE); // 1 s dwell
        assert(step(&s, 35 * S) == PL_HIDEPOL_SHOW);
    }
    // Setting turned on late with no headphones: a full 30 s grace, no instant hide.
    {
        sim_t s = make(false);
        for (uint64_t t = 0; t < 1000 * S; t += 10 * S) assert(step(&s, t) == PL_HIDEPOL_NONE);
        s.in.enabled = true;
        assert(step(&s, 1000 * S) == PL_HIDEPOL_NONE);
        assert(step(&s, 1029 * S) == PL_HIDEPOL_NONE);
        assert(step(&s, 1030 * S) == PL_HIDEPOL_HIDE);
    }
    // Setting toggled mid-delay: off then on restarts the grace.
    {
        sim_t s = make(true);
        assert(step(&s, 20 * S) == PL_HIDEPOL_NONE);
        s.in.enabled = false;
        assert(step(&s, 21 * S) == PL_HIDEPOL_NONE);
        s.in.enabled = true;
        assert(step(&s, 22 * S) == PL_HIDEPOL_NONE);
        assert(step(&s, 40 * S) == PL_HIDEPOL_NONE);
        assert(step(&s, 52 * S) == PL_HIDEPOL_HIDE);
    }
    // Blocked (reboot pending / updater) and swapping: nothing starts.
    {
        sim_t s = make(true);
        s.in.blocked = true;
        assert(step(&s, 60 * S) == PL_HIDEPOL_NONE);
        s.in.blocked = false;
        s.in.swapping = true;
        assert(step(&s, 61 * S) == PL_HIDEPOL_NONE);
        s.in.swapping = false;
        assert(step(&s, 62 * S) == PL_HIDEPOL_HIDE);
    }
    // A refused request is retried: the action repeats until swap_started().
    {
        sim_t s = make(true);
        assert(tick(&s, 30 * S) == PL_HIDEPOL_HIDE);
        assert(tick(&s, 31 * S) == PL_HIDEPOL_HIDE);
    }
    // Host playing is not an input: nothing here stops a hide (by construction).
    printf("test_usb_hide_policy_logic: OK\n");
    return 0;
}
