// THROWAWAY coexistence soak spike (bead pico-link-l838.2). Not for merge.
// Advertise + hold one LE connection + dummy notify traffic while LDAC streams.
#ifndef BLE_SPIKE_H
#define BLE_SPIKE_H
#include <stdint.h>
#include <stdbool.h>
void pl_ble_spike_init(void);              // before hci_power_control
// Thread-context knobs (applied by a BTstack timer, never calls BTstack here).
void pl_ble_spike_set_adv(uint8_t mode);   // 0 off, 1 slow 1.28 s, 2 fast 100 ms
void pl_ble_spike_set_traffic(uint8_t on); // 0/1: 5 Hz notify + 1 KB burst / 5 s
void pl_ble_spike_set_params(uint16_t mn, uint16_t mx, uint16_t lat, uint16_t to, bool ll);
void pl_ble_spike_update_now(void);
void pl_ble_spike_status(void);            // log a status line
#endif
