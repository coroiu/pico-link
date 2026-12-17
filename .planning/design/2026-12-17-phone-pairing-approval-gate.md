# Phone pairing: approval decoupled from the Bluetooth bond

Ada, 2026-12-17, parent `pico-link-l838.22`. Base origin/main `1ff60f85` (l838.22.11 merged).
Evaluates Andreas's proposal against option A of
`2026-12-17-phone-pairing-hold-numeric-comparison.md` (NC) and the shipped l838.22.11 gate.
**Recommendation: ship this instead of NC.** F1 (`l838.22.16`) has no code; nothing is lost.
If adopted, this supersedes the NC design's section 3 and the l838.22.11 correction in
`2026-12-17-phone-initiated-pairing.md` 2.1 (bond removal on every non-accept).

## 1. The model

- SMP is never held. The dongle sends the Security Request as today. Android shows its Just
  Works "Pair" dialog, and SMP completes and bonds by itself (which BTstack does anyway).
- **Approval is a separate, persisted per-bond flag.** RPC needs `encrypted && bonded && approved`.
  A bonded but unapproved link may only subscribe, read hello, and send APPROVAL frames.
- The phone asks for approval explicitly. The dongle blinks (or shows Allow/Ignore) for the
  hold window and reports the state. The phone may **ask again** after any non-accept, with
  no new OS dialog and no new key. The dongle never deletes a bond the phone holds, except
  by the eviction rule in section 3, so the stale-key error goes away.
- **The ATT layer never refuses an encrypted link.** Refusing it was the root shape of
  attempt 3 (a refused CCC write on an encrypted link; Android never recovers in-session).
  Here, refusal is a frame status, not an ATT error.

## 2. Security

**What an unapproved bonded phone can do:** read hello (public today), write the rpc_out
CCC, and send APPROVAL frames (status / request / cancel). Every other frame is answered
`PL_BLE_ST_NOT_APPROVED` (new status 6) in `ble_control.c` **before** `pl_cfg_route`. It
never reaches the router, never claims the mailbox, and never stamps the host lease. This
covers GET_INFO too, because it carries the firmware version, headphone names and the library.
The APPROVAL reply carries only state, remaining time, generation, the headless bit and a
reason. No names, no version.

**MITM:** the same as today's Just Works with Secure Connections (passive eavesdropping
stopped; an active MITM during pairing is not). Against NC: on the headless Pico 2 W, NC adds
nothing, because there is no code to compare, and it marks the key "authenticated" as a lie.
On screen boards NC plus l838.22.9 would add real MITM protection. This model gives that up
for now. It can come back later as an optional hardening (screen boards show the code; the
Allow tap confirms NC *and* approves), with no protocol change. **This is the main security
trade.** NC's other advantage is that a stranger's attempt writes no key to flash. Here every
new stranger bond is one TLV write, bounded by the cooldown (section 3).

**What the press binds to:** the pending request's generation, which belongs to one link
and its bond slot. Accept sets `authorized=1` in that slot's `le_device_db` entry. BTstack
rewrites the entry with `authorized=0` on any new pairing of that identity
(sm.c:1545/1553, state reset at sm.c:3803). **Approval is bound to the LTK**: a
re-pair by a phone that lost its key, or a spoofed static identity, needs a fresh press. A same-link re-pair by a phone that holds the LTK keeps its approval (harmless). The
stranger-timing threat in 2026-12-17-phone-initiated-pairing.md section 6 is unchanged, and a
request is visible on the LED/modal. A new nuisance: a stranger can make the LED blink on
demand ("press to make it stop"). The cooldown and the 60 s unapproved-link limit bound this.

## 3. Bonds, slots, persistence

- **Storage of the flag: BTstack's own `le_device_db` `authorized` byte**, through
  `le_device_db_encryption_get/set` on accept, plus `sm_authorization_grant(con)` for the live
  link. On reconnect, sm loads it (sm.c:2169), and `gap_authorization_state(con)` reads it.
  It is deleted with the bond and cleared by a new pairing with a new key. No separate record, no slot-reuse
  mapping bug. Cost: one TLV rewrite per approval (an owner action, so an audio blip is acceptable).
- **Migration:** at the first boot of this firmware, if marker `PL:S:16` (next free after 15;
  Ruby verifies) is absent, mark every existing bond approved and then write the marker.
  Today a bond only survives if it was accepted (l838.22.11) or added in a window (v0.19.0).
  A downgrade followed by an upgrade can leave later bonds unapproved: one press fixes it.
- **Slot rule (load-bearing):** `le_device_db_add` **evicts the LRU entry when full**
  (le_device_db_tlv.c ~240). A stranger's bond must never evict an approved phone. So:
  - `NVM_NUM_DEVICE_DB_ENTRIES` 4 -> **6**: 4 approved (`PL_BLE_PHONE_MAX` unchanged,
    counts **approved only**), 1 unapproved, 1 spare so `add` always finds an empty entry.
  - **At most one unapproved bond.** At `SM_EVENT_PAIRING_STARTED` for an identity that is not
    the existing unapproved slot, remove that slot first (TLV delete). The evicted phone (by
    construction, the earlier unapproved one) gets a stale key. That is rare: it takes two
    different phones pairing and neither being approved.
  - **SUPERSEDED 2026-12-17 (Andreas, l838.22.18): there is no FULL refusal.** A refused fifth
    phone locks owners out, so with 4 approved bonds a new phone still gets the Security Request
    and still pairs (4 approved + 1 unapproved <= 6 entries; hello `SLOTS_FULL` stays as an
    informational bit). **Eviction happens only at the owner's approval** (button, Allow, op 28
    window): `approve_link` removes the least recently used approved bond, then approves the
    new one, so the table never grows and a stranger, who is never approved, evicts nobody.
    The old "FULL" rule (and the `PAIRING_COMPLETE` backstop for it) is gone; the host test
    still pins `used <= NVM-1` at every pairing start.
  - **Use order (l838.22.18):** `pl_ble_lru_t`, approved slots most recently used first. A slot
    is touched when an approved link comes up (link class becomes APPROVED) and when it is
    approved. The order is persisted as the raw slot byte list (`PL:S:17`) only when it
    changes: the same phone reconnecting writes nothing, so at most one TLV write per connection,
    in an owner-initiated moment. A power cut before that write only loses a recency stamp.
    At boot the list is reconciled with the bonds actually present (unknown approved slots count
    as oldest, in slot order). Per-request stamps were rejected: one link at a time, so the connect
    stamp already orders phones, and per-request writes would add flash wear for nothing.
  - **Surfaces:** op 28 is no longer `STORE_FULL` at four phones. APPROVAL state 7 (FULL) is
    reserved and never sent; the web decodes it as idle. The screen board's Allow modal and
    "Phone allowed" flash say a phone is removed when all slots are taken; the Phones card shows a
    one-line note at four phones and refreshes by the normal phones publish.
- **Lifetime:** the unapproved bond is kept indefinitely, across reboots. It is replaced only
  by the next unknown pairing, Forget all, or approval. Holding it grants nothing beyond what
  pairing afresh grants. There is no RTC, so there is no time-based expiry, and none is needed.
- **Rate limit (one counter, existing `s_cooldown`):** a failure is an approval request that
  ends without an accept, or an unknown bond whose link ends without any request.
  `PL_BLE_COOLDOWN_FREE` 2 -> **3**, then 60 s doubling to 10 min. An accept or op 28 resets it.
  During cooldown: no Security Request, `PAIRING_STARTED` from an unknown identity ->
  disconnect, and APPROVAL request -> `COOLDOWN` with the seconds left. Flash under a sustained
  drive-by attack: at most ~1 add + 1 delete per minute. This is an estimate, not a measurement,
  but it is far inside sector endurance.
- **Hold:** `PL_BLE_CONFIRM_US` 15 -> **30 s**. It is no longer bounded by SMP, and re-request
  covers a slow user. The Pimoroni countdown string changes with it.
- **Unapproved link limit:** kept while a request is pending. The unapproved clock is 60 s after the last
  request ended (or after connect, with no request); the general idle limit is 90 s (`PL_BLE_IDLE_LIMIT_US`). So a stranger cannot hold the single LE
  connection. A reconnect needs no OS dialog, because the bond is kept.
- **Backup/restore:** bonds are not in the backup (2026-12-15-ble-control.md:266), and the flag
  lives in the bond, so restore leaves phones and their approval alone. The marker is not backed up.
- **Forget:** unchanged per slot. Forget all also removes the unapproved bond. **Phones UI**
  (Pimoroni list, web card, `count`): approved only. `pl_ble_phones_t` phone `flags` bit1 =
  unapproved, for `BLEBONDS`/debug only. `BLEBONDS` prints `approved=0/1`.

## 4. Protocol

- **GATT: no change** (no Service Changed churn). `rpc_in` and the rpc_out CCC keep
  `WRITE_ENCRYPTED`. Before SMP, the CCC write gets Insufficient Encryption from the ATT db,
  and Android pairs and retries. That is the standard path, and it worked in the window flow.
- `att_write_cb`: the gate becomes `link_usable` = `encrypted && bonded` (`pump()` likewise).
  `link_authorised` (= usable && approved) gates frames in `handle_fragment`.
- **APPROVAL is a BLE-local frame**, request byte **0x40** (reserved in cfg_proto.h as
  "BLE-local, never USB"), handled in `ble_control.c`. It needs no op number: op_mask is u32 and
  already full at op 31 (op 32 exists past it), so the router stays transport-agnostic.
  `wValue`: 0 status, 1 request (start a hold; no-op while one is pending, so it cannot be
  extended forever), 2 cancel. Reply (8 bytes): state {APPROVED, IDLE, PENDING, DECLINED,
  TIMED_OUT, COOLDOWN, OFF, FULL (reserved, never sent since l838.22.18)}, flags (bit0 headless), remaining ms u16, gen u8,
  cooldown s u16, 1 reserved.
- **State delivery:** the web polls status every 500 ms while PENDING and runs its own
  countdown from `remaining`. Polling is chosen over unsolicited pushes, which would be a new
  frame kind. It is functionally "live" for a 30 s dialog. Cheap and right.
- **hello byte 7** (reserved, 0 today): bit0 `APPROVAL_GATE` (this firmware uses the model),
  bit1 `BONDED_UNAPPROVED`. Byte 3 is unchanged: `BONDED` still means "may use RPC" (approved),
  and bit 5 `CONFIRM_PENDING` = a request is pending. `PL_BLE_PROTO` is **not** bumped: the old
  web rejects an unknown proto.
- **Compatibility:** new web on old firmware: byte 7 is 0, so it takes the l838.22.6 path
  unchanged. Old web on new firmware: it subscribes and then gets status 6 on GET_INFO, shown
  as a generic failure. Only a stale cached page hits this, because the site deploys from main.
  Accepted.

## 5. What stays, what goes

- **Kept:** `s_confirm` (gen, 15->30 s, answer API `pl_ble_control_request_confirm`), cooldown,
  `confirm_gen` in the snapshot. **Core and the Pimoroni modal are unchanged** apart from the
  countdown string. The LED keys on `confirm_gen != 0` as before. Op 28 window becomes
  **pre-approval**: a bond completed, or a request made, inside it is approved with no press.
  Op 31 Off drops the link and keeps all bonds.
- **Changed:** the confirm starts on an APPROVAL request, not on `JUST_WORKS_REQUEST`, which
  becomes `sm_just_works_confirm` at once. Accept = persist the flag + `sm_authorization_grant`.
  The verdict gains the bonded-unapproved class (60 s unapproved clock, none while pending; general idle 90 s); the 10 s/30 s
  limits stay for links that are not yet bonded.
- **Removed:** `drop_unapproved_bond` on timeout/ignore/abandon/disconnect, the
  `PAIRING_COMPLETE` remove verdict (except for a refused pairing), and `s_link_unapproved` (replaced by
  the persisted flag). l838.22.14 is moot: the decline branches are gone, and spoof-DoS is
  inherent to re-pairing (RPA phones are safe).
- **l838.22.12 LED:** scope unchanged. Pick a continuous fast blink distinct from 4 Hz pairing
  (for example 8 Hz). The CYW43 LED is on/off over the radio bus, so verify the toggle cost.
- **l838.22.13 web dialog:** rescoped onto explicit state. Stages: connecting -> "tap Pair on
  your phone" -> waiting (press the button / Allow, with countdown) -> approved | timed out /
  declined with **Ask again** | cooldown (seconds) | off (the `full` stage was removed in l838.22.18). There is no stale-key stage on
  new firmware; keep it for old firmware only. Copy goes through ux-copy + copy-editor.

## 6. Proof (Andreas's Android, Pico 2 W; then Pimoroni for the modal)

1. Fresh: Connect, Pair, the dialog shows the button prompt and the LED blinks fast. Press:
   RPC in the same connection, `BLEBONDS approved=1`.
2. No press: TIMED_OUT, then Ask again. It blinks again, with no OS dialog. Press: works.
3. Close the page while pending and reopen: no Pair dialog, ask, approve.
4. Power-cycle between pairing and approval: reconnects with no Pair dialog. Approve, then
   power-cycle again: still approved (proves persistence).
5. Upgrade a board with an existing bond: still approved (migration).
6. Unapproved: forced GET_INFO gets status 6, and the router request count stays 0.
7. Forget the dongle on Android and pair again (known identity): unapproved until a press.
8. Four unanswered requests: COOLDOWN with seconds. Op 28 from USB: approved with no press.
9. Pair and approve while LDAC streams: listen for the TLV writes.
10. Leave an unapproved link idle: dropped at 60 s (the unapproved clock; a general idle link goes at 90 s). Phone control Off: link drops, bonds kept.

## 7. Beads (in order)

1. **N1 (Ruby, C + logic tests):** sections 3-5 firmware: NVM 6, slot rule, persisted flag
   and migration, APPROVAL frame, allow-list, hello byte 7, verdict, cooldown/hold constants,
   BLEBONDS. Plus the Pimoroni countdown string (core). Replaces `l838.22.16` (close it as
   superseded) and absorbs `l838.22.14`. **First step: a 10-minute hardware spike of proof 1
   + 2** before the tests are polished.
2. **l838.22.13 (Ruby, web):** rescoped per section 5. Can be built in parallel against the
   frame spec. Copy pass.
3. **l838.22.12 (Ruby):** LED pattern, parallel.
4. **l838.22.8 (Tess + Andreas):** proof, section 6.
5. **Scribe:** README/CHANGELOG plus this design's index entry. `l838.22.9` (NC code on screen)
   drops to P3 as optional hardening.

## 8. Top risks

1. **Android after a Just Works bond:** that `startNotifications` succeeds at once and the link
   idles happily while the page polls. The earlier evidence points that way (attempt 4, CCC on
   a bonded link), but prove it in the N1 spike.
2. **BTstack LRU eviction** if the free-entry invariant ever breaks (a pairing race at full).
   That would silently drop an approved phone. Mitigations: 6 entries, the check at
   `PAIRING_STARTED`, a host test, and `BLEBONDS` in the proof.
3. **Reusing `le_device_db.authorized`:** it is BTstack-owned semantics (it also feeds
   `att_connection->authorized`, harmless because no attribute uses AUTHORIZED), and it is a
   coupling to watch on a BTstack upgrade. The migration marker is a one-way grandfathering.

## 9. Implementation notes (N1, pico-link-l838.22.17.1)

- **`gap_authorization_state()` cannot carry the flag.** BTstack returns UNKNOWN for any link whose
  key is not authenticated (hci.c `gap_authorization_state`), and Just Works is unauthenticated.
  The firmware reads the `le_device_db` authorized byte directly (`le_device_db_encryption_get`),
  caches it per link, and invalidates on encryption change and pairing complete. Writes use
  `le_device_db_encryption_set` with every other field passed back, plus `sm_authorization_grant`.
- **Pre-approval at pairing** is applied at `PAIRING_COMPLETE` (explicit set), not by granting
  before SMP finishes.
- **Slot rule runs at `PAIRING_STARTED`**, where the decision also refuses (disconnect) a pairing
  that must not proceed; `PAIRING_COMPLETE` removes any bond a refused pairing still produced.
  A known approved phone that re-pairs becomes the (single) unapproved bond, so another
  unapproved bond is replaced first.
- **Failure accounting**: a request that ends without an accept (timeout, ignore, cancel,
  abandon) is one failure; a link that created an unapproved bond and ended with no request is
  one failure; Phone control Off is none. Free failures 3, cooldown from the 4th.
- **No unsolicited frames**: approval is observed by the web polling the status reply; the
  dongle-side "notify" is the published phones snapshot (screen/LED) only.
- Status reply `gen` is the latest generation handed out (0 before any request), also when idle.
