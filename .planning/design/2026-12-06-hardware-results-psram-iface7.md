# Hardware results: PSRAM bring-up (24wp.9) and now-playing iface 7 (24wp.19)

Board: Pimoroni Pico Plus 2 W, branch bd-pico-link-24wp.19 (38f70dd). Run 2026-12-06 by Tess.
Builds in /private/tmp: A = PL_DEBUG_REMOTE+PL_PSRAM_TEST, B = A + PL_PSRAM_FORCE_FAIL, C = release.
All three also built with PL_NP_TEST_ART_W/H=240 (C included, needed for the art test).
A2 = A plus a scratch watchdog_update() patch (see Bug 1) used for T2a/T2b.

| Test | Result | Numbers |
|---|---|---|
| T0 build | PASS | A, B, C all link (uf2 1861632 / 1861632 / 1733120 B); T4.3 residency check ran in the build |
| T1 init/ID | PARTIAL | `psram: OK id 0D 5D 53 8MB 75MHz timing=0x60247202 smoke=pass init=2825us` on every boot seen: 9 warm boots (BOOTSEL returns x5, watchdog reboots x3, plus final), 0 failures. COLD power-on x3 NOT RUN (needs a physical unplug) |
| Enumeration | PASS | ioreg: interfaces 0-7 present, bcdDevice 0x0104, CoreAudio shows "Pico Link Speaker", CDC works, HID present |
| T2a full 8 MB x3 | PASS (A2 only) | 0 mismatches. Stock A: reboots, see Bug 1 |
| T2b address lines | PASS (A2 only) | 21 offsets, 0 aliases |
| T2c flash write | PASS | flash_safe_execute rc=0, pre-write mismatches 0, fresh mismatches 0 |
| T3 throughput (idle, 3 runs) | PASS | (a) memcpy uncached read 23.8 MB/s min / 23.7 med; (b) cached after invalidate 18.2 / 17.9; (c) DMA32 uncached read 27.6 / 27.5; (d) memcpy write 28.4 / 28.2; (e) XIP stream FIFO not implemented in the hook. Thresholds read >=15, write >=10 |
| T3 under live LDAC | informational | first run while streaming: (a) 14.7 min / 13.5 med; (c) 20.6 / 13.5; (d) 25.6 / 14.5. Concurrent traffic roughly halves the median; (a) was under 15 |
| T4 LDAC A/B 300 s each | PASS on proxies | see below |
| T5 forced fail (B) | PASS | `psram: DISABLED (forced failure ...) smoke=fail`; boots; `usb-np: no PSRAM, art capability off`; np_send status art 0x0, flags 0x1; LDAC reconnected; no panic |
| iface 7 status | PASS | np_proto 1 len 58, boot_id changes per boot, face 240x240, chunk_len 2048, art 240x240 fmt1, wants_art set in test build |
| iface 7 track/heartbeat | PASS (protocol) | helper_present set, track_id_seen follows |
| iface 7 art | PASS | 57/57 chunks committed (115,200 B), EP0 throughput 56.3 / 56.2 / 56.6 KB/s over 3 runs [HISTORICAL, superseded by v0.8.7 (bead 24wp.28): measured ~410 KB/s sustained now; art is RGB888 since x6pg.5] (2.04 s per 240x240, equals ~0.91 s per 160x160) |
| iface 7 --clear | PASS | art_have_track_id 0 after clear |
| iface 4 BOOTSEL transfer | PASS | ctrl_transfer errno 5, /Volumes/RP2350 appeared, on release build C |
| CDC BOOTSEL (A, B) | PASS | used for every flash |
| iface 6 path | NOT RUN | pl_eq_ops claim fails EACCES: Google Chrome (pid 29052) holds UsbExclusiveOwner on the device interface |
| Panel Home block / idle view | NOT RUN | webcam points at the ceiling, no panel visible; idle delay untested |
| Audio unaffected under art traffic | PARTIAL | build C had no A2DP link (no debug connect in release). USB audio streaming from macOS continued: 8 art transfers, fifo_shortfall 0, usb_lost_bytes 0, underruns 0, stall episodes 0 |

## T4 detail (LDAC 990 kbps, A = PSRAM idle, B = `psram STRESS 100 300`)

STRESS: 2790 iterations of 3000 expected, worst iteration 19,386 us.

| metric | A | B |
|---|---|---|
| a2dp packets sent | +60,030 | +57,080 |
| pkt_fail | 0 | 0 |
| enc_mean_us median | 823 | 835 (+1.5%) |
| enc_win_max_us p99 | 1442 | 1406 (-2.5%) |
| pump_ticks_skipped / run | 1400 / 318,812 (0.44%) | 1324 / 303,098 (0.44%) |
| usb_lost_bytes | 0 -> 192 (once) | 0 |
| fifo_shortfall_bytes | 0 | 0 |
| underrun counter (und) | 0 -> 1581 (one event) | unchanged |
| stall_episodes (>20 ms) | +9 | +2 |
| worst_tick_interval_us (cumulative) | 15,329 -> 15,475 | unchanged |

Limitation: this build does not print the USB pump worst interval (`s_worst_interval_us`,
usb_pump.c:46/290 is kept but not in the report line); skip ratio and loss counters are the
proxy. The ear check was not done. Packet counters are non-zero, so both arms ran.

## Bugs

1. `psram_test.c` run_test (T2a, 6 full 8 MB passes, ~6 s) blocks the superloop; `pl_wdt_blackout_begin()`
   (watchdog_sup.c:377) is an empty stub, so the hardware watchdog expires. Log: `debug-remote: PSRAM TEST -> staged`,
   then `boot reason = UNATTRIBUTED hardware watchdog expiry`, 3 times. Proposed fix (verified, A2 run): call
   `watchdog_update()` every 65,536 words in `full_pass`. Not applied to the branch.
2. np_send repeated runs left `put_rejects 12 last_put_error NOT_CURRENT_TRACK` (not reproduced in a second
   batch of 8; cause not localised).

## Round 2 (commit a3b8d97, Pimoroni Pico Plus 2 W)

Builds: A2 = `-DPL_DEBUG_REMOTE=ON -DPL_PSRAM_TEST=ON` (second build also `PL_NP_TEST_ART_W/H=240`); D = `-DPL_DEBUG_REMOTE=ON` only. All flashes via iface-4 control transfer (errno 5) + uf2 copy.

- Bug 1 fixed: with no patch, `PSRAM TEST` (T2a 3 passes 0 mismatches PASS, T2b 21 offsets 0 aliases PASS), `BENCH`
  (a 15.0 / b 9.4 / c 16.3 / d 26.8 MB/s min), `FLASH` (T2c rc=0, 0 mismatches PASS) and `STRESS 100 20`
  (183 iterations, worst 17,729 us) all completed. No reboot: boot_id 0xa04f8917 before and after, no boot banner in
  the 70 s capture.
- Bug 2 fixed: with art 240x240, `--track` then `--heartbeat`, `--art` twice: 57/57 chunks committed both times,
  put_rejects 0, last_put_error ok. Note: idle gaps over the 3 s lease do expire the track, so ART puts sent
  >3 s after the last heartbeat are rejected NOT_CURRENT_TRACK by design (4 rejects seen that way on the art-off build).
- Build D: `psram: OK id 0D 5D 53 8MB 75MHz timing=0x60247202 smoke=pass init=2824us`, interfaces 0-7 enumerate
  (CDC comm/data, audio x2, HID, 4 vendor, 6, 7), usb-np ready. Headphones auto-connected: LDAC 990 kbps streaming,
  pkt_fail 0, und 0. The psram line is in the CDC backlog as soon as the host can read: enumeration +3.6 s after
  uf2 copy, psram line seen in the first read (+3.65 s).

## Round 3 (build D, Chrome closed)

- iface 6: no EACCES now. pl_telemetry GET_INFO ok (info_ver 2, import 1, telemetry 1, page_mask 0x1); pl_eq_ops list read the library (e.g. WH-1000XM3 preset 2 connected, EDIFIER M60 preset 8). First read right after boot said "not ready (no snapshot published)", a later read succeeded.
- Fake track 'Everything In Its Right Place' / Radiohead (251 s, pos 20, playing) plus 200 s heartbeat (1 s period): put ok/rej reached 204/0, status put_rejects 0 before and after. Art off in build D (art 0x0), so text only; art not tried.
- The firmware logs nothing for idle-view tier, backlight changes or lease expiry (no such log lines), so engagement/lease clear is only visible on the panel (webcam not used).

## Round 4 (cold boots, build D)

Only ONE cold boot was observed; cycles 1 and 2 never happened inside the 150 s windows (replug started later than the poller), and my poller's CDC read for the one it caught failed with errno 5 (read too early after re-enumeration; a tooling error, fixed with a longer settle). The board was read afterwards:
- Cold boot A: `psram: OK id 0D 5D 53 8MB 75MHz timing=0x60247202 smoke=pass init=2824us`; `wdt: boot reason = power-on / brown-out reset`; boot_seq=1; usb-np ready boot_id=a15997bf; CDC enumerated. Headphones had NOT reconnected during the 15 s read (a2dp codec=none). Interfaces 0-7 not re-read after this boot (device dropped before the check).
- Cold boots B, C: not observed (poller saw no further unplug in 150 s).

## Round 5: timed track/heartbeat run for pico-link-murp (Pimoroni, build D)

Epoch timeline (T0 = 1796553894 start of run; track push 1796553897): heartbeat playing 1796553897..1796554200 (~303 s, +3..+306 s), paused heartbeat 70 s 1796554200..1796554270 (+306..+376 s), heartbeats stopped 1796554270 (3 s lease expiry ~1796554273), clear at 1796554274 (+380 s). Status at start: face 240x240, put_rejects 0; at end put_rejects 0, last_put_error ok.
Heap (first measurement on hardware): arena=196608 used=119728 peak=119936 nonfb_peak=4736 fails=0 (peak vs the 81,408 non-framebuffer budget: ~5.8%). Console had no idle/screensaver/lease lines; only usb-np counters and heap. Panel photos by Andreas are mapped to this timeline by the orchestrator.

## Round 6: idle-view Cover on hardware (bead pico-link-fu1j, main 45edb3e, build D' = PL_DEBUG_REMOTE=ON only)

Flashed via CDC BOOTSEL (boot_id 28f26961 after; no prior id read). Pimoroni Pico Plus 2 W, LDAC 990 kbps to 94:DB:56:54:7C:F2, host playing a looped synthetic tone to Pico Link Speaker.

- 8uzg logging confirmed: `ui: tier=.. np=.. lease=..`, `ui: np lease acquired/expired`, `ui: backlight=`, `ui: blit1 y=0 h=240 bytes=115200`, `UI DUMP` (tier, lease, frames, 8-frame ring) all present.
- No button needed: NP settings default is VIEW STYLE Cover, ALBUM ART On, IDLE VIEW 30 sec ("no PL:S:4 record -- using default"). Split needs one `A` on VIEW STYLE (Home -> Settings -> NOW PLAYING); `NAV UP/DOWN/SELECT` debug commands can drive that, not exercised here.
- Art: np_send --art with synthetic 240x240 PNG (status art 240x240 on the default build): `--track ... --art` committed, whole track+art call 2.0 s wall (incl. USB open and status read).
- Takeover: 5/5 wake (NAV BACK) -> View takeover at 30.5 +/- 0.5 s (UI DUMP polled at 0.5 s), backlight 1000 -> 250, exactly one `blit1 y=0 h=240 bytes=115200` per takeover (5/5). Lease expiry ~3 s after the last heartbeat: tier -> Screensaver, backlight 100, another full blit1.
- View-tier frame lines (every 60th frame, ~1/s): render 0.3-1.7 ms, blit 56-179 us (median ~65-80 us), versus 8 ms / 12.7 ms for the Active meter repaint. The UI DUMP ring shows rc=0 for every View frame (1252 unique sampled), so the idle-view per-region repaints are NOT recorded in the ring: per-second progress rect and bytes are unobservable (gap in 8uzg instrumentation; blit 60-85 us is consistent with a few hundred bytes).
- Text layout on first frame: the log cannot show it (blit1 is the full frame, content invisible). The webcam in this session pointed at a ceiling. Unverified; Andreas must look at the panel.
- Audio health, 200 s run with ~120 s of Cover (run1): und 0 -> 0, pkt_fail 0 -> 0, fifo_shortfall 0 -> 0, stall_episodes 2 -> 3 (max_grant_gap 24,479 us unchanged, so the new episode is <=24.5 ms, none >50 ms), worst_tick_interval ~15.4 ms. Active (meter) baseline has the same stall profile. `usb_lost_bytes` toggles 0/192 between reports (also in the boot capture), so it is not a usable cumulative counter. Run 2 (5 takeovers) ended when the 400 s wav ended (und=1, counters reset), not a fault.
