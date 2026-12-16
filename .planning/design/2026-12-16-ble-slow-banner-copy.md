# BLE slow-link banner and connect copy (br0j.T4)

Uma, bead `pico-link-br0j.3`, 2026-12-16. Parent design:
`2026-12-16-ble-adaptive-conn-params.md` (D1, revised by Andreas: a banner at the
top of the page, not a hint line). Draft strings, written to `ux-copy`; they still
need the `copy-editor` pass before code review.

## 1. Wire facts checked (origin main 00c4970a)

- Firmware sets the bit: `firmware/src/ble_control_logic.h:295`
  `#define PL_BLE_HELLO_SLOWED (1u << 3)`, set in `hello_state()` at
  `firmware/src/ble_control.c:393-395` when `con == s_con &&
  pl_ble_params_slowed(&s_params)`.
- `pl_ble_params_slowed()` (`ble_control_logic.h:505-507`) is
  `state != IDLE && target == PL_BLE_TGT_STREAM`. Target is NONE until the first
  authorised tick, so **the pre-pairing `hello` never carries bit3**.
- Firmware hysteresis already exists on the exit side: `pl_ble_params_want()`
  (`ble_control_logic.h:569-585`) enters STREAM at once when streaming starts and
  holds it for `PL_BLE_FAST_HOLD_US` = 3 s of not-streaming before going fast.
- Page decoder ignores it today: `web/src/transport/bleFrame.ts:37-40` defines
  `HELLO_STATE_BONDED 0x01`, `WINDOW_OPEN 0x02`, `SLOTS_FULL 0x04`; `decodeHello()`
  (`bleFrame.ts:58-70`) reads state byte 3 and decodes only those three. Bit3 is
  read there: add `HELLO_STATE_SLOWED = 0x08` and `slowed: (state & 0x08) !== 0`
  on `Hello`.
- Refresh cadence: `web/src/transport/ble.ts:17` `HELLO_REFRESH_MS = 5_000`;
  `exchange()` (`ble.ts:301-307`) re-reads `hello` before a request once it is
  older than that. Status polls run about once a second (`MIN_POLL_MS` 1000,
  `ble.ts:23`), so the page sees a fresh `hello` about every 5 s while connected.
  A failed refresh keeps the last value.
- The UI can read it via `BleTransport` getter at `ble.ts:117-119` (the latest
  `hello`), but nothing notifies the UI when it changes. Ruby needs a small
  subscribe (or read it on each status poll) to drive the banner.
- Connect sequence (`ble.ts:130-150`): `gatt.connect`, service and characteristic
  lookups, unauthenticated `readHello`, `subscribeWithRetry` (one retry after
  `PAIRING_RETRY_DELAY_MS` 800 ms, then `BleSecurityError`), then a second
  `readHello`. None of these steps has a page-side deadline.
- USB never has a `hello`; the session kind is `session?.transport.kind === "ble"`
  (`web/src/app/CompanionApp.tsx:360`, `viaBle`).

## 2. Banner string

> **The page is slower while music plays.**

- 38 characters. At 390 px the alert text column is about 326 px
  (390 - 2 x 16 page padding - 2 x 16 alert padding, less the badge); 14 px Field
  text fits about 45 characters, so it stays on one line.
- It says why ("while music plays") in the reader's words. The mechanism (the
  dongle stretches the Bluetooth link to keep the sound from skipping) belongs in
  the commit, per rule 1.
- "Slower" is backed by a named symptom the user sees (the page itself), so rule
  10 holds.
- No second sentence. D1's draft had "USB is faster.", which I dropped: a desktop
  BLE session means the dongle is plugged into another host (a PS5, a TV), and on
  a phone there is no USB at all. The advice is useless in both cases.

**Dismiss: no. Learn more: no.** The banner hides by itself when the music stops,
so a dismiss control only saves seconds. It is one line, and a 44 px close target
would push it to two lines at 390 px. A "learn more" link has nothing to say the
line doesn't. If Andreas finds it nagging during a long listen, add a
session-only dismiss later (never persisted: the bead rules out a permanent hide).

## 3. When it shows and hides

| Condition | Banner |
|---|---|
| Session is USB, or no session, or the Gate screen | Never |
| BLE session, a `hello` read with bit3 set | Show at once |
| BLE session, bit3 clear | Hide after **two consecutive** `hello` reads with bit3 clear (about 10 s) |
| BLE link drops or the session ends | Hide at once |

Enter is immediate because the slowness is immediate (firmware enters P2 as soon
as streaming starts). Exit needs two clear reads on top of the firmware's 3 s
hold, so a gap between tracks or a quick pause does not flash it off and on. The
"or audio is streaming" clause in the bead is covered by bit3 itself: the bit is
the signal that the link is actually slow, and audio telemetry over BLE is
already throttled to the same poll, so a second source adds nothing but a way to
disagree.

Not during connect: the pre-pairing `hello` cannot carry bit3 (section 1), so
the connect spinner copy has to cover this case on its own (section 5).

## 4. Visual treatment (reuse, no new component)

Reuse the controller-down banner's pattern: `ControllerDownBanner.tsx` +
`shell.css:2-16`.

- Box: `field field-alert field-alert--warn` (amber tint + amber edge,
  `index.css:310-317, 520-523`).
- Text: one `<p className="field-alert-message">`, 14 px ink-1. Its badge is red
  by default (`index.css:157-159`); add one scoped override in `shell.css` next to
  `.field-home-down-title::before`, e.g. `.pl-ble-slow .field-alert-message::before
  { background: var(--field-warn); }`, so the badge is amber with its "!" mark.
  This is a notice, not an error. No title line and no button.
- `role="status"` (polite), not `role="alert"`: it is expected and recurring, and
  an assertive announcement every time a song starts would be noise.
- Placement: the first child inside `<main className="pl-main">`
  (`Shell.tsx:107`), above the page content, on every page while a BLE session is
  up. On compact (phone) it sits directly under the sticky top bar and scrolls
  with the page; it is not sticky. `mb-4` below it; full content width, not
  capped at 920 px like the controller banner, so it lines up with the page.
- Forced colours: inherits the existing `.field-alert` forced-colors border.
- If the controller-down banner is also showing (Home, Effects), the slow banner
  goes first: it describes the page itself.

```
390 px, compact
+--------------------------------------+
| Pico Link              [ Headphones ]|  sticky top bar
+--------------------------------------+
| |(!) The page is slower while music  |  <- amber edge, amber "!" badge
| |    plays.                          |     (one line at 14 px; wraps here
+--------------------------------------+      only in this ASCII sketch)
| Home                                 |
| ...                                  |
```

## 5. Connect and failure strings

All in `web/src/app/Gate.tsx`.

| Where | Current | Change? |
|---|---|---|
| `Gate.tsx:17` choosing | "Pick Pico Link in your browser's list." | No change. Promises nothing about time. |
| `Gate.tsx:19` BLE connecting | "Connecting. This can take a few seconds. Accept the pairing request if one appears." | **Yes**, see below. |
| `Gate.tsx:19` USB connecting | "Connecting to the dongle." | No change. USB is not affected. |
| `Gate.tsx:18` reconnecting (USB and BLE) | "Reconnecting to the dongle." | No change. No time promise, and it already reads true for both. |
| `Gate.tsx:48` security failure | "Pairing with the dongle did not finish. Try again and accept the pairing request on your phone." | No slow-link variant. One open fact question, below. |

**BLE connecting, replacement (one string, not a variant):**

> Connecting. Accept the pairing request if one appears. This takes longer while music plays.

- "A few seconds" is false while music plays: the parent design measures 10-20 s
  to a ready page over P2, and Andreas saw 20 s on a retry.
- It can't be a conditional variant: the page only learns bit3 after pairing, so
  at the connecting step it does not know whether music is playing. One string
  that is true in both cases.
- The action moves before the timing fact (rule 1). Three facts, three sentences.
  Longer than the original by 8 characters because it replaces a wrong fact.

**Security failure:** pairing itself is not slowed (firmware never asks for new
link parameters while pairing runs, parent design section 4), so music playing
is not the cause and the string should not blame it. Open fact question for the
copy-editor: Web Bluetooth also works on a desktop Chromium; "on your phone" is
wrong there. Does the page know it is on a phone at this point
(`usbSupported === false`)? If not, "accept the pairing request when it appears"
is the safe wording.

## 6. Timeouts (for Ruby, behaviour not copy)

Andreas's report ("did not finish" after minutes, a retry worked in 20 s) is a
missing deadline, not a string problem. `open()` (`ble.ts:130-150`) has no
page-side bound, so a stuck OS step leaves the spinner up until the browser gives
up. Proposal, to confirm with Ada against T2 numbers: one overall connect deadline
of about 60 s (time to read and accept the OS prompt, plus a slow first `hello`),
mapped to the existing `security` issue when it expires during
`subscribeWithRetry`, and to `failed` before that. Leave `REQUEST_TIMEOUT_MS`
(15 s) alone: a P2 round trip is 0.24-0.375 s.

Out of scope here, flagged: D2 drops the phone link when the phone refuses the
slow interval while audio plays. The page then shows the generic "Could not reach
the dongle over Bluetooth. Is it powered and in range?", which is misleading in
that case. That needs its own reason on the wire and its own string.

## 7. Handoff

- **Ruby:** `HELLO_STATE_SLOWED` + `slowed` in `bleFrame.ts`; a change signal from
  `BleTransport` to the app; a `BleSlowBanner` in `web/src/app/` following
  `ControllerDownBanner`; the two-clear-reads hysteresis as a pure, tested
  function; the Gate.tsx:19 string swap; the connect deadline if Ada agrees.
  Strings go through `ux-copy` and the `copy-editor`, not pasted from here.
- **Fern:** nothing new; the banner is an existing component pattern.
- **Tess:** fake transport with bit3 toggling (show at once, hide only after two
  clear reads, never on USB); a 390 px screenshot showing the banner on one line.
