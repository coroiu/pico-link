// Onboard LED status for headless boards (stock Pico 2 W: the LED hangs off
// the CYW43, CYW43_WL_GPIO_LED_PIN).
#ifndef PL_STATUS_LED_H
#define PL_STATUS_LED_H

#include <stdint.h>

// Call from the superloop. Writes to the radio only when the LED changes.
// `base` is pl_ui_led_base(), `cue` is pl_ui_take_led_cue(); a cue is shown by
// inverting the base pattern (status_led_logic.h).
//   off                          radio not up yet (booting)
//   even blink, 1 Hz             searching: no headphones connected
//   on, short off every 2 s      connected, not streaming
//   solid on                     streaming
//   blink, 4 Hz                  the button's pairing flow is running
//   on, two short offs every 2 s headset microphone live
void pl_status_led_service(uint64_t now_us, uint8_t base, uint8_t cue);

#endif // PL_STATUS_LED_H
