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


## 7. Addendum after hardware (Ada, 2026-12-14, desk)

Tess's V0/V2 runs show section 1.2 was wrong for the case that matters. The headphones are not the ones holding the stale link; our own host and controller disagree. F1-F3 stay (V1 passed 6/6, 6/6 and 7/7). This section adds the actual fix.

### 7.1 Mechanism (log + pico-sdk 2.1.1 BTstack v1.6.2-1, hci.c)

1. Boot auto-connect sends Create_Connection. The hci_connection_t is SENT_CREATE_CONNECTION.
2. The headset pages us at the same moment. Connection_Request for the same address finds that same struct (hci.c:3809) and moves it to RECEIVED_CONNECTION_REQUEST, then hci_run accepts it (ACCEPTED_CONNECTION_REQUEST, hci.c:7296). The role stays MASTER, which is wrong.
3. The controller fails our outgoing attempt with Connection_Complete status 0x0b. The struct is in ACCEPTED, an "expected" state (hci.c:3846), so hci_handle_connection_failed frees it (hci.c:2617-2641). The 0x0b goes on to L2CAP, and SDP and A2DP fail.
4. The incoming Connection_Complete arrives with status 0 and handle 12. No struct exists for it, so hci.c forwards it and does nothing else. After that, "acl_handler called with non-registered handle 12".
5. The controller now holds an ACL that the host does not know. Both basebands keep it alive (the headset set 5 s supervision, and polling satisfies it). Every later Create_Connection gets Command Status 0x0b from our own controller. Log signature: "Outgoing connection ... failed" at hci.c:2631 with no Connection_Complete before it. This lasts until the radio is reset.

This is not reboot-specific. It happens whenever we page a headset while the headset pages us: boot auto-connect, the sqht 120 s reconnect loop, or a user tapping Connect while the headphones power on. The reboot only made the timing likely, because the headset's supervision timer runs out during our boot page.

Upstream already fixed this, after our SDK's snapshot:
- be7469f189 (2025-01-22, in v1.7): ignore Page Timeout on a struct in RECEIVED/ACCEPTED_CONNECTION_REQUEST.
- f1a2ef6a50 (2025-10-24): also ignore ACL Connection Already Exists (0x0b) there.
- 76a5b563c3 (2025-10-27): set role = SLAVE when accepting.

Upstream does not guard the Command Status variant (hci.c:3290). That one needs a Connection_Request to arrive between Create_Connection and its Command Status, a window of a few ms.

### 7.2 Design

Three layers. P1 removes the cause, D detects and recovers from any orphan left over, and E stays deferred until measured.

**P1. Vendored SDK patch 11: backport the three upstream commits** (firmware/sdk-patches/11-btstack-hci-connection-collision.patch, applied by tools/apply-sdk-patches.sh, FATAL_ERROR marker check in firmware/CMakeLists.txt like patch 10).

Hunk A, hci.c event_handler, HCI_EVENT_CONNECTION_COMPLETE. It replaces the state switch at 3844-3853:

    switch (conn->state){
        // expected states
        case SENT_CREATE_CONNECTION:
            break;
        // pico-link (bead pico-link-g40i.5): backport of upstream BTstack
        // be7469f189 + f1a2ef6a50, see firmware/sdk-patches/README.md (patch 11).
        // Page Timeout or Connection Exists after an incoming connection
        // request is a connection collision => ignore event.
        case RECEIVED_CONNECTION_REQUEST:
        case ACCEPTED_CONNECTION_REQUEST:
            switch (packet[2]) {
                case ERROR_CODE_PAGE_TIMEOUT:
                case ERROR_CODE_ACL_CONNECTION_ALREADY_EXISTS:
                    if (pl_hci_collision_patch_enabled) {
                        pl_hci_collision_ignored++;
                        return;
                    }
                    break;
                default:
                    break;
            }
            break;
        // unexpected state -> ignore and don't forward event to app
        default:
            return;
    }

Hunk A also adds file-scope declarations above event_handler:

    extern volatile uint32_t pl_hci_collision_ignored;   // pico-link patch 11
    extern volatile bool     pl_hci_collision_patch_enabled;

Both are defined in firmware/src/bt.c. pl_hci_collision_patch_enabled defaults to true, and only a debug-remote command can clear it (see 7.3). Like patch 01, we count the event rather than silence it, so a run can prove the path was exercised. Using RECEIVED_CONNECTION_REQUEST for other statuses follows upstream: success opens the link, and any other failure frees the struct and tells L2CAP, so nothing hangs.

Hunk B, hci.c:7296, hci_run_general_pending_commands, the RECEIVED_CONNECTION_REQUEST case (upstream 76a5b563c3):

    connection->state = ACCEPTED_CONNECTION_REQUEST;
    connection->role = HCI_ROLE_SLAVE;

Patched flow: the 0x0b is swallowed, so L2CAP keeps our pending SDP channel waiting. The incoming success makes the struct OPEN, and l2cap_handle_connection_success_for_addr (l2cap.c:2627) carries our SDP and A2DP over the headset's link. If the headset also opens AVDTP signalling, BTstack's existing AVDTP collision rule handles it (avdtp.c:904-934, declines incoming while outgoing is active). This is the same path the pico-link-648 "headset re-paged us" recovery already uses.

Boards: BTstack is the host stack on all three boards (the CYW43 boards, and the custom board over HCI UART to the ESP32), so one host patch covers every board. The ESP32 controller may order the events differently. P1 handles either order: a success that arrives first goes to OPEN, and the late 0x0b then hits OPEN, which falls under default and returns. D catches any variant we have not seen.

**D. Orphan-ACL detector and recovery** (firmware/src/bt.c, about 40 lines, controller-agnostic, no SDK change).

Our handler runs after hci.c has processed the event (hci_emit_event at hci.c:4708), so the lookup below is authoritative.
- On HCI_EVENT_CONNECTION_COMPLETE with status 0 and link_type ACL: if hci_connection_for_handle(handle) == NULL, this is an ORPHAN.
  - s_orphan_acl++.
  - Log "bt: ORPHAN ACL handle=0x%04x -- disconnecting".
  - Remember the handle and address.
  - Do NOT call pl_bt_update_scan_mode or pl_bt_push_remote_link_up, and do not reset s_supervision_slots. Today all three run for the orphan; gate them on the struct existing.
- Recovery: send hci_send_cmd(&hci_disconnect, handle, ERROR_CODE_REMOTE_USER_TERMINATED_CONNECTION).
  - Send only when hci_can_send_command_packet_now(). Otherwise re-arm a 10 ms btstack timer, up to 50 tries, then log a give-up.
  - BTstack does not intercept HCI_Disconnect (no HCI_OPCODE_HCI_DISCONNECT case in hci_send_cmd_packet), so it reaches the controller even though the host has no struct. gap_disconnect cannot be used: it returns "unknown connection" for a handle the host does not know.
- On HCI_EVENT_DISCONNECTION_COMPLETE for the remembered handle: s_orphan_cleared++ and log "bt: orphan cleared in N ms". The headset gets LMP_detach. The next page, or F3's next 0x0b retry, then succeeds.
- Local signature, counter only: HCI_EVENT_COMMAND_STATUS for HCI_OPCODE_HCI_CREATE_CONNECTION with status 0x0b, when no hci_connection_t exists for that address.
  - s_local_acl_exists++.
  - If a remembered orphan handle for that address is still uncleared, resend the disconnect.
  - Otherwise log "bt: controller holds an ACL of unknown handle". E handles this case.
- Report every counter on the periodic "bt:" line: collision_ignored= orphan_acl= orphan_cleared= local_acl_exists=.
- F3 interplay (Ruby to check): F3's "inbound CONNECTION_COMPLETE success cancels the timer" must ignore orphans. Use the same hci_connection_for_handle test.

**E (deferred, measurement-gated). Controller reset for an orphan whose handle we never saw.** No observed path produces one once P1 and D are in. If local_acl_exists ever rises with no matching orphan handle, design the reset then: either BTstack power OFF/ON, which re-runs HCI_Reset (whether it works on the CYW43 pico transport is unmeasured), or the F1 reboot funnel. Building it now would be speculative.

**Rejected alternatives.**
- Delaying the boot auto-connect so the headset pages first. It costs reconnect latency on every boot and does nothing for collisions outside boot.
- Declining the inbound request while our page is pending. It fights the spec, and the headset may then also miss our page.
- A shorter supervision timeout (F4). Irrelevant to this mechanism.
- Upgrading the whole BTstack. It is the sustainable end state, but it means a pico-sdk bump with the TinyUSB and cyw43 patches 01-10 riding along. Too big for a release blocker. File it as follow-up debt, and drop patch 11 when the SDK carries BTstack 1.8.x or later.

Quick path vs sustainable: P1 is a three-line backport of upstream code, so the exact code is not ours to maintain long-term. It is the cheap and right fix. D is cheap insurance. Without D, the next unseen collision variant is again "permanent until power cycle".

### 7.3 Reproduce and verify on the device, unattended

Instruments:
- The counters above.
- The existing BTSTACK log lines Connection_incoming, Connection_complete and "non-registered handle".
- New debug-remote command (PL_DEBUG_REMOTE only): COLLPATCH 0|1 sets pl_hci_collision_patch_enabled at runtime, so one build can A/B both layers. Not persisted; it resets to 1 on boot.

Repro (Tess's V2 recipe, made into a loop):
- Start streaming with an LDAC or SBC listener-free tone. Then send PANIC and wait up to 60 s for A2DP STREAMING. Repeat 10 times.
- The loop sustains itself: the link that recovers after a collision is headset-initiated (5 s supervision), so the next PANIC lands the headset's page inside our boot page again. Tess saw this 2/2.

Note on COLLPATCH: PANIC reboots the board, so COLLPATCH must be re-sent after each boot before auto-connect fires. Either a boot-time build define PL_DEBUG_COLLPATCH_OFF, or cdc_sender sending it as soon as the console enumerates. Ruby picks one. The build define is simpler and needs no race.

- **VR1, P1 on (default build).** Pass requires all of:
  - 10/10 cycles stream again within 30 s;
  - "non-registered handle" appears 0 times;
  - orphan_acl = 0;
  - collision_ignored >= 1 summed over the run.
  If collision_ignored is 0, the run is INCONCLUSIVE, not a pass: no collision happened. Repeat it, or force the headset-initiated state first.
- **VR2, D alone (P1 disabled).** Pass requires all of:
  - orphan_acl >= 1;
  - orphan_cleared == orphan_acl, each within 1 s;
  - every cycle streams again within 30 s, via F3's next retry;
  - no permanent 0x0b.
- **VR3, baseline (optional, Tess already has 2/2).** Pre-fix build, same loop: expect a permanent 0x0b.
- **Boards.**
  - Stock Pico 2 W: VR1 + VR2.
  - Pimoroni Plus 2 W: VR1, 5 cycles.
  - Custom ESP32 board: VR1, 5 cycles, only when the antenna board is available. Otherwise record it as open.
- **Host test (CI).** test_bt_orphan_logic.c, as a pure decision function in the style of test_bt_wedge_logic: it covers the classification (known handle vs orphan, success vs failure, ACL vs SCO), the retry bound, and the clear-on-disconnect. A host test that drives the patched SDK hci.c through a mock transport (the pattern of BTstack's own test/gap/hci_test.cpp, written fresh, not copied) would prove P1 deterministically. Cost is about 200 lines. Optional, and Ruby's call after VR1.

### 7.4 iface-4 BOOTSEL: send the ACK

Decision: ACK it.

usb_reset.c resetd_control_xfer_cb returns true at SETUP without tud_control_status. TinyUSB then never runs the status stage, so the host times out (errno 5/EIO). Before F1 that error was unavoidable, because the board reset inside the callback. Now the reset is deferred, so the request can complete properly:
- In both the BOOTSEL and FLASH branches at CONTROL_STAGE_SETUP, call tud_control_status(rhport, request) and then pl_reboot_request*(). Return true.
- The reboot funnel must keep a minimum dwell of 20 ms after a request before resetting, even when no ACL is up, so the EP0 IN status ZLP goes out at full speed (1 ms frames). Do not move the request to CONTROL_STAGE_ACK: if the host aborts the status stage, the board would then never reboot, which is a regression from today's 7/7.
- Tools: cdc_sender's iface-4 path must treat both a clean 0-byte return and errno 5 as success, since older firmware still sends no ACK. The web (webusbPicoboot.ts:34-40) already accepts "ok" and treats a throw as expected, so it needs no change. picotool ignores the result.
- Verify: 5/5 iface-4 requests return without error, and the board reaches BOOTSEL each time.

### 7.5 Tasks

1. P1 patch 11 + apply script + CMake marker + README entry -> Ruby.
2. D detector + counters + COLLPATCH / PL_DEBUG_COLLPATCH_OFF + gating the remote_link_up/scan/supervision calls + test_bt_orphan_logic -> Ruby. Rides with 1, same bead.
3. iface-4 ACK + 20 ms funnel dwell + cdc_sender tolerance -> Ruby. Small; can ride with 1.
4. VR1/VR2 on the Pico 2 W, VR1 on the Pimoroni, then the custom board -> Tess.
5. Follow-up bead: SDK/BTstack upgrade to retire patch 11 (debt, P3).

### 7.6 Risks

- After P1, our outgoing SDP rides the headset-initiated link and the headset may also open AVDTP. BTstack declines the inbound AVDTP, and if the headset then gives up, A2DP still comes from our side. VR1 must confirm STREAMING, not just ACL up.
- The role fix changes which side BTstack thinks is master on collided links. That affects the supervision write (master only) and anything in a2dp.c that reads the role. Grep for gap_get_role / conn->role before merging.
- If the ESP32 controller resolves collisions some other way (for example by rejecting the incoming request itself), P1 is inert there and D is the safety net. Only the antenna board can show which.

### 7.7 As built

- The SDK patch is number 12, not 11 (11 is taken by the unmerged UAC1 branch).
- Its two globals are weak in hci.c, so builds without bt.c's definitions still
  link against the shared SDK.
- No COLLPATCH console command: the PL_DEBUG_COLLPATCH_OFF build define only.
- COMMAND_STATUS carries no address, so local_acl_exists counts a Create
  Connection 0x0b when the host has no ACL struct at all, and resends the
  disconnect for any uncleared orphan.
- The 20 ms dwell was already met by reboot.c's 100 ms minimum.
- cdc_sender has no iface-4 path, so there was nothing to change there.
