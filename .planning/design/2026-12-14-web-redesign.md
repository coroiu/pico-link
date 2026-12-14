# Web redesign from scratch: the page as the primary control surface (pico-link-g40i.6)

**Status:** Proposed, for Andreas to review in the prototype. Design only; nothing in `web/` changed.
**Author:** Uma (report-only).
**Prototype:** `mocks/2026-12-14-web-redesign/pico-link-web-prototype.html` (one file, 296 KB, no
network requests, Geist embedded). Screenshots: `mocks/2026-12-14-web-redesign/screenshots/`.
**Parents:** `2026-12-08-design-language.md` (direction A, Field), `2026-12-09-field-web-tokens.md`
(tokens, contrast), `2026-12-10-field-web-rollout.md` (primitives), `2026-12-14-screenless-pico2w.md`,
`2026-12-14-bootsel-button.md`.

```
This is Uma, UX Designer, reporting:

GOAL: the web page stops being a companion to a screen and becomes a complete way to use
      the firmware, because the Pico 2 W has no screen, one button and one light.

FLOW:
  1. [nothing connected] --(Connect, pick Pico Link)--> [no headphones saved] --> setup
  2. [setup: pairing mode] --(Search)--> [found list] --(pick)--> [Link > Pair > Audio > Codec]
       --> [connected: choose Pico Link as sound output] --> Home
  3. [Home] --(Quality / Sound / Mic / Connect another)--> applied at once, saved on the dongle
  4. [Home] --(Headphones | Sound | Dongle)--> manage pairs | edit profiles | board settings

VISUAL SPEC: Field tokens unchanged (ground, ink 100/82/60/40, lifts 6.5/11%, accent #AC9FFF,
             amber/red/green for state only, Geist + Geist Mono, radii 8/12). Sec 3.
RATIONALE:   sec 4.   HANDOFF: sec 6 (firmware), sec 7 (beads).
```

## 1. Information architecture

Four destinations, named for what the user is thinking about, not for firmware subsystems.
Sidebar on desktop (>= 821 px), bottom tab bar on phones.

| Destination | Answers | Holds |
|---|---|---|
| **Home** | "Is it working, and how well?" | Headphone name, battery, codec, bitrate hero, L/R meter, volume and mute state. Cards: Quality (LDAC), Sound (profile in use), Headset microphone (voice mode), Switch headphones, Connection (alerts in plain words), and on a board without a screen: On the dongle (what the light is doing, what the button does). |
| **Headphones** | "Which pairs, and how does each behave?" | Saved pairs (n of 8). Per pair: connect / disconnect, codec, LDAC quality, sound profile, forget. Pair new headphones (a focused flow, not a card). |
| **Sound** | "How does it sound?" | Sound profiles (n of 8): curve, bands, preamp, crossfeed, mic boost, who uses it, live preview, new / import / duplicate / delete. |
| **Dongle** | "The board itself." | Identity and update state; Button and light (boards with the button); Audio (buffer, lowest Adaptive quality); Backup and restore; Software and Advanced. |

Outside the four: the gate (connect, unsupported browser, open elsewhere, firmware too old, install
on a blank board), first-run setup, the update flow, and the unplugged dialog. A status pill
(headphone name, codec, kbps) sits on every page except Home and returns to it.

Rule for where a setting lives: if it follows a pair of headphones it is on Headphones; if it
shapes the sound it is on Sound; if it belongs to the board it is on Dongle. Home only repeats
the few a person changes while listening.

## 2. Key flows

1. **First run.** Connect screen says what will happen in three steps and that the page can be
   closed afterwards. After the browser's picker, a dongle with no saved headphones goes straight
   into setup (Connect done, Pair headphones, Ready) with no navigation to wander into.
2. **Pairing** (same flow for the first pair and later ones): prepare (pairing mode, keep close,
   search takes about 10 s) -> results appear as they are found, strongest first, pick as soon as
   yours shows -> four named steps with the failing step marked -> done, with the one instruction
   people miss: choose Pico Link as the computer's sound output. Failure names what happened and
   what to do (refused: remove the old pairing; no response: on, in range, pairing mode; nothing
   found: pairing mode is not the same as switched on). Searching while music plays asks first.
3. **Daily use.** Home is glanceable in one screen on a phone: who, which codec, how many kbps,
   is sound flowing. Switching to another saved pair is one press from Home.
4. **Without the page.** The unsupported-browser screen and the end of setup both say how the
   board works alone: hold the button one second to pair (Pico 2 W), or use the screen.
5. **Settings apply at once** and are saved on the dongle; a toast confirms. The only Save
   button is in the profile editor, where a half-edited curve should not be persisted.
6. **Update / repair / install** keep the existing wizard's steps and copy model; they are
   entered from the Dongle header, the Home repair alert, or the gate.

## 3. Visual and interaction spec (deltas from the rollout doc only)

- Typography: Home hero Geist 600, clamp 68-132 px, tabular. Page title 28/600 (24 on phones),
  section 20/600, card title 16/600, body 14-15/500, hint 13 ink-3, eyebrow 12/600 caps +0.14em,
  Geist Mono for versions, counts, kbps in the pill.
- Colour: accent = selection, primary action, codec word. Amber = degraded but working. Red =
  audible fault, failed step, microphone live. Green = linked / done, always beside a word.
- New primitives: nav item (active lift + 2 px accent bar), segmented control (accent fill on
  the pressed option), switch (accent; red when it means the mic is live), stepper reused from the
  wizard for pairing, signal bars (4), LED dot that mirrors the board's light pattern, the
  "needs firmware" tag (prototype only).
- States covered in the prototype: streaming, idle, muted, voice, not connected, connecting,
  alerts, chip down, dongle busy from its own buttons, unplugged, 8 of 8 saved, empty headphones,
  empty profiles, update available, light theme.
- Accessibility: one h1 per view (focused on navigation), landmarks, skip link, native `dialog`
  (focus trap, Esc), `aria-current` nav, `aria-pressed` segments, `role=switch`, curve points are
  focusable sliders (arrows, Shift for big steps) with the band table as the exact alternative,
  40 px targets (44 on touch), reduced-motion and forced-colours rules. Checked by keyboard event
  in the smoke test only for the curve; a full Tab-order pass is in bead W6.

## 4. Rationale

- **Home becomes a control surface.** Today it mirrors the device Home (read-only telemetry plus
  the voice row). With no screen there is nowhere else to change quality or switch pairs, so
  the four things changed while listening sit under the hero.
- **Pairing is a flow, not a card in a tab.** It is the one task a new owner must complete, it
  has a strict order and four failure modes, and it interrupts audio. It gets the whole column.
- **Plain words first, the engineering term second.** "Busy airwaves" with advice, then
  `Air congested · 14% · 3 times` in mono for the bug report. Same for Buffer and Lowest
  Adaptive quality.
- **The light and the button are documented where they are used.** A one-LED device is only
  legible if the page teaches the patterns; Home shows the current one live.
- **Per-headphone settings left Settings.** Codec, LDAC quality and profile are found on the
  pair they belong to. Settings is renamed Dongle because that is what is left.
- **"Effects" is now "Sound profiles."** The feature is an EQ curve with crossfeed and mic
  boost; "effect" suggests reverb.
- **Bitrate stays the hero**, as on the board (design-language decision), so both surfaces
  read the same.

## 5. What changes from today

| Today | Proposed |
|---|---|
| Top bar tabs Home / Effects / Devices + gear | Sidebar or bottom tabs: Home / Headphones / Sound / Dongle |
| Home: telemetry + voice row + fault strip | Hero + Quality, Sound, Microphone, Switch headphones, Connection, On the dongle |
| Devices tab: paired list card + pair card | Headphones page; pairing is a focused flow; first run enters it automatically |
| Codec card in Settings | Per pair, on Headphones |
| Fault strip rows (glyph, name, count) | Connection card: plain sentence, advice, technical line |
| Effects tab: side lists + editor | Sound: list then editor (two panes on desktop, list -> detail on phones) |
| Settings: Screen, Button, Codec, Backup, Software, Advanced | Dongle: identity + update, Button and light, Audio, Backup, Software |
| Connect screen: one paragraph | Connect + the three steps + "works without this page" |
| No light legend, no "choose Pico Link as output" hint | Both |

Kept as is: transports, session, protocol decoders, the wizard model and copy, backup/restore
controllers, effect maths, Field tokens. This is an IA and composition change over the same
controllers.

## 6. What needs new firmware (and what I could not verify)

Shown in the prototype with "Mark what needs new firmware" switched on.

| Item | State | Needed |
|---|---|---|
| Buffer, Lowest Adaptive quality (LDAC min), Show alerts | no host op | `g40i.3` (open). Middle buffer label "Balanced" and the 246/198 floors must match core; core marks 246/198 "untested". |
| Saved LDAC quality per pair | op 12 sets it, GET_LIBRARY does not report it | `g40i.3` comment: add it to the device record. Until then the control shows only this session's pick. |
| Blink its light (identify) | does not exist | small new host op raising an LED cue. Optional. |
| Reset dongle (erase pairs, profiles, settings) | does not exist | new host op; needs an Ada design (flash erase + reboot). Optional for v1; hide the row until then. |
| Earbuds / speaker icon in scan results | scan record has name, bars, already-paired only | either add device class to GET_RADIO or use one icon. Recommend one icon. |
| "No skips or slowdowns since it connected" | faults carry first/last seen, not link-up time | page can track link-up while open; otherwise word it "recently". Copy decision, no firmware. |
| Mic boost shown as +3 dB steps | levels 0-6 exist; the dB mapping is my assumption | check against core before copy is final. |
| "Chrome on Android" in the unsupported copy | WebUSB exists there; this app is untested on it | one test on a phone, or drop the words. |

Already supported and used as designed: scan, connect, disconnect, forget, cancel (ops 7-13),
GET_RADIO steps and failure reasons, the device-wizard-open gate, codec per pair (op 23), profiles
and preview (ops 1-6), voice (op 22), button map (op 24), brightness (op 21), backup/restore,
battery and volume in telemetry, the LED base patterns in `status_led_logic.h`.

## 7. Implementation plan (beads; one per dispatch)

Fern first: confirm the shell/component split and whether the new UI is built behind a flag
(`?ui=2`) beside the current one until parity. I recommend the flag: the live site deploys from
`main`, and a half-converted IA is worse than either whole one.

| # | Bead | Who | Depends |
|---|---|---|---|
| W0 | Architecture note: shell, view routing by session state, shared primitives (Card, Segmented, Switch, Stepper, Dialog on native `dialog`, Toast), flag strategy | Fern | |
| W1 | Shell and gate: sidebar / bottom tabs, dongle card, status pill, connect / unsupported / busy / old firmware / cancelled, unplugged dialog | Ruby | W0 |
| W2 | Home: hero states + Quality, Sound, Microphone, Switch headphones, Connection, On the dongle | Ruby | W1 |
| W3 | Headphones page, pairing flow, first-run setup | Ruby | W1 |
| W4 | Sound: list/detail, editor, new/import dialog (port `EffectsTab` logic) | Ruby | W1 |
| W5 | Dongle: identity, Button and light, Audio, Backup/restore, Software; update flow entry points | Ruby | W1 |
| W6 | Proof: fake-device screenshots at 360 / 1280 in both themes for every state in sec 3, Tab-order pass, reduced motion, forced colours, contrast re-measure for any new stack | Tess | W2-W5 |
| W7 | Switch the default, delete the old tabs and `SettingsTab` composition, update README | Ruby | W6 + Andreas |
| F1 | `g40i.3` as filed, plus saved LDAC quality in GET_LIBRARY | Ruby | |
| F2 | Identify op (blink) | Ruby | optional |
| F3 | Factory reset: design, then op | Ada, Ruby | optional |

W2-W5 are independent after W1. Audio settings in W5 ship hidden until F1's op_mask bits are set.

## 8. Open decisions (Andreas)

1. Names: Home / Headphones / Sound / Dongle, and "sound profile" for effect. Recommended as shown.
2. Build behind a flag and switch once (recommended), or convert in place.
3. Which optional firmware items are wanted for the first screenless release. Recommended: F1 only.
4. Light theme: kept (flat, as today). Drop it if only Field dark should ship.

## 9. Not real

The prototype is hand-written HTML with invented data; it shares no code with `web/`. Timings are
shortened (search 3.6 s for "about 10"). It was checked in headless Chrome only (screenshots at
1280 and 360 px, a scripted click-through of the main flows with 0 script errors, no horizontal
overflow, no duplicate ids); not on a phone, not with a screen reader, and not by hand in a
windowed browser.

## Ruling (Andreas, 2026-12-14)

The web never configures anything that pertains to the screen (brightness, screensaver, on-screen
alerts, views). Those are set on the device. The Screen section is removed; any screen-setting
mention above is superseded.

Decisions (Andreas, 2026-12-14): names accepted; NO ?ui=2 flag, replace the app directly (on a branch,
merged when complete); dark Field only, drop the light theme; firmware extras: F1 only. Also remove
every screen setting from the web (brightness included). Implementation approved.
