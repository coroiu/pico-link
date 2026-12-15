// Pico Link firmware -- the UAC1 AudioControl status word (USB Audio Class 1.0
// spec 3.7.2.2), header-only and free of TinyUSB so it is host-tested
// (firmware/tests/test_uac1_status_logic.c). Bead pico-link-53wk.9.
//
// The status interrupt endpoint carries 2-byte words:
//   byte 0 bStatusType: D7 interrupt pending, D6 memory contents changed,
//                       D3..0 originator type (0 AudioControl interface,
//                       1 AudioStreaming interface, 2 AudioStreaming endpoint)
//   byte 1 bOriginator: ID of the terminal or unit that changed
// A feature-unit volume/mute change is reported by the AudioControl interface
// naming the feature unit. D7/D6 stay clear: nothing else is pending, and the
// change is to a control value, not to addressable memory.
#ifndef PICO_LINK_UAC1_STATUS_LOGIC_H
#define PICO_LINK_UAC1_STATUS_LOGIC_H

#include <stdint.h>

#define PL_UAC1_STATUS_LEN 2

#define PL_UAC1_STATUS_ORIG_AC_INTERFACE 0x00
#define PL_UAC1_STATUS_ORIG_AS_INTERFACE 0x01
#define PL_UAC1_STATUS_ORIG_AS_ENDPOINT 0x02
#define PL_UAC1_STATUS_MEMORY_CHANGED 0x40
#define PL_UAC1_STATUS_INTERRUPT_PENDING 0x80

static inline void pl_uac1_status_word_entity(uint8_t entity_id, uint8_t out[PL_UAC1_STATUS_LEN]) {
    out[0] = PL_UAC1_STATUS_ORIG_AC_INTERFACE;
    out[1] = entity_id;
}

#endif
