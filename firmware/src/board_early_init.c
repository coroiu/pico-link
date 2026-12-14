// Custom board only (PICO_BOARD=pico_link_hw; firmware/CMakeLists.txt adds
// this file to that build and no other): work that has to happen before
// main(), from a pico-sdk runtime init hook.
//
// 1. Put the pins this firmware does not otherwise own, but whose reset state
//    is not safe to leave, into a safe state:
//    - PSRAM chip select (GPIO47) driven high. It shares the QSPI bus with
//      the flash and has only a 100k pull-up (R105) against the pad's reset
//      pull-down, which leaves it at an undefined level; a PSRAM that sees
//      itself selected can disturb flash (XIP) reads, and everything up to
//      here runs from flash. Nothing in this firmware uses the PSRAM. See
//      pico-link-hw bead pilink-6b0.
//    - ESP32 EN (GPIO20) and IO0/BOOT0 (GPIO21) released: input, pulls off,
//      output latch low, so that only ever switching the direction to output
//      pulls them low (open-drain). Their 10k pull-ups then let the ESP32
//      boot normally from its own flash. Nothing here drives them yet.
//
// 2. Encoder knob held at power-up (or at any reset) -> USB bootloader. SW101
//    (BOOTSEL) and SW102 (RESET) face into the PCB on this board revision, so
//    this is the escape for an image that hangs before the superloop, where
//    the X+Y hold (main.c) and picotool's reset interface (usb_reset.c) are
//    not running yet. It runs before the clocks, USB, the display or anything
//    else that could hang. Bead pico-link-rcvf.
//
// Both follow pico-link-hw's hardware test firmware (firmware/src/recovery.c,
// early_recovery_init), which ran this sequence on the first assembled board.
// Unlike that firmware this hook does NOT arm the watchdog: watchdog_sup.c
// owns it, and main.c snapshots the watchdog registers as its first
// statement. Nothing here touches the watchdog unless the knob is held.

#include <stdbool.h>

#include "board.h"
#include "hardware/gpio.h"
#include "hardware/sync.h"
#include "pico/bootrom.h"
#include "pico/runtime_init.h"

#if !defined(PICO_LINK_HW)
#error "board_early_init.c is only for PICO_BOARD=pico_link_hw"
#endif

// The knob must read low on every sample. These are CPU cycle counts and the
// hook runs before the clocks are set up, on the ring oscillator (roughly
// 11 MHz nominal, but its frequency varies), so they are sized for the
// fastest plausible clock: at 150 MHz the settle time is ~0.7 ms and the
// sampling window ~3.3 ms; at 11 MHz they are ~9 ms and ~45 ms. A
// bouncing or noisy line fails the check and the board boots normally.
#define PL_KNOB_SETTLE_CYCLES 100000u
#define PL_KNOB_SAMPLES 500
#define PL_KNOB_SAMPLE_GAP_CYCLES 1000u

static void pl_board_early_init(void) {
    // pico-sdk runs every per-core initialiser after all the others,
    // whatever its number says, so at this point the GPIO coprocessor is not
    // enabled yet -- and on RP2350 gpio_put()/gpio_set_dir() use it, so they
    // would fault. Run the two per-core steps this hook depends on now (both
    // are safe to run twice; the SDK runs them again later): the ROM state
    // reset and the coprocessor enable. Same as pico-link-hw's recovery.c.
    runtime_init_per_core_bootrom_reset();
    runtime_init_per_core_enable_coprocessors();
    __dsb();
    __isb();

    // 1. Safe pin states.
    gpio_init(PL_BOARD_PIN_PSRAM_CS);
    gpio_put(PL_BOARD_PIN_PSRAM_CS, 1);
    gpio_set_dir(PL_BOARD_PIN_PSRAM_CS, GPIO_OUT);

    const uint esp_straps[] = {PL_BOARD_PIN_ESP_EN, PL_BOARD_PIN_ESP_BOOT0};
    for (unsigned i = 0; i < sizeof(esp_straps) / sizeof(esp_straps[0]); i++) {
        gpio_init(esp_straps[i]); // input, output latch 0
        gpio_disable_pulls(esp_straps[i]);
    }

    // 2. Knob held -> BOOTSEL. R309 pulls the switch line up; the internal
    // pull-up is a backstop in case it is missing or open. input.c
    // re-initialises this pin later either way.
    gpio_init(PL_BOARD_INPUT_PIN_ENC_SW);
    gpio_pull_up(PL_BOARD_INPUT_PIN_ENC_SW);
    busy_wait_at_least_cycles(PL_KNOB_SETTLE_CYCLES);
    bool held = true;
    for (int i = 0; i < PL_KNOB_SAMPLES && held; i++) {
        held = !gpio_get(PL_BOARD_INPUT_PIN_ENC_SW);
        busy_wait_at_least_cycles(PL_KNOB_SAMPLE_GAP_CYCLES);
    }
    if (held) {
        // A software reset does not reset the ESP32: hold EN low (output latch
        // is already 0) so it drops any link for the whole bootloader stay.
        gpio_set_dir(PL_BOARD_PIN_ESP_EN, GPIO_OUT);
        // No activity LED on this board. Does not return.
        rom_reset_usb_boot(0, 0);
    }
}
// After the early peripheral resets (PICO_RUNTIME_INIT_EARLY_RESETS, 00100,
// which take IO_BANK0/PADS_BANK0 out of reset) and before the clocks
// (PICO_RUNTIME_INIT_CLOCKS, 00500). Same slot as pico-link-hw's hook.
PICO_RUNTIME_INIT_FUNC_HW(pl_board_early_init, "00360");
