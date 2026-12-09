# Web companion: one guided Update wizard

**Date:** 2026-12-09 · **Bead:** `pico-link-hzhp` (epic) · **Author:** Uma (UX) · **Status:** Proposed. Design only, nothing built.
**Reads on:** `2026-12-08-esp32-update.md` (updater mode, recovery record, approved gate, baud pair), `2026-12-07-firmware-update.md`, `2026-12-08-design-language.md` + `2026-12-08-field-impl.md` (Field).
**Needs next:** Fern (view-model shape, HomeApp wiring), then Ruby.

## 0. Problem and decision

Today one update is spread over five surfaces that share three controllers:
`PackageCard` (step header), `UpdateCard` (firmware detail, Continue, confirm board),
`ControllerCard` (controller detail, Check, Update, Finish), `ControllerDownBanner`
(points at a Settings card) and a second card stack on the connect screens when the
session is gone. The user reads three cards to follow one job, and the buttons he
needs move between them.

**Decision:** one full-page **Update wizard** owns every update moment. It is a
*view* over the existing `PackageController`, `UpdateController` and
`EspController`. No guard moves, none is added, none is removed. Settings keeps one
status row that opens it, plus a closed "Advanced" disclosure for the two expert
tools (install a `.uf2` file, read-only controller check).

Rules that shape everything below:

1. **One place.** While an update is in any non-idle state the wizard is on screen,
   with or without a session. Nothing else on the page shows update state.
2. **The board line never goes blank.** A fixed line at the top always says where
   the board is and whether that is expected.
3. **Every wait names its length and its fallback.** No bare spinner.
4. **One primary button per screen.** The click the browser needs (USB chooser) is
   that button, labelled with what to pick in Chrome's list.
5. **Honest about the controller.** The page cannot know the Bluetooth chip's
   version without restarting the board into the updater, so it never claims
   "everything is up to date" before a run has checked it.

## 1. Where it lives

- A page-level view, like `InstallScreen` today: it replaces `<main>` content.
  Not a modal (it must outlive the session and render on the connect screens).
- The TopBar stays. Tabs are disabled while the wizard is **busy** (any of
  `preparing / firmware / switching / controller`, or `rp.updating`, `esp.updating`);
  otherwise a "Close" link top-left returns to where the user came from.
- **Auto-opens** when, on load or on a USB connect/disconnect: `pkg.kind === "resume"`,
  `esp.kind === "recovery"`, or any controller is mid-flow. The user never has to
  find the right card after a reload.
- `beforeunload` prompt while `rp.updating` or `esp.updating` (UI only; the
  recovery paths still cover a closed tab).

## 2. Entry points

| # | Situation | What the user sees first | Opens wizard at | Existing call |
|---|---|---|---|---|
| E1 | Normal check, main firmware current | Settings row "Pico Link v0.10.0 · latest" + `Check for updates` | **Plan** (variant "current") | none until click; then `pkg.start(ctx)` (goes straight to the controller compare, as v0.10.0 did) |
| E2 | Main firmware outdated (manifest version != GET_INFO version) | Dot on the Settings tab; Settings row "v0.9.2 · v0.10.0 available" + `Update...` | **Plan** (variant "update") | `pkg.start(ctx)` |
| E3 | Controller blank or dead (`extras.controllerUnresponsive`) | Home/Effects banner "Bluetooth chip not responding" + `Repair Bluetooth` | **Plan** (variant "repair") | `pkg.start(ctx)` (main firmware first if it is not the release, so the baud pair holds) |
| E4 | Board already in Bluetooth updater mode (`esp.kind === "recovery"`), no session | Wizard auto-opens | **Finish** | `esp.update()` (resumes in place, no ENTER) |
| E5 | Reload mid-update (`pkg.kind === "resume"`) | Wizard auto-opens | **Unfinished** | `pkg.resume(ctx)` / `pkg.discardResume()` |
| E6 | Board in BOOTSEL (blank, new, button held), no session | Connect screen link `Install or update firmware` | **Start without a session** | `pkg.start({connected:false})` -> `rp.startFromBootsel(true)` |
| E7 | No session, board runs firmware the page cannot talk to (connect screen "oldfw", or permission never granted) | Same link | **Start without a session** | `rp.startFromRunning(true)` under the package (the one controller delta, sec 7) |
| E8 | No WebUSB | Settings row / connect link | **Unsupported** (the drag-and-drop text from `UPDATE_COPY.fallback`) | none |

Precedence when several are true: **E4 > E5 > running flow > E3 > E2 > E1.** E4 beats
E5 because `pkg.resume` refuses a controller-stage record without a session, while
`esp.update()` is the path that works in updater mode. When E4's `esp.update()`
reaches `updated` and a package record still exists, the wizard calls
`pkg.discardResume()` so the user is not asked twice.

## 3. Steps and the single progress view

One vertical stepper. Rows exist only if they apply to this board (Pimoroni has no
row 3).

| Row | Label | Active while | Done text | Skipped text |
|---|---|---|---|---|
| 1 | Check the release | `pkg.preparing`, `rp.downloading` | "v0.10.0 checked" | - |
| 2 | Main firmware | `pkg.firmware` (all `rp` states) | "Updated to v0.10.0" | "Already v0.10.0, not rewritten" |
| 3 | Bluetooth chip | `pkg.controller` (all `esp` states), or E4 | "Updated" | "Already up to date, nothing written" / "Not offered with this release" (warning tone) |
| 4 | Back online | `pkg.switching` after the last write, `esp.updated.rebooting`, `rp.done` before the session returns | "Connected" | - |

Row states: `pending` (40% ink), `active` (accent marker, 100% ink), `done` (OK
tick), `skipped` (60% ink, no tick), `needs you` (accent, with the button), `failed`
(ERR). Only the active row expands: one phase line, one progress bar, one hint.

- **One bar, for the active row only.** No overall percentage: the two writes have
  different speeds and the reboots are not measurable, so a global number would lie.
  Step ticks are the overall progress.
- Bar is determinate for `rp.updating` (`done/total`) and `esp.updating` (percent);
  indeterminate for the waits in sec 4.
- Under the stepper, always: "Keep the board plugged in and this page open. Pairings,
  presets and settings are kept."
- `pkg.switching` between rows 2 and 3 shows row 2 done and row 3 active with the
  "restarting" phase, not a separate step: the user thinks in two writes, not in
  transitions.

**Board line** (top of the wizard, one line, `role="status"`), derived only from
existing state:

| Derived from | Line | Tone |
|---|---|---|
| session ready | "Board: connected · v0.10.0 · Pico Link board" | ink 82% |
| `rp.restarting`, `esp.entering`, `pkg.switching`, `*.rebooting` | "Board: restarting (expected)" | accent |
| `rp.needContinue / needConfirm / updating / failed.inBootsel` | "Board: in update mode" | accent |
| `esp.needAllow / identifying / updating / recovery` | "Board: in Bluetooth updater" | accent |
| no session, no flow | "Board: not connected" | ink 60% |
| no session, flow expects one, past its fallback time | "Board: not found" | WARN |

## 4. The gaps: what the page says each time the board drops

The existing `expects*Disconnect` functions keep the Unplugged overlay away; the
wizard fills the silence. "Fallback" is shown after the stated time; the two 10 s
ones are the controllers' own poll limits (40 x 250 ms), the others are a UI timer.

| # | Moment | State | Phase line (active row) | Fallback, after | Button then |
|---|---|---|---|---|---|
| G1 | Reboot into update mode | `rp.restarting` | "Restarting the board into update mode. A few seconds." | 10 s -> `rp.needContinue`: "The board is in update mode, but Chrome needs your OK to talk to it. In the list, pick **RP2350 Boot**." | `Allow access` -> `rp.continueInBootsel()`; secondary `Restart board without updating` |
| G2 | Writing main firmware | `rp.updating` | "Erasing... / Writing... / Checking what was written... / Activating..." with the bar | - | none (tabs locked) |
| G3 | Main firmware done, board rebooting, next is the chip | `pkg.switching` | "Main firmware installed. The board is restarting, then the Bluetooth chip is next. About 5 seconds." | 15 s: "Still waiting for the board. If Chrome does not reconnect by itself, press Connect and pick **Pico Link**. Unplugging and replugging is safe now." | `Connect` (existing `onConnect`) |
| G4 | Reboot into the Bluetooth updater | `esp.entering` | "Restarting the board into its Bluetooth updater. The board's screen says Updating Bluetooth." | 10 s -> `esp.needAllow`: "The board is in its Bluetooth updater, but Chrome needs your OK. In the list, pick **Pico Link ESP Updater**." (wrong pick: existing `needAllow.error`) | `Allow access` -> `esp.continueInUpdater()` |
| G5 | Comparing / writing the chip | `esp.updating` | "Connecting / Comparing / Erasing / Writing / Verifying NN%" with the bar. "Do not unplug. The board's screen shows the same progress." | - | none |
| G6 | Chip done, board rebooting to normal | `esp.updated.rebooting` | "Bluetooth chip done. The board is restarting; Bluetooth comes back in a moment." | 15 s: same text and button as G3 | `Connect` |
| G7 | Updater could not be left | `esp.failed/result` with "stays in updater mode" | "The board is still in its Bluetooth updater. It returns to normal by itself in about two minutes. Nothing more is needed." | - | none; Result shows when the session returns |

In G1 and G2 the board's own screen is not driven (the boot ROM has no display
code): say "The board's screen is off or frozen during this step. That is normal."
**[verify on hardware which of the two it is, then keep one word.]**

## 5. Screens and copy

### 5.1 Plan (E1-E3)

Title by variant, then the stepper preview (all rows pending) and one button.

| Variant | Title | Body | Primary |
|---|---|---|---|
| update | "Update to v0.10.0" | "Installed: v0.9.2. This updates the main firmware, then the Bluetooth chip. About two minutes. Audio and Bluetooth are off meanwhile." | `Update now` |
| current | "Main firmware is the latest (v0.10.0)" | "The Bluetooth chip can only be checked by restarting the board into its updater for a few seconds. Audio drops while it checks. Nothing is written if it already matches." | `Check Bluetooth chip` |
| repair | "Bluetooth chip is not responding" | "The board cannot bring Bluetooth up. This reinstalls the chip's firmware (and the main firmware first if it is not v0.10.0). About two minutes." | `Repair Bluetooth` |
| Pimoroni | "Update to v0.10.0" | "This board has no separate Bluetooth chip, so only the main firmware is updated. Under a minute." | `Update now` |
| current, Pimoroni | "Up to date (v0.10.0)" | "Nothing to do." | `Close` |

All three buttons call `pkg.start(ctx)`. No confirm dialog on top: the Plan screen
*is* the confirmation (it states what is erased and how long), which replaces
`ControllerCard`'s separate "Yes, update" step for the wizard path.
Not-offered controller (`preflight` -> `not-offered`) is only known after the click;
it shows as row 3 "Not offered with this release" in WARN with the existing
`notOfferedNote`, and the run continues main-firmware-only, as today.

### 5.2 Start without a session (E6, E7)

"Where is the board right now?" Two large choices, no default:

- **"In update mode"** - "Blank or new board, or you held BOOTSEL (Pimoroni) / the
  knob (Pico Link board) while plugging in." -> `pkg.start({connected:false})`.
  Chrome list: pick **RP2350 Boot**.
- **"Running Pico Link"** - "It shows its normal screen, but this page is not
  connected to it." -> E7. Chrome list: pick **Pico Link**.

Then the same stepper. If the installed image cannot be identified:
`rp.needConfirm` screen, unchanged content (board select, `wrongBoardWarning`,
`Install anyway`, `Restart board without updating`), shown inside row 2.

### 5.3 Finish (E4)

Title "Finish the Bluetooth update". Body: "The board started in its Bluetooth
updater because an update was interrupted. Bluetooth is off until it is finished.
What was already written is not written again." Primary `Finish update` ->
`esp.update()`. Tertiary text, not a button: "To use the board without Bluetooth for
now, unplug it and hold B while plugging it back in." Stepper shows rows 3 and 4
only.

### 5.4 Unfinished (E5)

Title "An update was not finished".
- stage firmware: "The main firmware step was interrupted. Continuing starts it again;
  that is safe to repeat."
- stage controller: "The main firmware is installed. The Bluetooth chip step did not
  finish."

Primary `Continue update` -> `pkg.resume(ctx)`; secondary `Discard` ->
`pkg.discardResume()`. If stage is controller and there is no session and no updater
board, the primary is `Connect` instead (so `resume` is never clicked in the one
case where it silently resets). If `resume` returns to `idle` (stale record: other
release, or main firmware is not the release), land on Plan with the note "That
update was for a different release. Start again from here."

### 5.5 Result

| Outcome (`pkg.done`) | Title | Lines |
|---|---|---|
| both fine | "Pico Link is up to date · v0.10.0" | "Main firmware: updated from v0.9.2." or "already v0.10.0, not rewritten." / "Bluetooth chip: updated." or "already up to date, nothing written." |
| `not-offered` | "Main firmware updated to v0.10.0" (WARN marker) | "Bluetooth chip: not updated. This release does not offer its image yet. If Bluetooth does not come back, open Settings > Advanced > Bluetooth chip." |
| `no-updater` | "Up to date · v0.10.0" | "Main firmware: updated." (no chip line) |
| E4 finished | "Bluetooth is back" | "Bluetooth chip: update finished." |

Always: "Pairings, presets and settings were kept." Primary `Done` -> `pkg.reset()`
(and `esp.reset()` for E4), close to Home. The Result waits for the session (row 4)
before it shows; until then it is G3/G6.

### 5.6 Failure, retry, resume

One failure block in the failed row: what happened (the controller's own message,
verbatim), **what state the board is in**, and one primary action.

| Source | Board state line | Primary | Secondary |
|---|---|---|---|
| `pkg.failed` stage prepare | "The board was not changed." | `Try again` -> `reset(); start(ctx)` | `Close` |
| `pkg.failed` stage firmware (download) | "The board was not changed." | `Try again` | `Close` |
| `rp.failed`, `held` set, reason != board | "The board is in update mode and can always be finished. Nothing is lost." (+ `sector0Written` sentence) | `Resume` -> `rp.resume()` | `Restart board without updating` -> `rp.restartWithoutUpdating()` |
| `rp.failed`, reason board | "This image is for a different board. Nothing was written." | `Restart board without updating` | `Close` -> `rp.reset()` |
| `pkg.failed` stage controller, `halfWritten` | "Main firmware is updated. The Bluetooth chip may be half-written, so Bluetooth is off until this finishes. Keep the board plugged in." | `Try again` -> `pkg.resume(ctx)` | none while half-written; "hold B at power-up" text |
| `pkg.failed` stage controller, not half-written | "Main firmware is updated. The Bluetooth chip was not changed." | `Try again` -> `pkg.resume(ctx)` | `Close` |
| `esp.failed` in E4 | controller's message | `Finish update` again | - |
| Board unplugged mid-write, then replugged | becomes E4 (chip) or `rp.failed.inBootsel`/G1 (main) | as above | |

`Close` on a failure never hides an unfinished chip: with `halfWritten` the wizard
stays, and the banner (E3) or recovery (E4) brings it back anyway.

## 6. What stays in Settings

One **Software** card replaces `PackageCard`, `UpdateCard` and `ControllerCard`:

```
Software
Main firmware   v0.10.0            latest
Bluetooth chip  checked 9 Dec, up to date      (or: "not checked yet")
[ Check for updates ]                          (or: [ Update to v0.11.0... ])
> Advanced
```

- "Bluetooth chip" shows the last wizard outcome for this board from this browser
  (localStorage, display only, never used for a decision); otherwise "not checked
  yet". On Pimoroni the row is absent.
- **Advanced** (closed `<details>`), disabled while the wizard is non-idle:
  - "Install from a file (.uf2)": today's `UpdateCard` reduced to the file path.
  - "Bluetooth chip": today's `ControllerCard` as it is (read-only Check, and Update
    with its confirm), for the not-offered / baud-mismatch expert case.
  - Licence links (firmware licences, esptool-js).
- `ControllerDownBanner`: same placement, button becomes `Repair Bluetooth` and
  opens the wizard (E3) instead of switching tab.
- Connect screens: the `Install firmware` link becomes `Install or update firmware`
  and opens the wizard (E6/E7). `InstallScreen` and the no-session card stack in
  `HomeApp.tsx:402-413` are removed.

## 7. Mapping onto the existing controllers (for the bead split)

The wizard is a **pure selector** `wizardView(pkg, rp, esp, ctx, intent, elapsed)`
-> `{ screen, boardLine, rows[], phase, progress, actions[] }` plus dumb components.
All safety stays where it is: approved-hash gate and baud pair in
`EspController.preflight/update`, board match in `UpdateController.pick/applyPicked`,
`FlashGuard`, the RP-side allow-list and PRECHECK, the localStorage package record,
the on-board in-progress record. The selector only reads states and names which
existing method each button calls.

| Wizard element | Reads | Calls |
|---|---|---|
| Plan buttons | `rp.latest`, `ctx` | `pkg.start(ctx)` |
| Row 1 | `pkg.preparing`, `rp.downloading` | - |
| Row 2 detail | `rp.state` while `pkg.firmware` | `rp.continueInBootsel`, `rp.confirmAndInstall`, `rp.resume`, `rp.restartWithoutUpdating`, `rp.reset` |
| Row 3 detail | `esp.state` while `pkg.controller` or E4 | `esp.continueInUpdater`, `esp.update` (E4), `pkg.resume(ctx)` (retry) |
| Row 4 | session phase, `pkg.switching`, `*.rebooting` | `onConnect` |
| Unfinished | `pkg.resume` state | `pkg.resume(ctx)`, `pkg.discardResume()` |
| Result | `pkg.done`, `esp.updated` (E4) | `pkg.reset()`, `esp.reset()` |
| Overlay suppression | unchanged `expects*Disconnect` | - |

**Deltas outside the view (small, no safety logic):**

1. `PackageController.start` gains a way to begin from a running board without a
   session (E7): route to the existing `rp.startFromRunning(true)` instead of
   `rp.start(true)`. Preflight, record and step order are unchanged.
2. The separate `installer` `UpdateController` instance in `HomeApp` is retired; the
   wizard uses the one `updateController` for every entry.
3. E4/E5 precedence: on `esp.updated` reached from `recovery`, call
   `pkg.discardResume()`.
4. Wizard copy in one `wizardCopy.ts`; `packageCopy.ts` folds into it;
   `updateCopy.ts`/`controllerCopy.ts` keep only what Advanced uses.

**Suggested beads (order):**

| # | Bead | Owner | Depends |
|---|---|---|---|
| W0 | Fern: view-model + HomeApp ownership design (who holds "wizard open", tab lock, auto-open), confirm deltas 1-3 | Fern | - |
| W1 | `wizardView` selector + table-driven tests over every state in sec 3-5 | Ruby | W0 |
| W2 | Wizard components (board line, stepper, active-row detail, result, failure), driven by `?pkg=`/`?esp=` fakes | Ruby | W1 |
| W3 | HomeApp wiring: open/auto-open/precedence, tab lock, `beforeunload`, remove no-session card stack and `InstallScreen`; delta 2, 3 | Ruby | W2 |
| W4 | Delta 1 (`start` from a running board without a session) + tests | Ruby | W1 |
| W5 | Settings Software card + Advanced disclosure; banner and connect-screen retarget; delete `PackageCard` | Ruby | W3 |
| W6 | Field tokens (sec 9), applied to the wizard only | Ruby | W2 |
| W7 | Tess: headless screenshots of every screen and gap from the fakes; then one hardware pass on the custom board (E2, E3, cable pull mid-chip-write -> E4, reload -> E5) and one on Pimoroni | Tess | W5, W6 |

## 8. Mocks (ASCII; 720 px column, Field styling per sec 9)

**A. Plan, update variant (E2)**

```
 < Close                                         Board: connected · v0.9.2 · Pico Link board
 ------------------------------------------------------------------------------------------
   Update to v0.10.0

   Installed: v0.9.2. This updates the main firmware, then the Bluetooth
   chip. About two minutes. Audio and Bluetooth are off meanwhile.

   o  Check the release
   o  Main firmware                v0.9.2 -> v0.10.0
   o  Bluetooth chip               checked, written only if it differs
   o  Back online

   [  Update now  ]

   Keep the board plugged in and this page open.
   Pairings, presets and settings are kept.
```

**B. Mid-run, in a gap (G3: main firmware done, board away)**

```
                                                 Board: restarting (expected)
 ------------------------------------------------------------------------------------------
   Updating to v0.10.0

   v  Check the release            v0.10.0 checked
   v  Main firmware                Updated to v0.10.0
   >  Bluetooth chip
      +------------------------------------------------------------------------+
      | Main firmware installed. The board is restarting, then the Bluetooth   |
      | chip is next. About 5 seconds.                                         |
      | [~~~~~~~~~~~~~~~~      indeterminate      ~~~~~~~~~~~~~~~~~~~~~~~~~~~~~] |
      +------------------------------------------------------------------------+
   o  Back online

   Keep the board plugged in and this page open.
```
after 15 s the panel text becomes "Still waiting for the board. If Chrome does not
reconnect by itself, press Connect and pick Pico Link." with `[ Connect ]`.

**C. Mid-run, writing the chip (G5)**

```
                                                 Board: in Bluetooth updater
 ------------------------------------------------------------------------------------------
   v  Check the release            v0.10.0 checked
   v  Main firmware                Updated to v0.10.0
   >  Bluetooth chip
      +------------------------------------------------------------------------+
      | Writing                                                           62%  |
      | [##############################################....................... ] |
      | Do not unplug. The board's screen shows the same progress.             |
      +------------------------------------------------------------------------+
   o  Back online
```

**D. Finish (E4, no session, board came up in the updater)**

```
                                                 Board: in Bluetooth updater
 ------------------------------------------------------------------------------------------
   Finish the Bluetooth update

   The board started in its Bluetooth updater because an update was
   interrupted. Bluetooth is off until it is finished. What was already
   written is not written again.

   >  Bluetooth chip               unfinished
   o  Back online

   [  Finish update  ]

   To use the board without Bluetooth for now, unplug it and hold B while
   plugging it back in.
```

**E. Result**

```
 < Close                                         Board: connected · v0.10.0 · Pico Link board
 ------------------------------------------------------------------------------------------
   Pico Link is up to date · v0.10.0

   v  Main firmware                updated from v0.9.2
   v  Bluetooth chip               already up to date, nothing written
   v  Back online                  connected

   Pairings, presets and settings were kept.

   [  Done  ]
```

## 9. Visual language: should the web adopt Field?

**Yes, as "Field for web": the same tokens and typography, not the same pixels.
Start with the wizard, then the shell, then tab by tab.**

Why: the device and the page sit side by side during exactly this flow (the board
shows "Updating Bluetooth" while the page shows the stepper). Today they look like
two products (Iris violet-graphite cards with 1 px borders and system-ui here; ink
on a field with Geist there). The wizard is new UI, so it costs nothing extra to
build it in the new language, and it is self-contained enough to judge before the
rest follows.

**What does not carry over: the cover.** The web receives no artwork (telemetry has
no art; the helper feeds the device only). So the web ground is the **house field**,
always. Do not fake a cover. If art ever reaches the web (needs a protocol op; Ada),
the ground becomes a CSS-blurred cover capped to the same luminance and the accent
is computed with the same algorithm as `field-impl` sec 3.3. That is a later bead
and nothing below depends on it.

**Tokens (dark; `device` and `dark` themes):**

| Token | Value | Use |
|---|---|---|
| Ground | house field: four-corner gradient TL `#191630`, TR `#0b1629`, BL `#231323`, BR `#34231a` (the device's corners scaled to L 0.02 max), `background-attachment: fixed`, over `#0a0a12` | page background; replaces flat `--background` |
| Ink | `#F4F1EA` at 100 / 82 / 60 / 40% | primary / strong / secondary / tertiary (40% only for non-essential text) |
| Lift: panel | ink 6.5% fill, ink 9% hairline, no drop shadow | replaces `border-border bg-card` cards |
| Lift: selected / active | ink 11% | active step row, selected list row |
| Lift: dialog | ink 8% over a `--scrim` | confirm dialogs |
| Lift: alert | ERR 7% fill | failure block |
| Accent | `#AC9FFF` (house) | primary button fill (text `#0B0A14`, 8.6:1), progress bar, focus ring, active-step marker, links |
| State | WARN `#FFBA40`, ERR `#FF6054`, OK `#6EDE96` | state only, never decoration; always paired with a word or glyph |
| Radii | 12 panels, 8 controls, full for pills | |

Accent on the bare field is 6.5:1; ink contrast figures are the device's measured
table (`field-impl` 3.2): 60% ink is 5.7:1 on the house field and about 4.4:1 on a
panel lift, so body text on panels uses 82%.

**Type:** Geist and Geist Mono (OFL 1.1), self-hosted woff2, no CDN.
Scale: 28/600 page title, 20/600 section, 15/600 row title, 14/500 body, 13/500
secondary, 11/600 caps +0.08em label, Geist Mono 12-13 for versions, percentages and
addresses. Sentence case everywhere.

**Shape and motion:** no boxed cards with borders; structure comes from lifts and
spacing. One column, 720 px max for task flows. The device uses cuts only; the web
may use 150 ms opacity/transform on step changes and a width transition on the bar,
off under `prefers-reduced-motion`. An indeterminate bar is used only while the page
is actually polling for the board.

**Light theme:** Field is dark-native. Keep `light` working with a flat ground and
the same roles (ink `#15141c`, lifts at ink 5% / 9%, accent `#4a39c2`); do not design
a light field now.

**Rollout (each a bead, each shippable):**

1. W6: Field tokens as new CSS variables beside the Iris ones in `index.css`,
   applied through a `.field` scope on the wizard root. Geist added. Nothing else
   changes.
2. Andreas judges it on the live wizard.
3. Shell: ground on `<body>`, TopBar, connect screens.
4. Home (meter and now-playing card), then Settings, then Effects (EQ canvas colours
   last; it has its own measured palette).
5. Remove the Iris tokens once nothing reads them.

Field on the device is still status Proposed/in build (`pico-link-isko`). The web
tokens live in one file so they follow if the device direction moves.

## 10. Open items

- G1/G2: is the board's screen dark or frozen in BOOTSEL? One hardware look, then
  fix the sentence.
- G3/G6 15 s fallback is a guess; measure the real return time on both boards in W7.
- "Bluetooth chip: checked <date>" in Settings is browser-local; fine for one user,
  wrong after the board moves to another machine. Acceptable; it says "not checked
  yet" there.
- Delta 1 needs Fern's call on the API shape (`start(ctx, from)` vs a second method).
