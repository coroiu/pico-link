# Hi-res USB mode: UI and copy (device + web)

Uma, 2026-12-17. Bead `pico-link-f1rf.6`. Builds on Ada's
`2026-12-15-ldac-96khz.md` sec 1 and 4, the USB mode UX of record
`2026-12-15-usb-mode-ux.md` (sec 6 table is the live copy), and the info page
layout in `2026-12-15-info-button.md`. Read against origin `main` 104e1f12.

All strings are **drafts for the copy-editor pass** (CLAUDE.md copy gate). Ruby
runs them through `ux-copy`, then `copy-editor`, before code-review. Pixel widths
are summed advances from `core/assets/fonts/*.a4f` (same method as the USB mode
doc; the method reproduces its "USB audio" 69 px and "Compatible" 78 px). Every
device string still needs a fit test.

Facts used (Andreas and code):
- Class 3 = Hi-res = UAC2, one format, 96 kHz / 16-bit / stereo
  (`firmware/src/usb_class.h:15`). Compiled in only with `PL_HIRES_USB`
  (default OFF). GET_INFO `modes_supported` bit 3 says it exists.
- Same UAC2 descriptor length and the same AC status interrupt endpoint as
  Standard (`usb_descriptors.c:291,336`), so volume behaves as in Standard [I:
  read from the descriptor, prove on a Mac in f1rf.7].
- LDAC runs at 96 kHz only when USB is Hi-res and the headphones advertise LDAC
  96 kHz (caps byte 6 bit 0x04). Everything else gets 48 kHz through the
  decimator. Sound still plays. Compatible (UAC1) stays 48 kHz.
- It switches through the existing trial machine (restart, trial, revert).

## 0. Name

**Hi-res.** One name for the mode on every surface. "UAC2" and "96 kHz" appear
as the technical name only in info and help text, as "Hi-res (UAC2, 96 kHz)".

- Not "96 kHz": a number reads as a setting of the rate, and the headphones may
  not run at it. "Hi-res" names the mode; the rate is shown where it is live.
- Not "Hi-Res": that capitalisation is Sony's certification mark. Sentence case
  matches "Standard" and "Compatible".
- Meaning line (the one-line "what it's for", same slot as "For computers"):
  **"For 96 kHz music"**. It is the plain fact that decides the choice.

## 1. Device: Settings row and picker

### 1.1 When it shows

Show the Hi-res option **only when `modes_supported` has bit 3**
(`UsbClassStatus::supports(3)`). That is already how `options()` filters
(`usb_audio.rs`, `.filter(|c| status.supports(*c))`); it just needs `3` in the
list.

**Recommendation: hide, don't disable.** A build without Hi-res can never offer
it, and the user can't change the build from the device. A greyed row with a
reason ("Not on this firmware") is a dead end on a 3-row screen and invites
questions nobody on the device can act on. A downgraded image that finds
`committed = 3` already folds to Standard (F1), so the check sits on Standard.

### 1.2 Row value (Settings > USB audio)

| Active | Value | Fit at 240 (148 px room, Body) |
|---|---|---|
| 3 | Hi-res | 69 + 42 = 111 |

"Trying" during a trial, unchanged. `UsbClassStatus::class_name(3)` returns
"Hi-res" (today: "Mode 3").

### 1.3 Picker

Order: **Standard, Compatible, Hi-res** (`[2, 1, 3]`). Existing rows keep their
positions, so a user moving between a Hi-res build and a plain one finds
Standard and Compatible where they were. Hi-res is the opt-in; it goes last.

Rows carry no note except "Trying" on the trial row (unchanged). The footer
under the rows shows the focused mode's note (`help::usb_mode_note`):

| Mode | Footer note | Lines 240 (182 px) / 320 (254 px) |
|---|---|---|
| Standard | For computers. Volume syncs both ways. (unchanged) | 2 / 2 |
| Compatible | For game consoles and older devices. Volume syncs one way: source to headphones. (unchanged) | 4 / 3 |
| Hi-res (new) | For 96 kHz music. Headphones without 96 kHz play it at 48 kHz. | 3 / 2 |

The Hi-res note is where the honest fact lives for someone who never opens Y.

**Layout change Fern/Ruby must make (blocker).** `picker.rs` `FOOTER_TOP = 100`
is "two rows and a gap". With three rows the list viewport shows two and the
third scrolls under the footer. Derive it from the row count:
`LIST_TOP_PAD 6 + rows x ROW_HEIGHT 42 + 4` = 136 for three rows. That leaves
216 - 136 = 80 px, enough for `4 + 4 x 18 = 76` (four footer lines), so
Compatible's 4-line note still fits at 240. Pin the existing
`usb_footer_notes_fit_the_footer_lines_at_both_widths` test against the 3-row
footer height. **Needs a check:** that the picker content height is 216 at both
panels. If it is less, the fallback is to shorten only the Compatible note to
"For game consoles and older devices. Volume syncs one way." (3 lines at 182);
that is a copy change and goes to the copy-editor with this doc.

### 1.4 Confirm (switch to Hi-res)

| Part | String | Fit 240 (158 px) / 320 (238 px) |
|---|---|---|
| Headline | Switch to Hi-res? | 136 px, 1 line / 1 line |
| Body (Small, 3 lines max) | Only helps with 96 kHz music. A new device may appear. | 3 lines (130/144/43) / 2 |
| Verb | Restart (unchanged) | |

`confirm_body(class)` today picks the volume sentence by class (1 vs other). For
3 it must return the string above, not "Volume syncs both ways." The 96 kHz fact
changes the decision; the volume fact for Hi-res equals Standard's and is on the
info page. Switching away from Hi-res uses the existing Standard/Compatible
bodies unchanged.

"Restarting" message after A: unchanged.

### 1.5 Revert notice

Unchanged headline "Switch didn't work". **Bug to fix with this bead:**
`UsbNotice::reverted` names the tried mode as `UsbClassStatus::other(active)`.
With three modes that is wrong: a failed Hi-res trial reverts to Standard, and
`other(2)` = Compatible, so the body would say "Compatible didn't work". The web
has the same assumption (`usbMode.ts:252` `pending ?? otherUsbClass(u.active)`,
`usbModeCopy.ts` `confirmRevert` uses `otherUsbClass`).

Recommendation (Ada to confirm, it is a C/FFI field): C keeps the reverted
trial class next to `last_result` (one byte, e.g. `last_trial`), passed in the
settings FFI and GET_INFO. Copy:

| Case | Body | Fit 240 / 320 |
|---|---|---|
| Tried class known (existing string) | {tried} didn't work after two tries. Pico Link is on {now} again. | Hi-res/Standard: 3 lines, first line 158 px = **0 px margin** at 240 / 2 lines. Pin it. |
| Tried class unknown (new, also the interim until C reports it) | The new mode didn't work after two tries. Pico Link is on {now} again. | 3 lines (149/153/120 worst case "Compatible") / 2 lines (238 = 0 px margin at 320). Pin it. |

Until the field exists, use the unknown form whenever `modes_supported` has bit
3; a build without Hi-res keeps today's named form (two modes, `other()` is
right). **Needs a check:** MessageView's wrap width equals the confirm card's
(158 / 238).

## 2. Switching flows: what changes for Hi-res

Nothing in the machine changes. Hi-res is a trial like the other two: restart,
host must start the audio driver, two failed boots revert to the committed
class, one-shot result, notice.

Copy-relevant differences only:
- Revert target is the **committed** class, not "the other one" (1.5). Web
  `confirmRevert` must name `usb.committed`, not `otherUsbClass(cls)`.
- A host that can't take a 96 kHz-only UAC2 device (consoles, older devices)
  reverts by design. The notice covers it; no extra copy.
- 15 s trial and "within a minute" timing: unchanged, still unmeasured, and the
  copy still avoids quoting it.

## 3. Info page (Y) for the USB audio row and picker

Add a third block. The page is static, so make it two statics: `USB_AUDIO`
(today's two blocks, for builds without bit 3) and `USB_AUDIO_HIRES` (three
blocks), chosen by `supports(3)`. `HelpRef::at_option` already scrolls to the
focused option's block.

```
# Standard (UAC2)
For computers. Volume syncs both ways.
# Compatible (UAC1)
For game consoles and older devices. Volume syncs one way: source to headphones.
# Hi-res (UAC2, 96 kHz)
For 96 kHz music. Headphones that play LDAC at 96 kHz get 96 kHz. Others get 48 kHz. Volume syncs both ways.
```

Hi-res heading (Row face) 158 px, fits 182. Hi-res paragraph: 5 lines at 182,
4 at 254. Page height: **274 px at 240, 238 px at 320**, over the 200 px budget
at both, so it scrolls (thumb shown). Accepted: there is no three-mode page that
fits 200 px, and the picker footer carries the deciding fact without Y.

## 4. Web: Dongle > Audio > USB audio card

### 4.1 Options

`offeredUsbModes` becomes `[UAC2, UAC1, HIRES]` filtered by the mask (same
order as the device). The `Segmented grid` already sets one column per option,
so three options give three equal columns.

| Segment | Name | Sub-line (11 px) |
|---|---|---|
| 2 | Standard | For computers |
| 1 | Compatible | For game consoles and older devices |
| 3 | Hi-res | For 96 kHz music |

At 390 px the columns are about 100 px. "For game consoles and older devices"
wraps to about three lines; the grid stretches all three buttons to the same
height. Accept it. **Tess:** screenshot at 390 px wide to confirm no column
overflows and the names stay on one line.

When the mask has no bit 3 the card is exactly today's two-column card.

### 4.2 Help line under the grid (keyed by the active mode)

"Sound quality is the same in both modes" is false once a third mode exists.
Change both existing strings; the new wording is true with or without Hi-res.

| Key | Before | After |
|---|---|---|
| help[2] | On a Mac, the volume slider follows volume changes made on the headphones. Sound quality is the same in both modes. Standard is also called UAC2, and Compatible is also called UAC1. | On a Mac, the volume slider follows volume changes made on the headphones. Standard and Compatible sound the same. Standard is also called UAC2, and Compatible is also called UAC1. |
| help[1] | Try this if a game console or older device doesn't play through the dongle. Sound quality is the same in both modes. Your computer's volume slider doesn't follow the headphones. Standard is also called UAC2, and Compatible is also called UAC1. | Try this if a game console or older device doesn't play through the dongle. Standard and Compatible sound the same. Your computer's volume slider doesn't follow the headphones. Standard is also called UAC2, and Compatible is also called UAC1. |
| help[3] (new) | | Only helps with 96 kHz music. Headphones that play LDAC at 96 kHz get 96 kHz. Other headphones get 48 kHz. Volume works as in Standard. Hi-res is UAC2 at 96 kHz. |

### 4.3 Confirm dialog for Hi-res

| Key | String |
|---|---|
| confirmTitle(3) | Switch USB audio to Hi-res? |
| confirmMeaning(3) | Hi-res: For 96 kHz music. |
| confirmHires (new, Hi-res only, after the meaning) | Headphones that can't play 96 kHz get 48 kHz. |
| confirmRestart, confirmNewDevice | unchanged |
| confirmRevert(cls) | Before: "...After two failed tries, it goes back to {otherUsbClass(cls)}." After: same string, but `{committed}` = `usbModeName(usb.committed)`. Text unchanged. |
| confirmGo / confirmCancel | unchanged |

### 4.4 Reverted alert

Same rule as 1.5. Named form when the tried class is known (this page started
the switch, or C reports `last_trial`). Otherwise:

- New `revertedUnknown(back)`: "The new mode didn't work after two tries. The dongle is on {back} again ({meaning of back, lowercase})."

### 4.5 Restore review

Key 9 can carry 3. Row value "Hi-res". On a firmware without bit 3 the restore
treats 3 as "no change" (F1), so add a note instead of the restart note:
- New `restoreNoHires`: "This firmware doesn't have Hi-res. USB audio stays as it is."

## 5. Live rate and headphone support

### 5.1 Home hero (device)

**Rule: the rate shows only while USB audio is Hi-res**, as a qualifier on the
codec label row, for any codec, from `ConnectedCodec::sample_rate_hz` (live, per
connect). In Standard and Compatible nothing changes: 48 kHz is the unmarked
default.

| Link | Label row |
|---|---|
| Hi-res, LDAC 96k headphones | LDAC  96 kHz |
| Hi-res, LDAC 48k-only headphones | LDAC  48 kHz |
| Hi-res, SBC at 44.1 | SBC  44.1 kHz |
| Hi-res, Adaptive quality | LDAC  96 kHz · ADAPTIVE |
| Standard / Compatible | as today |

- Qualifier text is mixed case "96 kHz" (Caption holds lowercase; "KHZ" is a
  wrong unit). Tone tertiary, like ADAPTIVE.
- Precedence unchanged: voice and fallback reasons replace the qualifier, so
  the rate drops out while one shows.
- Widths (Label + gap 9 + tracked Caption): "LDAC 96 kHz" 87 px; worst
  "LDAC 96 kHz · ADAPTIVE" 163 px, against 178 px room on a 206-wide hero. The
  FX name moves to its own line via the existing `arrange()` when it does not
  fit beside it. `resting_row_width` must include the rate qualifier so the
  layout doesn't move when it appears.
- "48 kHz" in Hi-res mode is the honest message on Home: a plain fact in the
  same quiet tone, no warning colour.
- The idle status-bar readout ("LDAC 990") stays as is: no room.

### 5.2 Device page (headphones)

New stored row **"Max sample rate"**, directly above "Sample rate".

| State | Row |
|---|---|
| Image has no Hi-res (mask bit 3 clear) | no row |
| LDAC never seen on these headphones (`ldac_seen` lacks addr) | no row |
| LDAC seen, `LDAC_96K_SEEN` set | Max sample rate  96 kHz (Primary) |
| LDAC seen, `LDAC_96K_SEEN` clear | Max sample rate  48 kHz (Secondary) |

- Before the flag can be known (never connected over LDAC), the user sees no
  row. Not a dash: a dash reads as "live value missing", which is what the
  live rows below mean. Headphones that never use LDAC top out at 48 kHz on
  every codec anyway, and Home shows the live rate in Hi-res.
- **Requirement for Ruby (F4 leftover):** set `LDAC_96K_SEEN` from the caps
  byte at the same point as LDAC_SEEN, **in every USB mode**. A Standard user
  must see "96 kHz" before they switch, or the row can't inform the switch.
- "48 kHz" is the short fact for headphones without 96 kHz. No "not
  supported", no warning tone.
- Fit at 240 (readonly row, 160 px label + gap + value, Body): 112 + 46 = 158
  for 96 kHz, 112 + 48 = **160 = 0 px margin** for 48 kHz. `Row::fit` steps the
  value down a face if it misses, which is acceptable. Pin with a test.
- Y info page for the row (new `MAX_SAMPLE_RATE`), 4 lines at 182 (72 px), 3 at
  254: "The highest sample rate these headphones accept. They get 96 kHz only when USB audio is set to Hi-res."
- The live "Sample rate" row already shows "96 kHz" from the codec, and "USB in"
  shows "96 kHz 16-bit" from the host. No change.

### 5.3 Web per-device line

Not now. The web device list carries no LDAC flags today (`proto/library.ts` has
none). Adding it is a wire change; file it as a follow-up if Andreas wants it.
The web card's help (4.2) states the 48 kHz fallback.

## 6. String table (for Ruby, through ux-copy then copy-editor)

| # | Key | Surface | String | Status |
|---|---|---|---|---|
| 1 | class_name(3) | both | Hi-res | new (was "Mode 3") |
| 2 | class_meaning(3) / usbModeMeaning(3) | both | For 96 kHz music | new |
| 3 | usb_mode_note(3) | device picker footer | For 96 kHz music. Headphones without 96 kHz play it at 48 kHz. | new |
| 4 | confirm headline | device | Switch to Hi-res? | new (pattern unchanged) |
| 5 | confirm_body(3) | device | Only helps with 96 kHz music. A new device may appear. | new |
| 6 | notice body, tried unknown | device | The new mode didn't work after two tries. Pico Link is on {now} again. | new |
| 7 | USB_AUDIO_HIRES block 3 heading | device info | Hi-res (UAC2, 96 kHz) | new |
| 8 | USB_AUDIO_HIRES block 3 text | device info | For 96 kHz music. Headphones that play LDAC at 96 kHz get 96 kHz. Others get 48 kHz. Volume syncs both ways. | new |
| 9 | help[2] | web | On a Mac, the volume slider follows volume changes made on the headphones. Standard and Compatible sound the same. Standard is also called UAC2, and Compatible is also called UAC1. | changed (before in 4.2) |
| 10 | help[1] | web | Try this if a game console or older device doesn't play through the dongle. Standard and Compatible sound the same. Your computer's volume slider doesn't follow the headphones. Standard is also called UAC2, and Compatible is also called UAC1. | changed (before in 4.2) |
| 11 | help[3] | web | Only helps with 96 kHz music. Headphones that play LDAC at 96 kHz get 96 kHz. Other headphones get 48 kHz. Volume works as in Standard. Hi-res is UAC2 at 96 kHz. | new |
| 12 | confirmHires | web | Headphones that can't play 96 kHz get 48 kHz. | new |
| 13 | revertedUnknown | web | The new mode didn't work after two tries. The dongle is on {back} again ({meaning of back, lowercase}). | new |
| 14 | restoreNoHires | web | This firmware doesn't have Hi-res. USB audio stays as it is. | new |
| 15 | hero rate qualifier | device Home | {rate} kHz, e.g. 96 kHz, 48 kHz, 44.1 kHz; with Adaptive: 96 kHz · ADAPTIVE | new |
| 16 | device page row label | device | Max sample rate | new |
| 17 | device page row value | device | 96 kHz / 48 kHz | new |
| 18 | MAX_SAMPLE_RATE info | device info | The highest sample rate these headphones accept. They get 96 kHz only when USB audio is set to Hi-res. | new |

Unchanged and reused: "USB audio", "Standard", "Compatible", "Trying",
"Restarting", "Switch didn't work", the restart and new-device lines, the named
revert body, "Switch and restart", "Cancel".

## 7. Needs a check (for the copy-editor and f1rf.7)

1. "Volume syncs both ways" / "Volume works as in Standard" for Hi-res: inferred
   from the descriptor (same AC interrupt EP). Prove on a Mac in f1rf.7.
2. "Only helps with 96 kHz music": Ada's sec 0 claim and Andreas's bead wording.
   It claims no audible gain, only that nothing else gains. Keep as is.
3. "Headphones without 96 kHz play it at 48 kHz": verified in design (decimator,
   f1rf.5 merged). Prove with a 48k-only LDAC sink in f1rf.7.
4. Picker content height 216 at both panels (1.3), and MessageView wrap width
   158 / 238 (1.5).
5. Three 0 px fits: notice "Hi-res didn't work after two" at 240, unknown notice
   first line at 320, "Max sample rate 48 kHz" at 240. All need fit tests.
6. That `LDAC_96K_SEEN` is written from caps regardless of USB mode (5.2).

## 8. Handoff

- **Ada:** `last_trial` byte beside `last_result` (FFI + GET_INFO), or accept the
  unknown-mode notice for good.
- **Fern:** picker footer top derived from row count (1.3); hero qualifier list
  of two parts with a middle dot (5.1).
- **Ruby:** everything in sec 6, the `other()` fixes on device and web, the
  `USB_AUDIO_HIRES` static, the `LDAC_96K_SEEN` flag plumbing and device-page
  row, fit tests for every row in sec 7.5. Copy through `ux-copy` and
  `copy-editor` before code-review.
- **Tess:** web card at 390 px, device picker with three rows at 240 and 320,
  Home with "96 kHz · ADAPTIVE" at 240.

## 9. Device half as built (bead `pico-link-f1rf.6`, Ruby, 2026-12-16)

Strings are the COPY FINAL ones (bead comment overrides sec 6 where they differ); "Volume syncs both ways" is
left out of every Hi-res string until f1rf.7 proves it on a Mac. Everything is behind `PL_HIRES_USB` (bit 3 of
`usb_modes_supported`); with it OFF the only visible change is the picker footer top (identical at two rows).

**Wire for the web half (all additive):**
- GET_INFO `info_ver` 10, 101 bytes: byte 100 `usb_class_last_trial` (u8). 1/2/3 = the class whose trial last
  reverted; 0 = unknown. Only non-zero while `usb_class_last_result` == 2. RAM-only in C (the `PL:S:12` record is
  unchanged), so it survives until a power cycle only; a host must fall back to the generic words on 0
  (`revertedUnknown`). A host reading fewer than 101 bytes (but >= 61) still consumes the one-shot result and
  gets no `last_trial`. Golden: `fixtures/telemetry/info-v10.bin/.json`.
- GET_LIBRARY settings tail, after the per-device `ldac_quality` bytes: one **LDAC capability byte per device
  record, in record order**. bit0 = LDAC negotiated with these headphones, bit1 = they advertised LDAC at
  96 kHz (only ever set with bit0). `len` covers it; an older firmware has no such bytes, so read it only when
  `len >= tailEnd + deviceCount`. The BLE phones tail (if any) now starts `deviceCount` bytes later; the max
  library length is 1043 (1061 with BLE control), `GET_INFO.library_max_len` follows. Web "Max sample rate":
  show only when bit0 is set (else no row), "96 kHz" when bit1, else "48 kHz".

**Persisted flag.** The design said device record `flags` bit 1; bits 1-4 already hold the codec set. LDAC_96K_SEEN
is **bit 7** (`0x80`) and the codec mask is now `0x7E`. It is set from the sink's own LDAC capability byte 6 (`&
0x04`) when LDAC is negotiated, in every USB mode (not only on a 96 kHz link), never cleared (Forget deletes the
record). Echoed to core as bit 1 of `PlPairedDeviceUpsertedPayload.ldac_seen`.
