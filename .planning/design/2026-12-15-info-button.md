# Info button (Y): explain the focused setting

Uma, 2026-12-15. Bead `pico-link-sxgt`. Copy follows `.claude/skills/ux-copy/SKILL.md`.
Builds on `2026-12-15-usb-mode-ux.md` (USB audio names, picker notes, confirm).
That doc's section 5 help line is **superseded** by section 6.1 here.

Pixel figures come from the baked atlases on origin/main (`core/assets/fonts/body.a4f`
14 px / line 18, `row.a4f` 15 px / line 20), summed advances, greedy word wrap. They
are not renders. Ruby pins each page with a fit test (section 8).

## 1. What it is

On any settings screen, Y opens a short page that explains the focused row. B or Y
closes it. The rail shows `info` on Y only when the focused row has text.

Two rules shape everything below:

1. **Nobody has to read it.** Every label, value and picker note must still be enough
   to pick right without the info page. Info adds the why and the edge cases (volume
   sync, UAC names, untested rates). It never holds the only warning about something
   that loses data or audio. Confirms keep their own body text.
2. **A mispress is free.** Y on a row without text does nothing and the rail shows the
   inert dot, as everywhere else (button-rail design rule 2).

## 2. Where Y is free (origin/main, both boards)

Y is logical button Y on both pin maps (`firmware/src/board.h`: GP21 on Pimoroni +
Waveshare, pin 27 / SW308 on `pico_link_hw`), so one map covers both boards.

| Screen | Y today | Info here? |
|---|---|---|
| Home, status face | opens the menu face (`render/home.rs:634`) | No. Keep. |
| Home, menu face | inert | No. Rows are places, not settings. |
| Headphones list (`devices.rs:434`) | `info`: opens the device page | No change. Same word, same idea ("more about this"). |
| Device page (`device_page.rs`) | inert (X is drop/pair/link) | **Yes**, per row |
| Codec picker, LDAC Quality picker | inert | **Yes** |
| Effect picker (device page) | inert | No text in v1 |
| Settings list (`settings.rs`) | inert | **Yes**, per row |
| Settings pickers (Buffer, LDAC minimum, Brightness, USB audio, Screensaver ones) | inert | **Yes** |
| Now playing, Screensaver, Debug subpages | inert | **Yes**, per row |
| Effects list (`effects.rs:1325`) | `use`: assign to connected headphones | No. Keep. |
| Effect editor (`effects.rs:1036`) | `reset` band / mic boost | No. Keep. |
| Pairing wizard, ConfirmView, why? page | inert | No |

Effects keep their Y bindings. Moving `use`/`reset` to make room would break muscle
memory for a screen whose rows (bands, gain) explain themselves. Open question 1.

## 3. Flow

```
Settings list, focus on "USB audio"     rail Y = "info" (live)
  --(Y)--> Info page "USB audio"        rail B = "back", Y = "close", A and X inert
  --(B or Y)--> Settings list, same focus, same scroll

USB audio picker, focus on "Compatible"
  --(Y)--> Info page "USB audio", opened at the Compatible section (6.1)
  --(B or Y)--> picker, focus still on Compatible, nothing picked

Settings list, focus on "Debug"          rail Y = dot (no text)
  --(Y)--> nothing
```

- The info page is a pushed `Screen`, not an overlay. Navigator push/pop restores the
  parent's focus and scroll, as for any child screen.
- **Y toggles.** The button that opened it closes it, so a user who pressed Y by
  accident presses it again and is back. B closes as on every screen.
- **A and the stick/knob press do nothing.** On this page A has nothing to confirm.
  Making A close would make a double press on A (close, then select) change a setting
  the user only meant to read about.
- In a picker, Y never picks. Picking stays on A.
- The info page follows the screensaver like any other screen, and wakes back to it.
- One text per setting. The Settings row and its picker open the same page. From a
  picker, the page opens scrolled so the focused option's section starts at the top
  line (only matters when the page overflows). From the Settings row it opens at the top.

## 4. Layout

Chrome as on every screen: 24 px title bar, 34 px rail. Title = the setting's name as
shown on its row or picker title (for example "USB audio", "LDAC min" row opens
"LDAC minimum", matching its picker title).

| | 240x240 | 320x240 |
|---|---|---|
| Content area | 206 x 216 | 286 x 216 |
| Side margins | 12 / 12 | 16 / 16 |
| Text measure | 182 px | 254 px |
| Top / bottom padding | 8 / 8 | 8 / 8 |
| Text height budget | 200 px | 200 px |

Text blocks, top to bottom, no card:

- **Section heading** (optional): Row face (15/600), ink-1, line 20. Used only for
  option names, spelled exactly like the picker row ("Standard", "Compatible", "Low
  latency"). A skimmer gets the name-to-meaning mapping from the headings alone.
- **Paragraph**: Body face (14/500), ink-2 (secondary), line 18, greedy wrap.
- No gap between a heading and its paragraph. 8 px between blocks.
- Left aligned. Never centred: multi-line centred text is slow to read.

```
240x240                                   320x240
+--------------------------------+---+   +------------------------------------------+---+
| USB audio                      |   |   | USB audio                                |   |
+--------------------------------+ A |   +------------------------------------------+ A |
|  Standard (UAC2)               | . |   |  Standard (UAC2)                         | . |
|  For computers. Volume         |   |   |  For computers. Volume syncs both ways.  |   |
|  syncs both ways.              | B |   |                                          | B |
|                                |back   |  Compatible (UAC1)                       |back
|  Compatible (UAC1)             |   |   |  For game consoles and older devices.    |   |
|  For game consoles and         | X |   |  Volume syncs one way: computer to       | X |
|  older devices. Volume         | . |   |  headphones.                             | . |
|  syncs one way: computer       |   |   |                                          |   |
|  to headphones.                | Y |   |  Both modes sound the same.              | Y |
|                                |close  |                                          |close
|  Both modes sound the same.    |   |   |                                          |   |
+--------------------------------+---+   +------------------------------------------+---+
```

### Overflow

- Target: every page fits one screen at 240 without scrolling. All drafts in section 6
  do (USB audio fills the 200 px budget exactly at 240; see section 8).
- If text does overflow (future copy, a longer string), Up/Down and the knob scroll by
  one line per step. JumpBy scrolls by a page less one line. Only whole lines are
  drawn: the viewport snaps to the 18 px grid and clips at a line boundary.
- A 2 px scroll thumb, ink tertiary, sits 4 px inside the content's right edge, inside
  the margin. Drawn only when the page overflows. Thumb height is
  `visible / total` of the track, min 12 px.
- Scrolling past either end does nothing (no wrap, no bounce).
- Up/Down on a page that fits does nothing.

### Visual states

| State | Look |
|---|---|
| Focused row has text | Rail Y ring with letter, label `info` (4 chars, inside the 5-char budget) |
| Focused row has no text | Rail Y dot, no letter |
| Info page | Rail B `back`, Y `close`, A and X dots |

The Y slot repaints alone as focus moves (rail regions are paint-keyed per slot,
`rail.rs` `rail_paint_plan`). The info page is static: one content paint on open, one
per scroll step. No per-frame work.

## 5. Copy rules for info text (in addition to ux-copy)

1. Lead with what the option is for, in the reader's words ("For computers").
2. Two to five short sentences per page. Fit the 240 budget (200 px tall) without a
   scroll.
3. Describe options in the order the picker lists them. Use the option name as the
   heading.
4. Technical names (UAC1, UAC2, A2DP) appear here, in brackets after the user's name or
   as the thing being explained. They do not appear in labels or values (USB audio row
   and picker show only Standard / Compatible and Computers / Consoles).
5. Nothing on the page may be the only place a user learns something that changes their
   choice for the worse. If a fact is that important, it goes in the picker note or the
   confirm.
6. No live values on the page (no "990 kbps now"). The page is a fixed explanation.
7. Same wording as the web where the web already has help (rule 11), shortened to fit.
   Where the device needs a different sentence, the web keeps its own until a copy pass
   aligns both.

## 6. Copy

Fit columns: height at 240 / 320 against a 200 px budget. "needs a check" lists the
fact to confirm before shipping; the copy-editor gate runs on the final strings.

### 6.1 USB audio (Settings row and picker) — first to ship

```
# Standard (UAC2)
For computers. Volume syncs both ways.
# Compatible (UAC1)
For game consoles and older devices. Volume syncs one way: computer to headphones.
Both modes sound the same.
```
Fit: 200 / 164 px by the earlier wrap (Compatible stays 4 lines at 240; Ruby re-pins with the
fit test). No scroll at either size.

- Nobody has to read this page (section 1, rule 1). The one-way volume limit changes the
  choice, so the picker note for Compatible must carry it too, in the same words:
  "Volume syncs one way: computer to headphones." **Needs a check:** the picker note and the
  confirm body in `2026-12-15-usb-mode-ux.md` say this. If not, add it there.

- Facts: mode meanings and names are Andreas's (bead comment 2026-12-15). One-way sync
  in Compatible is his statement and the release gate `pico-link-7ep1` ("UAC1 volume
  sync"). **Needs a check:** that computer-to-headphones sync in Compatible has
  actually shipped when this string ships. If it hasn't, the sentence is false. "Both
  modes sound the same": both are 48 kHz 16-bit stereo today (usb-mode-ux sec 7.7);
  false if 96 kHz Hi-res mode (`7ep1`) lands only in Standard. **Re-check against the
  96 kHz work before release.**
- "One way" is followed by the direction ("computer to headphones"), so the reader doesn't
  guess which way. **Needs a check:** a game console is not "the computer". If the
  source can be a console, the word may need to be "the device".
- Names: the page uses only Standard and Compatible (UAC1/UAC2 only here). Section 5 rule 4
  still lists "Computers / Consoles" as picker values: **needs a check**, that is a second
  name for each mode. Use Standard / Compatible alone unless the picker note needs it.
- The web's per-mode help (`web/src/pages/dongle/usbModeCopy.ts`) says the same facts at
  more length. Leave it.

### 6.2 Buffer (Settings row and picker)

```
# Low latency
Keeps the audio delay short. Best for calls.
# Stable
Allows more delay, so a short stall is less likely to cause a skip.
Applies to all headphones.
```
Fit: 164 / 146. From web `bufferHelp`, shortened. Facts kept.

### 6.3 LDAC min (row; picker titled "LDAC minimum")

```
Sets the lowest rate Adaptive quality can drop to. A fixed quality ignores it.
The default is 330 kbps. 246 and 198 kbps are untested.
```
Fit: 134 / 98. From web `floorHelp`. Facts kept.

### 6.4 Show alerts

```
Shows a message on Home when audio has a problem, such as a crowded radio channel.
```
Fit: 72 / 54. **Needs a check:** that "Air congested" is one of the eight FaultKey
notices (bead `0o7o` quotes it as the user's example).

### 6.5 Screensaver

| Row | Text | Fit |
|---|---|---|
| Screensaver (Settings) | Changes the screen after a while without a button press. You can pick a different look for connected headphones. | 108 / 72 |
| Starts after | Time without a button press before the screensaver starts. | 54 / 36 |
| Brightness | Auto uses 10% for Dim and 30% for Aurora. | 36 / 36 |
| Disconnected | The screensaver while no headphones are connected. ¶ Black turns the screen off. Dim keeps it readable at low brightness. Aurora shows slow-moving colours. | 152 / 98 |
| Connected | Same as Disconnected with "while headphones are connected." | 152 / 98 |
| Speed | none | |

**Needs a check:** Black turns the backlight off (its picker note is "saves power");
Dim Auto is 10% (`DIM_BACKLIGHT_PERMILLE`); Aurora Auto is 30% (CLAUDE.md says so);
any input resets the timer, not only buttons (knob turns?).

### 6.6 Now playing

| Row | Text | Fit |
|---|---|---|
| Now playing (Settings) | Shows the song playing on your Mac, with album art. Needs the Pico Link helper app running on that Mac. | 72 / 54 |
| View style | # Cover ¶ Album art fills the screen. # Split ¶ Album art on one side, song details on the other. | 102 / 102 |
| Home row | Shows the playing song on Home. | 36 / 18 |
| Idle view | Switches to the now-playing view after this long without a button press. | 72 / 36 |
| View brightness | Screen brightness while the now-playing view is up. | 36 / 36 |
| Album art | none | |
| Level meter | Shows left and right audio levels in the Cover view. Levels are measured before the headphone volume. | 90 / 72 |
| Status bar | Shows the connection and volume along the top of the now-playing view. | 54 / 54 |
| Helper, Last seen (read-only) | The Mac running the Pico Link helper app. Last seen shows when it last sent song details. | 72 / 54 |

**Needs a check:** the helper is Mac-only and Spotify-only today (if Spotify-only, say
"playing in Spotify"); Split's actual layout; the level meter shows in Cover only and
reads pre-volume PCM (memory note "volume belongs in the title bar"); what the status
bar holds (battery too?).

### 6.7 Debug > Buffered frame

```
For testing. Draws each frame in memory, then sends it to the screen at once. Goes back to Off after a restart.
```
Fit: 90 / 72. Facts from the buffered-frame design (runtime toggle, not persisted).

### 6.8 Device page and its pickers

| Row | Text | Fit |
|---|---|---|
| Codec (row and codec picker) | The audio format sent to these headphones. Automatic picks the best one they support. | 72 / 54 |
| Quality (row and picker) | # Adaptive ¶ Plays the best rate the connection allows. It steps down instead of skipping. # Fixed rates ¶ 990 kbps sounds best but may skip in busy places. 330 kbps skips the least. | 156 / 156 |
| Effect | The sound profile used with these headphones. You edit profiles in Effects. | 54 / 54 |
| USB in | The audio format the computer sends to Pico Link. | 54 / 36 |
| A2DP | The Bluetooth audio link. Streaming means audio is going to the headphones. | 54 / 54 |
| Sample rate, Address, Forget, Mic | none in v1 | |

Quality is from the web `QualityCard`, reworded: "most reliable" became "skips the
least" (rule 10 names the symptom), and "when the air is clear" became "the connection
allows" (rule 3). **Needs a check:** "Automatic picks the best one they support"
(the auto order); the menu item is called "Effects" on the device; what the Mic row's
values mean, before it gets text.

### 6.9 No text, on purpose

Brightness, Speed, Album art, Debug (row), Address, Forget, Sample rate. The label says
it all; a page that restates it teaches people Y is not worth pressing.

**Cover transition** has no setting since 2026-12-14 (`8033`, always on where
supported), so nothing to explain. If a toggle comes back: "Slides and fades between
album covers when the song changes."

## 7. Handoff

**Fern (component model):**
- A per-row optional help on `FieldRow` (e.g. `with_help(&'static HelpText)`) and a
  per-screen help on picker screens. `HelpText` = ordered blocks
  `{ heading: Option<&str>, body: &str, option: Option<ListItemKey> }`. `&'static` so
  it lives in flash, not the 235 KB UI heap.
- Where the Y handling lives: one place in the Settings-family list widgets and picker
  view (not per screen), reading the focused row's help. Chrome contributes
  `y: Live("info")` or `Inert` from the same lookup, so label and behaviour can't drift.
- The info page: a `Screen` with a static text widget (pre-wrapped lines computed once
  at push), scroll offset in lines, optional thumb. B pops (Navigator); Y returns the
  same pop action; A, X, Left, Right are no-ops.
- Opening from a picker passes the focused option key; the page sets its first visible
  line to that block's heading.

**Ruby:**
- Wire 6.1 first (USB audio, row and picker), then the rest in one pass.
- Leave Home, Headphones list and Effects Y bindings alone.
- Tests: Y label live/inert per row; Y opens and Y/B close with focus restored; A is a
  no-op on the page; picker opening offset; scroll clamps at both ends.
- Zoomed host screenshots of the USB audio page at 240 and 320, and one overflowing page
  (synthetic long text) showing the thumb.

## 8. Fit tests (Ruby)

For every help text: wrap with `face(Role::Body).wrap` at 182 and 254 and assert total
height <= 200 px (heading lines 20, body 18, 8 px between blocks, 0 after a heading).
USB audio is exactly 200 at 240: label the test so a one-word addition fails loudly and
points here. Shorten the words before adding scroll to a shipped page (ux-copy rule 12).

## 9. Open questions

1. **Effects.** Y means `use` on the Effects list and `reset` in the editor. Info there
   would need another button. Recommendation: no info on Effects in v1.
2. **Confirm screens.** The USB "Switch to Compatible?" confirm could take Y = info for
   the target mode (ConfirmView sets X/Y inert today). Recommendation: no; the confirm
   body already carries the meaning, and a fourth live button on a confirm invites
   mispresses.
3. **Compatible sync wording** depends on the UAC1 volume-sync work shipping in the same
   release (`7ep1`). If it slips, the Compatible line becomes "Volume set on the computer
   may not reach the headphones." or similar; ask Andreas.
4. **96 kHz.** If Hi-res mode is Standard-only, "Both modes sound the same" must go, and
   the Standard line gains "Supports 96 kHz."
