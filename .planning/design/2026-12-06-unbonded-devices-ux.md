# Unbonded ("needs pairing") devices: on-device UX

Bead: `pico-link-vu67.3` (Uma, UX step; Ruby builds after). Parent design:
`2026-12-06-device-state-export-import.md` sec 6. Vocabulary from the design
of record `2026-08-28-on-device-ui.md` (sec 8 Devices, sec 9 wizard).

## Problem

After a restore (or a link key lost on its own), a `PairedDevice` can have
`bonded = false`: name, LDAC quality and EQ assignment kept, but no link key.
The headphones do not know this dongle, so the only way back is a pairing they
accept, and they accept it only in pairing mode. Today such a row says `Paired`,
A pages it, and it fails with copy that blames the wrong thing
(`Remove dongle from paired list`).

Goal: the row says plainly what it needs, A walks the user through the one
thing only they can do, and nothing at boot looks broken.

## Decisions in one place

1. Row sublabel `Needs pairing` instead of `Paired`. Neutral colour, no new
   widget API. The word does the work; amber or red would read as a fault on a
   state the user caused on purpose by restoring.
2. A on a keyless row does **not** page straight away. It opens the pairing
   wizard at a new first phase, **Re-pair prompt** (put them in pairing mode,
   then A). One extra press, and it is the press that makes the attempt work.
   Paging first would fail every time the user had not already guessed to
   enable pairing mode, with a 6 s+ wait before it did.
3. After A in that prompt, it is the existing connect flow (phases 4-6:
   Connecting / Pairing / Setting up audio / Negotiating codec), with failure
   copy for this context and a success subline confirming that settings carried over.
4. Boot: keyless devices are never paged. No Home special case, no fault-strip
   entry, no "Couldn't reconnect". Home shows its ordinary disconnected
   state.
5. No device page for a keyless device. The page is reachable only for the
   connected device (Devices A on the connected row, Home Y), and a keyless
   device cannot be connected. That stays as it is.
   *Superseded 2026-12-08 (`pico-link-zl75`, user decision):* Y on the Devices
   list opens any saved device's page, keyless included. Its X reads `pair` and
   opens the same pairing-mode prompt as A on the list.

## Flow

```
Devices list
  [row: Sony WH-1000XM5 / Needs pairing]  rail A "pair", X "forget"
     --(A)--> Pair headphones wizard, phase 0: Re-pair prompt
                 --(B)--> back to Devices (nothing sent)
                 --(A)--> Connect(addr) queued; phase 4 Connecting steps
                             1 Connecting  2 Pairing  3 Setting up audio  4 Negotiating codec
                             --(6 s no answer)--> Not responding / Still trying (n)
                             --(success)--> Connected / Settings kept   (auto-dismiss ~2 s)
                             --(failure)--> re-pair failure copy (table below)
                                              X retry (retryable) / B back
     --(X)--> existing Forget confirm, unchanged
```

The keyless row keeps its MRU position (no "unbonded go last" re-sort): rows
that jump when a flag flips break the "recognise it by position" rule in design
of record sec 8. A successful re-pair bumps `mru_seq`, so the device moves to the
top as it does after any connect.

## ASCII sketches (240x240, rail on the right, ~206 px content)

Devices list, after a restore with one headphone already re-paired:

```
+----------------------------------+---+
| Devices                          |   |
+----------------------------------+ A |
| > Sony WH-1000XM5                |pair
|   Needs pairing                  | B |
|   Pixel Buds                     |back
|   Connected                      | X |
|   Desk Cans                      |forget
|   Needs pairing                  | Y |
|   + Pair new headphones          |   |
+----------------------------------+---+
```
(The connected row stays pinned first in the real ordering. Shown out of order
here only to fit the sketch.)

Re-pair prompt (wizard phase 0):

```
+----------------------------------+---+
| Sony WH-1000XM5                  | A |
+----------------------------------+pair
|                                  | B |
|      Put in pairing mode         |back
|      Then press A to pair        |   |
|                                  |   |
+----------------------------------+---+
```

Failure, headphones not in pairing mode:

```
+----------------------------------+---+
| Sony WH-1000XM5                  | X |
|                                  |retry
|        Pairing refused           | B |
|     Put in pairing mode first    |back
+----------------------------------+---+
```

The 320x240 custom board uses the same strings. It has more width, so
everything that fits on 240 fits there. The rotary encoder produces the same
Up/Down NavIntents as the joystick; nothing here depends on the d-pad.

## Exact strings

All lengths are at or under strings already proven to fit the same font slot
on the 240 face. Headlines use `font::name` and are compared with
`No headphones found` (19 chars). Sublines use `font::username` and are compared
with `Remove dongle from paired list` (30 chars).

| Where | Element | String | Colour |
|---|---|---|---|
| Devices row (keyless, not connected) | sublabel | `Needs pairing` | default sublabel (unchanged) |
| Devices row (keyless) | rail A verb | `pair` (`Verb::Pair`) | - |
| Forget picker row (keyless) | sublabel | `Needs pairing` | default |
| Re-pair prompt | screen title | device label (`paired_device_label`) | - |
| Re-pair prompt | headline | `Put in pairing mode` | `TEXT_PRIMARY` (calm) |
| Re-pair prompt | subline | `Then press A to pair` | default |
| Re-pair prompt | rail A | `pair` | - |
| Success (not degraded) | headline / subline | `Connected` / `Settings kept` | `STATUS_SUCCESS` |
| Success (degraded) | unchanged | `Connected` / `Using a fallback codec` | `STATUS_WARNING` |
| Fail: Timeout | headline / subline | `No response` / `On and in pairing mode?` | `STATUS_ERROR` |
| Fail: Rejected | headline / subline | `Pairing refused` / `Put in pairing mode first` | `STATUS_ERROR` |
| Fail: NoA2dpSink, NeedsPin, RadioError | unchanged | existing `failure_text` | `STATUS_ERROR` |
| Not responding | unchanged | `Not responding` / `Still trying (n)` | `STATUS_WARNING` |

`Settings kept` appears only when the connect target was a keyless record when
the attempt **started** (see Handoff). An ordinary connect to a bonded device
keeps the plain `Connected`.

Why these words: "pair" rather than "re-pair" or "repair" (a 6-char rail budget,
and on a dim screen "repair" reads as "fix"). "Needs pairing" names the remedy,
not the cause. The user does not need "link key" or "bond" to act. "Settings kept"
answers the one worry a migrating user has at that moment: did my EQ survive?

## Boot and Home

- The auto-reconnect target filters to bonded devices (parent design sec 6). If no
  bonded device exists, nothing is paged and Home shows the existing
  disconnected hero (`NO LINK`, A `devs`). That is the same screen as
  "headphones are off", which is an honest description of the state and not
  an error message. Do not add a Home state for this. The user finds `Needs
  pairing` one press away on Devices.
- No fault-strip entry and no state 9 "Couldn't reconnect". No attempt was
  made, so there was no failure to report.
- If the user wants a nudge, it can come later as a Home subline. Out of
  scope here.

## Edge cases

| Case | Behaviour |
|---|---|
| Headphones on but not in pairing mode | Page succeeds, auth refused → `Pairing refused` / `Put in pairing mode first`, X retries. Record stays keyless. |
| Headphones off / out of range | 6 s → `Not responding / Still trying (n)`, then `No response` / `On and in pairing mode?`. |
| B at any phase | Aborts back to Devices, same as today. Record unchanged. |
| Re-pair from "Pair new headphones" scan instead | Same connect path. If the address matches a keyless record, success shows `Settings kept` too. No scan-list hint on device: the sublabel slot holds the signal bars. |
| Same-board restore, headphones still hold an old key for our address | Usually pairs anyway (they accept the new SSP). If refused, `Put in pairing mode first` is still the right first remedy. The `Remove dongle from paired list` advice stays on the bonded path, where a stale key on the headphones' side is the likely cause. |
| BTstack drops a key later (auth failure on a bonded device) | That attempt shows the existing bonded copy (`Pairing refused` / `Remove dongle from paired list`), which is correct for it. Once `bonded=0` arrives, the row reads `Needs pairing` and the next A goes through the prompt. |
| Key dropped during a boot auto-reconnect chase | The chase must stop when its target becomes keyless. Rejected is retryable, so without this it would keep paging a device that cannot authenticate. |
| Stale `bonded=1` before the echo | Row still says `Paired`, and A pages directly. If the headphones happen to be in pairing mode it works. Otherwise the bonded failure copy shows. Harmless, and closed by the C echo below. |
| 8-device cap reached by restored keyless entries | The forget picker shows `Needs pairing` so the user can drop an entry that is not working on this board. |
| Forget a keyless device | Existing X → confirm. Presets are global, so only the assignment goes. |

## Handoff

**Fern:** nothing new in the framework. Reused as-is: `ListItem::with_sublabel`,
`Verb::Pair`, `MessageView` (headline + one subline), the wizard's
phases-replace-never-push screen, `ConfirmView` for forget.

**Ruby (core):**
- `DevicesListView::build_items`: sublabel `Needs pairing` and `Verb::Pair` when
  `!device.bonded && Some(addr) != connected_addr`. Fold `bonded` into
  `projection_key`, or the row never updates (see the memory note "damage keys must
  fold only what is drawn": the projection key must fold everything read).
- Activation for a keyless row: set `WizardPhase::RepairPrompt { addr }` and
  push the wizard (no `Command::Connect` yet). In that phase, A (activation
  `Verb::Pair`) runs the existing `connect(..)` + `connecting_pending`, and B is
  the existing wizard abort.
- Carry `repair: bool` (target keyless when the attempt began) into
  `Connecting`/`NotResponding`/`Failed`/`Succeeded`. Do not look it up at
  render time, because the echo flips `bonded` mid-flow. `failure_text(reason,
  repair)` and the `Settings kept` success subline key off it.
- Forget picker: same sublabel rule.
- Auto-reconnect: the boot target filter (parent sec 6), plus `poll_auto_reconnect`
  drops the chase when its target is keyless.
- Headless screenshots at zoom on both faces (240 and 320): Devices with mixed
  rows, prompt, both re-pair failures, `Connected / Settings kept`. Check the
  subline `On and in pairing mode?` and the headline `Put in pairing mode` for
  overflow. They are within the proven lengths, but character widths vary.

**Ada / C (request, not a UX decision):** re-push `PairedDeviceUpserted` for the
address after a `ConnectFailed(Rejected)` or a link-key deletion, so `bonded`
flips right away instead of on the next unrelated write. That removes the
staleness risk in parent sec 11 from the user's view.

## Decision for Andreas

**Boot target when the most-recent device is keyless.** Parent sec 6 pages the
most recent *bonded* device. The design of record (sec 6.1) says "MRU device
only, never silently hop". These conflict in one case: the device you used last
lost its key, and the dongle boots into an older pair of headphones.
Recommendation: **keep the bonded filter.** In the restore case, keyless devices
were never used on this board, so the "last used here" device is the bonded
one. The key-drop hop is rare. The alternative (page nothing if the MRU device
is keyless) would also stop a board's own headphones auto-connecting after an
import whose entries rank above them.
