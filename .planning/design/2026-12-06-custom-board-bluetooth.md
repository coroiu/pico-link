# Custom board Bluetooth: BTstack over HCI UART to the ESP32 (Ada)

Bead `pico-link-6r79`. Status: Proposed. Base: `main` at `7528416`.

## 1. Overview

On `PICO_BOARD=pico_link_hw`, Bluetooth Classic comes from an ESP32-WROOM-32UE
running Espressif's `controller_hci_uart_esp32` example (ESP-IDF v5.4: UART1, H4,
921600 baud, RTS/CTS). BTstack stays the host on the RP2350. That build currently
forces `PL_DIAG_SKIP_BT`, so it also loses everything gated behind it.

The design keeps BTstack's threading model **identical on both boards**. Only the
HCI transport changes, along with the code that brings the controller up. All of
that board-specific code sits behind one new seam, `pl_bt_transport_init()`.

## 2. What the current architecture depends on (read before changing anything)

- **BTstack runs in a low-priority IRQ, not in the superloop.** Today that is
  `pico_cyw43_arch_threadsafe_background`: `cyw43_arch_init()` builds an
  `async_context_threadsafe_background` with a claimed user IRQ at
  `PICO_LOWEST_IRQ_PRIORITY`, and `btstack_cyw43_init()` (pico-sdk
  `pico_cyw43_driver/btstack_cyw43.c`) runs `btstack_memory_init()`, then
  `btstack_run_loop_init(btstack_run_loop_async_context_get_instance(ctx))`, then
  `hci_init(hci_transport_cyw43_instance(), NULL)`, then sets up the TLV.
- **About 40 contracts assume that context.** `persist.c`/`persist.h` ("async_context
  ONLY" for flash writes), `bt.c` (`pl_bt_pending_service` runs from the 100 ms
  heartbeat timer; the MPSC event ring with an IRQ producer), `a2dp.c` (10 ms media
  timer, core1 `__sev` handoff, the "never pl_log on the hot path" rule tied to the
  0xC0 USB pump), and `codec_ldac.c` ("background async_context, never
  concurrently"). The USB pump (0xC0 user IRQ) has to keep preempting BTstack.
- **Nothing outside `main.c` touches cyw43.** Grepped: the only cyw43 calls are
  `main.c:28` (include) and `main.c:475` (`cyw43_arch_init`). USB, audio, timers,
  the core1 encoder, the DSP and the watchdog have no cyw43 dependency. They only
  depend on BTstack running in that async_context.
- **TLV and link keys are already ours.** `persist.c:561-567` builds its own
  `btstack_tlv_flash_bank` and calls `hci_set_link_key_db`, so it does not rely on
  `btstack_cyw43_init()`'s `setup_tlv()`. Nothing there needs porting.
- No vendor HCI commands are sent to the CYW43 (`bt.c`/`a2dp.c` only send standard
  commands). No DMA IRQ, UART or extra user IRQ is in use besides the USB pump's.

## 3. Run loop decision

**Keep `btstack_run_loop_async_context`. Give it our own
`async_context_threadsafe_background` instead of cyw43's.**

- pico-sdk ships this as the standalone library `pico_btstack_run_loop_async_context`
  (`pico_btstack/CMakeLists.txt:227`). It depends only on `pico_btstack_base` and
  `pico_async_context_base`, not on cyw43. It supports data sources and
  `poll_data_sources_from_irq` (`btstack_run_loop_async_context.c:24-106`), which is
  what BTstack's UART driver uses.
- Build the context with `async_context_threadsafe_background_default_config()`,
  the same config cyw43_arch uses (`cyw43_arch_threadsafe_background.c:32`). That
  gives the same lowest IRQ priority and the same single-logical-thread
  serialisation, so every contract in section 2 holds without edits.

**Rejected: `btstack_run_loop_embedded`.** It runs BTstack in thread context from
the superloop. The superloop's period is 16-40 ms; the media timer needs 10 ms.
Every "IRQ/async_context only" contract in `persist.c`, `bt.c` and `a2dp.c` would
flip meaning. This is the quick fix that looks smaller and would break audio
pacing and flash-write safety. Do not do it.

## 4. Transport

Use the stack BTstack itself recommends for embedded UART controllers:

```
hci_transport_h4 (BTstack src/hci_transport_h4.c)
  -> btstack_uart_block_embedded (BTstack platform/embedded/btstack_uart_block_embedded.c)
     -> hal_uart_dma.h implementation: NEW firmware/src/hal_uart_dma_rp2350.c
```

Both BTstack files are in the vendored pico-sdk btstack but **not** compiled by any
`pico_btstack_*` target. Add them to `pico_link`'s sources for this board only.

### 4.1 `hal_uart_dma_rp2350.c` (uart1 + 2 DMA channels)

- **Pins:** GPIO4 TX, GPIO5 RX, GPIO6 CTS, GPIO7 RTS. **Use `GPIO_FUNC_UART` (F2)
  on all four.** `UART_FUNCSEL_NUM()` chooses the aux UART function (F11) for 6/7,
  which is wrong here. This was measured in pico-link-hw.
- `uart_init(uart1, baud)`, 8N1, FIFOs on, `uart_set_hw_flow(uart1, true, true)`.
  The PL011 deasserts RTS from its 32-byte RX FIFO level, so the ESP32 is held
  off while BTstack is busy. This is what makes block DMA safe when the
  low-priority IRQ gets preempted.
- `hal_uart_dma_send_block(data, len)`: TX DMA paced by uart1's TX DREQ. On
  completion, call `block_sent`.
- `hal_uart_dma_receive_block(buf, len)`: RX DMA for exactly `len` bytes (H4 asks
  for the 1-byte type, then the header, then the payload). On completion, call
  `block_received`.
- DMA completion runs on `DMA_IRQ_1` through `irq_add_shared_handler`, with
  `dma_claim_unused_channel` for both channels. Never hard-code channels: the ST7789
  and PSRAM paths already claim DMA. The callbacks only call
  `btstack_run_loop_poll_data_sources_from_irq()`, which sets the async_context's
  work pending. No BTstack work happens in the DMA IRQ.
- `hal_uart_dma_set_baud`: `uart_set_baudrate`. `set_flowcontrol`: toggle hw flow.
  `get_supported_sleep_modes` returns 0, and `set_sleep_mode`/`set_sleep`/
  `set_csr_irq_handler` are no-ops (no eHCILL; the example controller does not sleep).
- `hal_uart_dma_init` also drains the RX FIFO, so boot garbage cannot desync H4.

### 4.2 BTstack wiring (`firmware/src/bt_transport_esp32.c`, new)

```c
static const hci_transport_config_uart_t cfg = {
    HCI_TRANSPORT_CONFIG_UART, PL_ESP32_HCI_BAUD, PL_ESP32_HCI_BAUD /* main */, 1 /* flow */, NULL, BTSTACK_UART_PARITY_OFF };
// btstack_memory_init(); btstack_run_loop_init(btstack_run_loop_async_context_get_instance(&ctx.core));
// hci_init(hci_transport_h4_instance_for_uart(btstack_uart_block_embedded_instance()), &cfg);
// hci_set_control(&pl_esp32_control);   // section 5
```

- **No chipset driver.** The ESP32 is a standard HCI controller; BTstack's `chipset/`
  has nothing for it and nothing is needed. One known ESP32 quirk is already handled
  upstream in `hci.c:3558`: the SC level-4 pre-check is skipped until the remote
  features are known.
- **Baud is fixed and set at compile time on both ends.** Without a chipset driver,
  BTstack ignores `baudrate_main` (`hci.c:1805/1882`), and the Espressif example has
  no runtime baud-change command. `PL_ESP32_HCI_BAUD` is a CMake cache variable that
  must match the controller build's `CONFIG_EXAMPLE_HCI_UART_BAUDRATE`. Start at
  921600 (proven). Section 7 explains why that is not the final value.
- `btstack_config.h` stays shared. Add board-conditional items under a
  `PL_BT_TRANSPORT_H4` compile definition (the BTstack sources compile inside
  `pico_link`, so a target definition reaches them):
  - `HCI_INCOMING_PACKET_BUFFER_SIZE` must cover the ESP32's 1021-byte ACL.
  - `HCI_ACL_CHUNK_SIZE_ALIGNMENT` is a cyw43-only requirement and is harmless to keep.
  - `ENABLE_HCI_CONTROLLER_TO_HOST_FLOW_CONTROL` should go **off** for H4 if bring-up
    shows the ESP32 rejects `Set_Controller_To_Host_Flow_Control` / `Host_Buffer_Size`.
    UART RTS backpressure makes it redundant on this link. Measure it, don't assume.

## 5. ESP32 EN / IO0 control

- **Open-drain only.** To assert, drive the pin as an output low. To release, make it
  an input with pulls off; R201/R202 (10k) pull it high. `board_early_init.c`
  already releases both at power-up, so the ESP32 boots in parallel with the RP2350.
- **Always reset the ESP32 when the host starts.** A warm RP2350 reboot (watchdog,
  BOOTSEL reflash, panic) does not reset the ESP32. A controller left with a live
  ACL and stale connection handles confuses a fresh host more than `HCI_Reset`
  fixes. So:
  1. `pl_esp32_reset_begin()` runs early in `main()`, before USB/UI init: hold IO0
     released (high = normal boot), pull EN low for 10 ms (the datasheet minimum is
     about 50 us), release it, and record a timestamp.
  2. `pl_bt_transport_init()` (where `cyw43_arch_init()` is called today) does
     `sleep_until(stamp + PL_ESP32_BOOT_MS)`. Most of that wait overlaps the USB/UI
     init. It then drains the RX FIFO and starts BTstack. Begin with
     `PL_ESP32_BOOT_MS = 1500` and tighten it once the boot is timed on hardware
     (the ESP32 log on UART0 / GPIO1 can timestamp it).
  3. BTstack's `HCI_Reset` resends every 200 ms (`HCI_RESET_RESEND_TIMEOUT_MS`).
     That absorbs a boot that runs slightly late.
- `pl_esp32_control` (a `btstack_control_t`): `on` is a no-op once
  `pl_bt_transport_init` has waited, and `off` asserts EN. Through this hook, a
  later recovery path (power-cycle the controller on HCI timeout) has a place to
  live without touching `bt.c`. That recovery path is out of scope here, because
  `on` cannot block 1.5 s in IRQ context.
- IO0 is driven low only by a future in-firmware ESP32 flasher. Nothing in this
  epic touches it except to keep it released.

## 6. The seam, and dropping `PL_DIAG_SKIP_BT` for this board

New `firmware/src/bt_transport.h`:

```c
void pl_bt_transport_early(void);  // ESP32: EN pulse + stamp. cyw43: no-op.
bool pl_bt_transport_init(void);   // ESP32: wait, h4/uart/async_context, hci_init. cyw43: cyw43_arch_init().
```

- `bt_transport_cyw43.c` contains today's `cyw43_arch_init()` call, moved verbatim.
  `bt_transport_esp32.c` and `hal_uart_dma_rp2350.c` are the new code. CMake picks
  the files by `PL_BOARD_HAS_CYW43`.
- `main.c` loses its `#include "pico/cyw43_arch.h"`, its `#error`, and the
  `PL_BOARD_HAS_CYW43` log split. The block from `main.c:474` onward becomes
  `if (!pl_bt_transport_init()) halt;` followed by the unchanged `pl_bt_init(ui)`.
  Board knowledge then sits in the transport files, `board.h` and CMake, and
  nowhere in `main.c`, `bt.c` or `a2dp.c`.
- CMake: `if(PL_DIAG_SKIP_BT OR NOT PL_BOARD_HAS_CYW43)` becomes
  `if(PL_DIAG_SKIP_BT)`. For `pico_link_hw`, link `pico_btstack_run_loop_async_context`
  and `pico_async_context_threadsafe_background` explicitly (cyw43_arch pulled
  both in transitively before) plus `hardware_uart`. `PL_DIAG_SKIP_BT` remains a
  diagnostic option on both boards.

**What comes back automatically once the skip is lifted** (all inside the existing
`#ifndef PL_DIAG_SKIP_BT` blocks, so no code moves):

- `pl_bt_init` -> `pl_persist_init` (TLV, link keys, device records, presets).
- The PL:S:0/1/2/4 boot snapshot pushes (`main.c:490-558`).
- The core1 encoder launch (`main.c:570`).
- The superloop's `pl_bt_drain_events`, `pl_a2dp_poll_levels`/`poll_ldac_bitrate`,
  the DSP submit/service, `pl_bt_poll_commands`, and **`pl_persist_service`**.
- The watchdog BTstack checkpoint (`watchdog_sup.c:279`) and the `bt.c:776/809/860`
  skip stubs.
- The **DSP not-in-flash post-build check** (`CMakeLists.txt:739`, `if(NOT
  PL_BT_SKIPPED)`). It re-arms by itself because core1 is linked again. Verify it
  runs and passes on a `pico_link_hw` build; do not edit it.
- USB audio goes somewhere again: `pcm_ring` feeds core1, which feeds A2DP.

Flash-bank offset: `PICO_FLASH_BANK_STORAGE_OFFSET` assumes 16 MB. The custom board
has a W25Q128JV (16 MB), so it is unchanged.

**Pairing does not carry over between boards.** The BD_ADDR now comes from the
ESP32 eFuse. Headphones paired to the Pimoroni see a new device, and the TLV store
is per-flash anyway.

## 7. A2DP / LDAC viability

- **SCO, eSCO and ISO are not needed.** A2DP and AVRCP are ACL only (HFP is already
  ruled out project-wide), so the controller's SCO data path config doesn't matter.
- **921600 baud cannot carry LDAC 990.** 8N1 is 10 bits per byte, so 92.16 kB/s is
  737 kbps of H4 bytes. Per media packet, H4 + ACL + L2CAP + RTP + media header add
  about 22 B (about 3 %). Required link rate:

  | LDAC rung | needs | load at 921600 | at 2 Mbaud | at 3 Mbaud |
  | --- | --- | --- | --- | --- |
  | 990 kbps | ~1.02 Mbps | 139 % (impossible) | 51 % | 34 % |
  | 660 kbps | ~0.68 Mbps | 92 % (no headroom) | 34 % | 23 % |
  | 330 kbps | ~0.34 Mbps | 46 % | 17 % | 11 % |

  So step 1 runs at 921600 and is limited to 330 (the ABR floor default rung) and
  SBC. **The target is 3 Mbaud.** Divisors: RP2350 at clk_peri 150 MHz gives
  150e6/(16*3e6) = 3.125 exactly (2 Mbaud: 4.6875, also exact). ESP32 at APB
  80 MHz gives 26.6875, an error of about 0.06 %. Both are well inside UART tolerance.
- **Raising the baud means rebuilding and reflashing the ESP32.** The Espressif
  example has no runtime baud change, and adding one means patching Espressif code,
  which is not worth it. Reflashing currently goes through the pico-link-hw *test*
  firmware's `u` bridge, and 460800 failed through that bridge (115200 worked). That
  is a RP2350 round trip: flash the test firmware, flash the ESP32, flash pico-link
  again. It is acceptable for a one-off. An in-firmware bridge is a separate,
  later bead.
- **Controller build config is part of this design.** Commit a reproducible recipe
  with no code: `firmware/esp32-controller/sdkconfig.defaults` plus a README. The
  Espressif example is CC0. Set:
  - `CONFIG_EXAMPLE_HCI_UART_BAUDRATE`: 921600 in step 1, 3000000 in step 6.
  - **BR/EDR-only controller mode** (`CONFIG_BTDM_CTRL_MODE_BR_EDR_ONLY`). This frees
    controller RAM for ACL buffers, and BLE is unused.
  - A quieter bootloader log level, which shortens boot.
- **Unknowns, measured not assumed.**
  - The ESP32 BR/EDR air throughput at 990: it needs 2-DH5/3-DH5 sustained, and the
    ESP32 supports EDR, but nobody here has measured it.
  - The ESP32's `HCI_Read_Buffer_Size`, i.e. its ACL buffer count and size.
    `MAX_NR_CONTROLLER_ACL_BUFFERS 8` only caps the host's view.
  - Whether controller-to-host flow control is supported.
  - Secure Connections support (SSP works either way).

  The existing ABR and adaptive-floor machinery degrades gracefully if 990 is not
  sustainable over the air, so none of these blocks the MVP.

## 8. Risks

1. **CTS floating before the ESP32 app configures UART1.** TX DMA could stall, or
   bytes could go to a controller that isn't up. The boot wait (section 5)
   mitigates this. If it shows up anyway, add a TX DMA timeout in the HAL.
2. **H4 has no resync beyond "invalid packet type, reset state machine".** One
   corrupted length byte can eat a packet. HW flow control plus a clean boot
   should prevent this; count the `log_error` lines during soak.
3. **ESP32 controller quirks beyond `hci.c:3558`** (sniff, role switch, SC).
   Watch the first pairing and A2DP round closely; the HCI dump is available via
   `WANT_HCI_DUMP`.
4. **The ESP32 reflash workflow is slow** (section 7). Batch the baud and mode
   changes into one reflash.
5. **Measurement trap.** A `pico_link_hw` build that "boots fine" proves nothing
   about BT. Step 2 must show `HCI_STATE_WORKING` and the local BD_ADDR on the
   console before anything else is believed.
6. **`PICO_STACK_SIZE 0xC000`** exists for cyw43 firmware load. It is now oversized
   on this board. Leave it alone: shrinking it is an unrelated risk.

## 9. Bead split (ordered, each one Ruby-sized)

| # | Bead | Depends | Hardware? |
| --- | --- | --- | --- |
| 1 | **Transport seam, no behaviour change.** Add `bt_transport.h`; move `cyw43_arch_init` into `bt_transport_cyw43.c`; strip cyw43 knowledge from `main.c`; add a `bt_transport_esp32.c` stub returning false. `pico_link_hw` still forces the skip. Both boards cross-compile, the Pimoroni `.uf2` boots with BT working, and the size diff is near zero. | none | Pimoroni smoke flash only (seconds) |
| 2 | **`hal_uart_dma_rp2350.c` + H4 + own async_context + EN control** (sections 4, 5). Lift the forced skip for `pico_link_hw`, add the per-board CMake links, `PL_ESP32_HCI_BAUD=921600`, `PL_ESP32_BOOT_MS`. Pass criteria: console shows `HCI_STATE_WORKING`, the ESP32 BD_ADDR and `HCI_Read_Buffer_Size` values; inquiry results show up in the devices screen; the DSP not-in-flash check runs and passes. Also measure controller-to-host flow control acceptance and adjust per section 4.2. | 1 | yes (custom board + antenna) |
| 3 | **Pair + persist on the custom board.** Pair the test headphones, reboot (proven reboot, not assumed), and check that the link key and device record survive and auto-reconnect works. Mostly verification; code changes only if an ESP32 quirk surfaces. | 2 | yes |
| 4 | **A2DP SBC + LDAC 330 at 921600.** Stream from the host and check the audible result, the codec/bitrate on screen, and the ABR counters. Capture UART RX/TX utilisation counters from the HAL (add them in 2). | 3 | yes |
| 5 | **ESP32 controller recipe.** `firmware/esp32-controller/sdkconfig.defaults` + README (BR/EDR-only, baud as a variable, low boot log), CC0 provenance note. No firmware code. | none (parallel with 2-4) | no (desk), ESP32 build check only |
| 6 | **3 Mbaud.** Rebuild and reflash the ESP32 from recipe 5 at 3000000 and set `PL_ESP32_HCI_BAUD=3000000`. Pass criteria: HCI up, LDAC 660 and 990 attempted, and the measured air-side outcome recorded (sustained or ABR-limited). Find out whether the RP2350 side needs a TX DMA timeout (risk 1). | 4, 5 | yes (includes the ESP32 reflash round trip) |

Follow-ups, not in this epic:

- Controller power-cycle recovery on HCI timeout (the `btstack_control_t` hook is
  already in place).
- An in-firmware USB-UART bridge for ESP32 reflashing.
- Bridging the ESP32 UART0 log into `pl_log`.

## 10. Tasks -> agents

- Beads 1, 2 and 5: Ruby (rust-embedded-supervisor; C here).
- Beads 2, 3, 4 and 6 hardware verification: Tess, one agent on the board at a time.
- code-reviewer on 1 and 2. The seam and the HAL are load-bearing.
