# Hide the USB sound card while no headphones are connected

Ada, bead `pico-link-dag6`, 2026-12-16. Status: Proposed. No code.
Related: `pico-link-53wk` (UAC1/UAC2 runtime switch), `pico-link-f1rf` (Hi-res 96 kHz).
Line numbers are against `origin/main` at `9afee89b`.

## 1. Overview

When no Bluetooth headphones are connected, the host should not list Pico Link
as a sound output. When headphones connect, the card comes back. The web
companion (iface 6), the reset interface (iface 4), the CDC console, the media
keys (HID, iface 5) and the Now Playing interface (iface 7) must stay
reachable the whole time.

**Recommendation in one line:** a second, audio-less USB "personality" with
vendor placeholder interfaces at 0 and 1 (so every other interface keeps its
number), swapped in by dropping and restoring the D+ pull-up
(`tud_disconnect()`/`tud_connect()`). Hiding waits for a 30 s debounce;
presenting happens on connect. It is opt-in (default Off) and a host gate has
to pass before any policy or UI work starts.

## 2. Constraints found in the source

| Fact | Evidence |
|---|---|
| USB only shows or hides a function by re-enumerating. Nothing hides interfaces live, so the change costs a full detach and attach. | USB 2.0 ch. 9; TinyUSB has no hot interface API |
| TinyUSB exposes the pull-up toggle publicly | `usbd.c:446-454` (`tud_disconnect`/`tud_connect`) -> `dcd_rp2040.c:443-452` (clear/set `SIE_CTRL.PULLUP_EN`) |
| A pull-up drop does NOT raise `DCD_EVENT_UNPLUGGED` (VBUS stays). `tud_umount_cb` is not called, and the bus reset on reattach runs `usbd_reset` -> `audiod_reset` | `usbd.c:606-615`; `audio_device.c:1682-1695` |
| Descriptors are served by callbacks at every GET_DESCRIPTOR, so a runtime flag can choose them (the ESP updater personality already does this, at boot) | `usb_descriptors.c:143-148`, `276-282`, `456`, `470-483`; `esp_updater.c:636-641` |
| Interface numbers are load-bearing: iface 4 is FROZEN (press-free BOOTSEL/picotool), and the web hardcodes iface 6 | `usb_descriptors.h:67-101`; `web/src/transport/webusb.ts:23,113` |
| The MS OS 2.0 set names interfaces 4/6/7 by number. Windows caches it per VID+PID+bcdDevice | `usb_descriptors.c:315-393`, `95-116` comment |
| An interface no class driver claims fails SET_CONFIGURATION | `usbd.c:1067-1068` `TU_ASSERT(drv_id < TOTAL_DRIVER_COUNT)` |
| The app driver table is ours | `usb_reset.c:121-137` (reset, config, NP, ESP updater) |
| Audio APIs are safe while the audio function is unopened: they verify `p_desc != NULL` | `audio_device.c:668`, `1091-1093` |
| `streaming` is cleared only by SET_INTERFACE alt 0. A bus reset leaves it stale. Deferred flash writes gate on it | `usb_audio.c:313-314`, `336-343`; `persist.h:47` |
| `tud_mount_cb` already re-arms SOF and resets the drain servo, the host clock ref and the mic on every enumeration | `usb_pump.c:278-294`; `usb_mic.c:268-269` |
| The UAC class is fixed before `tusb_init`. A 53wk trial boot commits only after it sees an audio-class request, or reverts after 15 s with no request | `main.c:587-598`; `usb_class.c:82-90`, `98-122`; `usb_class_logic.h:27` |
| Link state has one emitter, and its boolean is compiled only on LED boards | `bt.c:363-371` (`PL_BOARD_HAS_STATUS_LED`), `bt.c:477-487` |
| Voice (HFP) mode suspends A2DP but keeps the link CONNECTED. Voice uses the USB mic (ifaces 8/9) | `voice.h:1-5`, `voice_logic.h` states |
| Boot auto-reconnect retries for up to 120 s, with backoff 5/5/10/15 s | `core/src/app/reconnect.rs` `BUDGET_US`, `retry_delay_us` |
| The web already auto-reopens a permitted device on `navigator.usb` `connect` | `webusb.ts:55-69` |
| The helper (iface 7) already reconnects | `helper/src/main.rs:11`, `208-268` |
| Free numbers: PL:S:13, backup key 10, op 30. Op bits are scarce | `.planning/design/2026-12-15-ldac-96khz.md:150`; `host_op.rs:206-210`; `backup.rs:100` |
| Reboot is not a usable mechanism: every reboot drops the Bluetooth link (g40i.5), and the trigger is the link itself | `git log` 68b0417f |

## 3. Answers to the bead's open questions

### Q1. Mechanism: whole-device detach, audio-only removal, or tud_disconnect/connect?

- **Removing only the audio interfaces is impossible.** USB has no live
  interface removal. Any change to the interface set needs a full
  re-enumeration, which drops every interface, including iface 6 and the CDC.
- **`tud_disconnect`/`tud_connect` is the mechanism.** It is the smallest
  public lever: one register write (`dcd_rp2040.c:445/451`). The bus reset
  on reattach runs TinyUSB's normal reset path. `tud_deinit`+`tusb_init` is
  rejected: it removes and re-adds the DCD IRQ handler. That handler is
  shared with `pl_ep0_dbg` and the usb_pump worker (`main.c:600-630`), and the
  extra code buys nothing.
- **What is presented while hidden: placeholders, not a renumbered config.**
  The hidden configuration keeps `bNumInterfaces = ITF_NUM_TOTAL - 2*mic`. It
  puts two vendor-specific, endpoint-less interfaces (class 0xFF,
  PL-private subclass/protocol) at 0 and 1, keeps 2-7 byte-identical, and
  drops 8/9, which are last, so no gap is left. Interfaces 4/6/7 keep their
  numbers. The web, picotool, the iface-4 BOOTSEL transfer and the helper
  need no change. Interface numbers stay contiguous from 0 (Windows usbccgp
  is the host least tolerant of gaps).
- A tiny placeholder class driver goes in `usbd_app_driver_get_cb`: `open`
  claims only the placeholder subclass/protocol, with no endpoints and no
  control. Without it, SET_CONFIGURATION asserts (`usbd.c:1068`).
- Windows: the hidden personality gets its **own bcdDevice (proposed
  0x0300; confirm it is free at implementation)**. It also gets its own MS OS
  2.0 set: the existing 4/6/7 subsets plus WINUSB subsets for 0 and 1, so the
  placeholders bind silently instead of showing as "Other devices" with a
  warning. The same bcdDevice cannot serve both: a WINUSB subset on iface 0
  in the presented config would steal the audio function from usbaudio2.
- The hidden personality does not depend on the class. One hidden config
  serves UAC2, UAC1 and the future Hi-res (f1rf value 3), so there is no
  class x hidden matrix.

**Swap sequence** (thread context, core 0, superloop; never from an IRQ):
1. Check that no inhibit holds (sec 4.3).
2. Call `tud_disconnect()`. Clear the stale audio state: `streaming = false`,
   mic `s_open = false`, flush the PCM ring. The stale `streaming` would
   otherwise block deferred flash writes (`persist.h:47`).
3. Wait a settle time, proposed **300 ms** and measured in the gate. Then flip
   the personality flag. Flip it ONLY while detached, so that no host ever
   reads a mix of two descriptor sets.
4. Call `tud_connect()`. The host bus-resets and re-enumerates. `tud_mount_cb`
   re-runs its existing resets.

### Q2. Interactions

| With | Behaviour |
|---|---|
| 53wk trial boot | **Never hide while a trial is uncommitted** (`usb_class.c` trial_boot && !committed). A hidden trial would never see an audio request and would falsely revert after 15 s. Needs a new accessor `pl_usb_class_trial_pending()`. |
| ESP updater mode | Not involved: it has its own personality and no superloop (`esp_updater.c:630+`). |
| f1rf Hi-res | No new work: the hidden config has no audio. Hi-res class 3 is just another presented config. |
| HFP voice | The link stays CONNECTED through voice mode, so the card stays. The mic is hidden together with the speaker, since the mic is the headset's. |
| Volume sync | `usb_audio.c` FU state is static and survives re-enumeration. The host may write its remembered per-device volume on re-attach (SET CUR), and volume.c then forwards it to AVRCP. This is a proof item, not a design change. The status interrupt is a no-op while hidden (`audio_device.c:1091-1093`). |
| Media keys HID | Stays on iface 5 in both personalities. |
| Boot | **Boot presented (today's behaviour).** The hide debounce starts at boot. See product decision P3. |
| Reboot / BOOTSEL | Iface 4 stays in place. No swap starts while a reboot is pending. |

### Q3. Debounce

Asymmetric:
- **Hide** only after the link has been continuously not-CONNECTED for
  `HIDE_AFTER` (proposed 30 s; product decision P2). CONNECTING does not stop
  the timer. A drop and reconnect within the window causes no USB event.
- **Present** as soon as the link reaches CONNECTED. Connecting is a
  user-visible intent, and every second of delay is a second of a missing
  output.
- **Minimum dwell** of 5 s between swaps, so even a pathological flap
  re-enumerates at most once per 5 s.
- **Web quiet gap:** a swap waits while an iface-6/7 multi-part transfer is
  in flight (backup, restore, art), capped at 10 s. It does not wait for the
  whole 2 s host lease (`host_lease_logic.h:15`). A web page that polls
  continuously would otherwise block presenting forever.

### Q4. Setting

- One boolean, "hide when no headphones", **default Off** (P1). Persisted as
  a new record **PL:S:13**, backup key **10**, web op **30**, and one GET_INFO
  byte carrying setting + current personality. Op bits are scarce: if a
  generic settings op lands first, use it instead of 30.
- Device: a row in Settings next to the USB audio mode row (53wk.5). Web: a
  toggle in the Dongle > Audio card next to USB mode (53wk.4). It takes
  effect live, with no restart.
- Screenless boards: web only, and they keep the default. No button gesture:
  the feature is not needed to reach the device, so it does not earn a
  gesture.
- Debug builds: a `PL_DEBUG_REMOTE` command that forces a swap and reports
  state, for the gate and for Tess's harness. The audio soak harness needs the
  card present without headphones; default Off keeps it working.

### Q5. Host behaviour on vanish and reappear

Not predictable from the desk. These are proof items (sec 7):
- Mid-stream vanish: macOS and Windows move the default output to another
  device. A player may pause or may **continue on the laptop speakers**. That
  is product-relevant (P4).
- On reappear: does the OS restore Pico Link as the default? Windows usually
  restores a remembered preferred default. macOS behaviour is unknown.
- Windows plays the device disconnect/connect chimes on every swap. This is a
  real cost of this design.
- On macOS (Apple silicon), the accessory-security setting may refuse a
  re-attach while the Mac is locked. Headphones that connect to a locked Mac
  might get no card until unlock.
- PS5 (UAC1): the hidden personality is a composite with no audio. The PS5
  may show "USB device not supported" on every hide.

### Q6. Copy

All new strings go through the ux-copy skill and a copy-editor pass in bead
U1, which comes before any UI bead. That covers the setting name, help text,
the web toggle, and any on-device note that the card is hidden. Nothing user
visible is drafted here.

## 4. Design

### 4.1 Modules

```
bt.c ──link CONNECTED bool (all boards)──┐
usb_class.c ── trial_pending ────────────┤
persist (PL:S:13) ── setting ────────────┼─> usb_presence_logic.h (pure, host-tested)
usb_config_itf/np ── transfer in flight ─┤        decide(target personality, now)
reboot.c ── reboot pending ──────────────┘                 │
                                                           v
                                       usb_presence.c (superloop service):
                                       detach -> settle -> flip -> attach
                                                           │
                         usb_descriptors.c callbacks read pl_usb_presence_hidden()
```

- `usb_presence_logic.h`: pure C, in the style of `host_lease_logic.h`, with
  host tests under `firmware/tests/`. It holds the debounce, dwell, inhibits
  and the swap state machine timing.
- `usb_presence.c`: owns the personality flag and the swap. It is called from
  the superloop next to `pl_usb_class_service`.
- `bt.c`: a `volatile bool` set in `pl_bt_push_link_state` on every board,
  replacing the LED-only `s_status_connected`.
- `usb_descriptors.c`: the device, config, BOS and MS OS 2.0 callbacks check
  `pl_usb_presence_hidden()` after `pl_esp_updater_active()`.
- Core (Rust) owns only the setting's model, UI row, op and backup key,
  following the 53wk pattern. The policy stays in firmware because it is USB
  mechanism plus timing. No platform dependency enters `core/`.

### 4.2 Descriptor shapes

- Presented: unchanged, byte for byte. The golden files in
  `firmware/tests/golden/` must not move.
- Hidden: device descriptor with bcdDevice 0x0300. Config = config header,
  placeholder itf 0, placeholder itf 1, `PL_USBD_CFG_COMMON` (2-7). No 8/9.
  MS OS 2.0 hidden set = subsets for 0, 1, 4, 6, 7. A new golden file and
  `_Static_assert`s matching the existing pattern.

### 4.3 Inhibits (a swap does not start while any holds)

- Setting Off. If the setting is turned Off while hidden, present at once.
- 53wk trial uncommitted.
- Reboot pending, or ESP updater active.
- An iface-6/7 multi-part transfer in flight (cap 10 s).
- Less than 5 s since the last swap.

## 5. Rejected alternatives

| Alternative | Why rejected |
|---|---|
| Renumbered audio-less config (gaps or shift) | Breaks the frozen iface 4 and the web's hardcoded iface 6. Windows usbccgp does not tolerate gaps well. |
| AS interface with only alt 0 / AC without AS | Host driver behaviour is undefined: Windows usbaudio2 likely reports Code 10 with a yellow mark, and macOS may list a device with no formats. |
| Reboot into the hidden personality | Every reboot drops the Bluetooth link (g40i.5). Hiding on connect would loop. |
| `tud_deinit` + `tusb_init` | Same host-visible effect as the pull-up toggle, with IRQ handler teardown on a shared vector. |
| Boot-time-only choice | Does not meet the request: the link changes at runtime. |
| UAC2 jack detection (Connectors/Insertion control via the existing AC interrupt EP 0x85) | It would avoid re-enumeration, the chimes and the web blips. But support for it in macOS and Windows usbaudio2 is unverified (I could not confirm it from the desk), and UAC1/PS5 has no equivalent. **Kept as the fallback**: if gate G fails on Windows (driver churn or warning marks), time-box a 1-round jack-detect spike before abandoning the feature. |
| Don't hide while the host is streaming | Defeats the purpose of the request. Offered as P4 instead. |

## 6. Bead breakdown (one supervisor each)

| Bead | Owner | Scope | Depends on |
|---|---|---|---|
| **dag6.1 D1: hidden personality + swap mechanism** | Ruby | Placeholder driver, hidden device/config/MS OS 2.0/BOS, golden test, `usb_presence.c` swap state machine (detach, settle, flip, attach), audio/mic/streaming cleanup, `PL_DEBUG_REMOTE` force-swap + status command. No policy, no setting. Both boards build. | - |
| **dag6.2 G: host gate** | Tess + Andreas | Sec 7 gate, driven by the debug command. **Stopping rule:** one round per host. If Windows shows a warning mark or reinstalls drivers on every swap and one WinUSB-subset fix round does not clear it, stop and report to the orchestrator (jack-detect spike or abandon). | D1 |
| **dag6.3 D2: policy** | Ruby | `usb_presence_logic.h` + host tests (debounce, present-on-connect, dwell, inhibits, setting off -> present), link bool on all boards, `pl_usb_class_trial_pending()`, transfer-in-flight signal, superloop wiring. Setting compiled as a constant until D3. | G |
| **dag6.4 U1: UX + copy** | Uma | Setting name and help, device row placement, web toggle, whether the device shows a "hidden" hint, ux-copy + copy-editor pass. | G (parallel with D2) |
| **dag6.5 D3: setting end to end** | Ruby | PL:S:13 record, op 30 (or the generic op), backup key 10, GET_INFO byte, core model + Settings row per U1, firmware applies it live. | D2, U1 |
| **dag6.6 W1: web blip tolerance + toggle** | Ruby | Treat disconnect+reconnect of the same serial within about 5 s as a blip: keep the screen, reopen silently, retry an idempotent in-flight read once. Add the toggle per U1. The blip part can start now and also helps reboots. | blip: - ; toggle: D3, U1 |
| **dag6.7 T: acceptance** | Tess | Desk gate (host tests, goldens, both boards build), then the sec 7 acceptance with the policy and the setting. | D3, W1 |

## 7. Hardware proof plan

Custom board with the panel and antenna, debug build. **One agent holds the
board.** Each "x N" below is a scripted debug-command loop.

**Gate G (after D1, via force-swap command):**
- macOS (this Mac): the output list drops and gains "Pico Link" on each
  swap. Check the interface count with a short, piped `ioreg` grep, not
  `system_profiler`. 50 swaps while the host is streaming: no panic record, no
  `ep already available`, `s_ep_out_busy_at_alt1_entry` unchanged, streaming
  resumes. Web open on the Dongle page through 10 swaps: it recovers by
  itself. Helper reconnects. `cdc_reader.py` behaviour noted. One swap while
  the Mac is locked: does the card come back before or after unlock? Measure
  the settle time: the shortest pull-up gap macOS reliably sees, then x3
  margin.
- Windows 11 (Andreas): Device Manager after the first and the tenth swap (no
  warning marks, placeholders under WinUSB); the time for the first hidden
  enumeration (driver install) and for later ones; chimes; whether the
  default output is restored on re-present; web reconnect in Chrome.
- PS5: only if Andreas provides one. Hidden personality in UAC1 mode: any
  "not supported" popup, and whether audio returns on re-present.
- Linux: optional, `dmesg` for interface warnings.

**Acceptance T (after D3/W1):** with the setting On: power headphones off
-> card gone after 30 s +- 1 s (measured from the link-state log line); on
-> card back within 3 s of CONNECTED. A drop/reconnect inside 30 s -> no USB
event. Voice mode in and out -> no USB event. A 53wk trial boot with no
headphones -> commits, no hide until committed. Setting Off while hidden ->
presents. A backup running during a link drop -> completes. Default Off ->
behaviour identical to main.

## 8. Product decisions for Andreas

| # | Decision | Recommendation |
|---|---|---|
| P1 | Default on or off | **Off (opt-in).** Every swap blips the web, helper and console, chimes on Windows, and is untested on PS5. Revisit default On after acceptance on macOS + Windows. |
| P2 | Hide debounce length | **30 s.** It covers a walk-out-of-range blip and the first auto-reconnect retries (5 s + 5 s), and stays short enough that the list is honest. Present: immediate. |
| P3 | Boot with no headphones | **Boot presented, then hide after 30 s** if nothing connects. Booting hidden would re-enumerate a second time on the common path (auto-reconnect lands in seconds), and a 53wk trial boot needs audio present anyway. Cost: the card is visible for about 30 s after a boot without headphones. |
| P4 | Host still streaming when the debounce expires | **Hide anyway** (that is the request). The consequence to accept: a player may continue on the laptop speakers. If that is unwanted in meetings, the alternative is "never hide while the host is streaming". |
| P5 | PS5 / UAC1 | **Allow it, but only after a PS5 proof.** Until then, the setting is ignored in UAC1 mode if gate G cannot cover PS5. |

## 9. Risks

- **Bus-reset path exercised far more often.** Our ISO patches (04/05/07)
  have panicked at arm/complete races before. The 50-swap streaming loop in G
  is the guard.
- **Windows caching per bcdDevice.** A wrong first hidden MS OS 2.0 set is
  cached. Mitigation: get the bytes right against a golden before the first
  Windows plug, and if it is wrong, bump the hidden bcdDevice instead of
  fighting the cache.
- **macOS locked-screen refusal** may make the feature feel broken on a
  sleeping laptop. Measured in G.
- **Quick-fix to refuse:** "just call `tud_disconnect` and leave the device
  detached while no headphones". It kills the web companion and the BOOTSEL
  path exactly when the user is trying to pair. The placeholder personality
  is the sustainable version, and its present cost is one descriptor set, one
  20-line driver and a golden file.
