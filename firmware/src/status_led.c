#include "status_led.h"

#include <stdbool.h>

#include "pico/cyw43_arch.h"

#include "a2dp.h"
#include "board.h"
#include "bt.h"

void pl_status_led_service(uint64_t now_us) {
    static bool s_on;
    if (!pl_bt_status_radio_up()) {
        return;
    }
    bool on;
    if (pl_a2dp_media_streaming()) {
        on = true; // no LED traffic on the radio bus while audio flows
    } else if (pl_bt_status_connected()) {
        on = now_us % 2000000u >= 100000u;
    } else {
        on = now_us % 1000000u < 500000u;
    }
    if (on != s_on) {
        s_on = on;
        cyw43_arch_gpio_put(CYW43_WL_GPIO_LED_PIN, on);
    }
}
