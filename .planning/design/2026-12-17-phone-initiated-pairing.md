# Phone-initiated pairing (button confirms) and a Phone control off switch

Ada, bead `pico-link-l838.22`, 2026-12-17. Base `d736e17c`. Supersedes section 5.2
("Opening the window") and section 5.4/6 ("Nobody bonded: no advertising") of
`2026-12-15-ble-control.md`. Everything else there (GATT, framing, router, Secure
Connections only, bonded-only attributes, connection parameters) stands.

## TL;DR

- **Always advertise (slow) while Phone control is On.** 1.28 s, the interval every
  v0.19.0 board with a bonded phone already uses. 100 ms only while the 60 s window is
  open. Off while an LE link is up or a GAP inquiry runs (unchanged).
- **A new phone pairs from the phone.** The page connects, the dongle sends a Security
  Request, Android shows its Pair dialog, and the dongle **holds the Just Works
  confirm** (`SM_EVENT_JUST_WORKS_REQUEST`) until a human confirms on the dongle:
  - headless Pico 2 W: **any press of the button** (the press-down edge), no binding;
  - screen boards: an **Allow / Ignore** modal (A or joystick press = Allow, B = Ignore).
- **15 s to decide**, then decline + disconnect. One pending request at a time (one LE
  link at a time already). Repeated failures earn a cooldown (section 4.3).
- **The 60 s window stays, as pre-approval**: op 28 (USB, or a bonded phone) opens it;
  inside it the next pairing is accepted with no press. **Button action 8 is deleted**
  (wire id 8 reserved, decodes as None).
- **Phone control On/Off** (default **On**): Off = no advertising, any LE link dropped,
  no pairing, nothing sent over LE. PL:S:14, backup key 11 (always written), host op 31
  (allowed over BLE: a phone may switch it off, never on), GET_INFO v11 byte 101,
  Settings row on screen boards, Phones card in the web.
- **Button defaults** (boards with no stored map): press = Voice mode, double = Play/pause,
  hold = Pair headphones (`[3, 1, 4]`).

## 1. What exists (read on main d736e17c)

- `ble_control.c`: advertising via `pl_ble_adv_decide(bonded, window, connected,
  inquiry)` (logic.h:343): OFF with no bond and no window. Security Request on connect
  only inside the window (`pl_ble_should_request_pairing`, logic.h:792). Just Works is
  confirmed inside the window, else declined + disconnected (ble_control.c:604-620).
  Watchdog: unauthorised link dropped after 10 s, 30 s while SMP runs (logic.h:729-732).
- Window: `pl_ble_control_request_allow()` from host op 28 (core host_op.rs:796) and
  button action 8 (hw_button.rs:347-360). The web on main **does not use op 28** (the
  5i7w Dongle card is unmerged and abandoned).
- **Action 8 never reached a user by default**: main.c:1100-1115 pushes `[1,8,4]` only
  when `PL_BLE_CONTROL && !PL_BOARD_HAS_VOICE`, and `PL_CYW43_VOICE` defaults ON
  (CMakeLists.txt:766), so the branch is dead in release builds, v0.19.0 included. The
  web picker (ButtonCard.tsx:7) never listed it. Removing it is free.
- The Pico 2 W LED: `PL_BOARD_HAS_STATUS_LED 1` (board.h:128), patterns in
  `status_led_logic.h`, base chosen by core's `App::led_base()` (hw_button.rs:280).
  The Pimoroni has no status LED; it has the panel.
- Gate.tsx:46 and :124 tell the user to "press the button twice": wrong today, and
  replaced by this design.

## 2. The flow

```
phone page                 Android                    dongle (BTstack ctx)            core / user
requestDevice + connect ------------------------------> LE link up; Security Request
read hello (bits 4,6) <-------------------------------- confirm_ok=1, headless=1
show "tap Pair, then press the button"
startNotifications (fails while prompt up, retried)
                           Pair dialog -> Pair -----> SMP ... JUST_WORKS_REQUEST
                                                       pending gen=N, 15 s clock,
                                                       publish snapshot ---------------> LED PhoneAsking / modal
                                                                                         press (edge) or Allow
                                                       <-- PhoneConfirm{gen N, accept} -- Command
                                                       sm_just_works_confirm
                                                       SMP completes, bond stored
startNotifications OK, hello bonded=1                  pending cleared, cooldown reset    Ack cue
```

Timeout: at 15 s with no confirm, `sm_bonding_decline` + `gap_disconnect`, Reject cue
on the LED, modal closes, the page shows the retry message (its startNotifications
fails as it does today on a decline).

### 2.1 Why hold the SMP, not "bond first, approve after"

SMP allows 30 s between PDUs; holding the Just Works confirm for 15 s is inside it, and
nothing is written to flash until a human says yes. The alternative (confirm at once,
treat the bond as unapproved, delete it on timeout) completes SMP fast but lets any
stranger cause TLV flash writes and erases (wear, plus the flash-write audio stall) and
transiently fill slots. **Hold the SMP.** Keep the alternative as the fallback only if
the hardware proof shows Android abandons a held confirm before 15 s (proof item P2).

**Correction (bead l838.22.11, hardware 2026-12-17).** The paragraph above is wrong for an
LE Secure Connections responder: BTstack does NOT hold Just Works until
`sm_just_works_confirm()`. `SM_EVENT_JUST_WORKS_REQUEST` is informational, SMP completes
by itself and the bond is stored (TLV flash write) before anyone presses the button;
`sm_bonding_decline()` after completion is a no-op. The hold is therefore application
gating plus bond removal, not an SM hold:
- **Gate (A).** From the moment a confirm begins until its accept, the link is
  unauthorised (`pl_ble_link_authorised(..., unapproved)`): rpc_in/CCC writes are refused
  with the unbonded-link error, notifications are cancelled, hello shows no BONDED bit.
  The accept clears the gate before any ATT request can be served. Window (op 28),
  dev-open and already-bonded reconnects never set it. The 15 s hold, cooldown and
  generation logic are unchanged.
- **Cleanup (B).** Every end that is not an accept (timeout, ignore, supersede, disconnect
  during the hold, Off, SMP failure) removes the bond just created
  (`le_device_db_remove(idx)`, slot taken before the disconnect), so no slot is consumed
  and nothing is authorised later without approval. A `PAIRING_COMPLETE` success with no
  accepted confirm and no open window also removes the bond and disconnects. Cost: one TLV
  delete (flash page write) per declined attempt, bounded by the cooldown; the audio stall
  the alternative above feared is accepted for strangers because the cooldown caps it.
- **Known identity.** A phone that lost its key re-pairs against a bond the dongle still
  holds (BTstack resolves its IRK to a slot). It is held and gated like a new phone, is
  not counted twice against `PL_BLE_PHONE_MAX` (`known_identity` in `pl_ble_pair_decide`),
  and when not accepted its old bond is removed too (the phone has lost the key anyway).
- Numeric Comparison (a real SM hold) was not adopted: headless boards cannot show a code.
- Debug remote: `BLEBONDS` lists slot + 2-byte IRK prefix; `BLEFORGET <idx|all>` removes.

### 2.2 Second request, phone cancels

- One LE link at a time (`pl_ble_accept_connection`): a second phone cannot connect while
  one is pending; it gets the existing refusal.
- A pending request ends by: accept, Ignore (screen boards), 15 s timeout, the phone
  disconnecting, Phone control switched Off, or a forget-all. Every end except accept
  counts as one **failure** for the rate limit (4.3). A phone that cancels and retries
  starts a new request with a new generation.
- The confirm carries the generation it was shown for. C accepts it only if it equals the
  current pending generation on the same `s_con`. A late press for request N never
  accepts request N+1.

## 3. The button during a pending request (headless)

Core decides (hw_button.rs `button_sample`), because the recogniser lives there:

1. When the phones snapshot shows a pending generation core has not seen, reset the
   recogniser to `Unarmed`: a press already down, or a single still waiting in the
   350 ms double gap, is **dropped** (nothing fires for it). A press must start after the
   request did to count.
2. While pending, every sample goes to the confirm, none to gestures: the first
   **press-down edge** pushes `Command::PhoneConfirm { gen, accept: true }`, sets the
   cue `Ack(Single)`, and sets the recogniser to `Spent` (its release fires nothing).
   Acting on the edge, not the release, means no 350 ms double-press wait and no
   long-press: the double-press binding cannot interfere.
3. When pending ends, normal recognition resumes (`Spent` -> `Idle` on release).
4. Pending outranks the Pair-headphones scan's "any press cancels" rule. They do not
   meet in practice: advertising is off during inquiry, so a phone cannot connect then.

Outside a pending request the button is unchanged: its three bound actions.

Screen boards: the modal is a pushed screen (Fern/Uma own the mechanism) that wakes the
panel, takes focus over anything (wizard included), and closes itself when the pending
state clears. A/press = accept, B = `PhoneConfirm { accept: false }` (C declines at
once; counts as a failure). No hardware-button path there.

## 4. Firmware (ble_control.c / ble_control_logic.h)

### 4.1 Advertising

`pl_ble_adv_decide(enabled, window_open, connected, inquiry)`:
OFF if `!enabled || connected || inquiry`; FAST if window; else SLOW. The bond count no
longer matters (with slots full, bonded phones still need the advert).

### 4.2 Pairing decision

| state at JUST_WORKS_REQUEST | action |
|---|---|
| not the live link | decline (unchanged) |
| Phone control Off | decline + disconnect |
| slots full | decline + disconnect (unchanged) |
| window open | confirm at once, close window (unchanged) |
| cooldown active | decline + disconnect, no prompt |
| otherwise | **pending**: gen++, deadline now+15 s, publish |

Security Request on connect: `window_open || confirm_ok`, where
`confirm_ok = enabled && slots free && !cooldown`.

Constants (logic.h, host-tested): `PL_BLE_CONFIRM_US 15000000`,
`PL_BLE_COOLDOWN_FIRST_US 60000000`, `PL_BLE_COOLDOWN_MAX_US 600000000`.

### 4.3 Rate limit (stranger nagging)

- The first **two** consecutive failures cost nothing (the owner was slow; let them
  retry at once).
- From the third: cooldown 60 s, doubling per further failure, capped at 10 min.
- An accept, an op 28 window, or 10 min with no request resets the count.
- During cooldown: hello `confirm_ok` clear, no Security Request, any pairing declined
  at once with no LED/modal, and an unknown link is dropped by the existing 10 s
  unauthorised watchdog.

### 4.4 State published to core

`pl_ble_phones_t` gains `confirm_gen` (u8, 0 = none pending; wraps 1..255) and
`enabled`. Published immediately from `sm_handler` when pending starts/ends (not only on
the 250 ms tick). New API, same atomic-request idiom as allow/forget:
`pl_ble_control_request_confirm(uint8_t gen, bool accept)` and
`pl_ble_control_set_enabled(bool on)` (consumed in `timer_handler`).

### 4.5 hello (byte 3 state bits; bytes unchanged in size)

| bit | meaning |
|---|---|
| 4 `CONFIRM_OK` | a new phone can pair now with a confirm on the dongle |
| 5 `CONFIRM_PENDING` | this link is waiting for the confirm |
| 6 `HEADLESS` | confirm is "press the button" (else "Allow on the screen") |

`hello` stays the only unauthenticated attribute; these bits reveal nothing a scan does
not (whether a phone could pair, which kind of board).

### 4.6 Turning Off

`set_enabled(false)`: decline any pending request, close the window, stop advertising,
and drop the live link. If the request came over BLE, drop the link only once the
op's response has been notified (`!s_tx.active`), or after 1 s, whichever is first.
Bonds are **kept**: On again restores every phone. Forget stays a separate action.
The GATT table stays registered; with no advertising no central can connect, so nothing
is sent over LE.

## 5. Phone control setting

| piece | value |
|---|---|
| persist | **PL:S:14**, one byte 0/1; absent = On. C loads it before `pl_ble_control_init`'s first tick and applies directly (same three-call shape as PL:S:13, persist.h:410) |
| core | `PhoneControlLoaded { on }` event; `Command::SetPhoneControl { on }` -> C persists + applies |
| host op | **31 SET_PHONE_CONTROL**, body `on` u8. Allowed over BLE. On=1 over BLE is a no-op by construction. Refused with `UnknownOp` when BLE is not built (phones snapshot None) |
| op 28 while Off | `NotReady` |
| GET_INFO | **info_ver 11**, byte 101 `phone_control`: bit0 setting On, bit1 a confirm is pending (so a USB page can say "a phone is asking"). Wire len 102 |
| backup | **key 11**, one byte 0/1, **always written**; absent (older image) = leave unchanged; other values = `InvalidSetting` |
| device UI | screen boards with BLE: Settings row "Phone control" On/Off (Uma places it). Hidden when the phones snapshot is None (custom board until l838.6) |
| web | Dongle tab "Phones" card (5.1) |
| default | **On** |

**Why default On.** The feature is useless if it has to be found first; the cost of On
is the slow advert every board with a bonded phone has carried since v0.19.0 (about
0.1% airtime, coexistence with LDAC already soaked in l838.2). Off is for people who
never use a phone and want the radio quiet.

**Backup rule.** New keys are always written and an absent key leaves the current value
alone. The omit-when-default pattern (keys 7, 8, 10) makes an old image restore the
*current* default, which silently changes behaviour when a default moves. This design
fixes key 8 (button map) because its default moves here (S0). Keys 7 and 10 keep their
pattern (their default is Off and is not changing); retrofit them only if a default ever
moves.

### 5.1 Web (Android Chrome and desktop)

- **Connect flow** (ble.ts:145): after the first hello, proceed if `bonded || windowOpen
  || confirmOk || knownBonded`; else `BleNeedsAllowError` with reason full / cooldown.
  While `subscribeWithRetry` waits, show the confirm prompt (button or screen copy by
  `HEADLESS`). Retry `startNotifications` every 1 s until it succeeds or 30 s pass (one
  retry at 800 ms is too short for a human). Older firmware (no bit 4) keeps today's
  window logic.
- **Phones card** (USB, and a bonded phone): Phone control toggle (op 31; over BLE,
  switching Off asks first, because only USB turns it back on), the bonded list with
  Forget / Forget all (op 29, already in the GET_LIBRARY tail), and "Let a phone in
  without the button" (op 28) as the fallback when the dongle is out of reach.
- Gate copy (Gate.tsx:44-46, :122-124) rewritten.

## 6. Security notes

- **Threat**: a stranger in range runs the page against this dongle and pairs while the
  owner presses the button for another reason. Needs presence, intent, and timing inside
  a 15 s pending window that the LED/modal is visibly signalling; the press then accepts
  the stranger instead of toggling voice. Mitigations: visible pending state, 15 s cap,
  cooldown after repeated failures, the owner sees an extra phone in the list and can
  forget it (USB), and the Off switch. Accepted for this product.
- **Just Works vs numeric comparison**: Just Works + Secure Connections stops passive
  eavesdropping, not an active MITM during pairing. Numeric comparison on screen boards
  (DisplayYesNo, show the 6 digits in the modal) is a real upgrade and is filed as a
  follow-up, not in this epic: it changes the Android dialog per board and doubles the
  proof matrix. The headless board cannot do better than Just Works.
- **Slot exhaustion**: a stranger cannot bond without a confirm, so slots fill only
  through the owner. Full slots decline at once (no prompt) and the page says so.
- **What a stranger sees** in the advert: flags, the Pico Link service UUID, the name
  "Pico Link" (scan response; the Android chooser needs it), and the controller's
  public address, the same one headphones see. A stable address makes a stationary
  dongle recognisable; LE privacy (a random resolvable address) is not attempted here.
  Off is the answer for anyone who minds.
- **Bonded phones** reconnect and re-encrypt with no prompt, unchanged. A phone that lost
  its own keys must pair again, which needs the confirm (or the window). Full slots plus
  a re-pair of a known identity is declined as today (no silent eviction).
- **Off** removes every LE surface; USB is the way back.

## 7. Coexistence and cost (reasoned, not measured)

- Advertising: SLOW is the state v0.19.0 already runs on every board with a bond, so the
  only change is that boards with no bond now do the same. No new coexistence class.
- Pending request: the link runs on the phone's own parameters (P0; asking for slow
  parameters mid-SMP made pairing take ~13 s, 2c34440f). If audio streams meanwhile,
  LDAC can drop frames for up to 15 s, as during today's window pairing. Accepted: the
  user is at the dongle doing a deliberate thing. The cooldown bounds how often a
  stranger can cause it.
- RAM: a few bytes of state in C, one small screen in core. Pico 2 W and Pimoroni have
  tens of KB free (2026-12-15 memory plan). The custom board has no BLE until l838.6.

## 8. Deletions (AllowPhone, action 8)

- core/src/app/hw_button.rs:36-38 variant -> a comment "8: reserved (was Allow phone,
  never shipped as a default)"; `try_from_wire(8)` returns `Some(Self::None)` in both the
  lenient and the strict decoders (a stored or restored 8 becomes None, not a rejected map).
- hw_button.rs:347 match arm and 353-360 `button_allow_phone`.
- core/src/app/phones.rs:160-200 tests that bind AllowPhone (keep the op 28 tests).
  `can_allow_phone` stays (op 28 uses it through `host_op_phone_allow`).
- firmware/src/main.c:1100-1115 the `PL_BLE_CONTROL && !PL_BOARD_HAS_VOICE` default branch.
- firmware/src/bt.c:2813 comment ("or the Allow a phone button action").
- ble_control.h:50 and logic.h:721/761 comments: the window is "pre-approval", opened by op 28.
- Gate.tsx "press the button twice" strings and their NEEDS A CHECK comments.
- Do not build on branch `bd-pico-link-5i7w`. Its Dongle phone card can be read for
  layout ideas only.

## 9. Button defaults

`ButtonMap::default()` becomes `[VoiceToggle, PlayPause, PairNew]`. It applies to every
board with no stored PL:S:11, including upgraded ones that never changed the map, so a
v0.19.0 Pico 2 W on defaults changes from press = play/pause to press = voice. Changelog
says so. Double = Play/pause (not None) so no action reachable by default in v0.19.0
disappears. Backup key 8 becomes always written; absent leaves the map alone.

## 10. Copy (drafts only: implementers run ux-copy, then copy-editor)

Web:
- Gate, how to connect: "Press Connect over Bluetooth and pick Pico Link. When your phone
  asks to pair, tap Pair, then press the button on the dongle."
- Confirm prompt, headless: "Press the button on the dongle to let this phone in."
- Confirm prompt, screen: "Choose Allow on the dongle's screen."
- Timed out / ignored: "The dongle did not let this phone in. Try again, and press its
  button within 15 seconds."
- Cooldown: "The dongle is not taking new phones right now. Try again in a few minutes."
- Not in the list: "Not in the list? Phone control may be off. Turn it on from a computer
  with a USB cable."
- Phones card: title "Phones"; toggle "Phone control" with help "Lets a phone change the
  dongle's settings over Bluetooth. Off: the dongle stops advertising to phones."; button
  "Let a phone in without the button" with help "For 60 seconds, the next phone that
  pairs gets in without a button press."; "Forget"; "Forget all phones".
- Off from a phone, confirm: "Turn off phone control? This phone disconnects, and only a
  USB cable can turn it back on."
- USB page while pending: "A phone is asking to connect. Press the dongle's button to let
  it in."

Device (screen boards): modal title "Phone wants to connect", body "Let it control this
dongle?", rails "Allow" / "Ignore"; Settings row "Phone control" On / Off.

CHANGELOG: phone pairing starts from the phone and the dongle's button confirms it; the
new Phone control setting (On by default) turns phone control off completely; new button
defaults; "Allow a phone" is no longer a button action (it was never a default).
README: rewrite the phone control section (pairing steps, the Off switch, the USB
fallback), the button defaults table, and the custom-board caveat (phone control arrives
with l838.6).

## 11. Plan (one supervisor each, in order)

| bead | who | scope | depends |
|---|---|---|---|
| S0 | Ruby | Delete action 8 (section 8), new default map, backup key 8 always written / absent = unchanged; core + main.c + tests | - |
| U0 | Uma | Pimoroni modal, Settings row placement, Pico 2 W PhoneAsking LED pattern (distinct from Pairing 4 Hz and Reject 3 x 80 ms; suggestion: two 100 ms flashes per second) | - |
| S1 | Ruby | C confirm state machine, cooldown, adv decide, hello bits, snapshot fields, confirm API, FFI event/command, core headless consumption (section 3), LedBase::PhoneAsking + C pattern, library tail window_state bit1 = pending; host tests in test_ble_control_logic.c and core | S0, U0 (LED pattern) |
| S2 | Ruby | Phone control setting end to end (section 5) except web | S1 |
| S3 | Ruby | Screen-board modal + Settings row per U0, emulator injection of a pending request for headless screenshots | S1, S2, U0 |
| S4 | Ruby | Web: connect flow, Phones card, GET_INFO v11, backup key 11, Gate copy; ux-copy + copy-editor | S2 |
| S5 | scribe | README + CHANGELOG; ux-copy + copy-editor | S3, S4 |
| P | Tess + Andreas's Android | Hardware proof on Pico 2 W and Pimoroni (below) | S3, S4 |

Follow-ups, not blocking: numeric comparison on screen boards; l838.9 rescoped to the
Phones list screens on display boards (its LED and prompt parts are covered here).

**Proof (P)**, Pico 2 W then Pimoroni, on the live web build from the branch:
1. Fresh board, no bonds: the chooser lists Pico Link; Pair + press at ~3 s works; page
   controls the dongle.
2. Press at ~14 s still works (Android tolerates the held confirm). **If not, stop**:
   this is the fallback trigger of 2.1.
3. No press: declined at 15 s, Reject cue, page retry copy.
4. Three failures in a row: cooldown copy, no LED, then works after the cooldown.
5. Press with no request pending: the bound action runs (voice toggles).
6. Pairing while LDAC streams: pairing completes; note audio during the pending seconds by ear.
7. Phone control Off over USB: the chooser no longer lists it; On: a bonded phone
   reconnects without pairing. Reboot keeps the setting.
8. Off from the phone: the link drops after the reply; page shows the copy.
9. Op 28 from USB: pairs with no press.
10. Pimoroni: modal appears over Home and over the screensaver; Allow pairs, Ignore declines.
11. (l838.22.11) While the confirm is pending the page gets no RPC access (requests refused,
    hello not BONDED); after a 15 s timeout or Ignore `BLEBONDS` shows the slot gone and
    the count unchanged; a bonded phone that lost its key re-pairs only on a press, and a
    declined re-pair leaves no stale bond.

## 12. Risks

- Android may give up on a held Just Works confirm before 15 s (proof item 2). Fallback
  is 2.1's bond-then-approve, which costs flash writes per attempt.
- GET_INFO version collision: f1rf work in flight may also bump info_ver. Whoever merges
  second takes the next number; the byte layout is append-only.
- An upgraded v0.19.0 Pico 2 W on default bindings changes behaviour (section 9).
