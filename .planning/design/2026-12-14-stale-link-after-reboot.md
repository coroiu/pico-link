# pico-link-g40i.5: stale link across a reboot (0x0b until power is removed)

Ada, 2026-12-14. Desk analysis only. No USB or board access. Reference code is main at 2ef679eb plus pico-sdk 2.1.1.

## 1. What the code shows

### 1.1 The radio is never powered off by any reboot path we have

- No reboot site touches the radio.
  - Deliberate sites: debug_remote.c:457 (CDC BOOTSEL), debug_remote.c:932 (REBOOT), main.c:1125 (X+Y), usb_reset.c:80/85 (iface-4 BOOTSEL/FLASH), esp_updater.c:149/626, board_early_init.c:89.
  - Crash sites: panic_recorder.c (reset_usb_boot at about 146, watchdog_reboot at about 167/197/208, plus the stale/wedge/flash-lockout funnels), watchdog_sup.c:365 (through pl_panic_record_watchdog_stale), and the hardware watchdog expiring with no code running.
  - None of them disconnect the ACL or drop WL_REG_ON. The CYW43439 has its own supply and runs its BT firmware on its own core, so the baseband keeps the ACL alive with no host. From the headphones' side the link is fine.
- RP2350 pad isolation. After a reset every PADS_BANK0 pad comes up with ISO=1. The SDK clears ISO only in gpio_set_function (hardware_gpio/gpio.c:51). This is the part to verify on hardware: I believe ISO latches the pad's pre-reset output, so GPIO23 (WL_REG_ON) would stay HIGH through the reset and through the bootrom/BOOTSEL. If that is right, the radio holds the link for the whole flash or reboot, however long it takes.
- WL_REG_ON goes low much later than it looks.
  - cyw43_init (cyw43_ctrl.c:87-88) and cyw43_ensure_up (cyw43_ctrl.c:161-164) call cyw43_hal_pin_config/low/high. On the pico port those are only gpio_set_dir/gpio_put/gpio_set_pulls (cyw43_configport.h:150), and they set neither FUNCSEL nor ISO. While FUNCSEL is still NULL from reset, they do nothing at the pad.
  - The first real edge is cyw43_spi_gpio_setup -> gpio_init(23) (cyw43_bus_pio_spi.c:344), then cyw43_spi_reset: 20 ms low, then high (cyw43_bus_pio_spi.c:361-363). That runs inside BTstack's transport open, about 1-2 s into boot.
  - Today the radio gets one 20 ms pulse, late.
- After that pulse our side of the controller is fresh. The BT patch is downloaded unconditionally (cybt_shared_bus.c:112-177), and BTstack always sends HCI_Reset (hci.c:5377 -> 1886). A controller that kept an ACL across this sequence is unlikely.

### 1.2 So who answers 0x0b?

Most likely the headphones.
- When the radio drops (20 ms pulse at about T+1.5 s), the headphones' link supervision timer starts. Default is 0x7D00 = 20 s, and bt.c:899 tracks it.
- Our boot auto-connect pages them at about T+2 s and again 1.5 s later (a2dp.c:265, single bounded retry from pico-link-648). Both land inside the 20 s window, and the headphones' LM rejects with "ACL connection already exists".
- After that nothing retries automatically. Every manual connect inside the window fails the same way.
- Power removal fixes it because the radio really dies and stays dead. If the latch holds REG_ON high, a software BOOTSEL keeps the link alive through the bootloader. A physical BOOTSEL on a stock Pico 2 W is a power cycle, since there is no reset button. That is consistent with "10 s in the bootloader fixed it once".

Two corrections to what is banked in pico-link-t2js:
- "BTstack's own connection list was EMPTY (acl=0)" is not proven. The acl= field comes from pl_bt_any_acl_up, which counts only OPEN connections (bt.c:868ff), so a non-OPEN hci_connection_t would also print acl=0.
- "Controller held the link" is not established. The 0x0b came either from the local controller (HCI Command Status) or from the remote (Connection_Complete status 0x0b). The console was dropping lines, so it could not tell which. The fix below covers both.

### 1.3 Open question the code cannot answer

The report says every connect fails until power is removed. If a connect made more than 25 s after the reboot (with no power removal) still fails, the cause is on our board after all. That would mean the radio survives the 20 ms pulse, or a stuck non-OPEN hci_connection. In that case F2's longer off-time and the Command Status log decide it. Measurement V0 settles this in about a minute.

## 2. Other boards and radios

- **Pimoroni Pico Plus 2 W:** same CYW43 path and same exposure. pico-link-648 (2026-09-01) measured 0x0b after a short-gap reboot there. It cleared in about 1 s only because the headset happened to re-page us.
- **Custom board (ESP32 controller):** EN is open-drain with a 10k pull-up. bt_transport_esp32.c:57-61 already pulses EN for 10 ms at boot, but that is the same late, after-the-fact reset. The ESP32 keeps the link alive through the RP2350 reset and the bootloader, so the headphone-side mechanism is identical. One hole is specific to this board: board_early_init.c:89 (knob-held BOOTSEL) leaves the ESP32 running.

## 3. Design

One seam: a radio-agnostic "kill the radio" primitive on bt_transport.h, plus one reboot funnel. Four parts. F1 and F2 are the fix. F3 covers reboots that cannot disconnect gracefully. F4 is an optional policy call.

### F1. Graceful disconnect before every deliberate reboot (the release blocker)

New module firmware/src/reboot.c/.h:

    typedef enum { PL_REBOOT_TO_FLASH, PL_REBOOT_TO_BOOTSEL } pl_reboot_target_t;
    void pl_reboot_request(pl_reboot_target_t t);   // any context incl. IRQ/TinyUSB cb; non-blocking flag
    void pl_reboot_service(void);                   // superloop, once per iteration
    void pl_reboot_now(pl_reboot_target_t t) __attribute__((noreturn)); // radio kill + reset, no HCI

pl_reboot_service state machine:
1. REQUESTED: call gap_disconnect on every ACL-type hci_connection_t in any state, not only OPEN. Deadline is now + 500 ms.
2. WAIT: once no ACL connection remains, or the deadline passes, go to step 3. This must be a non-blocking poll across loop iterations, because BTstack runs from the async-context worker.
3. pl_reboot_now(target), which calls pl_bt_transport_radio_kill(), then busy_wait_ms(5), then watchdog_reboot(0,0,0) or reset_usb_boot(0,0).

Converting the sites:
- Convert every deliberate site to pl_reboot_request: debug_remote BOOTSEL/REBOOT, main.c X+Y, usb_reset.c BOOTSEL/FLASH, and esp_updater.c:149/626.
- usb_reset.c BOOTSEL must now return true (ACK) instead of not returning. Check the web updater and cdc_sender for timing assumptions: the device now disappears up to about 0.5 s later.
- board_early_init.c:89 runs before the radio is up. For the custom board, add en_assert before rom_reset_usb_boot there.

HCI Disconnect makes the CYW43 send LMP_detach, so the headphones drop the link at once. They announce "disconnected", and the next boot's first page succeeds.

### F2. Kill the radio on every crash path, and hold it off at boot

- void pl_bt_transport_radio_kill(void) on bt_transport.h. It must be ISR- and fault-safe: GPIO register writes only, no locks.
  - CYW43: gpio_put(CYW43_PIN_WL_REG_ON, 0). The pin is SIO-owned after the transport is up. If it is not yet SIO-owned, the kill is a harmless no-op.
  - ESP32: en_assert().
- Call it first thing in every panic_recorder.c funnel: arm_record_and_reboot, record_watchdog_stale, record_bt_wedge, record_flash_lockout_end_timeout, the reset_usb_boot fallback, and the HardFault path if it is separate. The radio then dies at the moment of the crash, the headphones' supervision timer starts at once, and if the pad latch holds, the radio stays off through the reset or bootloader.
- Boot side, in pl_bt_transport_early for CYW43 (currently empty; called at main.c:491):
  - gpio_init(23), gpio_put 0, set dir out. This clears ISO and drives REG_ON low within milliseconds of reset. It handles the hardware-watchdog case, where no code ran at reset, and a latched-high pad.
  - Timestamp it. In pl_bt_transport_init, before cyw43_arch_init, busy-wait until REG_ON has been low for at least PL_CYW43_OFF_MIN_MS. Use 100 ms to start; the natural gap is probably already larger, so this is usually 0 ms.
  - Log the actual off time every boot.
- Cost: a few lines per funnel. No new dependency. The core/ boundary is untouched.

### F3. Tolerate the stale-link window once (crash or no-code reboots)

F2 starts the headphones' supervision timer early but cannot shorten it. Replace the single 1.5 s retry for 0x0b (a2dp.c:3540ff, pl_a2dp_reconnect_retry_arm) with a bounded backoff: retries at about 1.5, 3, 5, 8, 12, 17, 23 s, capped at pl_bt_supervision_ms(slots) + 5 s from the first 0x0b. Rules:
- Use the default 20 s if supervision is 0 or unknown.
- Only status 0x0b re-arms. Any other status ends the attempt as today.
- An inbound CONNECTION_COMPLETE success from the same address (the headset re-paging us, the pico-link-648 path) cancels the timer and proceeds.
- The UI and web keep showing "Connecting" during the window instead of failing at 1.5 s.
- Page scan stays on during the gaps. It already does: pl_bt_update_scan_mode only gates on an OPEN ACL.

This is the intended recovery the spec provides, not a hack, and it is bounded. Ruby must check how it interacts with the sqht "paired device paged us, no A2DP followed" logic.

### F4 (optional, Andreas decides). Shorter link supervision timeout

We are usually master, so gap_set_link_supervision_timeout(0x1F40) (5 s) would shrink the crash window from 20 s to 5 s.
- Cost: more link drops in RF fades (meetings, walking away), a behaviour change for every user, and the wedge threshold moves with it.
- Recommendation: do not do this now. F1 to F3 fix the release blocker without it.

### Quick path vs sustainable path

- **Quick:** a gap_disconnect plus sleep_ms(300) copied into each reboot site. It would do nothing at the IRQ-context sites (usb_reset.c), nothing on crash paths, and nothing for the latched pad. It would also scatter BT knowledge into debug_remote, usb_reset and esp_updater.
- **Sustainable:** F1 + F2 (one funnel, one transport primitive), at a present cost of about 150 lines and one new module.
- **Recommendation:** F1 + F2 + F3.

## 4. Verification on the device

- **V0 (before any code, about 1 min, settles 1.3):** connect the XM4 and stream, send CDC BOOTSEL (or flash), and listen to the headphones.
  - If there is no "disconnected" prompt while the board sits in BOOTSEL for 30 s, the radio is alive in the bootloader and the latch-high model is confirmed.
  - After the new firmware boots and shows 0x0b, wait 30 s without touching anything, then connect once. Success means it is headphone-side and bounded by supervision. A failure after 60 s means it is on our board, so escalate F2's off time and log HCI Command Status for opcode 0x0405 (add one pl_log in bt.c).
- **V1 (F1):** run each deliberate path at least 5 times while streaming: CDC BOOTSEL + flash, REBOOT, iface-4 BOOTSEL, a web firmware update, and X+Y on a board with buttons. Expect:
  - the headphones prompt "disconnected" within about 1 s of the command;
  - the first boot connect succeeds;
  - the log has no 0x0b;
  - the log shows "reboot: disconnected n=1 in X ms".
- **V2 (F2 crash path):** trigger a panic or stall while streaming. Use an existing debug command such as C1STALL if it reaches a reboot; otherwise add a debug-only PANIC command. Expect:
  - the disconnected prompt within the supervision timeout;
  - the boot log reporting the REG_ON off time;
  - reconnect within the F3 window, with at most a few 0x0b lines and then success.
- **V3 (pad latch, instrument):** in pl_bt_transport_early, log the raw pads_bank0_hw->io[23] (ISO bit) and io_bank0 FUNCSEL before gpio_init. This confirms the post-reset pad state on hardware, not from the datasheet.
- **Both boards:** repeat V1 once on the custom board (ESP32 EN path), and once on the Pimoroni.

## 5. Tasks

1. F2 primitive + boot hold + crash funnels + V3 instrument -> Ruby
2. F1 reboot funnel + converting the sites (depends on 1) -> Ruby
3. F3 0x0b backoff window in a2dp.c (independent) -> Ruby
4. V0 now; V1/V2 after 1-3 -> Tess or Tex on the board

## 6. Risks

- The web updater or picotool flows may assume the device vanishes immediately on the BOOTSEL request. F1 adds up to 0.5 s and turns a STALL/EIO into an ACK.
- The radio kill inside a fault handler must stay register-only.
- If V0 shows the radio survives the 20 ms pulse, we need a longer off time, the actual minimum is unknown, and we would have to measure it.
- F3 lengthens a failing connect to about 25 s in the worst case, so the UI copy must say "Connecting", not hang silently.
