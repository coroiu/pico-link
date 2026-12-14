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

## In-situ PSRAM staging probe (bead pico-link-u4vc.2, debug-only)

Build: `-DPICO_BOARD=pico_link_hw -DPL_DEBUG_REMOTE=ON -DPL_STAGING_PROBE=ON` (default OFF; the
OFF `.bin` is byte-identical to main). Not combinable with `PL_ART_PROFILE`.
Clock: Cortex-M33 DWT CYCCNT (1 tick = 1 core cycle; `stg: up dwt=ok` confirms it counts).

1. **Send the command FIRST, with no reader running** -- `cdc_sender.py` and `cdc_reader.py`
   both claim iface 3 and the second one gets `EACCES`, so they can never run concurrently
   (CLAUDE.md: one tool on the bus at a time). Order: send `STGPROBE ...`, wait for the sender
   to release the interface, *then* start `cdc_reader.py`. The probe keeps running after the
   sender exits, so nothing is lost.
2. `cdc_sender.py` sends `STGPROBE ROT` (rotates modes 0,1,2,3,6,4 on successive art-swap
   frames; `STGPROBE ROTV` adds per-row verify on 1-3) or `STGPROBE <0-6>[v]` for one fixed mode,
   `STGPROBE OFF` to stop. Modes: 0 baseline copy_from_slice, 1 4-aligned scratch, 2 aligned +
   SRAM ldm8, 3 DMA prefetch of next row, 4 copy skipped (compute only; art on the panel is
   stale garbage on purpose), 6 baseline + second back-to-back copy timed separately.
3. Device on the Cover view; `art_cycle.py --interval 6` triggers one art swap per art. Each swap
   frame prints two `stg:` lines (swap=1); non-swap Cover repaints print at most once per 2 s.
   Collect >= 6 swaps per mode (36+ swaps for ROT; stop art_cycle before reading other things).
   `art_cycle.py` runs until signalled: stop it with `kill <pid>` (SIGTERM) -- it exits cleanly
   and leaves the last art up. It claims iface 7, not iface 3, so it may run alongside the
   console reader; it may NOT run alongside anything else that claims iface 7
   (pico-link-helper, `np_send.py`), which fails with `EACCES`.

## Production prefetch counters + output CRC (bead pico-link-u4vc.7, debug-only)

Why does the production art-row DMA prefetch (`STAGEDMA 1`) save 0.8 ms on Cover while the probe
predicted 8.5 ms? Build (fresh dir, both knobs for the identity run):
`-DPICO_BOARD=<board> -DPL_DEBUG_REMOTE=ON -DPL_STAGE_PROFILE=ON [-DPL_BLIT_CRC=ON]`
(default OFF; OFF `.bin` byte-identical to main; own Rust dir; excludes core-1 compose, where
the engine is compiled out and `sdp` stays 0). Use `PL_STAGE_PROFILE` alone for TIMING (no CRC
cost in compose) and add `PL_BLIT_CRC=ON` only for the identity run (the CRC adds time).

Drive: static Cover scene, `RBENCH` on, `STAGEDMA 0` then `STAGEDMA 1` (a few seconds each).

**rb: trailing fields** (existing fields untouched; both appended last):
`sdp=n/fetch/wait/spins/wmax/kick/miss/gap/blocked` -- all per frame, cycles = core cycles
(divide by the sysclk in MHz for us; 150 on stock), restarted at each frame start:
- `n`: fetch calls that returned a row (hits + misses; expect ~240 on a Cover frame with `STAGEDMA 1`, 0 with 0).
- `fetch`: cycles inside whole `Engine::fetch` (staging cost of the frame, incl. wait and kick). OFF: n=0.
- `wait`: cycles blocked in `wait_idle`; `spins`: busy polls; `wmax`: worst single wait; `blocked`: fetches that found the DMA still running on arrival.
- `kick`: cycles in the DMA start call; `miss`: cycles in the plain copy on cache misses (first row).
- `gap`: cycles from the previous kick returning to the next fetch entering = the compute window the DMA hides behind (~hits).
- `crc=%08x` (`PL_BLIT_CRC` only): CRC-32 of the strips as sent, folded per frame. Identical scene, `STAGEDMA 0` vs `1` must give the same crc on every frame; a mismatch = prefetch is not byte-identical.

**Reading it** (per row = value / n): `wait/n` ~36us (5400 cyc) => DMA is slow in production
(blocked ~= n, spins large); `wait/n` ~0 and `fetch/n` ~3us => compute inflated by contention
(compare `gap/n` ON vs OFF; OFF has no gap). `fetch` ON minus the OFF copy cost is the real saving.
`STAGEDMA ?` also prints the same `sdp=` totals for the frame in flight (last frame once idle).

## Cover transition FPS (bead pico-link-u4vc.9)

Custom board, `-DPICO_BOARD=pico_link_hw -DPL_DEBUG_REMOTE=ON`. `-DPL_BLIT_CRC=ON` for the
identity run only (it recomposes every frame on the CPU, so its periods are meaningless).

1. Flash (`flash.sh`), then send `cdc_sender.py --raw "XFADE 1"` with no reader running.
2. `cdc_reader.py --out capture.log` in the background.
3. `art_cycle.py --interval 4 --count 34`. The Cover view appears after ~30 s without input
   (the first 7 or so swaps happen before it and give no transition).
4. `xfade_stats.py capture.log`.

`XFADE 1|0|?` toggles the RAM-only Settings > Debug row; `?` also prints the phase, slot, last
end reason and the prefetch counters. Lines: `xf:` one per frame (`t` = time into the
transition, `per` = frame start to frame start, `c` compose, `b` blit, `r` UI render, `hit`/`miss`
of the prefetch), `xfs:` one per transition, `xff:` end frame vs the transition's p=1 compose
and `xfc:` per-frame audit of the stream-DMA prefetch against CPU copies (both `PL_BLIT_CRC`).
