# Volume toast, T6 device measurement (pico-link-h8zz)

Date 2026-12-09. Board: sacrificial `pico_link_hw`, Release, `PL_DEBUG_REMOTE=ON`,
main at `8630ff8a` (toast T1-T5, T7, compose B2') plus the instrument below.
No panel (SPI still clocks, so blit time is real), no antenna, Bluetooth idle,
no audio stream. One device round of the three allowed.

## Instrument (debug builds only)

- `VOLEV <level 0..127> <muted 0|1> <source 0|1|2>`: pushes one
  `Event::VolumeChanged` onto the UI ring via `pl_bt_push_volume_changed`, the
  same call the real sources use. Does not touch canonical volume state.
- `RBLOG 1|0`: prints the `rb:` line for every REAL rendered frame (`b=2`),
  without forcing a repaint (`RBENCH` forces a full repaint every loop pass, so
  it cannot measure partial frames). `rows=0` lines are loop passes that
  painted nothing; they are excluded from the ledger.
- Release equality: `PL_DEBUG_REMOTE=OFF` `.bin` of this branch is byte-identical
  to main's (`cmp`), text 1091836 / data 0 / bss 399788 for both.
- Tools: `tools/compose-bench/device/measure_toast.py`, `analyze_toast.py`;
  capture `captures/toast-t6-1.log` (+ `.idx` host arrival times).

Script per scene (menu, Settings, Headphones): first reading `VOLEV 50` (never
toasts), then one step 56, ten steps 57..66 at 100 ms, mute, unmute, volume 0,
back to 50; 3 s between. Frames grouped by step marker, de-duplicated by `n`.

## Ledger (ms, median over 15 frames; 3 scenes x 5 non-burst steps; no spread over 1 ms)

`blit` includes `compose` (the 18-bit art path). `rows` is 24 and `rc` is 1 for
every toast frame in every bucket (no 240-row frame between a step and 3 s after).

| Frame | render | compose | blit | render+blit | rows |
|---|---|---|---|---|---|
| Enter1 (8 rows showing) | 3.96 [3.74..4.71] | 2.80 | 4.55 | 8.5 | 24 |
| Enter2 | 6.47 [5.41..6.62] | 3.50 | 4.94 | 11.4 | 24 |
| Rest | 7.21 [6.02..7.37] | 3.68 | 4.77 | 12.0 | 24 |
| Exit1 | 5.74 [4.68..6.10] | 3.09 | 4.52 | 10.3 | 24 |
| Restore (status line back) | 2.41 [2.14..3.02] | 2.31 | 3.82 | 6.2 | 24 |
| Baseline full frame, forced (Headphones, 15 frames) | 15.49 | 26.12 | 34.37 | 49.9 | 240 |

By body: level steps and the amber words (MUTE, unmute, 0) differ by under
0.5 ms on every phase (words Rest 7.17 / 4.80, level Rest 7.22 / 4.74). Menu,
Settings and Headphones agree within 0.4 ms. Ten steps 100 ms apart gave 12
painted frames (3 slide + 9 rest, steps coalesce at the ~20 Hz loop pass), all
24 rows, rest frame render 7.1-7.5.

## Timing (host arrival clock, +-20 ms)

- Enter1 -> Enter2 -> Rest at +24..31, +58..61, +91..95 ms after the send
  (33 ms boundaries honoured). Twice (Settings, first steps) Enter1/Enter2/Rest
  arrived together at +111..175 ms: the clock-driven phase degraded toward a cut
  as designed; rows stayed 24.
- Exit1 at +1512..1518 ms after the last send, Restore +44 ms later. Hold is
  1500 ms, so the loop was awake within about 20 ms of the hold end, against the
  150 ms bound. The loop runs about 20 passes per second while idle here.

## Against the bounds

| Bound | Result |
|---|---|
| every toast frame rows == 24, no 240-row frame | pass (15 steps x 3 scenes; Test N holds on device) |
| navigator toast frame render+blit <= 10 ms median | **fails narrowly**: per-step medians 10.1-10.7 (burst 11.9), Rest frame alone 12.0 |
| loop awake <= 150 ms past the hold | pass, about 20 ms |
| Uma's 7.5 ms strip estimate | status line frame measured earlier 3.1 + 4.4; the toast blit matches (4.5-4.9) but render is 6.0-7.4 vs about 3.1-4.1 estimated |
| album views | **not measured**: Cover/Split/Text need now-playing art from the host helper and status bar Off; none on this bench |
| LDAC (x1.72 est.) | not measured: no antenna, no stream |

## Verdict on the slide (D2)

The miss is the toast frame, not the slide. The cut's only frame (Rest) is
12.0 ms; the slide frames are Enter1 8.5, Enter2 11.4, Exit1 10.3, none above
the Rest frame. Marginal cost of the slide over a cut: about +20 ms entry
(spread over 67 ms) and +10 ms exit, against the design estimate of +17 and +8.
Both the 24-row bound and the loop-awake bound hold. **Keep the slide**, and
open a follow-up on toast render cost (6-7 ms for 24 rows, about twice the
status-line render): that is where the missing 2 ms live, and removing it helps
cut and slide alike. If Andreas holds the 10 ms bound literally, the slide cannot
fix it either way; reverting to a cut drops only the two extra frames.
