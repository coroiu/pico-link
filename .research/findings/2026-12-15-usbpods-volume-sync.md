# USBPods volume sync (read of the reference firmware)

Date: 2026-12-15. Read-only study of github.com/wasdwasd0105/USBPods-Pico2W
(GPL-3; nothing copied, short quotes only). Cloned at the head of its main
branch (96 commits) into a scratch dir; no code run. Tags: [V] verified in
code (path:line in the USBPods tree), [U] unverified (claim or inference, not
shown by the code). Paths below are relative to the USBPods repo root.

## Answer

Yes, it syncs both ways, and it does so differently per USB class:

- **UAC2 (the default):** host slider to headphones through the feature unit,
  headphones to host slider through the UAC2 AC interrupt endpoint. Same
  mechanism we proved on macOS (VT4a).
- **UAC1:** host to headphones works the same. Headphones to host does NOT use
  the UAC1 status interrupt. It presses HID Volume Up/Down keys until the
  host's own slider reaches the headphone level. That is the exact fallback
  Andreas ruled out for us on 2026-12-15.

## 1. USB audio class and descriptors

- UAC2 and UAC1 both exist; the user picks one per boot via a USB setting
  (console key `u`, README:105) and the device re-enumerates. Single
  configuration, no dual-config (src/tinyusb/usb_descriptors.c:92-104,
  125-133 [V]). UAC2 is the default: `USB_UAC1_FIRST` defaults to 0
  (tusb_config.h:107-108 [V]). README: "USB Audio Class 2, plus a legacy UAC 1"
  (README:28-29 [V]).
- UAC2: TinyUSB headset descriptor, feature unit `UAC2_ENTITY_SPK_FEATURE_UNIT`
  with mute and volume (src/tinyusb/uac.c:448-470, 487-511 [V]). Volume range
  advertised as 0 dB down to -50 dB, 1 dB resolution (256 in 1/256 dB units;
  uac.c:460 [V]). It has an AC interrupt endpoint (`tud_audio_int_write`,
  uac.c:1030, 1064 [V]).
- UAC1: hand-written descriptor, `src/tinyusb/uac1_descriptors.h`. The AC
  interface comment says "UAC1: protocol 0x00, no class EPs" (line 46 [V]):
  **no status interrupt endpoint**. Only an adaptive ISO OUT endpoint,
  192 B, 1 ms (line 66-67 [V]). Feature unit has mute and volume; GET_MIN,
  GET_MAX, GET_RES handled (src/tinyusb/uac1_device.c:222-228 [V]).
- HID: one HID interface with a consumer-control collection, report ID 1
  (usb_descriptors.c:208-209 [V]) on interrupt IN 0x83 (line 196 [V]), plus a
  vendor-page feature-report collection used by their WebHID config page.
  CDC console and a vendor interface too.

## 2. Host changes volume (SET_CUR on the feature unit)

Default ("classic") mode: forwarded to the headphones as AVRCP absolute volume.

- UAC2 SET_CUR stores `volume[ch]` and sets `need_change_bt_volume` for
  channel 0 only (uac.c:487-511 [V]). UAC1 does the same, also storing to the
  L/R channels and mirroring into `volume[0]` (uac1_device.c:193-209 [V]).
- `audio_control_task` then calls `set_bt_volume(-50 + host_fu_to_pct()/2)`
  (uac.c:1040-1046 [V]), which does `avrcp_controller_set_absolute_volume`
  with a 0-127 value (src/btstack/btstack_avdtp_source.c:3439-3443 [V]).
  PCM is not attenuated locally in this mode.
- **Cubic curve fix:** macOS maps its slider cubically to dB, so they invert it
  with a 51-entry table (`pct = 100 * 10^(dB/60)`, uac.c:941-957 [V]). Mapping
  linearly caused a visible slider/volume mismatch (comment at uac.c:941-946).
- **Optional "swvol" mode** (`USBSET_SWVOL`, settings.h:52 [V]): the host
  volume becomes a software gain on USB PCM only, headphones' absolute volume
  untouched, no BT-to-host push (uac.c:974-1001 [V]). Forced on while a phone
  is relayed through the dongle (uac.c:974 [V]), so the host cannot duck the
  phone's audio.
- Mute quirk: a mute with an unchanged volume is turned into AVRCP volume 0
  (`set_bt_volume(-50)`), and a second identical mute event restores volume
  (uac.c:1035-1050 [V]). A hack on a mute toggle that the host sends as a
  level; no documentation of why.

## 3. Headphones change volume

- AVRCP controller enables the `VOLUME_CHANGED` notification on connect
  (btstack_avdtp_source.c:4147 [V]); the handler stores the 0-127 value and
  sets `_bt_sink_volume_changed` (lines 4294-4298 [V]). Initial volume on
  first connect is set to 50% (lines 4149-4151 [V]).
- `audio_control_task` converts BT level to a host FU dB value via the same
  inverse cubic LUT (uac.c:1011-1017 [V]), then:
  - **UAC2:** `tud_audio_int_write` of a standard UAC2 interrupt data message
    for the feature unit, master volume (uac.c:1018-1030 [V]). The host then
    re-reads GET_CUR.
  - **UAC1:** `vol_nudge_start()`. A 50 ms task sends HID consumer Vol+ (0x00E9)
    or Vol- (0x00EA) key presses, re-reading `volume[0]` after each (the key
    makes the OS write the feature unit), until the host is within a 4% deadband
    of the target or a 30-press budget runs out (uac.c:161-226 [V]). Echo
    suppression: FU writes during the nudge and for about 1 s after are ignored
    so they do not loop back to the headphones (`usb_vol_nudge_active`,
    uac.c:172-176 [V]).
  - In UAC1 the code comment states the reason: "UAC1's status interrupt is
    ignored by the legacy hosts UAC1 targets" (uac.c:162-163 [V]). The comment
    is the author's claim; we have not seen their measurement of it [U].
- Convergence limits (comment, uac.c:166-168 [V]): host key steps vary
  (Windows 2%, macOS about 6% [U], those figures are theirs). A 6% step against
  a 4% deadband can overshoot and oscillate; the 30-press budget bounds it.
- Cost of the nudge: each press also shows the OS volume HUD on the host, and
  they are real key events the focused app can see. Neither is stated in their
  docs [U, inference].
- Headphone volume-up and down keys also forward to the host as consumer keys
  (README:33-34 [V], the media-key path).

## 4. AVRCP role setup and documented quirks

- USBPods registers BOTH roles. Target record: category 1 (player/recorder),
  handle 0x10001; Controller record: category 2 (monitor/amplifier), handle
  0x10003 (btstack_avdtp_source.c:4350-4369 [V]). Category 2 on the controller
  is what lets it send SetAbsoluteVolume to the headset; the Target role serves
  play/pause/track and now-playing.
- It uses `avrcp_controller_set_absolute_volume` and
  `avrcp_controller_enable_notification(VOLUME_CHANGED)`, i.e. it treats the
  headset as the AVRCP **target** of absolute volume (headset is the "amplifier").
  The Target side declares support for playback-status, track-changed and
  now-playing-changed events only (lines 4136-4138 [V]); it does NOT register a
  volume-changed event on the Target side, so it does not use the "dongle is
  the volume source and the headset is controller" direction that A2DP
  absolute volume usually describes. It works from the controller side only.
  We should check which direction our BTstack setup uses [U, our code not
  re-read here].
- Commit history on volume (only three):
  - `bd4b9d7` "host and control bt headset's volume" (the original sync).
  - `c5876a2` "add adjust volume by key" (console `[` `]`, README:98).
  - `88f52d4` "Register the AVRCP target SDP record on its own handle": the
    target record used the A2DP record's handle, was silently rejected, and
    "Volume control worked regardless (AVRCP rides the already-open channel)".
    Useful for us: volume does not need the AVRCP target SDP record to be
    published.
- A comment records an ESP32-era lesson: a phone's AVRCP channel, if adopted,
  hijacks volume state, so AVRCP from the relay phone is ignored and
  `avrcp_cid` only tracks the headset (btstack_avdtp_source.c:4122-4130,
  4290 [V]).
- README claim: "absolute volume is synced both ways" (README:33-34 [V], as
  claim; the code agrees for UAC2 and, via keys, for UAC1). No issue tracker
  search was done offline; the repo clone has commits only [U for issues].

## 5. Host targets

README names no per-OS support matrix. The README mentions macOS/Linux/Windows
only for the serial console (README:89-90). The code comments name macOS
(cubic slider, 6% step) and Windows (2% step) for volume behaviour, and
"legacy hosts" and KVMs for UAC1 (CMakeLists.txt:113 [V]). PS5 and Switch are
not mentioned anywhere I found [U for any claim about them].

## Compared with ours (UAC1 status interrupt, bead 53wk.9)

We: UAC1 AC interface declares a status-interrupt endpoint and sends the
UAC1 spec 3.7.2.2 status word. Andreas decided no HID fallback. In a simulated
test macOS did not follow it.

USBPods: gives up on the interrupt in UAC1 and substitutes HID keys, the very
thing we ruled out. Their note says the interrupt is ignored on legacy hosts,
which matches our macOS observation. This is independent support for
"macOS ignores the UAC1 status word" [U: their claim, not their measurement].

What works on macOS UAC1 in their design:
- HID Vol Up/Down nudging. macOS moves its slider on consumer-control volume
  keys and then writes the feature unit, so the device learns the host
  position after every press. This closed loop is why it converges without a
  read-back channel.

What it gives up:
- Exactness: it lands inside a 4% deadband, not on the exact value, and can
  fail to converge inside 30 presses.
- Speed: one key per 50 ms tick plus release, so a large change takes seconds.
- Side effects: OS volume HUD flashes for every press; any app seeing media keys
  may react; while nudging, user volume changes on the host in the same
  window are ignored (echo window ~1 s).
- Needs the HID interface present (not in their "no-audio" personality).

What they do that we do not have to copy:
- UAC2 is their default, where the interrupt works, so the nudge is the
  minority path. Our design question is whether UAC1 is ever the default.
  If macOS is the main UAC1 host, the options are the ones they have: HID
  nudging, or software gain (`swvol`) with no BT-to-host push at all.

Options this leaves open for 53wk.9 (a decision for Andreas, not made here):
1. Keep the status interrupt only (Linux works, macOS and Windows probably
   ignore it); accept the one-way sync on UAC1.
2. Adopt the HID nudge for UAC1 only (what USBPods ships); needs a
   consumer-control HID interface and a closed-loop controller with echo
   suppression.
3. UAC1 software-gain mode: host volume scales PCM locally, headphones'
   volume independent, no sync needed (what USBPods offers as swvol).
Unverified: whether macOS honours a UAC1 status word we send (our simulated
test says no), and whether the USBPods nudge converges on current macOS; no
hardware run was done here.
