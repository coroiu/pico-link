# Pico Link

**Hi-res Bluetooth audio for any computer, with a screen that shows you what
the link is doing.**

Plug Pico Link into a USB port and the computer sees a plain sound card: no
driver, no app. Pico Link sends that audio to your Bluetooth headphones in
**LDAC at up to 990 kbps** and shows the codec, the live bitrate and the output
level on its own display.

![Pico Link on a desk, streaming LDAC at 990 kbps to a pair of WH-1000XM3](docs/images/photo_home.jpg)

Most Bluetooth dongles give you one button, one LED, and no way to tell which
codec you actually got. Pico Link has a colour screen and real controls, so you
pair, switch headphones, pick quality and watch the link on the device itself.

- **LDAC up to 990 kbps**, SBC fallback, adaptive bitrate that steps down
  instead of stuttering when the air gets busy
- **Live link on screen**: codec, bitrate, stereo meter, volume, and a plain
  reason when quality drops (`AIR CONGESTED`, not just a crackle)
- **Headphones managed on the device**: pair, switch, forget; pairings survive
  a power cycle and reconnect on their own
- **Per-headphone EQ**: up to 10-band parametric EQ, crossfeed and preamp,
  with AutoEQ and Equalizer APO import
- **Now playing with album art** from your Mac (optional helper)
- **Free web companion** at **[picolink.coroiu.com](https://picolink.coroiu.com/)**:
  live view, EQ editor, backup, and firmware install in the browser

**Get it running:** buy the two off-the-shelf boards listed under
[Hardware](#hardware), plug the screen onto the Pico, and install the firmware
from [picolink.coroiu.com](https://picolink.coroiu.com/) or the
[latest release](https://github.com/coroiu/pico-link/releases/latest). No
soldering.

## What it does

- **Driverless USB audio in.** A standard USB Audio Class device; the host just
  sees a sound card.
- **LDAC out, with SBC fallback.** Adaptive bitrate steps down when the air
  gets crowded, or lock a headphone to a fixed quality. LDAC and SBC are the
  codecs today.
- **The link, on screen.** Codec, live bitrate, a stereo output meter,
  headphone volume, and a status strip that says *why* when something degrades.
  Each headphone has its own page with codec, quality, effect, sample rate and
  link details.
- **Headphones managed on the device.** Pair new ones with a guided scan,
  switch between paired ones, forget old ones, all from the buttons. Pairings
  are saved the moment you pair and reconnect automatically.
- **Volume and media keys.** Set volume on the device; it stays in step with
  the computer and the headphones. The headphones' play/pause and skip buttons
  control the computer.
- **Per-headphone EQ.** Up to 10-band parametric EQ, crossfeed and preamp,
  processed on the dongle. Effects are presets you assign to headphones, so
  forgetting a pair never loses your tuning. Import from AutoEQ or Equalizer
  APO.
- **Now playing.** With the optional macOS helper running, Pico Link shows the
  track title, artist and progress, and an idle view with album art (Cover or
  Split style, with a level meter and an optional status bar).
- **Display settings.** Screen brightness, and a screensaver that dims or turns
  the screen off after a timeout you choose.

<table>
  <tr>
    <td><img src="docs/images/photo_devices.jpg" alt="Devices screen listing a connected and a paired headphone, plus Pair new headphones"></td>
    <td><img src="docs/images/photo_device.jpg" alt="Per-device screen showing codec, Adaptive quality, effect and address"></td>
  </tr>
  <tr>
    <td align="center"><sub>Pair, switch and forget headphones</sub></td>
    <td align="center"><sub>Per-headphone codec, quality and effect</sub></td>
  </tr>
  <tr>
    <td><img src="docs/images/render_split_240.png" alt="Split now-playing view at 240x240: album art, level meter, title, artist and progress"></td>
    <td><img src="docs/images/render_split_320.png" alt="Split now-playing view at 320x240 on the custom board"></td>
  </tr>
  <tr>
    <td align="center"><sub>Now playing, 240x240 (emulator render, test artwork)</sub></td>
    <td align="center"><sub>Now playing, 320x240 custom board (emulator render)</sub></td>
  </tr>
</table>

## Web companion

[picolink.coroiu.com](https://picolink.coroiu.com/) runs in Chrome or Edge
(WebUSB) with nothing to install.

- **Live view**: the same link status and meter as the device, bigger.
- **Effects editor**: drag the EQ curve by hand and hear changes live on the
  connected headphones before saving them to the dongle. Drop a `.txt` export
  from AutoEQ or Equalizer APO onto the page to import it.
- **Backup and restore**: save effects and headphone settings to a file and
  restore them. Link keys are not included,
  so restored headphones need pairing again.
- **Firmware install and update**: flash the latest release straight from the
  browser, even onto a blank board. It updates the RP2350 only; the custom
  board's ESP32 is not updated this way. Dragging the `.uf2` onto the `RP2350`
  drive still works too.

![Web companion Home view: live LDAC bitrate and stereo output meter](docs/images/screencap_home.gif)

![Web companion Effects editor: 10-band parametric EQ curve, band table, crossfeed and preamp](docs/images/screenshot_effects.png)

### Linux

Needs a udev rule so the browser can claim the device without root:

```sh
sudo cp tools/udev/70-pico-link.rules /etc/udev/rules.d/
sudo udevadm control --reload
sudo udevadm trigger
```

Replug the device, then open the web companion in Chrome or Edge. Linux is
untested on real hardware so far; report back if you try it.

## Now-playing helper (macOS)

A small background helper sends the current track and album art from your Mac
to Pico Link. It is optional: everything else works without it.

```sh
brew tap coroiu/pico-link
brew trust --formula coroiu/pico-link/pico-link-helper   # recent Homebrew only
brew install pico-link-helper
brew services start pico-link-helper
```

It reads the system now-playing session on macOS 15.4+ through a third-party
adapter when that is installed, and otherwise falls back to AppleScript for
Spotify and Apple Music. `pico-link-helper status` shows what it is doing.
macOS only for now; Windows and Linux are not supported yet.

## Hardware

Pico Link runs on two boards from one firmware tree.

### Pimoroni Pico Plus 2 W + Waveshare LCD (build this one)

Two off-the-shelf boards. The LCD plugs straight onto the Pico; no soldering.

| Part | |
|------|--|
| [Pimoroni Pico Plus 2 W](https://shop.pimoroni.com/products/pico-plus-2-w) | RP2350B, 8MB PSRAM, 16MB flash, RM2 radio (Bluetooth 5.2 Classic + LE), USB-C |
| [Waveshare Pico-LCD-1.3](https://www.waveshare.com/wiki/Pico-LCD-1.3) | 240x240 IPS, ST7789, SPI, 5-way joystick + 4 buttons |

Firmware: `pico_link.uf2`. The joystick navigates; Up/Down sets volume on
Home. Album art is dithered to 16-bit colour on this panel.

### Pico Link custom board

A purpose-built board designed in the open at
[coroiu/pico-link-hw](https://github.com/coroiu/pico-link-hw) (KiCad PCB, BOM
and an OpenSCAD enclosure): an upright desk-clock-style device with the knob on
the left, screen in the middle and buttons on the right.

| | |
|--|--|
| MCU | RP2350B, 16MB flash, 8MB PSRAM |
| Bluetooth | ESP32-WROOM-32UE as a Bluetooth Classic HCI coprocessor over UART at 3 Mbaud, with an external U.FL antenna |
| Display | 2.4" Crystalfontz CFAF240320A0-024SN ST7789V, used as 320x240 landscape |
| Controls | Rotary encoder with push (volume, scrolling) + A/B/X/Y buttons |
| USB | USB-C |

Firmware: `pico_link-hw.uf2`. Things only this board does:

- **HD voice (experimental).** Press B on Home to switch the headphones into
  headset mode: their microphone appears on the computer as a USB mic (mSBC
  wideband, or CVSD), with an optional mic boost in the effect settings. Music
  plays at call quality while it is on. Needs the ESP32 controller built with
  SCO support (`.planning/design/2026-12-07-esp32-hci-3mbaud-sco.patch`).
- **Album art in 18-bit colour**, against 16-bit on the Pimoroni panel.

**This board is not for sale.** The design files are public under the
PolyForm Noncommercial licence, so you can have one made yourself, but it is a
project, not a kit: the display and antenna are fitted by hand, and the ESP32
needs a custom HCI controller image
(`.planning/design/2026-12-06-esp32-hci-controller-recipe.md`). Its bring-up is
recent, so expect rough edges.

### Why RP2350

LDAC rides on A2DP, which needs Bluetooth Classic (BR/EDR). That rules out most
hobbyist wireless MCUs: the ESP32-S3 is BLE-only, and the original ESP32 has
BR/EDR but no USB device peripheral, so it can't be a sound card. The RP2350
does USB audio, the screen and the app; the radio is the CYW43439 on the
Pimoroni board and an ESP32 acting purely as a Bluetooth controller on the
custom board.

## Status

Working and in daily use: LDAC streaming, adaptive bitrate, on-device pairing
and device management, EQ and crossfeed, now playing, and the web companion.
Tested on macOS; Windows and Linux support is in progress.

Hands-free calls (HFP) do not work on the Pimoroni board: the CYW43439 can't
route SCO audio the way it would need. On the custom board, HD voice (above)
covers the headset microphone.

## Install

Easiest: open [picolink.coroiu.com](https://picolink.coroiu.com/) in Chrome or
Edge and use the firmware installer.

By hand: download the `.uf2` for your board from the
[latest release](https://github.com/coroiu/pico-link/releases/latest)
(`pico_link.uf2` for Pimoroni, `pico_link-hw.uf2` for the custom board), hold
**BOOTSEL** while plugging the board in, and copy the file onto the `RP2350`
drive.

## Building

### Firmware

Needs pico-sdk 2.1.1, the Arm GNU toolchain and a Rust toolchain (pinned in
`rust-toolchain.toml`). Apply the vendored SDK patches once, then build:

```sh
export PICO_SDK_PATH=~/.pico-sdk/sdk/2.1.1
tools/apply-sdk-patches.sh
cmake -S firmware -B firmware/build -DCMAKE_BUILD_TYPE=Release
cmake --build firmware/build -j
```

Hold **BOOTSEL** while plugging the board in and copy
`firmware/build/pico_link.uf2` onto the `RP2350` drive.

That builds for the Pimoroni Pico Plus 2 W + Waveshare Pico-LCD-1.3. For the
custom board, pass `PICO_BOARD` in a separate build directory:

```sh
cmake -S firmware -B firmware/build-hw -DCMAKE_BUILD_TYPE=Release -DPICO_BOARD=pico_link_hw
cmake --build firmware/build-hw -j
```

The custom-board build expects the ESP32 to run the 3 Mbaud HCI controller. For
an ESP32 on a stock 921600-baud image, add
`-DPL_ESP32_HCI_BAUD=921600 -DPL_BT_LDAC_MAX_KBPS=330` (921600 baud cannot
carry LDAC 990). Pin map and per-board settings: `firmware/src/board.h`.

The custom board's BOOTSEL and RESET buttons face into the PCB, so it has
these ways back into the USB bootloader:

- `picotool reboot -f -u` (USB working, firmware running)
- hold **X+Y** for about 2-3 s (firmware running)
- hold the **encoder knob** while plugging in USB (or across any reset). It
  is checked before the clocks, USB or display start, so it also works for an
  image that hangs during boot. The knob must stay pressed for the whole
  check (a few ms to ~50 ms), so a bounce or a glitch does not trigger it.

### Desktop emulator

The UI runs on the desktop too, so it can be developed with no hardware:

```sh
cargo run --bin desktop   # windowed emulator
cargo test
```

### Web companion

```sh
cd web && npm install && npm run dev
```

Runs against a simulated device by default. See [`web/README.md`](web/README.md).

### Helper

```sh
cd helper && cargo run -- run --dry-run   # prints what it would send, no USB
```

## How it's built

C owns the firmware (pico-sdk, BTstack, TinyUSB, Sony's libldac), with the
LDAC encoder and the EQ running on the second core. The display and UI are a
platform-free Rust `no_std` crate called over a narrow FFI, which is what lets
the same UI run in the desktop emulator. Architecture decisions live in
`.planning/decisions/`, designs in `.planning/design/`.

## Credits and licence

The audio and radio half draws on
**[USBPods](https://github.com/wasdwasd0105/USBPods-Pico2W)** by wasdwasd0105
(UAC in, SBC/AAC/LDAC/LHDC out on a Pico 2 W) as a reference for how pico-sdk,
BTstack, TinyUSB and libldac fit together on this hardware.

LDAC encoding uses Sony's Apache-2.0 `libldac`; Bluetooth is BlueKitchen's
BTstack as distributed with the Pico SDK. Third-party components and their
licences are listed in [`NOTICE`](NOTICE).

Pico Link is licensed under the [PolyForm Noncommercial License 1.0.0](LICENSE.md).
