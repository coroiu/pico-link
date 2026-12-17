# Phone pairing hold: Numeric Comparison as the real SM hold

Ada, bead `pico-link-l838.22.15`, 2026-12-17. Base: origin/main `2f15f51b` plus the
unmerged gate fix `bd-pico-link-l838.22.11` (`7327e71b`), which this builds on.
Amends `2026-12-17-phone-initiated-pairing.md` 2.1 and the last bullet of its l838.22.11
correction ("Numeric Comparison was not adopted").

## 1. Evidence (Pico 2 W, Andreas's Android + Chrome, `pairfix2.log`)

| attempt | what the dongle saw | result |
|---|---|---|
| 1 (l.1433-2264) | JW pending gen=3; SMP completes 1.9 s later, LTK stored; `dropping link (not bonded in time)` at 11.9 s; bond slot 3 removed | phone keeps its LTK, dongle does not |
| 2 (l.2787-2811) | phone encrypts with the stale LTK; `LTK Request: IRK Lookup Failed`; phone ends 0x13 | Android "wrong keys" error; user must forget the dongle by hand |
| 3 (l.3306-5902) | JW pending gen=4; SMP completes; one CCC write on rpc_out **refused** (l.4045, link encrypted but unapproved); accept at 4485 ms; then **no ATT write and 0 requests** for ~41 s; phone ends 0x13 about 55 s after connect | page: "did not finish" |
| 4 (l.7916) | reconnect with the kept bond, encrypted at once | works |

**Why attempt 3 failed after the accept.** The accept worked on the dongle (bond kept,
link authorised). The page never wrote the CCC again: the `startNotifications()` that got
Insufficient Authentication on an encrypted, bonded link never settled (it has no per-call
timeout), so `subscribeWithRetry` never retried, and the whole attempt hit
`CONNECT_DEADLINE_MS` (60 s, ble.ts:32). `BleConnectTimeoutError` maps to `security`
(bleSession.ts:260), which is "Pairing with the dongle did not finish" (Gate.tsx:53); the
teardown is the 0x13. What Android does with the refused write internally (its GATT
auth-retry escalates to MITM, which a Just Works bond cannot satisfy) is inference; the
dongle-side fact is that nothing arrived after the accept. The root shape: **refusing ATT
on a link that is already encrypted and bonded is something Android does not recover from
in-session.** Only a fresh connect (attempt 4) works.

**Why the drop came at 11.9 s, not 15 s.** `SM_EVENT_PAIRING_COMPLETE` sets
`s_pairing = false` and `s_unauth_since_us = now` (ble_control.c:816-819 on 7327e71b). The
link is still unauthorised (`s_link_unapproved`), so `pl_ble_link_verdict` applies
`PL_BLE_UNAUTH_LIMIT_US` (10 s, logic.h:736) from pairing complete: 1.9 s + 10 s = 11.9 s.
The 10 s watchdog does not know a hold is running.

## 2. Options

- **(A) Numeric Comparison, chosen.** `sm_set_io_capabilities(IO_CAPABILITY_DISPLAY_YES_NO)`
  plus `SM_AUTHREQ_MITM_PROTECTION` in the auth requirements. Android Chrome pairs as
  KeyboardDisplay with MITM set (log: "master io cap: 4", method computed past the MITM
  check), so the SC table gives NUMERIC_COMPARISON. BTstack then really waits in
  `SM_SC_W4_USER_RESPONSE` (sm.c:1721) after the nonces, until
  `sm_numeric_comparison_confirm` (sm.c:5424); a DHKey Check that arrives first is stored
  (sm.c:4766-4778). Nothing is encrypted and nothing is written to flash until the accept.
  Decline or timeout: `sm_bonding_decline` in that state sends Pairing Failed 0x0C
  (sm.c:5374-5385); **neither side keeps a key**. Android's own wait is the SMP 30 s timer,
  restarted per PDU; our 15 s hold sits inside it.
- **(B) Pair without bonding, re-pair with bonding after the accept.** Rejected: two OS
  dialogs, `sm_set_authentication_requirements` is global (not per link), Android's
  behaviour for a non-bonding responder is unspecified, and the link is still encrypted
  but unapproved during the hold, so the attempt-3 failure stays.
- **(C) Keep Just Works, fix the copy.** Rejected as the fix: every non-accept leaves a
  stale key the user must forget by hand, and the accept path stays broken. Its copy is
  still needed for the rare stale-key cases A cannot prevent (section 4).

**Security, said plainly.** On screen boards, once l838.22.9 shows the 6 digits, this is
real MITM protection. On the headless Pico 2 W the dongle claims DisplayYesNo but shows
no code, so the user cannot compare: protection equals Just Works, while both sides record
the key as "authenticated". That flag is the cost; it buys a real SM hold. Accepted.
LE IO capabilities do not affect classic SSP (headphones), which has its own setting.

## 3. Firmware: F1 = bead l838.22.16 (C only, on top of l838.22.11)

1. `ble_control.c:1080` (main :982): DisplayYesNo; auth req `SC | BONDING | MITM`; SC-only stays.
2. `sm_handler`: handle `SM_EVENT_NUMERIC_COMPARISON_REQUEST` through the same
   `pl_ble_pair_decide` table as the JW request. Store the method with the pending state;
   accept calls `sm_numeric_comparison_confirm` for NC, `sm_just_works_confirm` for JW.
   Keep `s_confirm_code` (the passkey) in C for l838.22.9. Log the method per pairing.
3. **JW stays gated, not refused.** A central that ends in JW (NoIO, or no MITM bit;
   not Android Chrome) keeps the l838.22.11 gate + bond removal. Refusing JW would lock
   such centrals out; the gate already makes it safe.
4. **Watchdog:** `pl_ble_link_verdict` gets `holding` (`s_confirm.active`): no unauth drop
   while a confirm is pending; the confirm's own 15 s expiry owns the link. On any end,
   restart `s_unauth_since_us` so the 10 s limit counts from the end, not from the past.
5. **Decline order (NC):** `sm_bonding_decline` only; disconnect from the existing
   `PAIRING_COMPLETE` failure branch, with a 1 s fallback, so Pairing Failed reaches the
   phone before the link goes and Android shows a clean "couldn't pair".
6. Host tests (logic.h): verdict with `holding` (no drop at 11.9 s, drop after the hold
   ends unaccepted); method-to-confirm selection; decline-then-disconnect deadline; the
   pair-decision table is unchanged for NC.

## 4. What builds on this

- **LED, l838.22.12 (fast continuous blink).** Needs only `confirm_gen != 0`, as today.
  F1 makes that state last its full 15 s (no 11.9 s drop) and end with Ack/Reject. Not
  blocked by F1, but prove them together.
- **Web dialog, l838.22.13.** Takes the web half of this design:
  - Show the dialog as soon as the first hello says the confirm path
    (`!bonded && confirmOk && !windowOpen`), not on the first failure: under NC,
    `startNotifications()` blocks during pairing instead of failing.
  - Per-call timeout on `startNotifications()` (5 s), then re-read hello; if it says
    BONDED and the subscribe still fails twice, close and reconnect once automatically.
  - States: waiting; timed out (failure after >= 14 s); declined (failure sooner, screen
    boards); phone cancelled; stale key (link lost during `open()` before the first hello
    or before any confirm wait). No wire change: hello byte 3 has no free bit.
- **Code on screen, l838.22.9.** Expose `s_confirm_code` in the phones snapshot (one FFI
  field) and draw it in the Allow modal.

Draft strings (drafts only: the implementer runs ux-copy, then copy-editor):
- waiting, headless: "Tap Pair on your phone, then press the button on the dongle. Your
  phone may show a code; the dongle has no screen, so you don't need to check it."
- waiting, screen: "Check that your phone shows the same code as the dongle, tap Pair, then
  choose Allow on the dongle."
- timed out: "The dongle wasn't confirmed in time. Try again and press its button within
  15 seconds."
- declined: "The dongle turned this phone away. Try again and choose Allow."
- stale key: "Your phone has an old pairing for this dongle. Open your phone's Bluetooth
  settings, forget Pico Link, then try again."

## 5. Proof (l838.22.8, Andreas's Android, Pico 2 W)

1. Fresh pair, press within 15 s: one Android dialog with a code; log `method=NC`,
   `accepted`, then RPC requests > 0 in the same connection, no reconnect.
2. Do not press: at 15 s Pairing Failed 0x0C, no `not bonded in time`, `BLEBONDS` count
   unchanged; Android lists no Pico Link bond; the next try needs no forgetting.
3. Tap Cancel on the phone: no bond either side; page shows "phone cancelled".
4. Press before tapping Pair on the phone (order reversed): pairs.
5. Stale key: `BLEFORGET` the phone's slot, reconnect: page shows the stale-key copy.
6. Reconnect a phone bonded under Just Works (pre-F1): works without re-pairing.

## 6. Beads and order

`l838.22.11` merge -> **F1 `l838.22.16`** (Ruby, C + logic tests) -> `l838.22.13` web (needs F1
for the proof, can be built in parallel) and `l838.22.12` LED (parallel) -> `l838.22.8`
proof -> `l838.22.9` code on screen. Copy pass rides with l838.22.13.
