// Bead pico-link-2tc2.14: SET_DEVICE_CODEC with a full pending queue must
// report a retryable failure on its seq instead of leaving the picker's
// progress screen waiting. MODEL test (bt.c cannot link on host, same
// convention as test_pending_queue_write_enqueued_recovery.c): mirrors the
// handler in bt.c's PL_COMMAND_TAG_SET_DEVICE_CODEC case.
//   cc -std=c11 -Wall -Wextra firmware/tests/test_set_device_codec_queue_full.c \
//      -o /tmp/t && /tmp/t
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>

#define CAP 4u
#define RADIO_ERROR 4u
static uint8_t head, tail, failed_count, failed_reason;
static uint16_t failed_seq;

static bool push(void) {
    uint8_t next = (uint8_t)((head + 1) % CAP);
    if (next == tail) {
        return false;
    }
    head = next;
    return true;
}
static void failed(uint32_t reason, uint16_t seq) {
    failed_count++;
    failed_reason = (uint8_t)reason;
    failed_seq = seq;
}
static void set_device_codec(uint16_t seq) {
    if (seq != 0 && !push()) {
        failed(RADIO_ERROR, seq);
    }
}

int main(void) {
    set_device_codec(7);
    assert(failed_count == 0);
    set_device_codec(0); // store-only pick: never pushes, never fails
    assert(failed_count == 0);
    while (push()) {
    } // fill
    set_device_codec(9);
    assert(failed_count == 1 && failed_seq == 9 && failed_reason == RADIO_ERROR);
    set_device_codec(0);
    assert(failed_count == 1);
    puts("ok");
    return 0;
}
