# Configurable on-board button (BOOTSEL) on the headless Pico 2 W

Ada, 2026-12-14. Bead `pico-link-g40i.4`. Design only. VERIFY = needs a real board.
Base: branch `bd-pico-link-g40i.1` (pico2_w profile, `status_led.c`).
Commit this file as `.planning/design/2026-12-14-bootsel-button.md` with the work.

## 0. Facts (checked)
- Pico 2 W has exactly one button: BOOTSEL. SDK `boards/pico2_w.h` defines no button;
  the LED is on CYW43 (`CYW43_WL_GPIO_LED_PIN 0`). RUN is a pad, not a button.
- BOOTSEL pulls QSPI_SS low through ~1 kohm. The bootrom samples it at reset. At run
  time the only way to read it is to stop the chip driving CS (pad OE override) and
  read `sio_hw->gpio_hi_in & SIO_GPIO_HI_IN_QSPI_CSN_BITS` (bit 27, RP2350).
  While CS is not driven, ANY XIP fetch (either core, or DMA reading 0x1xxxxxxx)
  returns garbage. Cached lines still hit, but that cannot be relied on.
- pico-examples `picoboard/button/button.c` (`get_bootsel_button`):
  `__no_inline_not_in_flash_func`, `save_and_disable_interrupts`, OEOVER=LOW on
  `ioqspi_hw->io[1].ctrl`, `for (volatile int i = 0; i < 1000; ++i);` settle, read,
  OEOVER=NORMAL, restore. It is single-core and says outright that it does not work if
  the other core or a DMA is reading flash. Expected cost about 40-70 us at 150 MHz
  (VERIFY by measuring).
- This repo already has the correct two-core mechanism: `firmware/src/flash_lockout.c`
  overrides `get_flash_safety_helper()`. `flash_safe_execute()` parks core1 with
  `multicore_lockout_start_timeout_us` (core1 registers at `a2dp.c:2698`), disables
  core0 IRQs and quiesces the PSRAM stage DMA. Core1 uses no SIO FIFO messaging of
  its own, so the lockout handshake does not conflict with it.
- Media keys to the host already exist: `media_keys.h`,
  `pl_media_keys_push_tap(PL_MEDIA_KEY_USAGE_PLAY_PAUSE)`.
- Scan results carry `rssi` and audio-class info (`core/src/app/model.rs:80-90`).
- Settings tags in use: `PL:S:0..10`. Backup settings keys in use: 1-7.
  Host ops in use: 1-23. GET_INFO features in use: bit0 VOICE, bit1 ESP_UPDATER.
  (`g40i.2` takes a HEADLESS bit and `g40i.3` takes new ops. Allocate numbers
  whenever merging, not before.)

## 1. Safe sampling

**Decision: read only inside `flash_safe_execute()`, through the existing lockout
helper. Never use a bare copy of the example.**

- Rejected quick path: "core1 is mostly SRAM-resident (libldac is in SRAM), so
  just disable core0 IRQs". Core1 still reaches flash through rodata, libgcc/libm
  helpers and BTstack calls, and nothing checks this at build time. Getting it wrong
  is a rare core1 hardfault during audio, which would be very hard to attribute.
  Using the lockout costs one FIFO round trip, which is cheap.
- New API in `flash_lockout.c` (keeps one owner for "XIP is off"):
  `int pl_xip_off_execute(void (*fn)(void *), void *arg);`. It calls
  `flash_safe_execute(fn, arg, 0)` but sets a static `s_probe` flag, so
  `enter_safe_zone` counts into `s_probe_count` and leaves `s_write_count`
  alone (otherwise the flash-write counter becomes meaningless at 20 Hz).
  The START-timeout and END-timeout semantics are inherited unchanged: a START
  timeout skips the sample, and an END timeout panics into the recorder.
- New `firmware/src/bootsel_button.c/.h`. The read callback is
  `__no_inline_not_in_flash_func(pl_bootsel_read_xip_off)` and touches only
  registers and its stack. Copy the example's sequence (above). Add the name to the
  existing post-build "not resident in flash" check (`CMakeLists.txt`, the PSRAM
  direct-mode check pattern), and make that check unconditional for this symbol.
- DMA audit (Ruby, a grep, and record the result in the bead): no DMA channel may
  read from XIP while the button is sampled. Expected on pico2_w: CYW43 PIO/DMA and
  audio buffers are in SRAM, there is no panel and no PSRAM stage. If any channel
  can source flash, quiesce it in the same place as `pl_stage_dma_quiesce_and_invalidate`.
- Caller: the core0 superloop only, next to `pl_status_led_service`, and driven by a
  deadline (`now >= next_sample_us`), not by every iteration. Never call it from an
  IRQ or a BTstack callback, because it nests with flash writes.
- Rate: **20 Hz (50 ms)**. Per sample, core0 has IRQs off and core1 is parked for
  about the settle time plus a few us, which is about 0.1-0.15 % of each core. USB ISO
  (1 ms frames, hardware double-buffered) and CYW43 SPI tolerate 70 us of IRQ
  latency. Back-off: after a START timeout, skip sampling for 1 s.
- Keep the example's 1000-iteration settle. The physics suggests about 1 us would be
  enough (1 kohm and a few pF), but cutting about 50 us is not worth a hardware round.
- Gate: new board flag `PL_BOARD_HAS_BOOTSEL_BUTTON` = 1 for pico2_w only. Pimoroni
  has a screen and buttons, and the custom board's BOOTSEL faces into the PCB.
  Turning it on elsewhere later is just this flag, once that board passes section 2.
- Risk to name: this raises multicore-lockout handshakes from a few per day (flash
  writes) to about 1.7 M/day. A latent race in that path would now show up, as a
  recorded END-timeout panic. That is the right failure mode (attributed), but expect
  it to be found here if it exists.

## 2. Measurement (one hardware round, about 10 min of measuring)

Debug build only (`PL_DEBUG_REMOTE`), new commands in `debug_remote.c`:
- `BTNRATE <hz>`: 0 = off, 20 = ship, up to 1000 = stress. Runtime, not persisted.
- `BTNSTAT`: samples, presses, START timeouts, probe_count, max and p99 of the
  IRQs-off span, and max of the lockout START latency and of the park bound (START
  entry to END return). Time it with a raw `timer_hw->timerawl` read inside the
  RAM function (no flash calls).

Rounds:
1. **Timing (no LDAC needed; the Pimoroni is a fine proxy because it has the same
   chip and core1 encoder).** `BTNRATE 20`, 60 s, then `BTNSTAT`. Pass: IRQs-off max
   < 150 us, START latency max < 1000 us, 0 timeouts. A zero sample count means the
   test never ran.
2. **Audio A/B at LDAC 990, continuous source (soak harness, check duty first).**
   Three arms, 3 min each, same RF spot: `BTNRATE 0`, `20`, `500` (25x stress). Compare
   the deltas of the existing health counters: resync_drops, USB ISO
   overflow/underflow, core1 encoder late/ring high-water (`C1STALL`), A2DP send
   drops. Pass: arm 20 is within noise of arm 0, and arm 500 does not collapse. If 500
   is clean, 20 has 25x margin. Andreas listens for 30 s on arm 500.
3. **Pico 2 W only (VERIFY):** (a) a press reads correctly (held and released, 10
   presses); (b) hold BOOTSEL for 30 s during LDAC streaming: no crash, because XIP at
   75 MHz runs with the 1 kohm load on CS; (c) hold the button, then trigger a
   firmware reboot (debug `REBOOT`): does it land in the bootrom? Record the answer
   (see section 6).

Stop rule: if round 1 fails (IRQs-off max >= 150 us, START latency max >= 1000 us,
or any timeout), stop and send it back to Ada. Do not tune.

## 3. Gestures (core, platform-free, unit-tested)

C delivers raw samples only: `pl_ui_button_sample(ui, pressed, now)` with the same
time base the other `pl_ui_*` calls use. Gesture recognition and action policy live
in `core/src/app/hw_button.rs`, because they are pure logic and testable in
`cargo test`, and C stays a sampler.

State machine. Constants: LONG = 1000 ms, DOUBLE_GAP = 350 ms.
- Ignore everything until the first released sample after boot.
- Down, held to LONG -> fire **Long** at the threshold (while still held), then
  ignore until release.
- Released before LONG:
  - if Double is mapped to None, fire **Single** on release (no added latency);
  - otherwise wait DOUBLE_GAP. A second press-down -> fire **Double** at that
    down, then ignore until release. Timeout -> fire **Single**.
- A press is one sample (50 ms) minimum. Bounce shorter than 50 ms is invisible to
  the sampler, which is acceptable.
- Tests: single, double, long, long-then-release, double with a long second press
  (= Double), the boot-held guard, and single latency with Double=None. Each test
  drives explicit timestamps.

## 4. Actions (wire u8, persisted)

| id | Action | Implementation | Unavailable when |
|---|---|---|---|
| 0 | None | | |
| 1 | Play/pause | new `Command::HostMediaKey{usage}` -> `pl_media_keys_push_tap` | USB not mounted |
| 2 | Next track | same, usage Scan Next (0x00B5) | USB not mounted |
| 3 | Voice mode on/off | existing `voice.rs` path (same as the screen's button: optimistic Starting/Stopping) | no voice / not connected (`VoiceRequest::Unavailable`) |
| 4 | Pair new headphones | new core flow, below | |
| 5 | Connect / disconnect | connected -> `Disconnect`; else `Connect` the MRU paired device | no paired devices |
| 6 | Next paired device | `Connect` the next paired after the current one, in MRU order, wrapping | < 2 paired |
| 7 | LDAC quality cycle | `SetDeviceLdacQuality` Adaptive -> 990 -> 660 -> 330 -> Adaptive for the connected device; feedback is N blinks | not connected / not LDAC |

Excluded on purpose: reboot/BOOTSEL (hold-at-plug-in and PICOBOOT already cover
them), forget/factory reset (destructive with no confirmation screen), volume (the
host owns it).

**Pair new headphones (id 4)**, implemented in core (`radio_actions.rs`) so it is
testable:
- `StartScan`. At scan end, pick the strongest-RSSI device classified as audio
  (unknown class is not audio for auto-pick). Exclude the currently connected
  device. Floor: RSSI >= -70 dBm, which reduces grabbing a neighbour's headset (the
  study's named risk).
- Found -> `Connect` (reuses the wizard's connect and persist path). None found ->
  Reject cue, and the current link is untouched.
- Pressing any gesture during the scan or connect cancels it (`CancelScan` /
  `CancelConnect`).
- Already-paired devices in pairing mode are allowed; connecting to them is just a
  reconnect.
- Expect audio to break up during the inquiry if streaming. It is user-initiated,
  so that is accepted.

**Defaults** (also used when `PL:S:11` is absent):
- **Single = Play/pause**
- **Double = Voice mode**
- **Hold = Pair new headphones**

With these, a fresh Pico 2 W pairs with no computer page at all: put the headphones
in pairing mode and hold the button for 1 s. This goes in the README.

## 5. LED feedback (`status_led.c` overlay)

Core exposes a one-shot cue, `pl_ui_take_led_cue(ui) -> u8`, plus the existing model
state. C renders it over the base pattern, inverting the base state so it is visible
both when the LED is solid on and when it is off.

| Cue | Pattern |
|---|---|
| Ack (single / double / hold fired) | 1 / 2 / 1 long (300 ms) inversion |
| Reject / unavailable | 3 x 80 ms fast flicker |
| Value (LDAC cycle) | N inversions, N = 1 Adaptive, 2 = 990, 3 = 660, 4 = 330 |
| Base: pair flow scanning or connecting | 4 Hz blink until it resolves |
| Base: voice active | on, double off-blink every 2 s |

LED writes go over the CYW43 bus (`status_led.c` deliberately stays silent while
streaming). Cues are at most 8 writes per gesture, user-initiated, which is fine.
The 4 Hz pair blink only runs during the scan, when audio is disturbed anyway.

## 6. Bootloader interaction

- Holding BOOTSEL at plug-in or power-up enters the bootrom. Firmware never sees
  that press, and it stays the recovery path. No conflict, nothing to code.
- Hold = 1 s and fires while held. There is no long-hold tier that could collide
  with anything.
- Rule: no button action may reboot the board. If a reboot happens while the button
  is held (wedge recovery, restore apply, or the watchdog), the RP2350 bootrom may
  enter BOOTSEL mode. Section 2 round 3c answers this. If it does, accept it (rare,
  and the user is holding the boot button) and note it in the README.
- The web Button card says: "Hold while plugging in to update or recover firmware."

## 7. Persistence and backup

- `PL:S:11`, 4 bytes `{ver=1, single, double, hold}`. Absent -> defaults. An
  unknown action byte -> None (never guess).
- Same load-at-boot Event / persist-Command pair as the newest settings record. Use
  the audio-warnings / show-alerts setting as the template, and copy its lifecycle
  exactly, including the "load before the PL:M:0 marker" ordering in `persist.h`.
- Backup settings key 8: `{single, double, hold}`. Restore it on any board, which is
  harmless where there is no button.

## 8. Web protocol and UI

- Host op (next free number, about 24): `SetButtonMap {u8 single, u8 double, u8 hold}`.
  Any id > 7 -> rejected with the existing invalid-argument error. Persist
  through the core Command. Set the op_mask bit only when
  `PL_BOARD_HAS_BOOTSEL_BUTTON`.
- Read-back: append 3 bytes to the GET_LIBRARY header after `brightness`
  (`core/src/app/library.rs`), following exactly how brightness was appended
  (header length and proto handling). Meaningful only with the feature bit.
- GET_INFO feature bit `PL_CFG_FEATURE_HW_BUTTON` (next free bit).
- Web: new `web/src/home/settings/ButtonCard.tsx`, shown only when that feature
  bit is set:
  - three rows, "Press", "Double press", "Hold", each a select over the 8
    actions;
  - the bootloader note above;
  - fixture-driven tests like `CodecCard`;
  - the fake device implements the op.
  - Uma should take a quick look at the copy; no new layout work.

## 9. Tasks (one bead each, in order)

1. **B1 core** (Ruby): `hw_button.rs` recognizer + action enum + mapping + defaults;
   PairNew flow in `radio_actions.rs`; `Command::HostMediaKey`; LED cue; FFI
   `pl_ui_button_sample`, `pl_ui_take_led_cue`; PL:S:11 events/commands; backup key 8;
   host op + library header bytes. cargo tests for everything in sections 3, 4, 7 and 8.
2. **B2 firmware** (Ruby), depends on B1: `pl_xip_off_execute` in `flash_lockout.c`;
   `bootsel_button.c` + post-build residency check; superloop wiring;
   `PL_BOARD_HAS_BOOTSEL_BUTTON`; DMA audit; Command handlers (media key, others
   reuse existing tags); PL:S:11 in `persist.c`; LED cue rendering; op_mask + feature
   bit; `BTNRATE` / `BTNSTAT`. Cross-compile pico2_w AND Pimoroni AND custom, and
   check that the non-pico2_w builds have no new code linked.
3. **B3 measure** (Tess, then Andreas for 3a-c), depends on B2: section 2. Timing
   and A/B can run on the Pimoroni with `BTNRATE` forced, even though the flag is off
   there (add a debug-only override). Round 3 needs a Pico 2 W.
4. **B4 web** (Ruby), depends on B1's wire format only: ButtonCard, fake device, tests.
5. Docs: README "Headless Pico 2 W: the button".

Do not enable sampling in a release until B3 rounds 1 and 2 pass.

## 10. Open questions for Andreas (with recommendations)
- Defaults: Press = Play/pause, Double = Voice, Hold = Pair. Recommended: yes.
- Auto-pick RSSI floor -70 dBm: recommended. It can be tuned after the first real
  use.

## 11. Implementation notes (B1, core)

Where the build differs from the text above; B2 and B4 follow these.

- **GET_LIBRARY bytes are a tail, not header bytes.** Brightness filled a
  reserved header byte; none is left, and growing the header would shift the
  records under every existing web build. `[single, double, hold]` follow the
  last device record and are counted in `len`. Max reply 1025.
  Golden: `fixtures/library/library-button-map.bin`.
- **Sampler FFI takes `usb_mounted`**: `pl_ui_button_sample(ui, pressed,
  usb_mounted, now_us)`. Core cannot know it otherwise (actions 1 and 2).
- **`pl_ui_led_base`** (0 status, 1 pairing, 2 voice) gives C the base pattern;
  C cannot tell the pair flow from any other scan.
- **Next paired device** steps through bonded devices in stored order, skipping
  the current one. MRU order reorders on every connect, so "next in MRU order"
  would only swap the top two.
- **Pair new** also skips RSSI 0 (none reported), gives up if the inquiry has
  not ended after 20 s, and is refused while a scan, a user connect or the
  wizard is active. With 8 devices stored it only picks a known one.
- **Backup key 8** is written only when the map is not the default; absent
  restores the default (the key 7 rule). Max image 1107.
- Numbers: host op 24, event tag 34, command tags 22 (`SetButtonMap`) and 23
  (`HostMediaKey`), feature bit 2 (defined, not yet set), op_mask bit 24.

## 12. Implementation notes (B2, firmware)

- **A nesting race the design missed.** Every flash write runs from the
  async_context IRQ (lowest priority), and the probe is the only thread-context
  `flash_safe_execute` caller. Such an IRQ landing between the core1 park and the
  interrupts-off (or between restore and un-park) would start a second lockout:
  `hard_assert` in pico-sdk. `pl_xip_off_execute` therefore masks that priority
  with BASEPRI for the whole call. PRIMASK is not used: the handshake timeouts
  need the alarm IRQ, and USB keeps running.
- **Probe on other boards** is a CMake option, `PL_BOOTSEL_PROBE` (needs
  `PL_DEBUG_REMOTE`), off until `BTNRATE`, and never feeds core. Without it no
  other board links sampling code.
- **`BTNSTAT`** prints two `btn:` lines. `irqoff_*` is the whole interrupts-off
  span, `xipoff_max_us` the RAM function alone, `start_max_us` the START handshake wall
  time, `park_max_us` START entry to END return (upper bound on core1's park).
  `BTNRATE` clears the statistics. Rates above the loop rate (~60 Hz) are
  reached only during the superloop's idle time, so check `samples`/`ms`.
- **`REBOOT`** debug command added (sampler builds) for round 3c.
- **PL:S:11 is persisted on every board**, so a restored backup round-trips.
- DMA audit: pico2_w's only DMA is the CYW43 PIO SPI, synchronous and
  SRAM-sourced at run time (the radio firmware download from flash is inside a
  synchronous call too). Probe boards: the stage DMA is quiesced by the lockout
  helper, 565/666 blits are waited for, core1 compose streams from SRAM.
