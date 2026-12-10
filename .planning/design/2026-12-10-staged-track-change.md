# Staged track change (bead pico-link-cd5x)

Author: Fern (design), 2026-12-10. Placed by the orchestrator. Requested by Andreas:
on a track change the title/artist update first, the art goes blank, then the new art
arrives. Andreas proposed holding the title/artist change until the art is ready.

Old behaviour (deliberate): `core/src/app/now_playing.rs:783` drops `ready` on a new
track id; rule in `2026-12-06-now-playing-ui.md` ~:308/:369 "old art never beside a new
title". Art transfer is now ~240 KB/s (24wp.28), so the gap is helper fetch + 250 ms
poll + wire, not wire alone.

## Design

Staging lives entirely inside `NowPlaying`. No protocol, helper, FFI/ABI, C or web change.

### State
- `track` stays the incoming (newest) TRACK; wire validation and the status snapshot keep using it.
- New `staged: Option<Staged { shown: Track, first_at: Instant, track_at: Instant }>`.
- `ReadyArt` gains `pub track_id: u32`.
- Display accessors `lines()`, `track_id()`, `art_declined()` return the shown track
  (`staged.shown`, else `track`). New `incoming_track_id()` for protocol and tests.
- `track_id()` must be the SHOWN id: it folds into paint keys at `idle_view.rs:252` and
  `art_field.rs:242`; returning the incoming id would rebuild the art field on staging.

### Invariants
- I1 pairing: `ready_art()` is `Some` only if `ready.track_id == track_id()` (shown).
- I2 atomic swap: `lines()`, `track_id()`, `ready_art()` change in the same put/tick call.
- I3 bounded lag: shown differs from incoming for at most `STAGE_HARD` from `first_at`.
- I4 wire truth: STATE / ART_BEGIN / ART_NONE validate against incoming; status byte 34
  `art_have_track_id` is nonzero only when `ready.track_id == track.id`.
- I5 live fields: play state, position, duration, `play_since` follow incoming, no delay.
- I6 quiet window: entering the window changes no paint key except progress.

### TRACK with a new id (extract the Track arm to `fn on_track`)
1. As today: `abort_rx()`, `anchor = None`, `duration_ms = None`, `track_id_seen = id`.
2. `stage = art_will_follow && wanted.is_some() && (staged.is_some() || block_visible(now))`, evaluated before mutating.
3. If staging: `staged = Some { shown: current shown, first_at: existing or now, track_at: now }`, `track = new`, `ready` untouched.
4. Otherwise: `track = new`, then `settle()` (today's behaviour).
5. Edge: new id equals `staged.shown.id` -> unstage and keep `ready`.

`fn settle()`: `staged = None; if ready.track_id != track.id { ready = None }`.

TRACK with the same id as incoming: corrects `track` text only; if `art_will_follow` is now false, `settle()`.

### What ends the window
| Trigger | Function | Result |
|---|---|---|
| Art for incoming commits | `end_art` | new `ready` with `track_id`, `staged = None`, `ArtCommitted` as today |
| ART_NONE | ArtNone arm | `settle()`, tile |
| `art_will_follow = false` | `on_track` | `settle()`, tile |
| No receive open and `now - track_at >= STAGE_SOFT` (1500 ms) | `tick` | `settle()`; a later commit shows art as today |
| `now - first_at >= STAGE_HARD` (3000 ms) | `tick` | `settle()`; open receive NOT aborted |
| `wanted` changes | `set_art_wanted` | `settle()` |
| CLEAR, new nonce, lease expiry, link lost | `clear_track` | `staged = None` |

- Two timers: 320x240 RGB888 is ~230 KB, ~1 s of wire alone, so a flat 1.5 s would fire
  just before the commit (lag then blank). An aborted/rejected receive closes `rx`, so the
  soft rule takes over.
- Second change while staged: restage. Earlier receive aborted (existing `AbortRx`), shown
  stays the ORIGINAL old track, `first_at` kept, `track_at` reset. Intermediate tracks never shown.
- Helper dies mid-window: soft timeout swaps at 1.5 s, lease expiry clears at 3 s (unchanged).
- `end_art` dedupe: `ArtUnchanged` additionally requires `ready.track_id == track.id`
  (today only implied by the comment at :899, which staging makes false).

### Held vs live
- Held: title, artist, art, shown id.
- Live: play/pause glyph, paused dim, position, duration, bar.
- Volume, mute, toast, meter, codec, status bar are not in `NowPlaying` (`mod.rs:1704-1711`).
- Cost: the bar restarts under the old title for up to the window (Uma may prefer hiding
  the bar while staged; model can expose `is_staged()`).

### Dirty gating
- `drawn_eq` (:575) compares the whole struct incl. `rx`, so every art chunk marks the
  model changed today. Change to a drawn projection: shown track, `ready`, `play`,
  `play_since`, `anchor`, `duration_ms`, `wanted`, `host`, `helper_nonce.is_some()`,
  `last_seen.is_some()`.
- The timeout swap reaches the app through the existing `sync_now_playing_from` after
  `np.tick` (`ui-ffi/src/lib.rs:828-842`), same route lease expiry uses.

### Other surfaces
- ui-ffi: no code change (`np_sync_view`, `np_idle_art` key on `ready_art()`).
- C, helper, web: no change (web has no now-playing card using this model).
- Emulator/headless: `art_preview.rs:165` single-TRACK scenario never stages; a future
  multi-track scenario must call `np.tick(now)` inside `with_now_playing`; do NOT add np
  ticking to `App::tick`.
- Fade on swap: NOT in this bead (needs the old buffer readable after commit; the view
  contract forbids).

## Rule amendments (intent kept: old art never beside a new title)
- `2026-12-06-now-playing-ui.md` sec 2.4 (~:308) and 2.5 (~:369): replace "cleared immediately"
  with "previous title, artist and art stay together until the new art is ready, the helper
  says there is none, or the hold times out (1.5 s without a transfer, 3 s at most); then all
  three change in one repaint. Play state and progress follow the new track at once."
- `2026-12-06-now-playing-protocol.md` sec 5 TRACK row: "the display may hold the previous
  title+art as a pair until the new art commits (bounded, device-side)".
- Code comments at `now_playing.rs:899-900` and `ui-ffi/src/lib.rs:4990-4991`.

## Tests (each names the mutation it kills)
In `core/src/app/now_playing_tests.rs`:
1. `staged_track_holds_old_title_and_art` - kills not staging.
2. `commit_swaps_title_and_art_in_one_call` - kills text early / art late.
3. `art_none_swaps_to_new_title_with_no_art` - kills ART_NONE leaving old art.
4. `no_art_follow_track_swaps_at_once` (new id with flag 0, and same-id correction to flag 0 while staged).
5. `soft_timeout_swaps_when_no_receive_is_open` (held at SOFT-1 ms, swapped at SOFT).
6. `open_receive_extends_hold_to_hard_cap` (`rx_progress()` still `Some` after) - kills flat timeout and abort-on-timeout.
7. `restage_keeps_original_shown_and_first_deadline`.
8. `state_is_live_while_staged` (STATE for the old id is `NotCurrentTrack`).
9. `status_never_claims_old_art_for_the_incoming_track` (byte 34 is 0 while staged).
10. `no_dedupe_across_tracks_while_staged`.
11. `clear_hello_lease_and_wanted_change_end_the_window` (table).
12. `not_staged_when_block_hidden_or_art_off`.
13. `pairing_invariant_fuzz` - random put/chunk/tick, assert I1 and I3 after every call.
14. `drawn_eq_ignores_receive_progress_and_staging`.
In `core/src/app/invariants.rs`:
15. `staged_track_change_repaints_nothing_but_progress` (Split and Cover) - kills `track_id()` returning incoming.
16. `staged_swap_is_one_repaint`.
17. Home field-ground variant of 15.
In `ui-ffi/src/lib.rs` tests:
18. `staged_track_keeps_the_art_view`.
Amend: `new_track_detaches_art_and_position_same_id_is_text_correction` (:331),
`a_new_track_never_dedupes_against_the_old_tracks_art` (:779).

## Risks / open
- Timeouts proposed, not measured. Need TRACK-to-commit over ~20 changes per face size.
- Bar under the old title: live chosen; hiding is Uma's call.
- Skip responsiveness: title can lag a skip by up to 3 s when art is slow; lower `STAGE_HARD` if disliked.
- Same-album changes: follow-up (cross-track dedupe, drop `track_id` from art keys).
