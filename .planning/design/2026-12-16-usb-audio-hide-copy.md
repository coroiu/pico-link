# Copy: hide USB audio while no headphones are connected

Uma, bead `pico-link-dag6.5` (U1 copy for epic `pico-link-dag6`), 2026-12-16.
Status: Draft, ready for a copy-editor pass. No code.
Mechanism and decisions: `2026-12-16-usb-audio-hide-when-disconnected.md` (Ada).
Rules: `.claude/skills/ux-copy/SKILL.md`, info-page rules in `2026-12-15-info-button.md` sec 5.

## 1. Facts the copy rests on

From the task and Ada's design. Every string below says nothing beyond these.

- Setting, default Off. Applies in Standard and Compatible.
- On: the USB sound device goes 30 s after the last headphones disconnect. It comes
  back as soon as headphones connect. After a restart it is present, then goes after
  30 s if nothing connects.
- Each change makes the computer drop or add a sound device. Windows may play its
  connect/disconnect sound. A playing app may switch to the computer's speakers.
- The web page and the USB console reconnect by themselves.
- Turning it Off while hidden brings the sound device back at once (Ada sec 4.3).

## 2. Words

- **"USB audio"** is the thing hidden. It is already the name of the mode row
  (Standard / Compatible) directly above, so the new row reads as its pair (rule 11).
- **"sound device"** is what the computer lists. It matches the USB mode copy
  ("A connected computer may show a new sound device").
- **"Pico Link"** on the device and web, as in the existing help.
- Mode names only Standard and Compatible. UAC2/UAC1 nowhere in this feature's copy:
  the setting has no per-mode behaviour, so there is nothing to translate.

## 3. Device Settings row

Placement: directly under the `USB audio` row, above `Debug`. Toggle row like
`Show alerts` (`Verb::Select`, values from `on_off`).

| Key | String | Width (Body 14) |
|---|---|---|
| label | **Hide USB audio** | 103 px |
| value | **On** / **Off** | 19 / 23 px |

Fit, measured from `core/assets/fonts/body.a4f` advances (calibrated: "USB audio" 69,
"Compatible" 78, as in the USB mode design):
- 240x240: label + gap 8 + "Off" = 134 px. Room is 160 px for a Plain-end row and
  148 px if the row ever gets a Nav caret. Fits both, with 14 px spare at worst.
- 320x240: about 94 px spare. Same string on both panels; no longer variant.

Rejected labels: "Hide if no headphones" (148 px, does not fit beside a value at 240),
"Auto-hide USB audio" (139 px, no room for "Off"), "Hide when idle" ("idle" is wrong:
the computer can be playing), "Hide sound card" (not the word the computer shows).

The label alone does not say *when*. That is why the confirm (sec 5) exists: it is the
place the condition and the consequence appear without the info page.

No "hidden" hint on the device. Home already says no headphones are connected, and
the hide follows from that. The row value stays On / Off.

## 4. Info page (Y on the row)

Title: **Hide USB audio**

```
Removes Pico Link from the computer's sound devices 30 seconds after the last
headphones disconnect. It comes back when headphones connect.

A playing app may switch to the computer's speakers. Windows may play a sound.
```

Two paragraphs, no headings (no options to name). Fit, greedy wrap with Body 14 /
line 18 / 8 px between blocks:
- 240 (182 px measure): 6 + 4 lines = 188 px of 200. No scroll.
- 320 (254 px measure): 5 + 3 lines = 152 px of 200.

Left out on purpose: "Works in Standard and Compatible" (it pushes 240 to 214 px, and
it states the absence of a condition), the boot behaviour (true but changes no choice),
the web page reconnecting (the device user is not on the web page).

## 5. Confirm: yes, on turning On only

**Warranted.** Info-page rule 5: a fact that changes the choice for the worse must not
live only on the info page. "A playing app may switch to the computer's speakers" is
that fact (a meeting call can come out of the laptop). A toggle row has no picker note
to carry it, so the confirm is the only other place. It is one press, not a block:
it never refuses. Turning Off gets no confirm (it only brings the device back).

### Device (`ConfirmView`)

| Key | String |
|---|---|
| headline | **Hide USB audio?** |
| body | **It hides 30 s after headphones go. Apps may switch to the speakers.** |
| cancel button | Keep (existing) |
| confirm button | **Turn on** |

Fit (Heading for the headline, Small for the body, `confirm::text_width`):
- 240 (158 px): headline 1 line. Body 3 lines, the limit:
  "It hides 30 s after / headphones go. Apps may / switch to the speakers."
- 320 (238 px): body 2 lines.
- "Turn on" 49 px in Body; the button is 65 px wide at 240 (MetaStrong, check in the
  fit test).

"30 s" matches the Screensaver timeout values. "go" instead of "disconnect" is a fit
choice: "disconnect" makes the body 4 lines at 240.

Handoff for Fern/Ruby: the confirm needs a new `Verb::TurnOn` rendering "turn on"
(7 chars, same allowance as `restart`). This is a sanctioned addition, not a
`Verb::Exception`. The card's confirm button is red today; Fern may judge a neutral
fill fits a non-destructive setting better. That is a styling call, not copy.

### Option B (not recommended): no confirm

The row toggles at once and the consequence lives only on the info page and the web
help. Fewer presses, matching "just let me do it". Rejected because the user who never
presses Y learns about the laptop speakers from the laptop speakers.

## 6. Web, Dongle tab (Audio card, next to USB mode)

| Key | String |
|---|---|
| toggleLabel | **Hide USB audio when no headphones are connected** |
| help | **Pico Link leaves the computer's sound devices 30 seconds after the last headphones disconnect. It comes back when headphones connect. Works in Standard and Compatible.** |
| statusHidden (beside the toggle, while hidden) | **Hidden until headphones connect.** |
| confirmTitle | **Hide USB audio when no headphones are connected?** |
| confirmBody 1 | **The computer drops Pico Link as a sound device each time it hides.** |
| confirmBody 2 | **A playing app may switch to the computer's speakers. Windows may play a sound.** |
| confirmBody 3 | **This page reconnects by itself.** |
| confirmGo / confirmCancel | **Turn on** / **Cancel** |
| failed | (existing) The dongle did not accept the change. Try again. |

Help line wording differs from the device info page ("leaves" vs "Removes ... from")
only because the web line sits under a label that already says "Hide". If the
copy-editor prefers one sentence for both, use the device sentence on the web too.

`statusHidden` needs the GET_INFO personality byte (Ada sec 3 Q4). If D3 ships without
it, drop the string.

## 7. Screenless boards (web only)

Same strings as sec 6. The web confirm is mandatory here: there is no device confirm
or info page, so it is the only place the consequence appears. `statusHidden` matters
most here: it is the only way to tell "hidden by the setting" from "broken".

## 8. Needs a check (before shipping)

1. Turning On when headphones have been gone for more than 30 s: does the device hide
   at once, or 30 s after the switch? The confirm says "30 s after headphones go",
   which is true either way only if the timer runs from the disconnect.
2. "Windows may play a sound" and "A playing app may switch to the computer's
   speakers" are gate G proof items (Ada sec 7). If G shows neither happens, cut them.
   If G shows a macOS locked-screen delay, add a sentence to the web help.
3. "Works in Standard and Compatible": Ada's P5 suggests ignoring the setting in
   Compatible until a PS5 proof. The task says it applies in both. If P5 lands as
   written, change the web help to "Works in Standard." and say nothing on the device.

## 9. Next

Ready for a copy-editor pass (the orchestrator runs it), then Ruby implements in D3
(`pico-link-dag6.5`/D3) and W1 (`dag6.6`).
