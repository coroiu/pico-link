# BLE adaptive connection parameters

Ada, bead `pico-link-br0j`, 2026-12-16. Status: Proposed. Base: branch
`bd-pico-link-tlvwipe` @ 1cffef1a (includes the held-params fix 2c34440f).
Builds on `2026-12-15-ble-control.md` section 6.1 (l838.1/.2).

## 1. Problem

After pairing, the dongle asks for interval 240-300 units (300-375 ms), peripheral
latency 4, timeout 6 s (`ble_control_logic.h:362-365`, sent by `send_params`
`ble_control.c:463-477` from `timer_handler` `:660-668`). The phone accepts
(log: `itv=288 lat=4 to=600`). Every ATT round trip then costs 0.4-1.9 s: the
peripheral only listens every 5th event (5 x 360 ms = 1.8 s) unless it has data,
and each request fragment is a write-with-response (`web/src/transport/ble.ts:326`).
The hello + GET_LIBRARY sequence needs dozens of round trips, so Connect spins for
minutes.

The slow values are measured, not arbitrary (l838.2 round 2, Pimoroni, LDAC 990):

| Arm | LE state | resync_drops / 480 s | acl_can_send=0 s |
|---|---|---|---|
| A0 | no LE link | 0 | 6/498 |
| D | 45 ms, no traffic | +7328 (~15/s) | 61/499 |
| E1 | 45 ms, 1 Hz 20 B | +3856 | 43/497 |
| E2 | 375 ms lat 4, 5 Hz writes | 0 | 8/499 |

**The cost is the connection event rate, not the traffic.** That fixes the shape
of the answer: the interval may only be short when nothing streams.

## 2. What the slow parameters actually buy

- **Interval** buys audio airtime (D vs E2). Keep it long while streaming.
- **Latency 4** buys almost nothing while a page is open: the web polls at about
  one request per interval (`ble.ts:116-118`), so the peripheral is awake for most
  events anyway (E2 had 5 Hz writes and passed). It costs up to 4 extra intervals
  per round trip. It only saves airtime on a silent link, and a silent link is
  dropped after 90 s anyway (`PL_BLE_IDLE_LIMIT_US`).
- Latent bug at lat 4 (fix rides with T1): an OUT reassembly is bounded to 4 s
  per fragment and **4.5 s in total** (`PL_BLE_RX_TIMEOUT_US` / `PL_BLE_RX_TOTAL_US`,
  `ble_control_logic.h:52-57`, l838.11 I2, tied to the router's 5 s mailbox claim).
  At 1.9 s per write-with-response a 3-fragment write (about 700 B) already misses
  it. Big writes (EQ import, preset save) can fail on the slow link today.

## 3. Policy (decision)

Two targets, chosen by one input: is A2DP streaming.

| Phase | Condition | Request | Why |
|---|---|---|---|
| P0 Pairing / encrypting | link not authorised | nothing; the phone's own params | 2c34440f, keep. SMP took ~13 s on slow params; the phone runs pairing at itv 6 (7.5 ms) then 24 (30 ms). Bounded by the 10 s / 30 s watchdogs |
| P1 Fast | authorised, A2DP not streaming for >= 3 s | 24-40 units (30-50 ms), lat 0, to 400 (4 s) | nothing to protect; Android's own BALANCED range, so it is accepted |
| P2 Stream | authorised, `pl_a2dp_streaming()` (includes PRIMING) | 240-300 units, **lat 0**, to 600 (6 s) | interval is what E2 proved; lat 0 cuts the round trip from up to 1.9 s to 0.4-0.75 s for ~2 extra events/s (unmeasured: arm S1 in section 7) |
| P2' Stream tier (later, T3) | as P2, only if the sweep finds a knee | the longest-safe interval from section 7, lat 0 | only if a sweep arm passes go criteria |

### 3.1 What "active" means: no activity tier (deliberate)

The bead asks for "fast while a web session is active". I recommend **not** adding
an activity tier. A visible page polls at 5 Hz, so "a request in the last N s" is
true for the whole session and adds a state machine that decides nothing. When the
page is backgrounded Chrome stops polling and the existing 90 s idle watchdog ends
the link. Idle airtime only matters while streaming, and streaming already forces
P2. Cheap and right; revisit only if the phone's battery becomes a complaint.

### 3.2 Hysteresis and rate limits

- **Streaming starts:** go to P2 at the next 250 ms tick, no delay. PRIMING counts,
  so the update lands before media packets flow (about 0.3-0.5 s at a 30 ms
  interval: request, response, instant >= 6 events).
- **Streaming stops:** stay in P2 until not-streaming has held 3 s. Host pause,
  track gaps and codec reconfig flap the stream; each P1/P2 flip is a param update.
- **At most one request per 2 s.** A target change during an outstanding request
  waits for it.
- **Phone moves the link:**
  - Phone goes faster than P2 while streaming: re-ask, at most 2 times per 30 s;
    then stop asking for 30 s and set the guard flag (section 5).
  - Phone goes slower than P1 while idle: accept. The phone decides; never fight
    toward fast.
- The existing L2CAP -> LL -> give-up ladder (`pl_ble_params_tick`) stays; the
  target becomes a parameter, not the constants.

## 4. How the peripheral asks

- **Keep `gap_request_connection_parameter_update` (L2CAP signalling) first.** On
  the LE peripheral it is the portable path; Android and macOS both accepted the
  slow request (log `itv=288`, l838.2 Mac 1.4 s). The LL path
  (`gap_update_connection_parameters`, the Connection Parameters Request procedure)
  stays as the 3 s fallback.
- **Android/Chrome:** Chrome exposes no `requestConnectionPriority`, so the page
  cannot help. Android raises the link to HIGH (7.5-15 ms) for its own GATT work
  (service discovery, pairing) and drops back to BALANCED (30-50 ms) a few seconds
  later; it may override a peripheral request while it does so. VERIFY on the
  phone in T2: whether Android re-raises after a P2 request (it would show as
  `conn update itv<160` while streaming), and whether it ever refuses 240-300 with
  lat 0. The re-ask cap in 3.2 bounds a fight either way.
- **Never request params while SMP runs** (P0). An update mid-pairing adds an
  instant wait to every SMP round trip.
- Report the actual params: `hello` bytes 4-6 already carry interval and latency;
  add `hello` state **bit3 = "slowed for audio"** (P2 target) so the page can say
  why. The page re-reads `hello` every 5 s (`HELLO_REFRESH_MS`); a 5 s stale pace
  is harmless (`MIN_POLL_MS` 200 is the floor).

## 5. Guardrails from the audio path

P1/P2 is keyed on a state, not on counters: streaming is the measured hazard, so
P2 is entered before any damage. Counters guard what the state cannot:

- **Phone refused P2** (link interval < 160 units while streaming for > 5 s after
  the re-ask cap): this is soak arm D, ~15 resync drops/s at LDAC 990.
- **The P2' tier** (T3), if built.

Seam: `pl_a2dp_resync_drops()` and friends are documented as fault.c-only
(`a2dp.h:280-285`). Do not add a second consumer. Add one getter in `fault.c`:

    // True when the last evaluated window saw audio damage attributable to air:
    // resync events, underrun episodes or link-lost (not stop_queue_full, which
    // is nonzero at baseline: A0 +19280 in 480 s). Thread context, one word.
    bool pl_fault_air_damage(void);

fault.c already evaluates only while media streams and the host is not silent
(`fault.c:262-265`) and resets at transitions, so it cannot cry wolf on a paused host.
Trip rule (constants set from T2's baseline arm): damage in >= 2 of the last 5 one-
second windows. On a trip:
- in P2': fall back to P2 and latch P2 for the rest of the LE link;
- on a refused P2: product decision D2 (section 9). Recommended: disconnect the LE
  link with a logged reason ("protecting audio"), the page shows it, and the
  normal reconnect path applies.

`pkt_fail` and `acl_can_send=0` are measured in T2 but not used as triggers:
pkt_fail is a report-line counter without a fault-model gate, and acl0 has no
per-second getter.

## 6. Watchdogs

| Watchdog | Limit | Effect of this design |
|---|---|---|
| Unauthorised | 10 s (`PL_BLE_UNAUTH_LIMIT_US`) | unchanged; P0 runs on the phone's fast params. A bonded reconnect encrypts in a few round trips at 7.5-50 ms |
| Pairing | 30 s | unchanged; 2c34440f already keeps SMP fast |
| Idle | 90 s since last request | unchanged. At P2 lat 0 a round trip is <= 0.75 s, so a live page cannot approach it. It is the session-ends-when-page-goes signal that makes 3.1 safe |
| OUT reassembly | 4 s per fragment, 4.5 s total | Read: the per-fragment clock restarts on each fragment, but the 4.5 s total does not. P2 lat 0 at 0.4-0.75 s per fragment fits about 6 fragments (~1.4 KB at max_frag 244). T1 lists the largest OUT request the web sends; if any exceeds that, the sustainable fix is the router refreshing the BLE claim per accepted fragment (so the total bound can scale), not raising 4.5 s past the 5 s claim |
| Supervision | 4 s (P1) / 6 s (P2) | an inquiry is 10.24 s; arm F showed the link held through 5 inquiries at 45 ms. Keep 6 s in P2; P1 at 4 s gets one T2 inquiry check |
| Web request | 15 s (`REQUEST_TIMEOUT_MS`) | unchanged |

## 7. A/B measurement plan (Tess, T2)

Unattended part uses the Mac as the central (it accepts any params, l838.2) plus a
debug override from T1 (`BLEPRM itv_min itv_max lat to`, `PL_DEBUG_REMOTE` only)
so each arm is a command, not a rebuild. Only one agent holds the board.

Setup: XM3, LDAC 990 fixed, Adaptive off (so drops are not hidden by ABR),
`PL_CYW43_VOICE` at its default (say which), continuous stream (not a looped
short file), 5 Hz poll of a 200 B request + reply from the central. 300 s per arm,
order **A S1 A S1 ... then the sweep alternated with A**, same RF environment.
Pico 2 W first, then Pimoroni (the custom board has no LE).

| Arm | LE | Purpose |
|---|---|---|
| A | connected, 300 units lat 4 (today) | baseline, repeated between every other arm |
| S1 | 300 units lat 0 | P2 as designed: must be <= 1.25x A |
| K1-K4 | 160 / 120 / 80 / 60 units, lat 0 | find the knee for P2' (T3). Stop the sweep at the first failure |
| N | 24-40 units lat 0, **not streaming** | P1 round-trip time and time-to-ready |
| F1 | P1 + one 10.24 s inquiry | supervision 4 s survival in P1 |

Record per arm: resync_drops/s (and per 1 s window p95, for the trip constant),
underrun_events, link_lost, stop_queue_full, pkt_fail, acl_can_send=0 seconds,
round trip p50/p95 (firmware: request arrival to last notify, new BLESTAT line from
T1), param updates and who initiated them.

Android part (Andreas, <= 10 min, script supplied by Tess): Chrome on the phone,
real page. (1) Not streaming: Connect -> Home ready, seconds. (2) Streaming:
Connect -> ready, seconds, plus one listen. (3) Stop the stream, measure time to P1
from the log. (4) Record whether Android re-raises the interval while streaming.

**Go:** S1 resync drops <= 1.25x A and no extra underrun episodes, no wedge or
reboot in any arm, N time-to-ready <= 3 s on Android, F1 link survives or
reconnects within 5 s. A knee arm passes on the same rule as S1.

## 8. Bead breakdown (one supervisor each)

| # | Work | Who | Depends |
|---|---|---|---|
| T1 | Firmware: `pl_ble_params_*` takes a target (P0/P1/P2) with the 3.2 hysteresis and rate limits, pure + host-tested in `ble_control_logic.h` (the target becomes an argument of the existing L2CAP/LL ladder, not the constants); `ble_control.c` reads `pl_a2dp_streaming()` in the tick; `pl_fault_air_damage()` in fault.c; refused-P2 guard per D2; `hello` bit3; `BLEPRM` override and `BLESTAT` round-trip/param-change line under `PL_DEBUG_REMOTE`; list the largest OUT request vs the 4.5 s total (section 6). On top of `bd-pico-link-tlvwipe` | Ruby | none |
| T2 | Section 7 sweep + Android script; bank numbers in the bead; set the trip constant | Tess | T1 |
| T3 | P2' stream tier at the knee, only if T2 finds one; otherwise close as not needed | Ruby | T2 |
| T4 | Web: hint from `hello` bit3 per D1; spinner copy no longer promises "a few seconds" on BLE while streaming (follow-up to `xcmn`) | Ruby | T1 (bit3) |
| T5 | Investigation: count the round trips in Connect -> Home ready over BLE (hello, GET_INFO, GET_LIBRARY, art) and propose cuts (cache library on the phone by a version tag, bigger fragments). This is the multiplier P2 cannot fix. Relate to `0tek` | Ada or detective | T2 numbers |

T1 alone fixes the reported symptom (Connect while nothing plays) and is safe
without T2: P1 only runs when no media flows, so the soak's failure mode cannot
occur. T2 must still run before the change ships in a tag.

## 9. Product decisions for Andreas

- **D1 Page hint.** When `hello` bit3 is set: "Bluetooth control is slower while
  music plays. USB is faster." under the connection status. **Recommend yes**, one
  line, no modal.
- **D2 Phone refuses the slow link while streaming.** (a) Drop the phone link to
  protect audio, (b) keep it and let audio drop. **Recommend (a):** headphones are
  for meetings; the page shows why and can reconnect once streaming stops.
- **D3 Connect burst while streaming.** Allow P1 for up to ~8 s at session start
  even while streaming, accepting audible skips, to load the page fast. **Recommend
  no for now**: soak D is ~15 drops/s at LDAC 990, and T5 (fewer round trips) is the
  sustainable fix. Revisit after T2/T5 numbers.
- **D4 No activity tier** (3.1). **Recommend accept**; the 90 s idle watchdog covers it.

## 10. Debt notes

- Quick path rejected: just lowering the constants to 45 ms. That reintroduces the
  arm D failure (~15 drops/s) for every user who opens the page while listening.
- Quick path accepted: lat 0 in P2 before T2 measures it. Contained (one constant),
  reversible, and E2's 5 Hz writes already kept the peripheral awake most events.
- The real long-term cost driver is protocol chattiness (T5), not params. With
  ~30 round trips per Connect, even a perfect P2 is 10-20 s while streaming.
