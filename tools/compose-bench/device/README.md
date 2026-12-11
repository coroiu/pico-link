# Tear / impression rig (bead pico-link-3er9)

Film the custom board's panel in slow motion while art (or scenes) change every 5 s, then
compare display variants by eye (tearing, staged track change, meter).

## Variants (`variants.sh`, pico_link_hw, PL_DEBUG_REMOTE=ON)

| V | content path | flags |
|---|---|---|
| A | 666 colour, SPI mode 3, stock refresh | (none) |
| B | 666, SPI mode 0 | `-DPL_SPI_MODE3=OFF` |
| C | 565 forced, mode 3, stock refresh | `-DPL_DEBUG_FORCE_565=ON` |
| D | 565, 55 Hz | C + `-DPL_ST7789_FRAME_RATE_HZ=55` |
| E | 565, 50 Hz | C + `-DPL_ST7789_FRAME_RATE_HZ=50` |

```bash
cd <repo or worktree root>
export VARIANT_ROOT=<scratch dir>        # build dirs; default $TMPDIR/pl-variants
tools/compose-bench/device/variants.sh list
tools/compose-bench/device/variants.sh build all     # or: build A
tools/compose-bench/device/variants.sh go A          # build if missing, then flash (CDC BOOTSEL)
tools/compose-bench/device/variants.sh --dry-run go D
```
Flashing needs a debug-remote build already running on the board and exactly one Pico Link
on USB (it stops otherwise). It uses `flash.sh` (remote BOOTSEL). One agent on the board at a time.

## Moving content

- **A, B (666):** `art_cycle.py`. Sends TRACK + STATE + art every 5 s, cycling 6 arts:
  `vbars`, `hbars` (pure black/white, 4 px on / 4 px off), `checker` (16 px), `ramp`
  (hue x brightness), `album-sunset`, `album-rings`. STATE is re-sent at 1 Hz so the lease holds.
  ```bash
  python3 tools/compose-bench/device/art_cycle.py --list --outdir /tmp/arts   # just write the PNGs
  python3 tools/compose-bench/device/art_cycle.py --selftest                  # loopback, no USB
  python3 tools/compose-bench/device/art_cycle.py --interval 5                # Ctrl-C to stop
  ```
  Needs Pillow + pyusb. **Refuses** if `pico-link-helper` is running or iface 7 returns
  EACCES/EBUSY (prints the holder; never kills it). Stop the helper and close the Chrome
  web-companion tab first. Do not run with `cdc_reader`/`np_send` concurrently.
- **C, D, E (565):** art shows only the fallback aurora, so use `scene_cycle.py`
  (debug-remote NAV through Home / menu / submenus / back, one step per 5 s):
  ```bash
  python3 tools/compose-bench/device/scene_cycle.py --dry-run --count 8   # print the plan
  python3 tools/compose-bench/device/scene_cycle.py                       # Ctrl-C to stop
  python3 tools/compose-bench/device/scene_cycle.py --tour "Y;DOWN,SELECT;BACK,BACK"
  ```
  Menu measured on the panel: Headphones, Effects, Settings; cursor opens on Effects; UP/DOWN clamp (no wrap); default tour accounts for that.
  It claims CDC-Data iface 3 (do not run with cdc_reader/cdc_sender).

## Filming

- Phone in slow-mo, **240 fps** (1080p/240), on a tripod, panel filling the frame, square-on.
- Light the panel evenly (no glare, no window reflections); same exposure/lock focus for every variant.
- One clip per variant covering a full cycle of **6 arts** (30 s at 5 s) for A/B, or one full
  scene tour for C/D/E. Name clips `<variant>-<art|scene>.mov`.
- Look for: a horizontal seam/tear while the art swaps, whether the new track text and art appear
  in the same frame or staged, and meter smoothness.

## PSRAM staging bench (bead pico-link-u4vc.1)

Panel-less bench for why in-situ art staging runs ~8.8 MB/s vs ~25 MB/s in the big-chunk bench.
Debug only: build `-DPICO_BOARD=pico_link_hw -DPL_DEBUG_REMOTE=ON -DPL_PSRAM_TEST=ON`
(release builds do not contain it). Run `tools/compose-bench/device/stage_bench.sh idle`, then
again as `usb-audio` with the host streaming audio. Single command: `cdc_sender.py --raw
"PSRAM STAGE <BASE|CODE|PRIM|QMI|BG|WIRE|ALL>"`. Capture the whole log: every
`psram bench stage ... copy-only/total` MB/s line, the `psram STAGE qmi` decodes, each `STAGE done`.

Caveats (estimated durations, not measured): each mode BLOCKS the superloop (BASE ~3 s, PRIM 5-8 s,
ALL 20 s+); no art-held refusal is needed (read-only experiments, QMI timing is restored). The
usb-audio arm measures only USB ISR interference: usb_pump does not run during the bench, so expect
audible dropouts. WIRE draws garbage until the next UI repaint or reboot. A hang inside BG needs a
reboot. ART0 is read through the uncached alias 0x15xxxxxx, the same one compose uses. CODE prints
"cold control ok" or "COLD CONTROL FAILED"; ignore the code-placement rows in the latter case. Every
variant line carries "[data ok|CORRUPT]"; an unknown mode logs "unknown mode" and no "done" line.
