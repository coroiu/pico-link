## Current State

**2026-12-09.** `main` is at `4c5ffc3` (tag `v0.10.0`), pushed. Design docs of
record are indexed in `.planning/design/INDEX.md`; history is in
`.planning/progress.md`.

**Two boards, one firmware tree** (`-DPICO_BOARD=...`, pin map in `firmware/src/board.h`):
- **Pimoroni Pico Plus 2 W** — reference board, CYW43 radio.
- **`pico_link_hw` (custom)** — RP2350B + ESP32 Bluetooth coprocessor, HCI over
  UART1 at 3 Mbaud, 320x240 ST7789V, rotary encoder + A/B/X/Y.
  - Hardware-verified: boot, USB audio, 8 MB PSRAM, encoder, A/B/X/Y,
    Bluetooth pair + persist + auto-reconnect, LDAC 990 at 3 Mbaud, ESP32
    controller write from the web companion.
  - **Display is still unverified on hardware: no panel fitted yet.** Field
    redesign proof on the custom board with a screen is pending (`isko.21`).
  - 75 MHz flash (`PL_FLASH_FAST_XIP`) is now default ON for all boards; the
    custom board has a boot2 knob safe mode (hold the knob at power-up).
  - ESP32 runs the `pl-ctrl 1.1.0 b3000000 sco1` controller image (3 Mbaud,
    BR/EDR only). A dead controller shows "Bluetooth chip not responding" on
    the device.

**Shipped recently**
- `v0.10.0`: ESP32 controller update from the web companion (updater mode,
  guarded ROM proxy, identify + write + recovery flows). `approved.sha256`
  holds the approved image hashes; write proven on the custom board over the
  cable. **Untested:** the radio on its antenna after an update, and
  cable-pull recovery mid-write. Update-everything proven on the live site.
- Field UI redesign (design language A) merged; Home fallback, why-page fault
  icons, wizard fixes.
- aptX / aptX HD with an on-device codec picker and per-device noted codecs.
  AAC-LC is benched (diag only, default off), not shipping.
- BT media-path wedge recovery (reboots out of a stuck send path, `pvsy`).
- Spotify now-playing helper `helper-v0.2.1` (Homebrew tap
  `coroiu/homebrew-pico-link`; Developer ID signing deferred, `ew0g`).
- Backup/restore epic `vu67` S1-S7, hardware-proven on the custom board only.

**Open**
- `isko.21` Field hardware proof (needs a panel); `vu67.9` Pimoroni -> custom
  migration acceptance (both boards + Andreas).
- `hzhp` single guided Update wizard; `zj1c` whole-package follow-ups
  (`zj1c.23` ESP-5b GET_INFO ESP fields); `e4dy` persist collision guard for
  the ESP record sector 0xFFC000.
- `2tc2.9` aptX UI/web proof; keyless Connect pairing proof (needs headphones
  in pairing mode).
- `2rte` resync_drops 0.7% at LDAC 990; `0tek` GET_LIBRARY slow after boot;
  `3col` remote forget op.
