# ESP32 HCI controller firmware: build recipe (desk research)

Bead pico-link-6r79.5. Parent design: `2026-12-06-custom-board-bluetooth.md`.
Desk research only. Nothing here has been built or flashed. Items marked
**UNVERIFIED** are not established by any source read.

## 1. Which ESP-IDF and which example

- **Use ESP-IDF v5.4.5** (latest v5.4 release at time of writing). The pico-link-hw
  README was checked against v5.4 sources, and v5.4.5 contains
  `examples/bluetooth/hci/controller_hci_uart_esp32` (verified via GitHub contents API).
- Newer trees: v5.5.6 and v6.0.3 keep the same example and the same Kconfig. The
  ESP-IDF master README says the example was **removed in v6.1** in favour of a
  single `examples/bluetooth/hci/controller_hci_uart` (`idf.py set-target esp32`,
  settings in `sdkconfig.defaults.esp32`, same pins, uses
  `CONFIG_BTDM_CTRL_HCI_UART_INIT_BY_CONTROLLER`). The v6.1.1 tag still lists the old
  directory, so the removal boundary is unclear. Avoid the question: pin v5.4.5.
- The example is only a stub: `main/controller_hci_uart_demo.c` calls `nvs_flash_init`,
  `uart_set_pin(UART_NO, 5, 18, 19, 23)`, `esp_bt_controller_init(&bt_cfg)`,
  `esp_bt_controller_enable(ESP_BT_MODE_BTDM)`. The controller owns the UART/UHCI after that.

## 2. Pins (correction to the bead text)

The bead text says "IO18 TX, IO5 RX". The example hardcodes the opposite and the
pico-link-hw netlist note matches the example:

| ESP32 pin | Function | RP2350 side (hw README) |
| --- | --- | --- |
| IO5 | HCI TX | GPIO5 (RX) |
| IO18 | HCI RX | GPIO4 (TX) |
| IO19 | RTS | GPIO6 (CTS) |
| IO23 | CTS | GPIO7 (RTS) |

The example's defaults therefore already match the board (TX 5, RX 18, RTS 19, CTS 23).
No pin patch is needed. If the netlist were actually IO18=TX the pins would have to be
changed in `uart_gpio_reset()`'s `uart_set_pin(..., tx, rx, rts, cts)` call; re-check
the schematic once, since the bead and the hw README disagree.

## 3. Recipe (step 1: 921600)

```bash
. $IDF_PATH/export.sh                      # v5.4.5
cp -r $IDF_PATH/examples/bluetooth/hci/controller_hci_uart_esp32 esp32-controller
cd esp32-controller
idf.py set-target esp32
# append the block below to sdkconfig.defaults BEFORE the first build
idf.py build
```

Edit `main/controller_hci_uart_demo.c`: change
`esp_bt_controller_enable(ESP_BT_MODE_BTDM)` to `ESP_BT_MODE_CLASSIC_BT`. This is
mandatory in BR/EDR-only mode: `bt.c` (v5.4.5, ~line 1919) returns
`ESP_ERR_INVALID_ARG` when the enable mode differs from the mode set at init, and the
init mode comes from the Kconfig mode.

`sdkconfig.defaults` changes (stock file shown first, then ours):

```
# stock, unchanged
CONFIG_BT_ENABLED=y
CONFIG_BT_BLUEDROID_ENABLED=n
CONFIG_BT_CONTROLLER_ONLY=y
CONFIG_BT_CONTROLLER_ENABLED=y
CONFIG_BTDM_CTRL_HCI_MODE_UART_H4=y
CONFIG_BTDM_CTRL_HCI_UART_NO=1
CONFIG_BTDM_CTRL_HCI_UART_BAUDRATE=921600
CONFIG_BTDM_CTRL_MODEM_SLEEP=n          # keep: no eHCILL, the host design assumes it
# ours
CONFIG_BTDM_CTRL_MODE_BTDM=n
CONFIG_BTDM_CTRL_MODE_BLE_ONLY=n
CONFIG_BTDM_CTRL_MODE_BR_EDR_ONLY=y
CONFIG_BTDM_CTRL_HCI_UART_FLOW_CTRL_EN=y # default y; stated for clarity
CONFIG_BTDM_CTRL_BR_EDR_MAX_ACL_CONN=2   # stock 7; A2DP+AVRCP needs 1-2 (range 1-7)
CONFIG_BTDM_CTRL_BR_EDR_MAX_SYNC_CONN=0  # stock 3; no SCO (range 0-3)
CONFIG_BOOTLOADER_LOG_LEVEL_NONE=y       # UNVERIFIED key name; check menuconfig
CONFIG_LOG_DEFAULT_LEVEL_NONE=y          # UNVERIFIED key name; check menuconfig
```

Notes:
- The design doc names `CONFIG_EXAMPLE_HCI_UART_BAUDRATE`. **That key does not exist.**
  The real symbols are `CONFIG_BTDM_CTRL_HCI_UART_BAUDRATE` / `..._UART_NO` /
  `..._FLOW_CTRL_EN` (components/bt/controller/esp32/Kconfig.in). The example ships no
  Kconfig of its own; `PL_ESP32_HCI_BAUD` must match the former.
- `BLE_MAX_CONN` is irrelevant in BR/EDR-only mode (the `_EFF` symbol only applies to BLE/BTDM).
- `sdkconfig.defaults` only applies when no `sdkconfig` exists; delete `sdkconfig`
  and `build/` when changing it (same trap as the pico-sdk stale cache).
- Mode symbol names `CONFIG_BTDM_CTRL_MODE_BR_EDR_ONLY` verified in the stock defaults file.

### Quieter boot

- `CONFIG_BOOTLOADER_LOG_LEVEL_NONE` and `CONFIG_LOG_DEFAULT_LEVEL_NONE` (or WARN) cut
  the second-stage bootloader and app logs. Confirm exact names in `idf.py menuconfig`.
- The ESP32 **ROM** banner (`ets Jun 8 2016 ...`, boot mode, `load:`/`entry` lines) is
  printed by mask ROM on UART0 at 115200 and cannot be turned off by sdkconfig. Per the
  ESP32 datasheet strapping table, GPIO15 (MTDO) low at reset silences it
  (UNVERIFIED here, and GPIO15 is a board strap we may not be able to drive).
  It is on UART0 (IO1/IO0), not the HCI UART, so it does not disturb HCI; it only
  matters for boot time/ the `e` test.

## 4. Baud: 3 Mbaud is NOT selectable through Kconfig

- `BTDM_CTRL_HCI_UART_BAUDRATE` is `range 115200 921600`, default 921600, in v5.4.5,
  v5.5.6 and v6.0.3 Kconfig.in. Writing 3000000 in `sdkconfig.defaults` will be
  rejected or clamped by kconfig. **The "step 6 = 3 Mbaud, no code" assumption in the
  design doc is wrong as stated.**
- The value is consumed at runtime: `BT_CONTROLLER_INIT_CONFIG_DEFAULT()` fills
  `.hci_uart_baudrate = CONFIG_BTDM_CTRL_HCI_UART_BAUDRATE` (esp_bt.h) and the struct is
  passed to the closed controller library via `esp_bt_controller_init(&bt_cfg)`.
  So the likely path to 3 Mbaud is a one-line app change:
  `bt_cfg.hci_uart_baudrate = 3000000;` after the macro, before init.
  **UNVERIFIED:** whether the closed-source controller lib accepts it (it may validate,
  or may programme the UART divider correctly; Kconfig help says "use standard
  baudrate"). Also unverified: ESP32 divider accuracy claim in the design (APB 80 MHz,
  26.6875) is arithmetic only. The ESP32 UART itself supports several Mbaud, so the
  hardware is not the limit. This needs a hardware test; plan for it as a spike in the
  step-6 bead, and keep 921600 as the fallback (330 kbps LDAC cap).
- No runtime baud-change HCI command exists in the example (consistent with the design doc).

## 5. Flashing through the pico-link-hw test-firmware bridge

From the hw README: menu `u`, close the terminal, then esptool/idf.py on the same
port; bridge follows the host baud; DTR/RTS map to BOOT0/EN; "if `--baud` above
460800 fails, lower it". Known: 460800 failed here, 115200 worked.

```bash
idf.py -p /dev/cu.usbmodemXXXX -b 115200 flash
# or: esptool.py --port ... -b 115200 write_flash @flash_args   (from build/)
```
- Use `-b 115200`. The binary is a few hundred KB, so about 30-60 s. Do not retry
  460800; bead pilink-style bridge debugging is out of scope.
- Leave the bridge with the encoder knob (ESP32 resets into normal boot) or open the
  port at 300 baud. Then run `h` (HCI check).
- If the ROM bootloader sync fails even at 115200, try `--no-stub` (speculative:
  the stub's baud-switch is the most likely thing to differ on a bridge).
- The failure above 460800 is likely the bridge's USB-CDC to UART path (UART
  FIFO/IRQ or no flow control on UART0 in the test firmware), not esptool. UNVERIFIED.

## 6. Controller facts: ACL buffers, flow control, throughput

All three are **UNVERIFIED**. A search of Espressif docs, the example sources and the
web found nothing authoritative.

- **ACL buffer counts/size:** not documented. The controller lib is closed; Kconfig
  exposes only connection counts, not buffer counts. The only source of truth is the
  `HCI_Read_Buffer_Size` response at bring-up. Action: log it in the `h` test or the
  first BTstack boot (BTstack logs ACL len/num). The design doc's 1021-byte ACL
  figure (hci.c comment about ESP32 quirks) is the only number on file.
- **Controller-to-host flow control:** no documentation that
  `Set_Controller_To_Host_Flow_Control` / `Host_Buffer_Size` are supported. BTstack's
  fallback is to rely on hardware RTS/CTS, which Espressif states is mandatory for this
  example ("RTS/CTS required"). Recommendation stands: ENABLE_HCI_CONTROLLER_TO_HOST_FLOW_CONTROL
  off for H4 unless the commands succeed.
- **Sustained A2DP throughput:** no published numbers for ESP32 as an external HCI
  controller. ESP32 supports EDR (2/3 Mbps) per the datasheet; A2DP source on the
  same silicon runs SBC/AAC in Espressif's Bluedroid, but LDAC 990 (~1 Mbps of media)
  over HCI UART is not documented anywhere found. Measure.
- A forum report (esp32.com, ESP-IDF 4.1) had HCI over UART working at 921600 but with
  dropped data until flow control/wiring was sorted. This agrees with the RTS/CTS
  requirement; it is anecdotal.

## 7. Sources

- Example README (v5.4): https://github.com/espressif/esp-idf/blob/release/v5.4/examples/bluetooth/hci/controller_hci_uart_esp32/README.md
- Example source/defaults read via GitHub API at tag v5.4.5: `examples/bluetooth/hci/controller_hci_uart_esp32/{main/controller_hci_uart_demo.c,sdkconfig.defaults}`
- Kconfig (baud range, flow ctrl, ACL/SYNC ranges): https://github.com/espressif/esp-idf/blob/v5.4.5/components/bt/controller/esp32/Kconfig.in (same range at v5.5.6, v6.0.3)
- `esp_bt_controller_enable` mode check and baud field: https://github.com/espressif/esp-idf/blob/v5.4.5/components/bt/controller/esp32/bt.c and https://github.com/espressif/esp-idf/blob/v5.4.5/components/bt/include/esp32/include/esp_bt.h
- Replacement example and removal note (master): https://github.com/espressif/esp-idf/blob/master/examples/bluetooth/hci/controller_hci_uart_esp32/README.md ; migration guide https://docs.espressif.com/projects/esp-idf/en/latest/esp32c3/migration-guides/release-6.x/6.1/bt_common.html
- Forum thread (anecdotal): https://esp32.com/viewtopic.php?p=66022
- pico-link-hw bridge/flash notes: https://github.com/coroiu/pico-link-hw/blob/main/firmware/README.md
- BTstack flow-control option: https://github.com/bluekitchen/btstack/blob/8cbbcccdda01807650583e5dc712acc4367be5d3/doc/manual/docs/how_to.md

## 8. Spike result (bead pico-link-6r79.6, hardware verified)

**3 Mbaud works.** `bt_cfg.hci_uart_baudrate = 3000000` after the init macro is accepted by
the closed controller lib (patch: `2026-12-06-esp32-hci-3mbaud.patch`, applies to the stock
v5.4.5 example dir; also BR/EDR-only + ACL 2 / SCO 0). RP2350 built with
`-DPL_ESP32_HCI_BAUD=3000000`: HCI_STATE_WORKING, connect, LDAC 990 kbps stream with
stop_queue_full=0 over 3+ min. Flash via the hwtest bridge at 115200 worked (the hwtest menu
is drivable with cdc_rw.py --vid 0x2e8a --pid 0x9 --iface 1). `PL_BT_LDAC_MAX_KBPS` is now a
build-time override (`-DPL_BT_LDAC_MAX_KBPS=990`). The ESP32 must match the RP2350 build baud.
