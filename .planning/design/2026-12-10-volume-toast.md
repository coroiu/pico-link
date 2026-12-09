# Volume toast

**Date:** 2026-12-10 · **Author:** Uma (UX) · **Bead:** `pico-link-chfv`
**Status:** Proposed. Desk design: nothing built, nothing run, no hardware round.

**Builds on:**
- `2026-09-07-volume-on-display.md` (volume is a setting, it lives in the status
  line; the OUT meter reads pre-gain PCM; wake policy by source, section 5).
- `2026-12-08-design-language.md` and `2026-12-08-field-impl.md` (Field: lift,
  ink levels, status line).
- `2026-09-06-damage-rect-render-and-partial-blit.md` and
  `2026-12-10-compose-speed.md` (damage-key rules 3.4, the consumer test 3.5,
  the measured frame table section 4, the device protocol section 5).

Every figure is tagged **measured** (source given), **read** (from source,
file:line) or **est.** (my arithmetic). Text widths are all est.: no build was
run. Ruby measures them before fixing a constant.

## 0. Answers in ten lines

1. The toast is **not a floating card over content. It is the top 24 rows**:
   the status line's own region on navigator screens, and the same rows
   (`bar_rect`) in the album views. A lifted pill sits in that strip.
2. Why: that strip is already an independently keyed, independently damaged
   region on both render paths. A toast frame is a 24-row frame, which is
   measured on the custom board at 3.1 ms render + 4.4 ms blit = 7.5 ms. No new
   framework, no overlay layer, no content repaint to restore what was under it.
3. Shown wherever the volume is not already on screen: every navigator screen
   except Home's status face, and the album views with STATUS BAR Off.
4. Content: `VOL`, the number, a 3 px bar. The bar is the volume setting, not a
   signal level, and Home already draws the same thing during a step. Honest.
5. Muted and zero use Home's words exactly: `MUTED ON THE COMPUTER`,
   `MUTED ON THE HEADPHONES`, `VOLUME AT 0`, in amber, no number, no bar.
6. Hold 1500 ms from the last change (`VOLUME_STEP_SHOWN_FOR`, reused). A new
   step resets the hold and redraws in place. It never slides again.
7. Motion: 3 positions in (0, 33, 66 ms), 2 positions out. Two extra 24-row
   frames per appearance in, one out. Time-driven: a late frame skips a
   position. Built as its own bead so it can be dropped to a cut (D2).
8. The toast never wakes the panel and never touches the idle timer. Wake stays
   with the 2026-09-07 source rules.
9. Two behaviour changes ride with it in the album views: the knob changes
   volume in place when STATUS BAR is Off (today it wakes and drops the turn),
   and a headphone-dial change stays in the view (today it wakes to Home).
10. Risks: the album-view strip cost is unmeasured; a lift inside the art rect
    and a pill clipped by the panel top are untested paint cases (Questions for
    Fern, section 9).

## 1. Which screens

"Shows volume" means: the volume number is on screen at rest, without a toast.

| Surface | Shows volume today | Toast |
|---|---|---|
| Home, status face | Yes: status line `VOL 62`, and the step takes the hero number with a bar for 1.5 s (`hero.rs:571`, `:610`) | **No** |
| Home, menu face | No (`home.rs:709` contributes no volume) | Yes |
| Devices | No | Yes |
| Device page | No | Yes |
| Pickers (codec, LDAC quality, effect, settings pickers, effect editor picker) | No | Yes |
| Settings, Settings > Now playing | No | Yes |
| Effects list, effect editor | No | Yes |
| Why page | No | Yes |
| Pairing wizard | No | Yes |
| Confirm dialogs (forget, delete), message screens | No | Yes |
| Album view Cover / Split / Text, STATUS BAR On | Yes: `IdleBar.volume` (`idle_bar.rs:24`) | **No** |
| Album view Cover / Split / Text, STATUS BAR Off | No (a `MUTED` label only, `idle_view.rs:173`) | Yes |
| Album view with no track content (`idle_view_content` is `None`) | Nothing is drawn at all | No (Q5) |
| Updater screen (`updater_screen.rs`) | No | **No**: not a listening state, and its strip is not the navigator's |
| Panel blank (screensaver Off tier) | - | Nothing is rendered; see 3.5 |

Rule in one line, and the only eligibility test the code needs:

> Toast unless the app is on Home's status face, or in the album view with
> STATUS BAR On, or in the updater.

`App` already has both predicates: `on_home_status_face()` and
`volume_in_view()` (`app/mod.rs:1337`). No per-screen list to maintain.

Only Home's status face and the album view take volume input from the knob or
Up/Down. On every other navigator screen the knob moves focus, so a toast there
is always a host or headphone change.

## 2. Look

### 2.1 Geometry

One strip, rows 0..24, full panel width, on both panels and both render paths.
Inside it, one pill.

| | 240x240 | 320x240 |
|---|---|---|
| Strip | 240x24 at (0,0) | 320x24 at (0,0) |
| Pill, at rest | 140x18 at (50,4) | 180x18 at (70,4) |
| Pill radius | 6 px | 6 px |
| Left pad | 10 | 10 |
| `VOL` label slot | 22 wide | 22 wide |
| Gap | 5 | 5 |
| Number slot (right-aligned) | 24 wide | 24 wide |
| Gap | 9 | 9 |
| Bar track | 60x3, rows 11..14 of the strip | 100x3, rows 11..14 |
| Right pad | 10 | 10 |
| Text baseline | strip row 17 (the status line's `BASELINE`) | same |

**Amended 2026-12-09 (T2, Andreas' review of the prototype renders):** the pill
has a 4 px top margin and is 18 rows tall (rows 4..22), so the strip stays
24 rows (a 28-row strip would overlap the first content row and cost more per
frame). Radius 6 px, rendered at 2x beside the Home card's 10 px: 5 looked
tight on 18 rows, 6 reads as the same family. On the 240 panel the two long
muted phrases do not fit the pill (usable 120 px), so it shows `MUTED`; the
320 panel shows the full phrases. No widening step: `MUTED` replaces it.

- The number slot is fixed width and right-aligned so the bar never shifts
  between `9`, `62` and `100`.
- The baseline is the status line's, so on the swap the text does not jump
  vertically.
- On 240 the pill is 140 wide so that it clears the MIC chip (x 198..228) by
  8 px. The MIC chip is a privacy indicator and is the one status element that
  stays drawn while the toast is up, in its usual place.
- Everything else in the status line (title, crumb, readout, battery, link
  rune, status dot) is **not drawn** while the toast is up. Half a title beside
  a pill is worse than no title for 1.5 s.

### 2.2 Paint

| Element | Paint |
|---|---|
| Pill fill | `Paint::Lift(Lift::Selected)` (ink at 11%), the same lift a selected row uses |
| Pill ring | 1 px, ink at 35% (the codec chip's `CHIP_RING_ALPHA`), so the pill holds its edge over a bright cover |
| `VOL` | `Role::Micro`, ink `HINT` (as the status line) |
| Number | `Role::MetaStrong`, ink `VOLUME` (90%) (as the status line) |
| Bar track | ink `TRACK` (16%), radius 1.5 px |
| Bar fill | ink `PRIMARY`, width `percent * track / 100`, at least 2 px when percent > 0 |
| Muted / zero text | `Role::Micro`, `ink::WARN` at `PRIMARY`, centred in the pill |

Over the navigator's field the lift reads as a Field card. Over Cover art a lift
key resolves to the lifted ground, not lifted art (compose-speed 2.4: "a lift
key inside it is the ground's"), so the pill is the dark blurred field plus 11%
ink: a smoked card on the picture. One paint for every surface. Fallback if
Fern rules the lift-in-art case unsound on either path: `Paint::Ink` of the
scrim colour `[6,6,8]` at 88% in the album views only.

No accent colour. The accent means "live link" and "focus"; a volume number is
neither.

### 2.3 Content states

| Model | Pill shows |
|---|---|
| not muted, percent > 0 | `VOL` + number + bar |
| muted, source Host | `MUTED ON THE COMPUTER` |
| muted, source Sink or Device | `MUTED ON THE HEADPHONES` |
| not muted, percent 0 | `VOLUME AT 0` |
| `volume` is `None` | no toast, ever |

- The words are `Silenced::label()`'s (`hero.rs:320-322`). The toast calls that
  function; it does not hold its own strings.
- The source is shown only in the muted words, as on Home. A normal toast never
  says who changed the volume (2026-09-07 section 3: the value is the same
  value whoever set it).
- No `%` sign: the Field status line dropped it (`status_bar.rs:59`).
- Fit rule for the two long phrases (23 and 21 characters, est. 145-180 px in
  `Micro`): (1) the phrase in the standard pill; (2) if it does not fit, the
  pill widens symmetrically up to the room it has (strip minus 8 px each side,
  and minus the MIC chip when it is live); (3) if it still does not fit, the
  word `MUTED` alone. State word before remedy clause, the 2026-09-07 rule.
  Never an ellipsis.
- macOS sends mute and 0 together, so a host slider at the bottom arrives as
  muted and shows `MUTED ON THE COMPUTER`. `VOLUME AT 0` is the headphone dial.

### 2.4 The bar and the pre-gain rule

The rule from 2026-09-07 is: the OUT meter shows pre-gain PCM, so nothing may
make it look scaled by volume, and a volume bar must not sit beside it on the
same axis. Checked against the toast:

- The toast's bar is the setting, labelled `VOL`, beside its own number.
- Home already draws exactly this during a step (`Slot::VolumeBar`,
  `hero.rs:823`), in the meter's place, with the meter hidden.
- In the album views the level meter is at row 165 (Cover) or under the tile
  (Split), more than 100 rows from the strip and a different shape (two
  segmented rules). No shared axis.

Decision: **keep the bar.** It costs nothing (same 24 rows) and gives direction
and extent at a glance; the number gives the exact value.

### 2.5 ASCII

320x240, Devices screen, toast at rest:

```
+--------------------------------------------------------------+
|            ( VOL  62  ========------------ )                  |  rows 0..24
|                                                          .---.|
|  Headphones                                              | A ||
|  [ WH-1000XM5                         Connected ]        '---'|
|    Pixel Buds                                                 |
```

240x240, Cover view, STATUS BAR Off, muted on the computer:

```
+----------------------------------------------+
|     ( MUTED ON THE COMPUTER )                |  rows 0..24, over the art
|                                              |
|                 (album art)                  |
```

Mic live, 240:

```
|     ( VOL  62  =====------- )        [MIC]   |
```

## 3. Timing and behaviour

### 3.1 What one toast frame costs

| Frame | Custom board, idle | Source |
|---|---|---|
| Full frame, 240 rows | 50-57 ms | measured, compose-speed section 4 |
| Focus move, 68 rows | 23.5-24.3 ms | measured |
| Status line change, 24 rows | 3.1 + 4.4 = **7.5 ms** | measured, compose-speed 3.1 |
| Toast frame on a navigator screen, 24 rows | 8-9 ms | est.: the row above plus about 1 ms for 2,800-3,600 lifted pixels at +60 cycles/px |
| Same under LDAC | at most 13-15 ms | est.: CPU share x1.72, an upper bound taken from the other board |
| Toast frame in an album view, 24 rows | **unmeasured** | est. 6-12 ms. Wire is 23 KB = 2.5 ms; the art rows take the expand path |
| Pimoroni, 240x240, 565 in place | **unmeasured** | est. about a tenth of its full frame |

A toast frame is one seventh of a full frame. A design that repainted 240 rows
per step would cost 50-57 ms per knob detent and is rejected.

### 3.2 Motion

The Field language says "cuts only, no slides or fades". Andreas asked for a
slide. Proposed: the cheapest motion that still reads as "came from the top",
and the first sanctioned motion in Field.

| Phase | Time from appearance | Pill top row | Readable |
|---|---|---|---|
| Enter 1 | 0 ms | -12 (8 rows showing) | no |
| Enter 2 | 33 ms | -4 | yes |
| Rest | 66 ms | 2 | yes |
| Exit 1 | hold end | -8 | partly |
| Gone | hold end + 33 ms | status line back | - |

- Cost against a cut: 2 extra 24-row frames in, 1 out. About +17 ms of core 0
  spread over 66 ms on entry, +8 ms on exit (est., idle); at most +30 and
  +15 ms under LDAC (est., upper bound).
- The value is readable 33 ms after the first step. Acceptable; a cut would be
  0 ms.
- **The phase is a pure function of the clock**: `phase(now, appeared_at,
  last_change_at)`. A frame that arrives late draws the position for its own
  time. The animation never queues, never stretches, and under load degrades
  to a cut by itself.
- Each position is a full redraw of the cleared strip, as every region repaint
  is (anti-aliased paint is not idempotent, rule 5).
- No easing table, no fade, no alpha ramp.

### 3.3 Hold and repeats

- Hold: 1500 ms after the last change, the existing `VOLUME_STEP_SHOWN_FOR`.
  One constant for Home's step and the toast.
- A change while the toast is up (any phase, including Exit 1): the hold
  restarts, the pill is drawn at rest with the new value, **no second slide**.
  One 24-row frame per rendered change.
- A fast knob spin: the model holds the latest value; each rendered frame shows
  it. Steps are never queued for display.
- Host and knob (or headphones) changing at once: last reading wins, one toast,
  one value. No stacking, no second pill.
- A reading that changes nothing drawn (same percent, same mute) does not show
  or extend the toast. The first reading after connect (`None` to `Some`) does
  not show it either, as with Home's step today (`fold.rs:510`).
- What starts a toast: the drawn percent changed, **or** the mute flag changed.
  Home's `volume_stepped_at` is stamped on percent only and stays that way; the
  toast needs its own two timestamps (section 4.1).

### 3.4 Screen changes while it is up

- The toast is app-level, not screen-level. Push, pop, face toggle, entering or
  leaving the album view: the new surface draws the toast in its strip if it is
  eligible and the hold is still running. Those frames are full repaints anyway.
- No re-slide on the new screen: the phase is time-based and carries over.
- Arriving on Home's status face (or an album view with the bar On): the toast
  is gone at once; Home's own step display continues from the same event.

### 3.5 Screensaver, dim, blank

The toast draws. It never changes the power tier and never extends the idle
timer. All of that stays with 2026-09-07 section 5:

| Tier when the change arrives | Host | Headphones | Into muted / 0 |
|---|---|---|---|
| Active, navigator | toast | toast | toast (amber) |
| Dimmed | toast on the dim panel, timer not extended | wakes to full, toast | toast, stays up dim |
| Blank | no wake, nothing rendered, the toast expires unseen | wakes to full; the wake frame is full and shows the toast at whatever phase its clock says | blank to dim, toast at rest |
| Album view, bar Off | toast, view stays | **toast, view stays** (change, D4) | toast, view stays; the view's own `MUTED` label remains after |
| Album view, bar On | bar number | bar number, view stays (change, D4) | bar shows `MUTE` |

Knob or Up/Down in the album view with the bar Off: **applied in place, toast,
view stays** (change, D3). Today the turn wakes the display and is dropped
(`ui-ffi/src/lib.rs:728-737`, `app/mod.rs:1337`).

### 3.6 After a muted toast leaves

On the album views the layout's own `MUTED` label stays. On navigator screens
other than Home nothing does. Proposed follow-up (D5): those screens' status
line shows the amber `MUTE` or `0` in the right cluster while silenced, and
nothing while the volume is normal. "Normal is quiet, abnormal is loud."

## 4. Architecture (for Fern)

No general overlay layer. Two existing keyed regions each learn one more thing
to draw.

### 4.1 State: in `App`, never in a widget

- `BtModel` gains `toast_appeared_at: Option<Instant>` and
  `toast_changed_at: Option<Instant>`, stamped in `App::on_volume_changed`
  (`fold.rs:506`) when the drawn percent or the mute flag changed and the old
  value was `Some`. `toast_appeared_at` is set only when no toast was live at
  that instant.
- `App::volume_toast(now) -> Option<VolumeToast>`: `None` when not eligible
  (section 1) or outside the lifetime. Otherwise the **drawn form**:

```
VolumeToast { offset_rows: i8, body: ToastBody }
ToastBody::Level { percent: u8, fill_px: u16 }  |  ToastBody::Words(&'static str)
```

- Widgets do not survive frames; this follows rule 4 of compose-speed 3.4.
- `App` adds the toast's next phase boundary to `next_redraw_at` on both render
  paths (`app/mod.rs:1448` and `:1620`), the way `hero.redraw_after` does for
  Home's step.

### 4.2 Navigator screens: the status line region

- `RenderCtx` carries the toast (`with_volume_toast`), as it already carries
  `mic_live`: an app-wide fact, not a widget's.
- `StatusBarContent` gains `toast: Option<VolumeToast>`. `draw_status_bar`
  draws the pill and the MIC chip when it is `Some`, and the normal line
  otherwise.
- `status_bar_key` with a toast folds **only**: a toast discriminant,
  `offset_rows`, the body (number text and `fill_px`, or the words), the pill
  width class, `mic_live`. It does **not** fold title, crumb, readout, battery,
  status or link: they are not drawn. A battery change under the toast must
  cost zero rows; that is a test (5.2).
- Nothing else changes. Slot 0 is already `PaintPlan::whole(chrome.title, ..)`
  (`screen.rs:489`), so a key change damages rows 0..24 and
  `Screen::render_over` clears and redraws them. **Restoring is the same
  mechanism in reverse**: the key returns to the status line's and the strip is
  redrawn. No content widget is involved in either direction.
- The rail overlaps rows 16..24 of the strip and draws nothing there; its
  redraw is already inside the measured 3.1 ms.

### 4.3 Album views: one more keyed band

- `IdleViewContent` gains `toast: Option<VolumeToast>`; `IdleKeys` gains
  `toast`; the region is `bar_rect(w)` (rows 0..24). It joins the `regions`
  array in `render_bands` (`idle_view.rs:281`).
- The toast key is its **own** key. It must not reach `keys.art` or
  `static_key`: `keys.art` already folds `bar.is_some()` because the bar moves
  Split's tile, and anything folded there repaints all 240 rows.
- The toast is drawn last in `draw()`, behind `c.needs(rect)`.
- **Restoring**: the band is cleared to key pixels and the layout is redrawn
  clipped to it (`idle_view.rs:298-304`). Art comes back from the compositor at
  blit time on the 666 path, or from `compose_565` over the band on a 565
  panel. No art copy, no saved pixels.

What sits under the strip in each layout, bar Off:

| Layout | Under rows 0..24 | Cost concern |
|---|---|---|
| Cover | plain art keys (no head scrim without the bar) | none expected; unmeasured |
| Split, 320 | field; the tile's top 10 rows (it starts at row 14, x 14..178) with its rounded corners and ring | the tile's edge row goes through `framed()` (16 samples per edge pixel), about 170 px per frame: small |
| Split, 240 | the same tile edge, plus the top of the codec column (row 18) | as above; a codec change in the same frame merges into the band |
| Text | field or flat ground | none |

So the art band does **not** make the toast expensive, provided the toast key
stays out of the art key. That is the single thing to get right here.

### 4.4 Input and idle policy (album views)

- D3: `volume_in_view()` no longer requires STATUS BAR On. `view_volume_input`
  then consumes knob and Up/Down batches in every album view.
- D4: in `pl_ui_event`'s volume arm (`ui-ffi/src/lib.rs:3032`), a non-host
  reading while in view no longer calls `on_input`; the muted / zero floor is
  unchanged.
- Both exist twice: the FFI (`ui-ffi/src/lib.rs:728`, `:3032`) and the emulator
  loop (`core/src/run.rs:887`). The firmware does not run `run.rs`. Both are
  changed and both are tested.

### 4.5 What is deliberately not built

- A floating card over content (rows 24 and below). It needs a real overlay
  layer: a region that damages other widgets' rows and makes them repaint to
  restore. That is new framework, a cross-region key relationship, and at 40-48
  rows about twice the per-frame cost. See D1.
- Fades. Per-pixel alpha ramps over art are full-cost frames with nothing
  cached.

## 5. Test plan

### 5.1 Pure logic (core unit tests)

- `phase(now, appeared_at, changed_at)` as a table: 0, 32, 33, 65, 66,
  1499, 1500, 1532, 1533 ms; a change at 1400 ms (hold moves, no Enter phase);
  a change during Exit 1 (back to rest); a late first frame at 200 ms (rest).
- Eligibility: one case per row of the section 1 table, through `App`.
- Stamping: percent change, mute change, same-percent level change, first
  reading, `None`.

### 5.2 Keys fold only what is drawn

- With a toast up: changing title, crumb, readout, battery, link or status
  leaves `status_bar_key` equal. Changing percent, mute, offset or `mic_live`
  changes it.
- Album view: showing, stepping and removing the toast leaves `keys.art`,
  `keys.band`, `keys.progress`, `keys.meter` and `keys.codec` equal.
- Two raw levels with the same percent: equal keys, zero rows.

### 5.3 Goldens (PNG at 2x, committed; both 320x240 and 240x240)

Added to `core/tests/support/field_scenes.rs` `SCENES`, so the compose sweeps
and the FNV hashes of compose-speed 2.4 cover them too:

- Devices + toast at 62, at 100, at 7.
- Devices + `VOLUME AT 0`, `MUTED ON THE COMPUTER`, `MUTED ON THE HEADPHONES`.
- Devices + toast + MIC chip.
- Each motion position: -12, -4, 2, -8.
- Home menu face + toast. Home status face with the same event: no toast.
- Cover, Split and Text with STATUS BAR Off + toast, on a bright cover and a
  dark cover fixture. The same with the bar On: no toast.
- Inspect at zoom for: text overflow of the slots, the pill's corners over art,
  the ring, the MIC clearance on 240.

### 5.4 The consumer narrows (the test that matters)

At the FFI, the boundary C consumes, per compose-speed 3.5 level 1. Drive the
real app with `pl_ui_event` (VolumeChanged), `pl_ui_input`, `pl_ui_tick` and
`pl_ui_render_ex`, at 320x240 with `PL_PANEL_CAP_ART666` and at 240x240
without. Assert the summed height of `PlRenderOut.rects` per scripted step:

| Step | Navigator (Devices) | Album view Cover, art supplied, bar Off |
|---|---|---|
| Volume event, first frame | == 24 | == 24 |
| Each further motion frame | == 24 | == 24 |
| Render during the hold, nothing changed | == 0 | == 0 (a progress tick allowed, <= its band) |
| A second step during the hold | == 24 | == 24 |
| Exit frame, restore frame | == 24 each | == 24 each |
| Whole script | **no frame of 240 rows after the first** | **no frame of 240 rows after the first** |
| Battery change during the hold | == 0 | - |

Not a `Screen`-level or widget-level assertion. Those passed while Home never
narrowed.

### 5.5 Incremental equals forced

After every step of the 5.4 script, the framebuffer and the composed 666 rows
equal those of a second app brought to the same state and clock and
force-repainted (`core/src/app/invariants.rs` shape, `:412`, `:451`, `:559`).
The restore frame is the important one: it proves the status line, the Cover
art rows and Split's tile corner and ring come back exactly.

### 5.6 Scheduling and idle policy

- After a volume event the app's next redraw is due within 33 ms; after rest,
  at the hold end; after the restore frame, the toast asks for nothing.
- A second event at 1400 ms: still up at 2800 ms, gone by 2950 ms.
- Host change in the view: tier unchanged. Knob in the view with the bar Off:
  view stays, the step is applied (D3). Headphone change in the view: view
  stays (D4). Blank + host change: still blank, zero frames. Each through the
  FFI and through `run.rs`.

### 5.7 Emulator

Windowed: a key for volume up and down on Devices and in the album view;
`screencapture` of the live window at rest and mid-slide.

## 6. Beads

One bead per row, one dispatch per bead. Ruby builds, Tess proves, code-reviewer
before merge.

| Bead | Work | Acceptance |
|---|---|---|
| T0 | Fern answers section 9 and signs off section 4, or amends it | Written into this doc. Q3, Q4, Q7 answered from code or a host probe, not from memory |
| T1 | State and clock: the two timestamps, `VolumeToast`, `App::volume_toast`, eligibility, redraw scheduling. Draws nothing. Positions fixed at rest (no motion) | 5.1 and the scheduling half of 5.6 pass. `cargo test --workspace`, count named |
| T2 | Navigator consumer: `StatusBarContent.toast`, key, drawing, `RenderCtx` plumbing. Appears and leaves as a cut | 5.2 (status half), 5.3 navigator goldens, 5.4 navigator column, 5.5. Text slot widths measured and asserted in a test |
| T3 | Album-view consumer: `IdleViewContent.toast`, `IdleKeys.toast`, region, drawing | 5.2 (album half), 5.3 album goldens, 5.4 album column, 5.5 including the Split tile corner |
| T4 | Album-view input policy: D3 and D4, in the FFI and in `run.rs` | The idle half of 5.6, both paths. Home and bar-On behaviour unchanged (existing tests untouched and green) |
| T5 | Motion: the Enter and Exit positions | 5.1 phase table, motion goldens, 5.4 still == 24 on every motion frame |
| T6 | Device measurement (Tess), protocol below | Bounds below met, every bucket non-empty. Run once after T3, again after T5 |
| T7 | Optional (D5): amber `MUTE` / `0` in the status line of non-Home screens while silenced | Goldens; a normal volume draws nothing there; key folds the drawn text only |

Dependencies: T0 -> T1 -> T2, T3. T3 -> T4. T2 + T3 -> T5. T6 needs T2 and T3
and **compose-speed B0** (the `rb:` line and `RBENCH` behind
`PL_DEBUG_REMOTE`; today they exist only on the scratch branch
`bd-pico-link-ey4q-measure`). T7 after T2.

### Device measurement protocol (T6)

Reuses compose-speed section 5 unchanged where it applies.

- Board: sacrificial `pico_link_hw`, 150 MHz, flash 75 MHz, Bluetooth up and
  idle. One agent holds the board, one tool on the bus. Screensaver and album
  view delay set so neither interferes with the navigator half.
- Frames are **real, not forced**. Read the `rb:` line per frame: `rows`,
  render, compose, blit. Group by sequence number `n`, never by line count.
- Volume events come from the host: set the Mac's output volume in steps with
  Pico Link as the output device. **To verify first:** that a host volume
  change reaches the app without a Bluetooth link. If it does not, T6 needs a
  debug-console volume command behind `PL_DEBUG_REMOTE`; that is a small
  addition to B0's instrument, not a workaround.
- Script A, navigator (Devices): one step, wait 3 s; ten steps 100 ms apart,
  wait 3 s; one mute, wait 3 s; one unmute.
- Script B, album view (Cover, then Split, STATUS BAR Off): the same. Needs a
  playing track and art; if the sacrificial board cannot reach the view, B
  runs on the antenna board when Andreas connects it. Say so, do not skip.
- Bounds:
  - every toast frame reports `rows` == 24; no 240-row frame between the screen
    change and 3 s after the last step;
  - navigator toast frame render + blit <= 10 ms median (baseline 7.5 ms
    measured for a status-line frame, flashed in the same session);
  - album-view toast frame: reported, and <= 15 ms median as a first bound
    (est., to be replaced by the measurement);
  - ten steps produce at most 10 hold frames plus the motion frames; with T5,
    the gap between motion frames is reported (it tells whether the firmware's
    redraw timer can hold 33 ms);
  - a bucket with zero frames is "did not run".
- Stopping rule: two device rounds for T6 after T3, one after T5, each inside
  the 10-minute cap. If T5 breaks a bound, T5 is reverted to a cut and recorded,
  not tuned.
- Look: the custom board has no panel. The visual check is the Pimoroni by
  webcam (flash and capture in one command) and, later, `isko.21`.

## 7. Open decisions for Andreas

**D1. A strip, not a floating card.** The toast takes the top 24 rows and
replaces the status line for 1.5 s; it does not hang below it over the content.
- Strip: 7.5-9 ms per frame, no new framework, restore is free.
- Floating card (about 44 rows, over content): needs an overlay layer, costs
  about twice per frame, and every screen's content must repaint to restore.
- **Recommendation: the strip.** It still reads as a card coming from the top.

**D2. Slide or cut.** Field says cuts only. A three-position slide costs two
extra 24-row frames per appearance and delays the first readable value by
33 ms. **Recommendation: build the cut first (T2, T3), add the slide as T5,
keep it only if T6 passes.** This would be Field's one sanctioned motion.

**D3. Knob in the album view with STATUS BAR Off changes the volume in place.**
Today that turn wakes the display and is lost. **Recommendation: yes.** It is
the case the idea came from.

**D4. A headphone-dial change no longer leaves the album view.** Today it wakes
to full and returns to the navigator; the view can now confirm it itself.
From blank it still wakes. **Recommendation: yes.**

**D5. Amber `MUTE` / `0` stays in the status line on non-Home screens while
silenced** (T7), so a muted device is explained after the toast leaves.
**Recommendation: yes, as a follow-up.**

**D6. Host changes toast too**, although the Mac shows its own HUD. The panel
is already lit, the frame is 24 rows and nothing wakes. **Recommendation: yes;
one rule for every source is easier to trust than a source-dependent toast.**

## 8. Risks and unknowns

- Every text width here is an estimate. `MUTED ON THE HEADPHONES` may need the
  wide pill or the short form on 240; the fit rule in 2.3 covers each outcome.
- The album-view strip has never been measured on a device, on either board.
- LDAC figures are upper bounds from the Pimoroni's interrupt share.
- The custom board has no panel: nobody has seen a lift over art at 18 bits.
- Whether the firmware's redraw timer can deliver 33 ms steps is unknown;
  time-based phases make a miss harmless, and T6 reports the real gap.
- If host volume is gated on a link, T6 needs a debug command first.

## 9. Questions for Fern

Each with my best answer from reading the code. T0 is Fern confirming or
correcting them.

**Q1. Is "the strip learns to draw a toast" the right seam, or should there be
a general overlay region?** Mine: the strip. Both paths already key and damage
rows 0..24 on their own (`screen.rs:489`, `idle_view.rs:286`). A general overlay
would need cross-region damage and nobody else needs it yet.

**Q2. May the toast travel in `RenderCtx`?** Mine: yes; `with_mic_live` is the
precedent for an app-wide fact the status line draws (`app/mod.rs:1442`). The
alternative, a `ChromeContribution` field, is wrong: no widget owns it.

**Q3. Is a lift key inside the art rect sound on both paths?** Read:
`keys_to_art666` and `compose_keys565` replace only `ART_KEY`
(`art_layer.rs:414-438`, `:455-480`), so a lift key there is left for the
ground. Not verified: that the 565 in-place path (`compose_565` over a band,
`idle_view.rs:308`) resolves lift keys inside the art columns, and what a lift
resolves to in Cover when the ground is flat. If either is unsound, use the ink
scrim fallback in 2.2 for the album views.

**Q4. What do the anti-aliased corners of a lift pill blend against over art?**
Unknown to me. `paint.rs` says shapes blend "against what the compositor would
show behind a key pixel". If the corner of a `Paint::Lift` samples the ground
and not the art, the pill gets a dark fringe on a bright cover. The 1 px ring
may hide it; a golden on the bright cover fixture decides.

**Q5. Album view with no content.** `render_idle_view` draws nothing when
`idle_view_content` is `None` (`app/mod.rs:1616`). I have said "no toast
there". Is the panel in that state something a user ever looks at?

**Q6. A pill partly above the panel.** The motion draws the pill at row -12 and
-4. Do `fill_rrect`, `stroke_rrect` and the corner table accept a rect with a
negative top, clipped by the canvas? If not, T5 draws the visible part as a
rect with only its bottom corners rounded, or T5 is dropped.

**Q7. Text over a lift key.** Selected rows already draw text over
`Lift::Selected`, so I assume glyph blending over a lift key is solved on both
paths. Confirm it holds inside the art rect too.

**Q8. Redraw granularity on the device.** `MIN_REDRAW_DELAY` is 16 ms
(`app/mod.rs:143`). Does the firmware loop honour a 33 ms `next_redraw_at`, or
is its UI tick coarser? T6 measures it; the design tolerates either.

**Q9. Damage merging.** The strip is rows 0..24. `MERGE_GAP_ROWS` is 8, so a
change starting above row 32 in the same frame merges with it (Split's codec
column at row 18 on 240). Accepted; the 5.4 bounds are written for frames where
only the toast changed.

## HANDOFF

- **Fern:** section 4 and section 9 (T0).
- **Ruby:** T1-T5, T7. Reuse `Silenced::label()`, `VOLUME_STEP_SHOWN_FOR`,
  the status line's `BASELINE`, faces and inks; add no new strings and no new
  colours. Measure every text slot before fixing a width.
- **Tess:** 5.4-5.6 at the FFI, and T6 on the device with B0's instrument.

## 10. Fern: T0 sign-off, amendments and build plan

**Date:** 2026-12-10 · **Author:** Fern (frontend architect) · **Bead:** `pico-link-chfv` (T0)
**Status:** Signed off with the amendments A1-A8 below. Desk review: every claim
is **read** (file:line, `main` at `97c4ac82`); nothing was built or run.
Written as a section to append to `2026-12-10-volume-toast.md`. Where this
section and sections 1-9 disagree, this section wins.

### 10.0 Verdict

The seam is right: the toast is the top 24 rows on both paths, no overlay
layer. Eight amendments, each from the code:

| # | Amendment | Why (read) |
|---|---|---|
| A1 | The renderer owns geometry. `VolumeToast` carries `phase` and `percent`, not `offset_rows` and `fill_px` | `App` would otherwise hold pill rows and track widths (60 vs 100 px), which are layout facts |
| A2 | Toast clock lives in `App` (new `app/volume_toast.rs`, like `volume_hold.rs`), not `BtModel` | Only `App` reads it. `BtModel` is what screens read; `volume_stepped_at` is there because Home's widget is rebuilt from the model (`home.rs:396`) |
| A3 | A toast starts when the **drawn body** changes, not "percent or mute" | Muted + percent change draws the same words; a source change while muted draws different words |
| A4 | Album views: no new `IdleKeys.toast`. The existing strip key (`IdleKeys.bar`) becomes the strip's key for bar **or** toast | The two are mutually exclusive by eligibility, and they are the same rows (`idle_bar.rs:59`). One strip, one key, one region, as slot 0 is on the navigator (`screen.rs:489`) |
| A5 | The pill is an **occluding surface**, a new `Paint::Surface(Lift)`. `Paint::Lift` is not used for it | Q3 below: `Paint::Lift` gives three different results in the album views |
| A6 | `StatusBarContent` is not changed. Each consumer picks "line or toast" for the strip; key and draw of the toast live in one new module | `IdleBar` builds a `StatusBarContent` too (`idle_bar.rs:31`); a `toast` field there is dead weight on that path |
| A7 | Eligibility gets its own predicate. It must not use `volume_in_view()` | D3 changes what `volume_in_view()` means (`app/mod.rs:1336`); section 1 uses it for "bar On" |
| A8 | The 5.4 album column is wrong for mute steps, and a third behaviour change (D4b) is hiding in D4 | 10.2 and 10.4 |

### 10.1 The nine questions

**Q1. Strip or general overlay?** The strip. Agreed.
- Navigator: slot 0 is `PaintPlan::whole(chrome.title, status_bar_key(&bar))`
  (`screen.rs:489`); a key change damages rows 0..24 full width
  (`screen.rs:499-503`), the band is cleared (`:523-525`) and the strip redrawn
  (`:529-531`). Content widgets start at row 24 (`chrome.rs:131`) and are
  skipped by `needs` (`screen.rs:534`).
- The rail rect starts at row 16 (`chrome.rs:132`), so `draw_rail` runs on every
  strip frame (`screen.rs:539`). That is already inside the measured 3.1 ms.
- Album: the strip region exists (`idle_view.rs:286`) but only when
  `bar.is_some()`. A4 makes it unconditional.
- A general overlay would need cross-region damage. Not built; nothing else
  needs it.

**Q2. May the toast travel in `RenderCtx`?** Yes. `RenderCtx` is `Copy` and
`#[non_exhaustive]` with `with_mic_live` as the precedent (`ctx.rs:27-51`),
set at `app/mod.rs:1442`. Condition: the accessor is `pub(in crate::render)`
so only the chrome reads it; no widget may. `ChromeContribution` is wrong, as
Uma says.

**Q3. Is a lift inside the art rect sound?** Sound for damage on both paths;
**not one look**. Decided: A5.
- Damage-sound: `compose_keys565` and `keys_to_art666` replace only `ART_KEY`
  (`art_layer.rs:424`, `:436`, `:469`, `:477`, `:488`); a lift key in the art rect goes
  to the ground (`backdrop.rs:562-565`, `:587-592`). The idle view always
  paints with `Resolve::Keys` (`idle_view.rs:299`) and resolves the band with
  `compose_565` on a 565 panel (`:305-309`).
- But `paint_pixel` (`paint.rs:223-246`) gives three results for the same pill:
  1. Field ground, bare key pixel: writes the lift key, so the pill is the
     **lifted field**, opaque over the art (`:230-234`).
  2. Flat ground: `on_field` is false, so it is `lift.over(art pixel)`: the
     **art tinted 11%**, see-through (`:235`, `:238`). The device runs a field
     ground; tests default to flat (`backdrop_state.rs:5-6`, `:91-98`). A
     golden on the default fixture would show a pill the device never draws.
  3. Any pixel already inked or lifted in the same frame: `lift.over(base)`.
     The layout is drawn before the toast, so ink under the pill shows through
     it. Candidates in rows 2..22: Split's no-art tile (`Lift::Panel` and ring
     from row 14, `idle_art.rs:295-296`), the Text label at baseline 30
     (`:378`) and Split-240's codec word at baseline 30 (`:359`), both in a
     19 px face (`text/mod.rs:173`).
- `Paint::Surface(lift)`: the raised value is always the ground under that
  lift, `comp.ground565(x, y, lift.key())`, whatever the slot holds. Full
  coverage on a field under `Resolve::Keys` writes the lift key; otherwise the
  concrete value. Partial coverage blends that value over
  `comp.sample565(x, y, slot)` (Keys) or the slot (InPlace). About ten lines
  beside the `Paint::Lift` arm. The pill is then the lifted ground on every
  ground, path and layout. The ink scrim fallback in 2.2 is not needed.

**Q4. What do the pill's corners blend against?** The art. No dark fringe.
Partial coverage takes `base = comp.sample565(x, y, slot)` (`paint.rs:235`),
which returns the art for `KEY_FIELD` inside the art rect
(`backdrop.rs:587-590`), and blends the raised value over it (`:239-245`). The
corner is written as a concrete 565 value, so on the 666 path those few pixels
are at 565 precision. Accepted.

**Q5. Album view with no content.** Agreed: no toast. `render_idle_view`
returns `Damage::none()` (`app/mod.rs:1615-1617`); nothing is drawn, so there
is no strip to draw into. The view tier is entered from a visible track
(`run.rs` `ViewPlayback`), so this is a transient. Not verified beyond that
read.

**Q6. A pill partly above the panel.** Sound, no special case. `fill_rrect`
and `stroke_rrect` iterate `r.intersection(band)` and index the shape by
`y - r.top_left.y` (`paint.rs:280-298`); the clip is always inside the
framebuffer (`canvas.rs:29`, `:44-48`). The in-place lift path already allows
a rect left of the panel (`paint.rs:324`). Glyph rows use the same clipped
iteration (`:410-412`). No existing test paints a rect with a negative top: T5
adds one.

**Q7. Text over a lift key.** Holds, including inside the art rect. A glyph
pixel blends over `comp.sample565(x, y, slot)` (`paint.rs:200-207`,
`:416-420`); for a lift key that is the lifted ground, never the art
(`backdrop.rs:587-592`), which is what the compositor later writes there. With
A5 the pixel under the text is always that key or its concrete value.

**Q8. Redraw granularity on the device.** There is no UI tick period. The
firmware is a free-running superloop: `pl_ui_tick` every iteration
(`main.c:887`), which sets `dirty` when `next_redraw_at` is due
(`app/mod.rs:1249-1253`); `pl_ui_dirty` is read after it in the same iteration
(`main.c:1002`). A 33 ms boundary is honoured on the first iteration after it,
so the error is one iteration: small when idle, up to a full frame (50-57 ms)
when one is in flight. `MIN_REDRAW_DELAY` (16 ms, `app/mod.rs:143`) is below
33 ms. Iteration time under LDAC is unmeasured; T6 reports the gap.

**Q9. Damage merging.** Confirmed. Rects closer than 8 rows merge
(`damage.rs:12`, `:57`), so anything starting above row 32 joins the strip.
- Split-240's codec rows are 18..78 (`idle_art.rs:143`, `:220-223`): a codec
  change in a toast frame makes one band 0..78.
- Navigator: content starts at row 24, so any content damage starting above
  row 32 (the first row of a list) merges with the strip.
- Album views can now have five regions against four rects (`damage.rs:8`);
  the closest pair merges (`:62-67`). Correct, slightly wider.
- Accepted. 10.3's bounds are for frames where only the toast changed.

### 10.2 Things Uma's design did not see

1. **Mute steps are not 24-row frames in the album views.** `static_key` folds
   `shows_muted_label()` (`idle_view.rs:189`). With the bar Off a mute toggle
   changes `keys.band`, and for Split and Text that is a **full repaint**
   (`idle_view.rs:279`); for Cover it adds rows 175..240. The meter also goes
   `Hidden` when silenced (`app/mod.rs:1552-1553`). This is today's behaviour,
   not the toast's. Narrowing the `MUTED` label into its own region is a
   separate bead, not part of this work.
2. **A mute or zero reading leaves the album view today**, from any source.
   `pl_ui_event`'s third arm calls `ui.idle.on_input()` (`lib.rs:3037-3049`),
   and `on_input` turns `View` into `Active` (`run.rs:490-493`, `:209-216`).
   macOS sends mute with the slider at 0. Section 3.5 says "toast, view stays"
   and section 4.4 says "the floor is unchanged". Both cannot hold. This is
   **D4b** (10.6).
3. **Without D3 and D4 the album toast only ever shows host changes**: a knob
   turn is dropped and a dial change leaves the view (`lib.rs:728`, `:3032-3036`).
   T3 is still correct alone; it is just narrow in use until T4.
4. **The MIC chip moves during a toast.** Its normal x depends on the cluster
   to its right (`status_bar.rs:156-163`). Keeping it there would mean folding
   that cluster into the toast key. The chip is drawn at the right margin
   (x 198..228 on 240, as section 2.1 already assumes). Uma: confirm.
5. **`Silenced::label()` is private** (`hero.rs:311`, `:318`). T1 makes the
   words reachable as `pub(crate)`; no second copy of the strings.
6. **The fit rule is part of the key.** Which text is drawn (phrase, wide
   pill, or `MUTED`) depends on panel width and `mic_live`. One pure function
   resolves it; the key folds its output and the draw draws its output.

### 10.3 Damage-key rules and the tests

One module, `core/src/render/volume_toast.rs`, used by both consumers:

```
pub struct VolumeToast { pub phase: ToastPhase, pub body: ToastBody }
pub enum ToastPhase { Enter1, Enter2, Rest, Exit1 }
pub enum ToastBody { Level { percent: u8 }, Words(&'static str) }

fn resolve(strip: Rectangle, toast: &VolumeToast, mic_live: bool) -> ToastDrawn
    // pill rect (phase and fit applied), the text actually drawn, fill px
pub(crate) fn toast_key(strip_w: u32, toast: &VolumeToast, mic_live: bool) -> PaintKey
pub(crate) fn draw_toast(c: &mut Canvas<'_>, strip: Rectangle, toast: &VolumeToast, mic_live: bool)
```

**The strip key with a toast folds, and only folds:** its own seed (so it can
never equal a status-line key), the pill rect from `resolve` (covers phase and
width class), the drawn text (the number, or the resolved words), the fill
width in px, and `mic_live`.

**It must not fold:** the clock or either timestamp; the raw level; the raw
percent when muted; the volume source (only the resolved words); title, crumb,
readout, battery, status dot, link glyph; anything of the layout under it.

**Album views (A4):**
- `strip_key()` = the bar's key if `bar` is `Some`; else the toast's key if
  `toast` is `Some`; else the constant `SEED_NO_BAR`.
- The strip region becomes `bar_rect(w)` unconditionally (`idle_view.rs:286`
  drops the `self.bar.as_ref().map(..)`).
- The toast reaches **no other key**: not `keys.art` (it folds `bar.is_some()`
  at `idle_view.rs:240`, and an art change is 240 rows), not `static_key`,
  `progress_key`, `meter_key`, `codec_key`.
- `draw()` draws the toast last, after `bar.draw` (`idle_art.rs:263-265`),
  behind `c.needs(bar_rect(w))`.
- `App` passes `toast: None` whenever `bar` is `Some`.

**Test K (keys), core unit tests:**
- `toast_key`: equal across two raw levels with one percent; across percent
  changes while muted; differs on percent, words, phase, `mic_live`.
- Navigator strip key with a toast: equal when title, crumb, readout, battery,
  status or link change.
- `IdleViewContent::keys` for Cover, Split, Text at 240 and 320: with and
  without a toast, `art`, `band`, `progress`, `meter`, `codec` are equal and
  `bar` differs.

**Test N (the consumer narrows), `ui-ffi/src/lib.rs`**, real app through
`pl_ui_event`, `pl_ui_input`, `pl_ui_tick`, `pl_ui_dirty`, `pl_ui_render_ex`.
Two panels: 320x240 with `PL_PANEL_CAP_ART666`, 240x240 without. `rows` is the
summed height of `PlRenderOut.rects`. A first volume reading is sent before the
script (it never toasts, `fold.rs:510`).

| Step | Devices | Album view, bar Off, art supplied: Cover, Split, Text |
|---|---|---|
| Settle (render until 0) | 0 | 0 |
| Host `VolumeChanged` 50 -> 56, first frame | rows == 24, every rect inside y < 24 | same |
| Motion frames (T5) | each == 24 | each == 24 |
| Ticks during the hold | 0 | every rect outside y < 24 (progress and meter only) |
| Second step during the hold | == 24 | == 24 |
| Battery event during the hold | == 0 | - |
| Tick past the hold: restore frame | == 24 | == 24 |
| Whole script | no frame of 240 rows | no frame of 240 rows |
| Mute step (separate case) | == 24 | Cover: <= 24 + 65 + meter rows. Split and Text: 240 today, recorded, not asserted as a pass |

A step whose bucket holds no frame fails the test ("did not run").

**Test R (restore equals forced), `core/src/app/invariants.rs`**, in the shape
of `field_ground_partial_repaints_equal_full_ones_on_both_panel_paths`
(`:530`), with `over_field` (`:432`), `render_over_field` (`:439`) and `blit`
(`:446`). For `art666` in {false, true}, width in {240, 320}, ground in
{field, flat}, surface in {Devices, Cover, Split with art, Split without art,
Text}:
- App A runs the Test N script incrementally.
- After **every** frame, app B is brought to the same events at the same
  clock, `mark_dirty()`, rendered. Assert `framebuffer_raw` equal and, for
  `art666`, the composed 666 rows of the whole panel equal.
- After the **restore** frame, also compare with app C, which got the final
  volume as its first reading and so never had a toast. A must equal C.

The A = C comparison is the one that proves the status line, Cover's art rows
and Split's tile corner and ring come back exactly.

### 10.4 State model and the FFI seam

- **State:** `App.volume_toast: VolumeToastClock { appeared_at, changed_at }`,
  private, in `core/src/app/volume_toast.rs`. Pure:
  `note_change(now)`, `phase(now) -> Option<ToastPhase>`,
  `next_boundary(now) -> Option<Duration>`.
- **Stamping:** in `App::on_volume_changed` (`fold.rs:506-515`), when the old
  volume is `Some` and `ToastBody::of(old) != ToastBody::of(new)` (A3). It
  stamps whether or not the toast is eligible right now. `appeared_at` is set
  only if `phase(now)` was `None`.
- **`volume_stepped_at` is not generalised.** Home's step fires on percent
  only and is read by a widget rebuilt from the model. The two share
  `VOLUME_STEP_SHOWN_FOR` (`hero.rs:121`) and nothing else.
- **Eligibility:** `App::volume_on_screen()` = `on_home_status_face()` or
  (`idle_view_active` and STATUS BAR On). `App::volume_toast(now)` is `None`
  when that is true, when `model.volume` is `None`, or when `phase` is `None`.
  The updater needs no case: it is a separate FFI object
  (`lib.rs:5273-5289`) that never renders the `App`.
- **Delivery:** `RenderCtx::with_volume_toast` at `app/mod.rs:1442`;
  `IdleViewContent.toast` at `app/mod.rs:1574-1586`.
- **Timer: core owns all of it.** `next_redraw_at` takes the minimum with
  `next_boundary` on both paths (`app/mod.rs:1448`, `:1620`), only while
  `volume_toast(now)` is `Some`. `App::tick` turns it into `dirty`
  (`:1249-1253`); C already renders on `pl_ui_dirty` (`main.c:1002`). While the
  panel is blank C does not render and `dirty` stays set (`main.c:1016-1026`);
  the wake frame is full and draws the phase its clock gives.
- **FFI: no new fields, no new functions, no ABI change, no C change** in
  T1-T5. T4 changes logic inside `pl_ui_event`'s volume arm only.

### 10.5 Build plan

Each step ships alone. `cargo test --workspace`, count named, on every step.

| Step | Work | Files | Tests and acceptance |
|---|---|---|---|
| T1 | Clock, `VolumeToast` types, `App::volume_toast`, `volume_on_screen`, scheduling, `RenderCtx` and `IdleViewContent` fields (carried, not drawn, not folded). `phase` returns `Rest` for the whole hold. `Silenced` words made `pub(crate)` | new `core/src/app/volume_toast.rs`, new `core/src/render/volume_toast.rs` (types only), `app/fold.rs`, `app/mod.rs`, `render/ctx.rs`, `render/idle_view.rs`, `render/hero.rs` | 5.1 phase table (Rest and expiry rows), stamping per A3, eligibility per section 1 through `App`, scheduling half of 5.6. Every existing golden and FNV hash unchanged |
| T2 | `Paint::Surface`; `resolve`, `toast_key`, `draw_toast`; navigator strip picks line or toast; MIC chip draw shared from `status_bar.rs` | `render/paint.rs`, `render/volume_toast.rs`, `render/status_bar.rs`, `render/screen.rs` (`:447-456`, `:489`, `:529-531`) | Test K (toast and navigator halves), Test N Devices column, Test R for Devices. `Paint::Surface` unit tests: over field, flat, art, ink, a lift key; in place and keyed. Goldens 5.3 navigator at 2x on a **field** ground. Text slot widths measured and asserted |
| T3 | Album strip: A4 key and region, toast drawn last | `render/idle_view.rs`, `render/idle_art.rs`, `app/mod.rs` | Test K (album half), Test N album column for percent steps, Test R for all four album surfaces on field and flat grounds. Goldens 5.3 album, bright and dark cover |
| T4 | D3, D4, D4b in the FFI and in `run.rs` | `app/mod.rs` (`:1308-1338`, `:1371`), `ui-ffi/src/lib.rs` (`:3032-3049`), `core/src/run.rs` (`:887` and its volume-event twin) | Idle half of 5.6 through both paths. Home and bar-On tests untouched and green. Needs Andreas's yes on D3, D4, D4b first |
| T5 | Motion: `Enter1`, `Enter2`, `Exit1` in `phase` and `resolve` | `app/volume_toast.rs`, `render/volume_toast.rs` | Full 5.1 table, a paint test with a negative-top rect, motion goldens, Test N and Test R still pass on every motion frame |
| T6 | Device measurement (Tess), section 6 protocol unchanged | none | After T3 and again after T5. Needs compose-speed B0. Album bound for a mute step follows 10.3, not "== 24" |
| T7 | D5: amber `MUTE` / `0` in the status line off Home | `render/status_bar.rs`, `render/screen.rs` | Goldens; key folds the drawn text only |

Order: T1 -> T2 -> T3 -> T4; T5 after T2 and T3; T6 after T3 and after T5; T7
after T2. This matches Uma's T1-T7 except: `Paint::Surface` and the shared
toast module are added to T2, T3 loses `IdleKeys.toast`, and T4 gains D4b.

### 10.6 D3, D4, D5: beyond the toast

All three change behaviour that exists today and is tested. None belongs in
the steps that draw the toast.

- **D3 (knob in the album view, bar Off) and D4 (dial change stays in the
  view): one step, T4, after T3.** They touch the same two functions and the
  same two loops, and each only makes sense once the view can show the result.
- **D4b (new): a mute or zero reading while in the album view stays in the
  view.** The floor exists so the panel is never dark while silenced; the view
  is lit. Recommendation: yes, with T4. Without it the amber toast in the
  album view is unreachable and section 3.5's last column is false.
- **D5 (amber `MUTE` in the status line): separate, T7.** It changes every
  non-Home status line and its key, and is independent of the toast.

### 10.7 Old-device hacks ported forward

None found in this path. One thing to watch: the album layouts place text by
fixed rows (`idle_art.rs:53-64`), so the toast's clearance of row 24 and above
is by constant, not by layout. Test R on Text and Split-240 is what holds it.

### 10.8 Open

- **Andreas:** D3, D4, D4b, D5.
- **Uma:** the MIC chip moves to the right margin during a toast (10.2 item 4);
  the pill is the lifted ground and fully opaque over art and over anything
  under it (A5).
- **Unmeasured, unchanged from section 8:** album strip frame cost on either
  board; every text width; loop iteration time under LDAC.

## 11. T2 as built (2026-12-09)

`Paint::Surface`, `render/volume_toast.rs` (`resolve`, `toast_key`, `draw_toast`), the navigator strip picks line or toast, the MIC chip draw is shared from `status_bar.rs` (right margin during a toast). Strip stays 24 rows; Test N bound stays 24 (exact table in `ui-ffi/src/lib.rs`). Goldens: `field-screenshots/toast/` via `core/tests/volume_toast_goldens.rs` (a separate set, so the compose666 hashes are untouched).
