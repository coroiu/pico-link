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

## 9. SCO-over-HCI image (bead pico-link-1q4u.3, built 2026-12-07, NOT flashed)

**Source of truth since bead pico-link-zj1c.13:** `firmware/esp32-controller/` (built by CI).
The SCO patch named below was replaced by those files.

**Version correction:** the images in sections 8 and 9 were built with ESP-IDF **v5.4**
(`~/esp/esp-idf`, 67c1de1e), not the v5.4.5 that section 1 recommends. Stay on v5.4 so the
only difference between the two images is SCO.

Patch (stock v5.4 example dir, supersedes the 3mbaud one for voice):
`2026-12-07-esp32-hci-3mbaud-sco.patch`. Delta from the current image, `sdkconfig.defaults`:

```
CONFIG_BTDM_CTRL_BR_EDR_MAX_SYNC_CONN=1        # was 0
CONFIG_BTDM_CTRL_BR_EDR_SCO_DATA_PATH_HCI=y    # was PCM (default)
```

Build: copy the patched example, `. ~/esp/esp-idf/export.sh && idf.py build` (build dirs:
`~/esp/ctrl3m-sco`; unchanged-config control: `~/esp/ctrl3m-base`; the image believed to be
on the board: `~/esp/ctrl3m`, do not rebuild it).

**Control build:** stock example + 3mbaud patch reproduces `ctrl3m` sources and `sdkconfig`
exactly; app and bootloader differ only in build date/time and the hashes over them.
SCO build `sdkconfig` differs only in the two keys above plus derived symbols (`*_EFF`; the
PCM pin-role options disappear). In the binary: config struct data path 1 -> 0 (HCI), max
sync 0 -> 1, a few memory-reservation literals, and hashes.

### Images

In `~/Documents/pico-link/`, each with `flash_args`, `sdkconfig`, ELF and `SHA256SUMS`:

| Directory | App sha256 | Bootloader sha256 |
| --- | --- | --- |
| `esp32-hci-3m-sco1-hcipath-20261207/` | `4ba2c84289fa1861d0193983c45f42f40343078ffaf3fadf3cdfbd83fb76fa17` | `177e1c781096ec23944a2c575f341593af1f7ecabaed6c2ce740acc4ff804ac8` |
| `esp32-hci-3m-sco0-ROLLBACK-20261206/` | `6f05a04d5d45775add9abeb32361c3f1124b2d4dd710f023754a5842ae3026e9` | `8f7b50c2af1346e5875b33f18b13ee27c4131fca01eba348ba1df79799b95b23` |

Partition table (both): `7f00b6c042a89b15b0cac534f82ed988caf29278ff5700b0c511eb1b5bb7c820`.
RP2350 bridge: `pico_link_hwtest-35a928d.uf2`
(`18c9427b3d511e7f4baecd64933655d616738759658979849de4fcc88aa4c3c7`, pico-link-hw 35a928d,
pico-sdk 2.2.0; built, this particular file not yet run).
`~/esp/esp32-backup-2026-12-01.bin` is the pre-project 4 MB dump, not the rollback image.

### Flash and rollback (custom board)

```bash
cd /Users/andreas/code/esp32-bluetooth-tx
D=~/Documents/pico-link
# 1. RP2350 into BOOTSEL (debug build; otherwise hold the encoder knob at power-up)
python3 tools/usb-console/cdc_sender.py --bootsel
picotool load -v -x $D/pico_link_hwtest-35a928d.uf2
# 2. enter the bridge
python3 tools/usb-console/cdc_rw.py --vid 0x2e8a --pid 0x9 --iface 1 --duration 5 u
. ~/esp/esp-idf/export.sh
ls /dev/cu.usbmodem*; PORT=/dev/cu.usbmodemXXXX      # the bridge port
ARGS="--flash_mode dio --flash_freq 40m --flash_size 2MB"
FILES="0x1000 bootloader/bootloader.bin 0x8000 partition_table/partition-table.bin 0x10000 controller_hci_uart.bin"
# 3. BEFORE writing: prove the rollback image is what is on the chip
(cd $D/esp32-hci-3m-sco0-ROLLBACK-20261206 && shasum -c SHA256SUMS && \
  esptool.py --chip esp32 -p $PORT -b 115200 verify_flash ${=ARGS} ${=FILES})
# If verify fails, stop and dump first:
#   esptool.py --chip esp32 -p $PORT -b 115200 read_flash 0 0x400000 $D/esp32-before-sco.bin
# 4. flash the SCO image
(cd $D/esp32-hci-3m-sco1-hcipath-20261207 && shasum -c SHA256SUMS && \
  esptool.py --chip esp32 -p $PORT -b 115200 write_flash ${=ARGS} ${=FILES})
```

**Rollback:** steps 1-2, then

```bash
(cd $D/esp32-hci-3m-sco0-ROLLBACK-20261206 && \
  esptool.py --chip esp32 -p $PORT -b 115200 write_flash ${=ARGS} ${=FILES})
```

(`${=VAR}` is zsh word splitting; in bash write `$VAR`.) Afterwards: press the encoder knob
to leave the bridge, then `B` back to BOOTSEL
(`cdc_rw.py --vid 0x2e8a --pid 0x9 --iface 1 B`) and load the pico_link UF2 that was there
before. Keep to one tool on the port at a time.

### What the controller reports (static analysis of the ESP32 ROM)

`hci_rd_buff_size_cmd_handler` (ROM 0x40052808, identical in rev0 and rev300 ELFs) returns
constants: **ACL 1021 x 9, SCO 255 x 4**. BTstack will use SCO 255 x **3**
(`MAX_NR_CONTROLLER_SCO_PACKETS`). Not confirmed on the wire; the boot console line
`BTSTACK: hci_read_buffer_size: ...` shows it. **These values do not depend on Kconfig**, so
design spike S0's "SCO len/count > 0" criterion would also pass on the old image and proves
nothing about SCO. S0 hardware can only show "A2DP/LDAC 990 unharmed"; SCO itself is
proven in S1 (Setup Synchronous Connection accepted, packets flowing both ways).

### RP2350 side (code reading, BTstack from pico-sdk 2.1.1)

- H4 (`hci_transport_h4.c`) parses type 0x03: 3-byte header, 1-byte length. Max 255 fits the
  incoming buffer. TX is the same path as ACL.
- `hal_uart_dma_rp2350.c` is packet-type agnostic: one DMA block per H4 request. No change
  needed. A SCO packet costs three blocks (type, header, payload); RTS/CTS covers the
  re-arm gaps. Latency/jitter under load is unmeasured. A SCO TX can wait behind one ACL
  packet (~3.4 ms at 3 Mbaud, ~11 ms at 921600, against a 7.5 ms period).
- **S1 must change `btstack_config.h` (PICO_LINK_HW block):** define `ENABLE_SCO_OVER_HCI`
  (not defined today), and raise `MAX_NR_HCI_CONNECTIONS` from 1 to **2**: a SCO link is a
  second `hci_connection_t`, so with 1 it cannot be created (design doc omits this).
- With today's firmware and the SCO image, a headset-initiated SCO request is still
  rejected by BTstack (no free connection slot, `hci.c` CONNECTION_REQUEST), so flashing
  the SCO image first is expected to be harmless. The comment in `hfp_batt.c:7` (controller
  has 0 sync connections) becomes stale.
- `ENABLE_HCI_CONTROLLER_TO_HOST_FLOW_CONTROL` is on with 3 x 120-byte host SCO buffers;
  whether this controller honours SCO flow control in either direction is unknown (S1).

