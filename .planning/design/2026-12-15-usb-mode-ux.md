# USB audio mode: UX and copy (web, device, info help)

Uma, 2026-12-15. Beads `pico-link-53wk.4` (web) and `pico-link-53wk.5`
(device Settings entry), plus the Y-button help line for `pico-link-sxgt`.
Builds on Ada's `2026-12-15-uac-runtime-switch.md` sec 4.2, 6 and 7. Every
string follows `.claude/skills/ux-copy/SKILL.md`.

Pixel widths below come from the baked atlases in `core/assets/fonts/*.a4f`
(advances summed, tracking included), not from a render. Ruby must still pin
each device string with a fit test.

## 1. Names (one vocabulary everywhere)

| Thing | Shown as | Technical name (secondary text) |
|---|---|---|
| The setting | **USB audio** | none |
| UAC2 | **Full** | UAC2 |
| UAC1 | **Compatible** | UAC1 |

Why these:
- The user's question is "will this play on my PlayStation", not "which
  class spec". "Compatible" names the reason UAC1 exists.
- Not "Computer" / "Console" (Ada's suggestion). D8 may make UAC1 the
  default for fresh installs. A Mac would then show "Console" checked. Both
  modes also work on computers. "Compatible" stays true after the flip.
- "Full" means more features, not better sound. The only user-visible extra is
  volume sync: on a Mac, the host slider follows volume changes made on the
  headphones (VT4a, verified). Both modes carry 48 kHz 16-bit stereo, so the
  copy says "Sound quality is the same" wherever there is room. Without that
  line, people read "Full" as hi-res.
- "UAC2" / "UAC1" stay visible as secondary text. Console guides and forum
  posts use those terms, so a user searching for them finds the right option.
- The same word "USB audio" on both surfaces (rule 11). "USB mode" was
  rejected because it reads as data or charging mode.
- "Pico Link" on the device, "the dongle" on the web. That matches the
  existing copy on each surface.

## 2. Keep-this decision (Ada 4.2 step 6): no explicit op, no GET_INFO commit

**Recommendation: don't add a "Keep this" op. A GET_INFO read must not
commit.** The only commit stays the one already built in R2: the first
audio-class request from the host's audio driver
(`usb_class.c` `pl_usb_class_service`, latch `s_audio_req_latch`).
`cfg_router.c` GET_INFO only acks the one-shot `last_result`. That is
correct as is, so nothing changes in firmware.

Reasons:
- A web user switches from a computer. macOS, Windows and Linux all ship a
  UAC1 driver, so a switch to Compatible commits on the computer within
  seconds. The user then moves the dongle to the console, where it stays
  Compatible. "Keep this" has nothing to rescue there.
- The only case where Keep would differ is a host that binds the vendor
  interface but not audio. Keep would then commit a mode this host can't
  play. The trial exists to stop exactly that.
- If the user really wants that state, nothing is lost. The vendor interface
  works in both modes, so the web can switch again.
- It saves one of the 4 remaining op-mask bits.
- The UI has one fewer decision. The user picks a mode and confirms once.
  Asking again after the restart ("Keep this?") asks for a judgement they
  can't make better than the audio driver can.

## 3. Web (bead 53wk.4)

### 3.1 Where

Dongle page, **Audio** section (`web/src/pages/dongle/AudioSection.tsx`), as
a third card after Buffer and Lowest Adaptive quality. Same card frame and
`Segmented` control. It differs in one way: a pick opens a confirm dialog
instead of saving at once.

Show the card only when GET_INFO carries `usbClass` (info v6) and
`opSupported(opMask, 27)`. If either is missing, show nothing, as the other
cards do.

### 3.2 The card at rest

```
+------------------------------------------+
| USB audio                                |
| [   Full      |   Compatible   ]         |
|      UAC2           UAC1                 |   <- secondary text per segment
| On a Mac, the volume slider follows      |
| volume changes made on the headphones.   |   <- help for the ACTIVE mode
+------------------------------------------+
```

- The selected segment is `usbClass.active` (what this boot enumerated as).
- If `Segmented` can't take a second line, use the labels `Full (UAC2)` and
  `Compatible (UAC1)`. Don't drop the technical name.
- Help, keyed by the active class like `bufferHelp`:

| Active | Help |
|---|---|
| Full (2) | "On a Mac, the volume slider follows volume changes made on the headphones. Sound quality is the same in both modes." |
| Compatible (1) | "Try this if a game console or older device doesn't play through the dongle. Sound quality is the same in both modes. Your computer's volume slider doesn't follow the headphones." |

### 3.3 Confirm dialog (picking the mode that isn't active)

Title and body for a switch to Compatible. Swap the names for a switch to
Full.

- Title: **"Switch USB audio to Compatible?"**
- Body, as three short paragraphs:
  1. "The dongle restarts. Audio stops for a few seconds."
  2. "It may show up as a new sound device. Check your computer's sound output and volume afterwards."
  3. "If this computer can't use Compatible, the dongle goes back to Full within a minute."
- Buttons: primary **"Switch and restart"**, secondary **"Cancel"**.
- Cancel and Esc leave everything untouched. The segment snaps back to the
  active mode.

Picking the active segment does nothing (no op, no dialog).

### 3.4 Switching (after "Switch and restart")

The op is `encodeSetUsbClassRequest(seq, cls)`. Card states, in order:

| State | Shown in the card (segments disabled) |
|---|---|
| Op sent, waiting for the restart | "Restarting the dongle..." |
| Reconnected, `trial != 0` | "Checking that this computer can use Compatible..." |
| More than 60 s since the op and no result yet | "Still waiting for the dongle. If Chrome doesn't reconnect by itself, press Connect and pick Pico Link." |
| `active == target`, `trial == 0` (committed) | Card returns to rest. Toast: "USB audio is now Compatible." |
| `last_result == 2` (reverted) | See 3.5 |
| Op status not ok | Existing `DONGLE_COPY.failed`: "The dongle did not accept the change. Try again." |

Rules for Ruby:
- **Suppress `UnpluggedDialog`** from the moment the op is acked until the
  switch resolves or 60 s pass. A failed trial reboots up to 3 times (about
  35 s), so the page loses the dongle up to three times. The update wizard
  already does the same during its restarts.
- **Latch `last_result` at the session layer, not in the card.** It's
  one-shot. The firmware clears it on the first full-length GET_INFO reply,
  and the post-reconnect GET_INFO is read by the session before this card
  renders. If the session doesn't keep it, the reverted message never shows.
- Treat a reconnect where `active == target` and `trial == 0` as success even
  if `last_result` was already consumed. Treat `active != target` and
  `trial == 0` as reverted for the same reason.
- The "Checking" state is often skipped. A Mac's driver usually binds before
  WebUSB reconnects, so the first GET_INFO already shows the commit.

### 3.5 Reverted

An inline alert in the card (`role="alert"`, warning tone) with an "OK"
button that dismisses it:

> "USB audio went back to Full. This computer didn't start using Compatible."

(Names swap for a failed switch to Full.) No advice line: there's no setting
the user can change to make this host accept the mode. If they need it for a
console, a switch from a computer commits on that computer (sec 2).

Show it whenever the session sees `last_result == 2`, whether or not this
page started the switch. A device-screen switch or a restore can revert while
no page is open, and the next session is the only place the user can find
out.

`last_result == 1` (committed) from a switch this page didn't start: show
nothing. The card already shows the active mode.

### 3.6 A trial is pending when the page connects

Seen after a restore from backup (key 9 restores as a trial) or a device
Settings switch. The card shows the trial's state with the "Checking" line
from 3.4, with the trial class as the target. The segments stay enabled:
- Picking the committed mode cancels the trial. Firmware
  `pl_uc_request_switch` clears the trial and reboots. Use the same confirm
  dialog with the committed mode's name.
- Picking the trial mode is a no-op (it's already active).

### 3.7 Restore review (related, not in this bead's list)

`RestoreReview` will meet key 9. Row: label "USB audio", value "Full" or
"Compatible". Add the note "The dongle restarts to apply it." only when the
value differs from the active mode. A partial restore never switches the class
(53wk.3 review fix), so don't show the note there.

## 4. Device (bead 53wk.5)

### 4.1 Settings row

`core/src/app/screens/settings.rs` `settings_rows`: add
`FieldRow::action("USB audio").with_value(<active mode name>, Tone::Primary)`
**just above Debug**. It's set once per host and restarts the dongle, so it
shouldn't sit among the knob-adjusted rows at the top.

Fit (Body face, `menu.rs::Row::fit`, Nav furniture 12, gap 8):
- 240x240, content width 206 (`240 - RAIL_WIDTH 34`): room for label plus
  value is 148 px. "USB audio" is 69 px and "Compatible" is 78 px, so the
  total is 147. **It fits by 1 px.** If anything in the row geometry changes,
  `fit` drops the value to the Small face on its own, which is acceptable.
  Ruby: add a fit test at 240 that asserts Body and is labelled with this
  margin.
- 320x240, content width 286: about 80 px spare.

### 4.2 Picker screen

Title "USB audio". Two `PickerOption`s, in this order:

| Label | Note (Tone::Secondary) |
|---|---|
| Full | UAC2 |
| Compatible | UAC1 |

- The check follows `active`.
- During a trial, the trial row's note reads **"testing"** instead of its
  technical name.
- Picking the checked row does nothing.
- Picking the other row pushes the confirm (4.3).
- If a trial is pending, picking the committed row also pushes the confirm.
  Confirming cancels the trial (same firmware path).

### 4.3 Confirm (ConfirmView)

- Status title: "USB audio".
- Headline: **"Switch to Compatible?"** / **"Switch to Full?"**
  - At 240, "Switch to Compatible?" is 178 px against a 158 px card width
    (`confirm::text_width(206)`). It takes the two-line headline layout,
    "Switch to / Compatible?". At 320 it fits on one line (238 px).
- Body (Small, 3 lines max): **"Pico Link restarts. It may show up as a new
  sound device."**
  - At 240 it wraps to 3 lines: "Pico Link restarts. It may" (143) / "show up
    as a new sound" (137) / "device." (41). Measured with greedy wrap.
    `face(Role::Small).wrap` must agree, so pin it with a test like
    `delete_confirm_body_fits_the_card_at_the_worst_case_count`.
  - The revert promise doesn't fit in 3 lines at 240. It lives in the Y help
    (sec 5).
- Verb: a new `Verb::Restart`. The button reads "Restart" and the rail reads
  "restart". B keeps, as on every confirm.

After A, show a plain message screen "Restarting" (Body, centred, 73 px)
until the reboot about 300 ms later. That way the press is acknowledged
before the panel goes dark.

### 4.4 Reverted notice

The device needs `last_result` too. Ada's sec 7 FFI passes only active,
committed and trial. **Add `last_result` to that FFI, plus an ack command**
(see Open questions).

On the first frame after boot with `last_result == 2`, push a message screen
(dismiss with A or B):
- Title: "USB audio"
- Headline: **"Back to Full"** (or "Back to Compatible"), 94 px, one line.
- Body: **"Compatible didn't start. Pico Link went back to Full."** That's 2
  lines at 240: 134 / 156 px.

Dismissing it acks the one-shot. Whichever surface shows the result first
clears it. A user who has seen it on the device doesn't need it again on the
web.

### 4.5 Device-only limit to know about

A switch made on the device with no host attached (charger, or nothing at
all) still counts a trial attempt at every boot (`pl_uc_boot_decide`
increments at boot). The user's switch survives **one** replug. Plugged
straight into the console, it commits. Moved through a second power source
first, it reverts. The reverted notice (4.4) covers this case. See open
question 2.

## 5. Info help (Y, bead sxgt), two sentences

> "Try Compatible (UAC1) if a game console or older device doesn't play through Pico Link. Sound quality is the same in both modes."

Body face at 168 px: 3 lines for the first sentence. The sxgt layout decides
the box. The UAC names appear here deliberately: this is where someone who
knows the terms confirms the mapping.

Web reuse: the web has room for per-mode help (3.2), so it doesn't need this
string.

## 6. String table (for Ruby, copy-paste)

| Key | Surface | String |
|---|---|---|
| title | both | USB audio |
| standard / compat | both | Standard / Compatible (renamed from Full 2026-12-15: both modes have the same sound quality) |
| meaning | both | Standard: For computers. Compatible: For game consoles and older devices. (Device picker rows use the one-word forms Computers / Consoles; 240 px leaves about eight characters beside the name.) UAC2/UAC1 appear only in web help. |
| helpStandard | web | On a Mac, the volume slider follows volume changes made on the headphones. Sound quality is the same in both modes. Standard is also called UAC2, and Compatible is also called UAC1. |
| helpCompat | web | Try this if a game console or older device doesn't play through the dongle. Sound quality is the same in both modes. Your computer's volume slider doesn't follow the headphones. Standard is also called UAC2, and Compatible is also called UAC1. |
| confirmTitle | web | Switch USB audio to {mode}? |
| confirmMeaning | web | {mode}: {meaning}. |
| confirmRestart | web | The dongle restarts. Audio stops for a few seconds. |
| confirmNewDevice | web | A connected computer may show the dongle as a new sound device. Afterwards, check its sound output and volume. |
| confirmRevert | web | The dongle keeps {mode} once this computer starts using it. After two failed tries, it goes back to {other}. |
| confirmGo / confirmCancel | web | Switch and restart / Cancel |
| restarting | web | Restarting the dongle... |
| checking | web | Waiting for this computer to start using {mode}. |
| late | web | Still waiting for the dongle. If Chrome doesn't reconnect by itself, press Connect and pick Pico Link. |
| done | web toast | USB audio is now {mode}. |
| reverted | web | {mode} didn't work after two tries. The dongle is on {other} again (for {meaning of other, lowercase}). |
| failed | web | (existing) The dongle did not accept the change. Try again. |
| restoreNote | web | The dongle restarts to apply it. |
| devHeadline | device | Switch to {mode}? |
| devBody | device | {meaning}. Computers may see a new device. (The restart is on the A button; the earlier "Pico Link restarts. A connected computer may show a new sound device." no longer fits beside the meaning in 3 lines at 240.) |
| devRestarting | device | Restarting |
| devTesting | device picker note and Settings row value | Trying |
| devPickerNote | device picker | Computers / Consoles |
| devRevertHead | device | Switch didn't work |
| devRevertBody | device | {mode} didn't work after two tries. Pico Link is on {other} again (for {computers or consoles}). |
| help (Y) | device | Try Compatible if a game console or older device doesn't play through Pico Link. Sound quality is the same in both modes. |

`{mode}` is the requested mode and `{other}` is the one it went back to. On
the device, "Full" in devRevertBody is 22 px narrower than "Compatible", so
the 2-line fit holds for both orders.

## 7. Facts I couldn't verify (marked "needs a check")

1. **"It may show up as a new sound device."** Inferred from bcdDevice and
   descriptor changes (Ada sec 5, [I]). Hedged with "may". Check on macOS and
   Windows in T1/G3. If macOS keeps the same entry, the line can stay
   (it's still true on Windows).
2. **"Audio stops for a few seconds."** Restart plus re-enumeration time isn't
   measured for this flow. The wizard copy says "About 5 seconds" for a plain
   restart. Measure in T1.
3. **"within a minute"**: derived from 2 x 15 s fail timer plus boots,
   about 35 s (Ada 4.2). Not measured.
4. **"Try this if a game console ... doesn't play"**: PlayStation is a user
   report, design sec 8 [U]. The copy only says "try", which claims nothing
   tested. Revisit after G4.
5. **"Your computer's volume slider doesn't follow the headphones"** in
   Compatible: from the tn0q design (macOS/Windows ignore UAC1 status
   interrupts). Not observed on our hardware.
6. **"On a Mac, the volume slider follows..."** in Full: verified on macOS
   (VT4a). Windows is untested, so the copy names the Mac only.
7. **"Sound quality is the same in both modes"**: verified in code. Both are
   48 kHz 16-bit stereo, adaptive (Ada sec 2). It becomes false if UAC1 ever
   declares other rates.
8. The 1 px fit of "USB audio" + "Compatible" at 240 is computed from atlas
   advances, not rendered. It needs the fit test in 4.1.
9. Whether `Segmented` supports a second line per segment. Fallback in 3.2.

## 8. Open questions for Ada and Fern

1. **Device `last_result` and its ack** (4.4): add it to the settings FFI and
   a command tag that calls `pl_uc_ack_result`. Today only GET_INFO clears it,
   so a screen user who never opens the web would see the notice on every
   boot unless the device can ack.
2. **Boot-counted attempts and device switches** (4.5): is one replug of
   headroom acceptable? An alternative is to refund an attempt on a boot that
   never saw SOF. That costs a flash write on the next boot and weakens
   crash-loop protection, so it's Ada's call. My view: accept it for now, and
   let the reverted notice cover it.
3. `Verb::Restart` is a new verb on the rail. Fern, check that it doesn't
   collide with any existing rail word.

## 9. Copy revision (bead pico-link-mshn, 2026-12-15)

The section 6 table above is the revised copy. Changes: the revert notice names no mode in its headline and says what happened, the current state and that nothing is needed; the unmeasured "within a minute" is dropped; the confirm now says a new mode is kept only once the computer uses the audio; "testing" became "trying". Sections 3 and 4 still quote the earlier wording.
