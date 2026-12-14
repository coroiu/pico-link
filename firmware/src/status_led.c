#include "status_led.h"

#include <stdbool.h>

#include "pico/cyw43_arch.h"

#include "a2dp.h"
#include "board.h"
#include "bt.h"
#include "status_led_logic.h"

void pl_status_led_service(uint64_t now_us, uint8_t base, uint8_t cue) {
    static bool s_on;
    static pl_led_cue_state_t s_cue;
    if (!pl_bt_status_radio_up()) {
        return;
    }
    // While audio flows the status pattern is solid, so it costs no LED
    // traffic on the radio bus; a cue or voice writes a few times.
    const bool on = pl_led_level(&s_cue, cue, base, pl_a2dp_media_streaming(), pl_bt_status_connected(), now_us);
    if (on != s_on) {
        s_on = on;
        cyw43_arch_gpio_put(CYW43_WL_GPIO_LED_PIN, on);
    }
}
