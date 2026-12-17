# Phone pairing UX: confirm modal, Phone control row, Pico 2 W light, web prompts

Uma, bead `pico-link-l838.22.2` (U0), 2026-12-17. Base `dc3845d3`. Implements the UX
half of `2026-12-17-phone-initiated-pairing.md` (Ada), sections 3, 5, 5.1 and 10.
Consumers: S1 (LED pattern), S3 (modal + Settings row), S4 (web).

**Every string here is a draft.** Implementers run them through the `ux-copy` skill and
the orchestrator runs a `copy-editor` pass before code-review. Device widths below were
measured with the shipped atlases (`core/assets/fonts/*.a4f`, advance sum + tracking,
the same arithmetic as `Face::width`/`Face::wrap`), calibrated against the shipped
"Forget WH-1000XM5?" card (2 headline lines, body 151/130 px, matches the screenshot).
A rewrite that changes a string must re-measure it.

## TL;DR

- **Modal** = a `ConfirmView` variant: headline "Allow a new phone?", 2-line body,
  a 1 Hz countdown on body line 3, buttons Ignore (B) / Allow (A), Allow drawn in the
  cream ink (not red: nothing is lost). **Allow arms after 1 s, not 300 ms**, because
  this card arrives unbidden mid-navigation. B = Ignore (declines at once).
- After **Allow**: a 1.5 s "Phone allowed" message, then the previous screen. After
  **Ignore, timeout, phone cancel**: the modal just closes. Nothing is left behind.
- **Settings row** "Phone control" On/Off directly under "Hide USB audio", above
  "Debug". Toggles in place, **no confirm either way** (reversible on the spot); Y opens
  a 3-block info page.
- **Pico 2 W light**: PhoneAsking = a continuous 8 Hz even blink (62.5 ms on, 62.5 ms off) for the whole
  hold (bead l838.22.12, replaces the two-flash pattern). Outranks every other base pattern. Accept cue:
  **Ack Hold** (300 ms), not Ack Single. Timeout: Reject (3 x 80 ms, unchanged).
- **Web**: a new connect step "confirming" with a headless and a screen variant, one
  decline message (the page cannot tell Ignore from timeout from cancel), a cooldown
  message, a Phones card toggle, a light-legend row, and corrected "not in the list"
  copy (screen boards can turn it back on from Settings, not only USB).

## 1. Screen boards: the confirm modal

### 1.1 Flow

```
any screen (Home, screensaver, menu, wizard, another confirm)
  --(pending gen N appears in the phones snapshot)--> wake panel, push PhoneAsk(N)
PhoneAsk, t < 1.0 s : A / press do nothing (Allow drawn dim), B = Ignore
PhoneAsk, t >= 1.0 s: A / joystick press --> PhoneConfirm{N, accept}  --> "Phone allowed" 1.5 s --> previous screen
                      B (back)           --> PhoneConfirm{N, decline} --> previous screen
                      up/down/left/right, X, Y --> nothing
pending N clears without our answer (15 s timeout, phone cancelled, Phone control
turned off, forget-all) --> pop PhoneAsk(N) silently --> previous screen
pending N+1 while PhoneAsk(N) is up --> replace in place, restart the 1 s arm and the countdown
```

Rules for Fern/Ruby:
- The modal is owned by the pending generation. Close it when the snapshot no longer
  shows `confirm_gen == N`, whatever screen the stack has grown since (nothing can be
  pushed above it except the volume toast overlay, which is not a screen).
- **Wake**: the push wakes the panel to full brightness and resets the idle/dim timer.
  The screensaver must not start while it is up (it only starts on Home today; keep it
  that way). Because the modal itself does the waking, no press is swallowed as a wake.
- **Arm dwell 1 s** (ConfirmView's is 300 ms). Reason: a normal confirm is opened by the
  user's own press, so 300 ms only has to stop a double press. This card appears while
  the user may be mid-gesture with the joystick, and a centre press meant for a list row
  would accept a stranger's phone. 1 s of a 15 s window costs nothing. The dwell is
  measured from the first draw, like `ARM_DWELL`.
- **Joystick press = A**, as on every other confirm. Keeping the house rule beats a
  special case; the longer dwell is the guard.
- **B declines immediately** (`PhoneConfirm{accept:false}`, counts as a failure for the
  cooldown) and pops. ConfirmView's B only pops; this one must also push the command.
  Ignore is available from t = 0 (declining needs no guard).
- Over the pairing wizard or another confirm: when PhoneAsk pops, the screen underneath
  should restart its own arm dwell on reveal, so the press that answered the phone cannot
  carry into "Forget"/"Switch to". If the navigator cannot express "revealed", treat it
  like `on_wake`.
- A scan in progress cannot meet this modal (advertising is off during inquiry), so no
  interaction rule with the scan's "any press cancels" is needed on screen boards.

### 1.2 Layout (240x240, content 206 x 216, card text measure 158 px)

Same card geometry as `ConfirmView` (CARD_X 18, CARD_TOP 28, height 140, buttons at
124, 65 px wide each). Headline fits one line, so the one-line rhythm applies:
headline baseline 62, body baselines 84 / 100, countdown baseline 116.

```
+--------------------------------------+------+
| Phone control                        |  A   |
|                                      | allow|
|  +--------------------------------+  |  B   |
|  |       Allow a new phone?        | |ignore|
|  |  A phone is pairing. Allow lets |  |  .   |
|  |   it control Pico Link.         |  |      |
|  |       Ignores it in 12 s        |  |  .   |
|  |   [ Ignore ]   [ Allow  ]       |  |      |
|  +--------------------------------+  |      |
+--------------------------------------+------+
```

- **Status line**: `with_status_title("Phone control")` (matches the Settings row, so
  the user can find the switch that stops these).
- **Headline**: Heading face, PRIMARY.
- **Body**: Small face, SECONDARY, max 2 lines (the 3rd line belongs to the countdown;
  wrap the body to 2, not 3).
- **Countdown**: Small face, HINT ink, line 3. Seconds = ceil(remaining), from the time
  core first saw generation N plus 15 s (a sub-second skew against C's deadline is fine).
  Repaints once a second, one line of damage; fold the seconds value into the paint key,
  never a per-frame value. No bar: a draining bar is a per-frame redraw for no gain.
- **Ignore button** (left, B): Lift::Selected fill, MetaStrong ink VOLUME. Same as Keep.
- **Allow button** (right, A): fill `ink::INK` at 90%, label in the dark on-colour
  (ON_ERR's dark value works; rename or add an `ON_INK` if Fern prefers). Not ERR red:
  red on this device means "you lose something"; Allow loses nothing. Not OK green:
  green means "connected", and nothing is connected yet.
  **Before arm**: fill at TERTIARY (40%) alpha, label at HALF. One repaint at 1 s.
- **Rail**: A "allow", B "ignore", X/Y Inert dots. New `Verb::Allow` ("allow"); back
  verb "ignore". Both within the 6-char / 34 px rail budget (26 px, 31 px).

### 1.3 After the answer

| end | device shows | Pico 2 W (headless, for comparison) |
|---|---|---|
| Allow | MessageView "Phone allowed", subline "Finish pairing on the phone.", 1.5 s, then pop to the previous screen. Any button press also dismisses it (and does nothing else). | Ack Hold cue |
| Ignore (B) | pop at once, nothing else | n/a |
| 15 s timeout | pop, nothing else | Reject cue |
| phone cancelled / disconnected | pop, nothing else | Reject cue (it is a failure) |
| cooldown active | nothing ever shows | nothing |

Why nothing after a timeout or Ignore: the common cause of a timeout is that nobody was
looking, and a sticky "Phone not allowed" notice would then greet the owner later for an
event they never saw, or worse, for a stranger's attempt. The phone's page tells its own
user what happened (section 4).

If the pairing still fails after Allow (SMP error), the device shows nothing extra; the
page reports it. The "Phone allowed" message is about the user's choice, not about the
bond, so it is not a lie in that case.

### 1.4 Emulator / screenshots (S3)

Inject a pending generation in headless mode and capture, at 240x240:
`a_phone_ask_240.png` (armed, 12 s), `a_phone_ask_unarmed_240.png` (t = 0.2 s),
`a_phone_allowed_240.png`, and `a_settings_240.png` re-shot with the Phone control row.
Inspect at zoom: the headline is 155 of 158 px (3 px margin).

## 2. Screen boards: Settings > Phone control

- **Placement**: after "Hide USB audio", before "Debug":
  `... Show alerts, USB audio, Hide USB audio, Phone control, Debug`. These are the
  "what this dongle talks to" rows. Hidden when the phones snapshot is None (custom board
  until l838.6), exactly like the USB rows when not offered.
- **Value**: "On" / "Off", Tone::Primary, `Verb::Select`, toggles in place (the Show
  alerts pattern).
- **No confirm in either direction.** Turning Off drops a connected phone, but the user
  is standing at the screen that turns it back on, and bonds are kept. Hide USB audio
  confirms because its cost lands on the computer, out of sight; this one has no hidden
  cost. (Turning Off *from a phone* does confirm, section 4.4, because that phone then
  cannot undo it.)
- If a modal is pending when the user turns it Off here: impossible in practice (the
  modal is on top), and C clears the pending anyway (design 4.6).
- **Y = info page** `help::PHONE_CONTROL`, Body face at 182 px, 8 lines, 160 of the
  200 px budget:

| block | text (draft) | lines (px) |
|---|---|---|
| 1 | Lets a phone control Pico Link over Bluetooth with the web companion. | 3 (168/164/133) |
| 2 | To add a phone, start pairing on it. Choose Allow here when asked. | 3 (140/177/117) |
| 3 | Paired phones stay paired while it is off. | 2 (176/90) |

Block 3 describes the Off state, which `ux-copy` rule 8 normally forbids. It stays
because it answers the one question a user has before switching Off ("do I lose my
phones?"). Copy-editor may overrule.

## 3. Pico 2 W (headless): the light

Facts (board.h:121-130, status_led.c): `PL_BOARD_HAS_STATUS_LED 1`; the LED is the
CYW43's `CYW43_WL_GPIO_LED_PIN`, written over the radio bus, **on/off only, no PWM**, so
no fades or brightness levels. One colour (green). The one button is BOOTSEL
(`PL_BOARD_HAS_BOOTSEL_BUTTON 1`). No other output exists.

### 3.1 PhoneAsking base pattern

```
period 125 ms:  on 0-62.5 | off 62.5-125   (8 Hz, 50% duty, continuous while held)
```

```c
if (base == PL_LED_BASE_PHONE_ASKING) {
    return now_us % 125000u < 62500u;
}
```

Bead l838.22.12 (Andreas): the original two-flash pattern was easy to miss; a continuous
fast blink for the whole hold is clearly different from the other states.

| pattern | looks like | duty |
|---|---|---|
| Streaming | solid | 100% |
| Connected idle | on, 100 ms dip every 2 s | 95% |
| Voice | on, two 100 ms dips every 2 s | 90% |
| Disconnected | 1 Hz even blink | 50% |
| Pairing headphones | 4 Hz even blink | 50% |
| **Phone asking** | **8 Hz even blink, continuous** | **50%** |
| Reject cue | 3 x 80 ms, once | - |

Only the rate separates it from Pairing (twice as fast, reads as a buzz). On accept the
base drops to the normal pattern at once, so the Ack cue shows over that, not over the
blink (an inversion of a symmetric blink is only a phase shift).

- **Priority**: PhoneAsking outranks every base (Voice, Pairing, link states). It is
  short (<= 15 s) and the only one that wants an action.
- **Bus cost**: 16 writes/s for the hold (30 s), twice the Pairing strobe's 8/s.

### 3.2 Cues around it

- **Accept: Ack Hold** (one 300 ms inversion), not Ack Single as the design draft says.
  Ack Single is a 100 ms inversion; on a pattern made of 100 ms flashes it is
  indistinguishable from the pattern itself, so the press would look ignored until the
  base changes. 300 ms reads as "got it". S1 sets `Ack(Hold)` on the accepting edge.
- **Timeout / phone cancelled**: Reject (unchanged). The press that arrives after a
  timeout is outside a pending request and runs the bound action, with its own cue.
- **Cooldown**: no light change (design 4.3).

### 3.3 Light legend (web Dongle > Button and light)

Add a `"phone"` LedPattern and a legend row (`boardLed.ts`, `LightCard.tsx`); show it on
headless boards only (screen boards have no light):

- `lightPhone`: "Very fast blink: a phone is asking to pair. Press the button to give it access."

## 4. Web

The page learns the board kind from hello bit 6 (HEADLESS) before pairing, so every
confirm string has a **button** variant and a **screen** variant. Older firmware (no bit
4) keeps today's strings except the "press the button twice" ones, which are wrong on
every shipped image and go regardless.

### 4.1 Gate (before a link)

| id | where | draft |
|---|---|---|
| `connect-ble-lead` (phone browser) | Gate.tsx:122-124, replaces the "press its button twice" lead | Press Connect over Bluetooth and pick **Pico Link** in the list. The first time, your phone asks to pair. Tap Pair, then confirm on the dongle. |
| `notInList` (hint under the lead) | new | Not in the list? Phone control may be off. Turn it on in the dongle's Settings, or from a computer over USB. |

The lead cannot know the board yet, so it says "confirm on the dongle"; section 4.2 says
how, once the page knows. The design draft's "only a USB cable can turn it back on" is
wrong for screen boards (the Settings row does), hence the two routes. On a headless
board only the USB route exists; the sentence still holds.

### 4.2 Connect progress (`connectProgressNote`, new step `"confirming"`)

Shown from the first hello with `confirmOk && !bonded` until `startNotifications`
succeeds or the 30 s retry gives up. It replaces "Connecting. Accept the pairing
request..." for this case only.

| state | headless (bit 6 set) | screen board |
|---|---|---|
| waiting | Tap Pair on your phone, then press the button on the dongle within 15 seconds. | Tap Pair on your phone, then choose Allow on the dongle's screen within 15 seconds. |

No visible countdown on the page: the 15 s starts when the user taps Pair in the Android
dialog, which the page cannot see. The sentence carries the limit instead. Keep the
existing spinner.

### 4.3 Outcomes

| outcome | how the page knows | draft |
|---|---|---|
| accepted | startNotifications succeeds, hello bonded=1 | toast: Phone paired. (then the normal app; no extra screen) |
| declined, timed out, ignored or cancelled | startNotifications fails after a confirm wait (today's `security` path, when the firmware has bit 4) | headless: The dongle didn't give this phone access. Try again, and press its button within 15 seconds. / screen: The dongle didn't give this phone access. Try again, and choose Allow within 15 seconds. |
| cooldown | hello: not bonded, `confirmOk` clear, slots free -> `BleNeedsAllowError` reason `cooldown` | The dongle isn't taking new phones right now. Try again in a few minutes. |
| full | unchanged reason `full` | (existing string, unchanged) |
| Phone control Off | the dongle is not in the chooser at all | covered by `notInList` (4.1) |

One decline message for four causes is deliberate: the page cannot tell them apart, and
the next step is the same for all of them. Do not guess "you were too slow".

### 4.4 Dongle page: Phones card

A card in its own section, after "Button and light", before Audio (title from the
design: "Phones"). Shown over USB and over a bonded phone; hidden when GET_INFO has no
byte 101.

```
Phones
-------------------------------------------------
Phone control                              [on ]
Lets a phone control the dongle over Bluetooth with this page.
(when Off)  Phones can't find the dongle. Paired phones stay paired.
(pending)   A phone is asking to connect. Press the button on the dongle to give it access.
-------------------------------------------------
<phone as the library tail names it>       Forget
                                   Forget all phones
-------------------------------------------------
Allow the next phone                   [Allow]
For 60 seconds, the next phone that pairs gets access without a press on the dongle.
```

| id | draft | notes |
|---|---|---|
| `phonesTitle` | Phones | section and card title |
| `toggleLabel` | Phone control | same words as the device row |
| `toggleHelp` | Lets a phone control the dongle over Bluetooth with this page. | on-state only (rule 8) |
| `statusOff` | Phones can't find the dongle. Paired phones stay paired. | status line, only while Off |
| `pendingHeadless` | A phone is asking to connect. Press the button on the dongle to give it access. | GET_INFO byte 101 bit 1, USB only |
| `pendingScreen` | A phone is asking to connect. Choose Allow on the dongle's screen. | same |
| `forget` / `forgetAll` / `empty` | Forget / Forget all phones / No phones paired. | |
| `letInLabel` | Allow the next phone | replaces the design's "Let a phone in without the button", which is wrong on screen boards |
| `letInHelp` (headless) | For 60 seconds, the next phone that pairs gets access without a press on the dongle. | |
| `letInHelp` (screen) | For 60 seconds, the next phone that pairs gets access without choosing Allow. | |
| `letInOpen` | Pair the phone within 60 seconds. | status after op 28 succeeds |
| `letInOff` | Turn on Phone control first. | op 28 refused NotReady while Off; disable the button instead if the page already knows |

Turning **Off over USB**: no confirm (USB can turn it back on at once; same rule as the
device). Turning **Off from a phone** asks first (op 31 over BLE), `Dialog` like
UsbHideCard:

| id | headless | screen board |
|---|---|---|
| `offTitle` | Turn off phone control? | same |
| `offBody` | This phone disconnects. Only a computer over USB can turn it back on. | This phone disconnects. Turn it back on in the dongle's Settings or from a computer over USB. |
| `offGo` / `offCancel` | Turn off / Cancel | |
| `offDone` (gate note after the link drops) | Phone control is off. This phone has disconnected. | same |

The toggle is disabled-and-on, never hidden, when viewed from a phone that would need it
On (a phone can only switch it Off).

### 4.5 Strings to delete

Gate.tsx:44-46 `needsAllow/closed` "Press the button twice..." and :122-124 the lead,
with their NEEDS A CHECK comments. `needsAllow` reason `closed` survives only for old
firmware (no bit 4); give it the old-firmware copy: "This dongle's firmware is too old for
pairing from the phone. Update it over USB."

## 5. Every string with its budget

Device (measured, px):

| string | face | budget | measured | lines |
|---|---|---|---|---|
| Phone control (status title) | Meta | title bar | 88 | 1 |
| Allow a new phone? | Heading | 158 x 2 | 155 | 1 (3 px spare) |
| A phone is pairing. Allow lets it control Pico Link. | Small | 158 x **2** | 137 / 134 | 2 |
| Ignores it in 15 s (worst case "15") | Small | 158 x 1 | 91 | 1 |
| Ignore / Allow (card) | MetaStrong | 65 button | 41 / 36 | 1 |
| ignore / allow (rail) | Rail | 34 | 31 / 26 | 1 |
| Phone allowed | Heading | 182 | 115 | 1 |
| Finish pairing on the phone. | Small | 182 | 155 | 1 |
| Phone control (row) | Row | row label | 102 (Hide USB audio is 111) | 1 |
| On / Off (row value) | MetaStrong | value | 22 | 1 |
| Info page blocks 1-3 | Body | 182, 200 px tall | see section 2 | 8 lines = 160 px |

Rejected for width: "Phone wants to connect" (2 lines, a statement where every other
card asks a question), body "A phone is pairing. Allowed phones can control this dongle."
(3 lines, collides with the countdown).

"Ignores it in 15 s" is the weakest draft here (subject-less like the shipped "Hides
30 s after..."). Alternatives for the copy-editor, all 1 line: "Ignored in 15 s" (81 px,
passive), "15 s left" (shorter, says nothing about what happens at 0).

Web strings: sections 4.1-4.4. No pixel budget; keep each to one or two sentences.

## 6. Rationale in brief

- A question headline plus a verb button matches every confirm on the device; the user
  reads "Allow?" and the button says Allow.
- The phone's name is not shown because the dongle does not have it before pairing.
  Numeric comparison (design section 6 follow-up) would put 6 digits where line 3 is;
  the layout leaves that line free for it later (the countdown moves into the status
  title then).
- Silent close on timeout keeps a stranger's attempt from leaving residue on the owner's
  screen; the cooldown keeps repeated attempts from flashing it.
- On the headless board, the press is the only input and the light the only output, so
  the light must say "waiting for you" in a way no other state does, and the answer must
  look different from the question.

## 7. Handoff

- **Fern**: a `ConfirmView` variant (or options on it): custom keep word, non-danger
  accent fill, configurable arm dwell, dim-until-armed, a third "status" line with a 1 Hz
  paint key, and a B handler that runs a closure before popping. A way to push a screen
  from a snapshot change over any stack and pop it by identity (generation) later; the
  "re-arm the revealed confirm" rule in 1.1.
- **Ruby (S1)**: `PL_LED_BASE_PHONE_ASKING` per 3.1, top priority in `App::led_base()`;
  accept cue `Ack(Hold)`; host test of the pattern's four edges.
- **Ruby (S3)**: section 1 and 2; screenshots per 1.4; `Verb::Allow`; `help::PHONE_CONTROL`
  in the help registry and `help_tests.rs` budget.
- **Ruby (S4)**: section 4; `"phone"` LedPattern and legend row.
- **All**: strings go through `ux-copy` then copy-editor; re-measure any device string that
  changes.
