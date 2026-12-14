# Screenless Pico Link on a stock Pico 2 W: feasibility (GitHub issue #5)

Ada, 2026-12-14. Desk study only: nothing was built or flashed. VERIFY means it needs a
real Pico 2 W.

## TL;DR
- **Boot: probably yes. Usable: no.** The released Pimoroni `pico_link.uf2` probably
  boots on a stock Pico 2 W. The CYW43 pins are identical, SRAM is the same, PSRAM
  fails gracefully, and the missing panel and buttons do no harm. But nothing on the
  host can start a scan or pair, and the dongle is never discoverable, so it can never
  get headphones. Pairings may also not persist (the flash offset assumes 16 MB).
- `-DPICO_BOARD=pico2_w` does NOT compile today: the persist offset is hardcoded for
  16 MB.
- About two thirds of the web side already exists. Core implements scan, connect,
  disconnect, forget, LDAC quality and cancel (HOST_OP 7-13), and ui-ffi has
  GET_RADIO. Missing: the C wiring (jyhk.29), the web session (jyhk.30, in review
  since Sept, 695 commits stale) and the Devices tab (jyhk.31).
- Recommendation: a real `pico2_w` headless board profile, plus finishing the Devices
  epic (R5-R7). Do not stream the framebuffer to the web. Smallest useful release is
  about 7 beads.

## 1. What breaks or is wasted on a stock Pico 2 W

| Area | Evidence | On a Pico 2 W |
|---|---|---|
| Board gate | firmware/CMakeLists.txt:220-232 accepts any RP2350 board with CYW43 support; firmware/src/board.h:115-156 default branch = Pimoroni+Waveshare map (board.h:6 names pico2_w as same form factor) | pico2_w passes CMake, gets the Waveshare pin map |
| CYW43 pins | sdk boards/pico2_w.h:123-149 vs pimoroni_pico_plus2_w_rp2350.h:97-123: REG_ON 23, DATA 24, CS 25, CLK 29 on both; LED is WL_GPIO0 on both | Identical. The radio should come up |
| Flash layout | CMakeLists.txt:865 PL_FLASH_BANK_STORAGE_OFFSET = 16MB - 3*4096 (0xFFD000); :880 ESP record sector 0xFFC000; persist.h:13-17 | **pico2_w build:** compile error at sdk btstack_flash_bank.c:53 static_assert(OFFSET+TOTAL <= PICO_FLASH_SIZE_BYTES=4MB). **Pimoroni uf2 on Pico 2 W:** compiled size is 16 MB, so the hardware_flash/flash.c:116 hard_assert passes and the erase/program goes to 0xFFD000 on a 4 MB chip. It most likely aliases to 0x3FD000 (by coincidence the same relative sector), but that is unverified (VERIFY) |
| Image size | firmware/build Release: text 842 KB, __flash_binary_end 0x100CDA20 (about 0.82 MB) | Fits 4 MB easily. persist.c:678-693 collision check holds |
| PSRAM | psram.c:40 CS on GPIO47 (not bonded out on RP2350A; same die, so the register writes are harmless). main.c:492 pl_psram_init fails into psram_fail_safe_state (psram.c:191,265) | Graceful. Lost: album art (usb_np_itf.c:431), buffered frame (main.c:351), xfade (main.c:814). All irrelevant without a screen. Audio does not use PSRAM |
| SRAM / UI heap | board.h:164-166 heap = W*H*2 + 81408 = 196,608 B at 240x240; main.c:439, pl_ui_create main.c:780; bss 301,876 B | Same 520 KB, so it fits. 115 KB of framebuffer is wasted but not binding. Reclaim it later only if needed |
| Display | ST7789 write-only SPI GP8-13 | Blits go nowhere, so no hang. Render and blit CPU on core 0 is wasted (full-frame blit about 12-13 ms) |
| Buttons | pull-ups GP2,3,15-21 (board.h:145-154) | Float high, so they read as "not pressed". Harmless |
| BOOTSEL | X+Y combo main.c:1090-1094 unreachable; physical BOOTSEL exists; web installer uses PICOBOOT/resetd (web/src/update/flash.ts) | OK: updates work from the web, and the physical button is the recovery path |
| Fast XIP | CMakeLists.txt:580-598 boot2_pl_xip.S, flash at 75 MHz on every board | Likely fine (Winbond W25Q32-class), but a different part than the Pimoroni (VERIFY). Recover with physical BOOTSEL |
| Web installer | web/src/update/binaryInfo.ts:54 boardFromName; CI ships pico_link / -hw / -debug only (.github/workflows/firmware.yml:71-85) | Needs a pico2w BoardId + CI matrix entry |
| RF | Pico 2 W: CYW43439 chip-down + PCB antenna; Pimoroni: RM2 module | LDAC 990 margin and range unmeasured (VERIFY) |

**Verdict:**
- Today's Pimoroni uf2 very likely boots and enumerates as a sound card on a Pico 2 W.
- It is unusable: no web pairing, never discoverable (bt.c:786; design 13.2), no
  buttons.
- No build flag fixes it. PICO_BOARD=pico2_w fails to compile on the persist offset.
- The fix is small: derive both flash offsets from PICO_FLASH_SIZE_BYTES.

## 2. Device-only actions vs existing host ops

Transport: iface-6 vendor control requests (usb_config_itf.h:132-151). HOST_OP
table: core/src/app/host_op.rs:192-214. Advertised op mask: usb_config_itf.h:337-346.

| Action | Web/USB today | Gap |
|---|---|---|
| Scan + results | Core ops 7/8 done (host_op_radio.rs:140-180); ui-ffi pl_ui_radio = GET_RADIO 0x08 (ui-ffi/src/lib.rs:4949) | **Missing:** C 0x08 SETUP+publish; op_mask bits 7-13 deliberately unset (usb_config_itf.h:339); web session (jyhk.30, stale branch); Devices tab (jyhk.31) |
| Pair / connect / switch | Op 9 in core | Same gap. SSP from the dongle with no PIN entry (bt.c:1310-1316); NeedsPin stays out (design 13.2) |
| Disconnect / forget | Ops 10/11 in core | Same gap |
| Cancel connect | Op 13 in core | C side was dead (design 13.1, R0b); 57pc open. Check before advertising |
| LDAC quality per device | Op 12 in core | Unadvertised. No web UI |
| Codec per device | **Shipped** op 23, web/src/home/settings/CodecCard.tsx | none |
| EQ create/edit/assign/preview/import | **Shipped** ops 1-6, web/src/home/effects/ | none |
| Paired list | **Shipped** GET_LIBRARY 0x05 | Live link state via GET_RADIO |
| Status: codec, kbps, meter, faults | **Shipped** GET_TELEMETRY 0x03; web FaultStrip.tsx | Connect-failure reasons come via GET_RADIO (fixtures/radio/reasons.json) |
| Backup / restore | **Shipped** ops 14-20 + 0x09 | none |
| Voice mode | **Shipped** op 22 | none |
| Buffer (cushion), LDAC min (ABR floor), Show alerts | none (core/src/app/screens/settings.rs:72-77) | 2-3 new ops, a pattern copy of op 21 |
| Brightness / Screensaver / Now-playing view / Debug | op 21 only | Moot when headless |
| Firmware update | **Shipped** web PICOBOOT installer | pico2w BoardId + artifact |

Takeaway: the only hard gap is pairing and radio control from the web. Its design
(.planning/design/2026-09-27-iface6-eq-management-protocol.md sec 13) and its core
half are already merged.

## 3. Options

**A. Mirror the panel (headless render, framebuffer over USB + NAV op).**
- Quick path: little firmware (debug_remote.c already injects NavIntents).
- Cost:
  - about 115 KB/frame over EP0 at about 410 KB/s is about 3 fps, sharing the USB
    budget with audio;
  - explicitly rejected by ADR 2026-09-26 Amendment 2 (no pixel-clone LCD in the
    page);
  - keeps the dead render cost, and makes a d-pad emulator the product's UX.
- Load-bearing debt. Reject (dev tool at most).

**B. Headless board profile + host ops (recommended).**
- `pico2_w` in board.h with PL_BOARD_HAS_DISPLAY 0 / HAS_BUTTONS 0:
  - skip panel init, render and blit (core still owns model, fold and persistence:
    one control path);
  - skip PSRAM on RP2350A;
  - flash offsets from PICO_FLASH_SIZE_BYTES.
- GET_INFO features bit HEADLESS, so the web hides screen-only settings and makes
  Devices primary.
- Finish Devices R5-R7. Add the 2-3 settings ops.
- Every op queues the same Command the buttons do (design 13.1).

**C. Feedback (add-on to B):**
- **LED** (CYW43 WL_GPIO0, the same on the Pimoroni, so both boards benefit): no
  host / idle / scanning / connecting / streaming / fault, at low rate, from thread
  context.
- **BOOTSEL as a button:** needs QSPI CS taken from XIP with both cores out of flash
  while LDAC runs on core 1. Feasible via flash_lockout.c but audio-risky. Possible
  uses: "reconnect last" or "pair nearest headset in pairing mode" (that one can grab
  a neighbour's headset). Optional, design first.

**Product decision first (Vera/Andreas).**
- ADR 2026-09-26: the web is optional, and a web-only feature is a bug. B adds parity,
  not web-only features, but a board where the web is REQUIRED is a new product
  variant.
- Needs a short ADR: "headless profile: web is the only UI on boards without a
  display", plus the support level (community artifact vs supported board).

## 4. Phased plan

| Phase | Beads | Content |
|---|---|---|
| P0 | 1 | ADR: headless profile + support level |
| P1 boot | 3 | (a) firmware: pico2_w profile, offsets from PICO_FLASH_SIZE_BYTES (persist + ESP record; 16 MB layout must stay bit-identical), display/input/PSRAM compiled out, HEADLESS bit; (b) CI artifact pico_link-pico2w.uf2 + web installer BoardId; (c) web gating of screen-only settings |
| P2 devices | 3-4 (existing) | jyhk.29 C 0x08 + op_mask 7-12; jyhk.30 rebase/redo (695 behind); jyhk.31 Uma + build; check 57pc/R0b before op 13 |
| P3 settings | 2 | Ops for Buffer, LDAC min, Show alerts; web UI incl. op 12 |
| P4 feedback | 1-2 (+1 opt.) | LED status (both CYW43 boards); optional BOOTSEL gesture (design + audio-under-load proof) |
| Verify | 1-2 | Tess on a real Pico 2 W |

**Smallest useful first release: P1 + P2 (about 7 beads).**
- What it delivers: a pico2w uf2 where the web pairs, connects, switches and forgets
  headphones, and codec, EQ, voice and backup already work.
- After one pairing, the existing auto-reconnect works with no page open.
- P2 is open epic work that also benefits the screen boards.

## 5. Only verifiable on a real Pico 2 W

The project's reference Pico 2 W runs USBPods, so reflashing it loses that reference.
1. Boot with fast-XIP boot2 on the 4 MB part.
2. Persist survives power cycle and reflash at the derived offset, with no UF2
   metadata-block collision (16 MB rationale: CMakeLists.txt:845-864).
3. PSRAM probe fails cleanly on RP2350A.
4. Radio bring-up; LDAC 990/Adaptive throughput and range on the PCB antenna.
5. USB audio enumeration; web pair end to end (scan, pair, persist, auto-reconnect).
6. LED; BOOTSEL read under LDAC load (if P4b).
7. Web installer on a blank and an old Pico 2 W.

## 6. WH-1000XM4 caveats
- **LDAC:** needs Sony app "Priority on sound quality". It is not available with
  multipoint ("Connect to 2 devices simultaneously") on; the XM4 then uses SBC/AAC.
  Sony behaviour (VERIFY on the user's unit).
- **Voice:** mSBC mic works on CYW43 boards, but the XM4's CVSD fallback does not
  (no legacy SCO on this radio; README "headset microphone"). Self-builders need SDK
  patch 10 (CMakeLists.txt:196-205, tools/apply-sdk-patches.sh) or the XM4's HFP SLC
  never completes.
- **Pairing:** hold power about 7 s. The dongle always initiates (not discoverable),
  so the web scan must run while the XM4 is in pairing mode.
