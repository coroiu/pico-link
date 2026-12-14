// Onboard LED status for headless boards (stock Pico 2 W: the LED hangs off
// the CYW43, CYW43_WL_GPIO_LED_PIN).
#ifndef PL_STATUS_LED_H
#define PL_STATUS_LED_H

#include <stdint.h>

// Call from the superloop. Writes to the radio only when the LED changes.
//   off                          radio not up yet (booting)
//   even blink, 1 Hz             searching: no headphones connected
//   on, short off every 2 s      connected, not streaming
//   solid on                     streaming
void pl_status_led_service(uint64_t now_us);

#endif // PL_STATUS_LED_H
