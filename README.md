# Pico Link

**A USB-to-Bluetooth audio dongle with a screen. Hi-res wireless audio for your
computer, and you can see what the link is doing.**

Plug it into a USB port and the computer sees an ordinary sound card. Pico Link
sends that audio to your Bluetooth headphones, in **LDAC at up to 990 kbps**
when they support it, and shows the codec, live bitrate and output level on its
own display. You pair and switch headphones on the device, with no driver or app
needed on the computer.

From v0.18.0 a stock Raspberry Pi Pico 2 W works too, without a screen: you set
it up and control it from the web companion. See
[Pico 2 W](#raspberry-pi-pico-2-w-without-a-screen).

![The Pico Link custom board in its printed case, showing Home: LDAC at 990 kbps, output meter and the current track](docs/images/photo_home.jpg)

![The same device showing the Split cover view: album art, track, artist, output meter and progress](docs/images/photo_cover.jpg)

*The custom Pico Link board. You can build the same firmware on two
off-the-shelf boards, see [Hardware](#hardware).*

<table>
  <tr>
    <td width="50%"><img src="docs/images/photo_pimoroni_playing.jpg" width="100%" alt="The Pimoroni build on a wooden desk, showing the now-playing view: album art, level meter, track and progress"></td>
    <td width="50%"><img src="docs/images/photo_pimoroni_home.jpg" width="100%" alt="The Pimoroni build showing Home: LDAC adaptive at 660 kbps, output meter and the current track"></td>
  </tr>
  <tr>
    <td align="center"><em>Pimoroni Pico Plus 2 W build: now playing</em></td>
    <td align="center"><em>Pimoroni Pico Plus 2 W build: Home</em></td>
  </tr>
</table>

## Features

This list describes the boards with a screen. The Pico 2 W has none, so there you
see and manage these things in the web companion instead.

- **Driverless USB audio in.** Two USB audio modes. Pick one in Settings on
  the dongle or on the web Dongle page.
  - **Standard** is for computers, and it's the default. USB Audio Class 2,
    16-bit / 48 kHz.
  - **Compatible** is for game consoles and older devices. USB Audio Class 1.
  - In Compatible mode the volume syncs one way. Changing it on the computer or
    console changes the dongle volume, but the dongle's own volume doesn't
    change theirs.
  - **96 kHz audio** is a separate setting for Standard and Compatible. It is
    off by default. When it is on, the dongle offers 96 kHz as well as 48 kHz,
    and the computer picks which one to use. LDAC headphones that play 96 kHz
    get 96 kHz. Other headphones get 48 kHz.
  - 96 kHz audio needs a strong Bluetooth link. On a weak link it skips more
    than with it off.
  - Changing the mode, or turning 96 kHz audio on or off, restarts the dongle.
    It goes back to the old setting if the new one doesn't work.
- **Hide USB audio** (off by default). Removes the dongle's sound card from the
  computer 30 seconds after the last headphones disconnect, and brings it back
  when headphones connect. Works in Standard and Compatible. Only tried on
  macOS.
- **LDAC out, with SBC fallback.** Adaptive bitrate steps down when the link
  gets congested, or you can fix the quality per headphone. aptX and aptX HD are
  also in the firmware for headphones that offer them, but have not had a
  listening check yet.
- **The link, on screen.** Codec, live bitrate, stereo output meter, volume,
  headphone battery where the headphones report it. Turn on **Show alerts**
  in Settings (off by default) to also get a fault panel that names the problem
  (`Busy airwaves`, `Audio gap`, ...).
- **Headphones managed on the device.** Scan and pair, switch, forget. Pairings
  survive a power cycle and reconnect on their own.
- **Volume and media keys.** Volume set on the device stays in step with the
  computer and the headphones (one way only in Compatible mode, see above); the
  headphones' play/pause and skip buttons
  control the computer.
- **Per-headphone EQ.** Up to 10-band parametric EQ, crossfeed and preamp,
  processed on the dongle. Up to 8 effects, assigned to headphones, so
  forgetting a pair never loses your tuning. Imports AutoEQ and Equalizer APO
  files.
- **Headset microphone.** Press B on Home to switch to voice mode; the
  headphones' mic shows up on the computer as a USB microphone (see
  [Hardware](#hardware) for what works on which board).
- **Now playing with album art**, sent from your Mac by an optional helper. On
  the custom board, new art arrives with an animated transition in the Cover and
  Split views. The idle view defaults to Split with the level meter and status
  bar on (Settings > Now playing).
- **Screensaver**: black, dim or an animated aurora.
- **Phone control over Bluetooth.** Open the web companion in Chrome on Android
  and control the dongle without a cable. Pair the phone in Android's Pair
  prompt. The dongle gives it access after you press the dongle's button
  (Pico 2 W) or choose Allow on the screen (Pimoroni board), within 30 seconds.
  The dongle keeps up to 4 phones. Allowing a fifth removes the phone used longest ago. To stop Bluetooth to phones, turn **Phone control** off in
  Settings, or on the web Dongle page over USB. It doesn't work on the custom
  board yet. Over Bluetooth the page updates about every 1-2 seconds and has no
  level meter.
- **[Web companion](https://picolink.coroiu.com/)**: live view, EQ editor,
  backup and firmware updates from the browser.

## On the device

Shown at 320x240, as on the custom board. These are rendered by the device's UI
code on a desktop, with made-up names, tracks and artwork.

| | |
|--|--|
| ![Home: LDAC adaptive at 990 kbps with output meter, effect and now-playing card](docs/images/screen_home.png) | ![Home with the fault panel: air congested, buffer overflow, buffer starved](docs/images/screen_fault.png) |
| Home: codec, bitrate, meter and track | With Show alerts on: what is degrading |
| ![Headphones list: connected, saved, needs pairing, and Pair new headphones](docs/images/screen_devices.png) | ![Pairing scan listing four nearby audio devices with signal strength](docs/images/screen_pair.png) |
| Saved headphones | Pairing a new pair |
| ![Headphone page: codec, quality, effect, sample rate and address](docs/images/screen_device.png) | ![Effect editor: crossfeed, EQ band, frequency, gain and Q](docs/images/screen_effect.png) |
| Per-headphone codec, quality and effect | Editing an effect with the buttons |
| ![Split cover view: album art, title, artist, level meter and progress](docs/images/screen_split.png) | ![Voice mode: mSBC, 16 kHz, mic indicator](docs/images/screen_voice.png) |
| Now playing, Split style | Voice mode |
| ![Aurora screensaver](docs/images/screen_aurora.png) | |
| Aurora screensaver | |

The 240x240 board has the same screens in a square layout:

<p>
  <img src="docs/images/screen_home_240.png" width="320" alt="Home at 240x240">
  <img src="docs/images/screen_split_240.png" width="320" alt="Split cover view at 240x240">
</p>

## Hardware

One firmware tree builds for three boards: two with a screen, and a plain
Raspberry Pi Pico 2 W without one.

### Pimoroni Pico Plus 2 W + Waveshare LCD (the one to build)

| Part | |
|------|--|
| [Pimoroni Pico Plus 2 W](https://shop.pimoroni.com/products/pico-plus-2-w) | RP2350B, 8 MB PSRAM, 16 MB flash, Raspberry Pi RM2 radio (Bluetooth 5.2 Classic + LE), USB-C |
| [Waveshare Pico-LCD-1.3](https://www.waveshare.com/wiki/Pico-LCD-1.3) | 240x240 IPS, ST7789, 5-way joystick + 4 buttons |

The LCD plugs onto the Pico's header pins. If your Pico came without headers,
you need to solder a pair first. Firmware file: `pico_link.uf2`.

The **headset microphone** works on this board from v0.16.0, with mSBC (HD
voice) or CVSD. It was tried with a Sony WH-1000XM3 and, for mSBC, a
WH-1000XM4. One limit: this board cannot carry a legacy SCO link. The
WH-1000XM4 accepts CVSD only that way, so its CVSD fallback does not work; it
normally picks mSBC, which does. The custom board's microphone runs on a
different radio, so results on one board do not carry over to the other. On
this board the computer sees a new USB microphone input after the upgrade.

### Pico Link custom board

A purpose-built board, designed in the open at
[coroiu/pico-link-hw](https://github.com/coroiu/pico-link-hw) (KiCad, BOM and
OpenSCAD enclosure): knob on the left, screen in the middle, buttons on the
right.

| | |
|--|--|
| MCU | RP2350B, 16 MB flash, 8 MB PSRAM |
| Bluetooth | ESP32-WROOM-32UE as a Bluetooth Classic HCI controller over UART at 3 Mbaud, external U.FL antenna |
| Display | 2.4" Crystalfontz ST7789V, used as 320x240 landscape, album art in 18-bit colour |
| Controls | Rotary encoder with push (volume, scrolling) + A/B/X/Y |
| USB | USB-C |

Firmware file: `pico_link-hw.uf2`. The ESP32 runs its own small
[controller image](firmware/esp32-controller/README.md), which the web
companion can write through the board. This board has the headset microphone
too.

**This board is not for sale.** The design files are public under the PolyForm
Noncommercial licence, so you can have one made, but it is a project rather
than a kit, and it is young: expect rough edges.

### Raspberry Pi Pico 2 W, without a screen

A stock [Raspberry Pi Pico 2 W](https://www.raspberrypi.com/products/raspberry-pi-pico-2/)
is supported from v0.18.0, **without a screen only**: there is nothing to solder,
and everything is set up and controlled from the
[web companion](https://picolink.coroiu.com/) in Chrome or Edge. A Pico 2 W with
an LCD fitted is not a supported combination. Firmware file:
`pico_link-pico2w.uf2`.

1. Download `pico_link-pico2w.uf2` from the
   [latest release](https://github.com/coroiu/pico-link/releases/latest). Hold
   **BOOTSEL** while plugging the board in, and copy the file onto the `RP2350`
   drive. The web companion's installer can do this too.
2. Open the web companion and connect to the dongle; with no headphones saved
   it goes straight into pairing.
3. Put the headphones in pairing mode, search, and pair them. They reconnect on
   their own after that, with no page open.

Searching again while audio is playing pauses the sound for up to 30 seconds;
the page asks first.

The onboard LED is the only status on the board:

| LED | Meaning |
|-----|---------|
| Blinking, once a second | No headphones connected |
| On, with a short blink every 2 s | Connected |
| On | Audio is playing |
| Fast blinking | Pairing from the button |
| Very fast blinking | A phone is asking for access |
| On, with two short blinks every 2 s | Voice mode |

After a button press the light flickers to confirm, or flashes three times
quickly if that action is not possible right now.

The **BOOTSEL** button also works as a control button while the dongle runs:

| Button | Default |
|--------|---------|
| Single press | Voice mode (headset microphone) on or off |
| Double press | Play / pause |
| Hold for 1 s | Pair new headphones |

You can change all three on the web companion's Dongle page. The other choices
are next track, connect/disconnect, next paired headphones, change LDAC quality,
or nothing.

To pair from the button, first put the headphones in pairing mode near the
dongle: it connects to the strongest audio device it finds. Press again to
cancel.

With a Sony WH-1000XM4, LDAC needs **Priority on sound quality** selected in
Sony's app. Album art, the screensaver and the other screen features do not
exist on this board.

### Why RP2350

LDAC travels over A2DP, which needs Bluetooth Classic (BR/EDR). The ESP32-S3 is
BLE-only, and the original ESP32 has BR/EDR but no USB device peripheral, so it
cannot be a sound card on its own. The RP2350 does the USB audio, the screen and
the application; the radio is the CYW43439 on the Pimoroni board and the Pico 2 W,
or an ESP32 used purely as a Bluetooth controller on the custom board.

## Install and update

**In the browser (easiest):** open
[picolink.coroiu.com](https://picolink.coroiu.com/) in Chrome or Edge and follow
the firmware installer. It works on a new or blank board too.

**By hand:** download the `.uf2` for your board from the
[latest release](https://github.com/coroiu/pico-link/releases/latest), hold
**BOOTSEL** while plugging the board in, and copy the file onto the `RP2350`
drive.

| Board | File |
|-------|------|
| Pimoroni Pico Plus 2 W | `pico_link.uf2` |
| Pico Link custom board | `pico_link-hw.uf2` |
| Raspberry Pi Pico 2 W (no screen) | `pico_link-pico2w.uf2` |

(`pico_link-debug.uf2` in a release is a development build; you do not need it.)

Copying a `.uf2` updates the RP2350 only. On the custom board, update the ESP32
from the web companion.

The custom board's BOOTSEL button faces into the case, so to reach the
bootloader, either:

- hold the **encoder knob** while plugging in USB (works even if the firmware
  hangs during boot), or
- hold **X+Y** for about 2-3 seconds while the firmware is running.

## Web companion

[picolink.coroiu.com](https://picolink.coroiu.com/) runs in a Chromium browser
on a computer (Chrome, Edge) and talks to the device over WebUSB. A dongle with a
screen does not need it; pairing, switching, codec choice and sound profiles all work
from its own screen. The Pico 2 W has no screen and is set up from this page.

- **Home**: codec, bitrate and output meter, plus the things you change while
  listening: LDAC quality, sound profile, headset microphone and which
  headphones are connected.
- **Headphones**: search, pair, connect and forget; per pair, pick the codec,
  LDAC quality and sound profile.
- **Sound**: sound profiles. Drag the EQ curve, hear the change on the connected
  headphones, then save it to the dongle. Drop an AutoEQ or Equalizer APO `.txt`
  onto the page to import it.
- **Dongle**: firmware install and update (including the ESP32 controller on the
  custom board), audio buffer and lowest Adaptive quality, the button and light
  on a board without a screen, USB audio mode and Hide USB audio, and backup
  and restore of sound profiles,
  headphone settings and device settings. Bluetooth pairings are not included,
  so restored headphones need pairing again.

Screen settings (brightness, screensaver, views) are set on the device, not here.

![Web companion Home for a Pico 2 W: LDAC adaptive bitrate, output meter, quality, sound profile, microphone, headphone switching and the board's button and light](docs/images/web_home.jpg)

![Web companion Sound page: profile list, EQ curve, band table, preamp, crossfeed and mic boost](docs/images/web_sound.jpg)

*Screenshots use the page's built-in simulated device.*

### Linux

The browser needs a udev rule to open the device without root:

```sh
sudo cp tools/udev/70-pico-link.rules /etc/udev/rules.d/
sudo udevadm control --reload
sudo udevadm trigger
```

Replug the device afterwards. This has not been tried on real Linux hardware.

## Now-playing helper (macOS)

An optional background helper that sends the current track and album art from
your Mac to Pico Link.

```sh
brew tap coroiu/pico-link
brew trust --formula coroiu/pico-link/pico-link-helper   # if your Homebrew asks
brew install pico-link-helper
brew services start pico-link-helper
```

It reads the system now-playing session through the bundled
[mediaremote-adapter](https://github.com/ungive/mediaremote-adapter), and falls
back to AppleScript for Spotify and Apple Music. `pico-link-helper status` shows
what it is doing. There is no Windows or Linux version.

## Status

Built and used on macOS. Windows and Linux hosts are not tested yet. 96 kHz audio and
Hide USB audio have only been tried on macOS. Phone pairing has been tried on the Pico 2 W
with one Android phone; the Allow screens on the Pimoroni board have not been checked on hardware. This is a
hobby project that moves quickly; the
[releases page](https://github.com/coroiu/pico-link/releases) says what each
version has and has not been tested for.

## Building

### Firmware

You need [pico-sdk](https://github.com/raspberrypi/pico-sdk) 2.1.1 (with its
submodules), the Arm GNU toolchain (`arm-none-eabi-gcc` with newlib; CI uses 15.2.rel1), CMake,
Python 3 and Rust via `rustup` (the build adds the
`thumbv8m.main-none-eabi` target itself).

The project needs a few patches to the SDK's TinyUSB and BTstack. The script
below **edits your SDK checkout in place**, so use a copy if other projects
share it.

```sh
export PICO_SDK_PATH=~/.pico-sdk/sdk/2.1.1   # wherever your SDK is
tools/apply-sdk-patches.sh

# Pimoroni Pico Plus 2 W + Waveshare LCD
cmake -S firmware -B firmware/build -DCMAKE_BUILD_TYPE=Release
cmake --build firmware/build -j

# Pico Link custom board (separate build directory)
cmake -S firmware -B firmware/build-hw -DCMAKE_BUILD_TYPE=Release -DPICO_BOARD=pico_link_hw
cmake --build firmware/build-hw -j

# Raspberry Pi Pico 2 W, no screen
cmake -S firmware -B firmware/build-pico2w -DCMAKE_BUILD_TYPE=Release -DPICO_BOARD=pico2_w
cmake --build firmware/build-pico2w -j
```

Each build produces a `.uf2` in its build directory. Per-board pins and
settings are in [`firmware/src/board.h`](firmware/src/board.h).

Two CMake options decide which USB and control features a build has:

| Option | Default | What it does |
|--------|---------|--------------|
| `PL_HIRES_USB` | ON, all boards | Offers the 96 kHz audio setting |
| `PL_BLE_CONTROL` | ON on boards with the CYW43 radio, OFF on the custom board | Phone control over Bluetooth. Not available on the custom board; turning it on there fails the build. |

### Desktop emulator

The UI runs on the desktop, so it can be worked on without hardware.

```sh
cargo run --bin desktop                        # window, 240x240
cargo run --bin desktop -- --panel 320x240     # custom board size
cargo run --bin desktop -- --headless --frames 5 --dump-png screen.png
cargo test
```

Keys: arrows move, Enter or A select, B / Backspace / Esc go back, X and Y are
the extra buttons, `[` and `]` turn the knob.

### Web companion

```sh
cd web
npm install
npm run dev      # then open http://localhost:5173/?fake=1 for a simulated device
npm test
```

### Helper

```sh
cd helper
cargo run -- run --dry-run   # macOS: prints what it would send, uses no USB
```

## Repository layout

| Path | |
|------|--|
| `firmware/` | C firmware: boot, USB audio, Bluetooth, codecs, DSP, display driver; ESP32 controller build |
| `core/` | The UI and app logic in `no_std` Rust, platform-free |
| `ui-ffi/` | The C interface to `core/` |
| `emulator/` | Desktop emulator (windowed, headless, PNG capture) |
| `web/` | Web companion (React + TypeScript) |
| `helper/` | macOS now-playing helper (Rust) |
| `tools/` | SDK patches script, udev rule, USB console and release tools |
| `fixtures/` | Shared test data for the wire formats |
| `.planning/` | [Decisions](.planning/decisions/INDEX.md), [designs](.planning/design/INDEX.md), progress log |

C owns the firmware (pico-sdk, BTstack, TinyUSB, Sony's libldac), with the LDAC
encoder and the EQ on the second core. The UI is a Rust library called over a
narrow FFI, which is why the same UI runs in the desktop emulator.

## Credits and licence

**[USBPods](https://github.com/wasdwasd0105/USBPods-Pico2W)** by wasdwasd0105
was the reference for how pico-sdk, BTstack, TinyUSB and libldac fit together on
this hardware.

LDAC encoding uses Sony's Apache-2.0 `libldac` (its NOTICE requires Sony
certification to ship LDAC in a product), aptX uses the Apache-2.0 encoders from
the Android Open Source Project, and Bluetooth is BlueKitchen's BTstack as
distributed with the Pico SDK. See [`NOTICE`](NOTICE) for third-party licences.

Pico Link is licensed under the
[PolyForm Noncommercial License 1.0.0](LICENSE.md): free for personal,
non-commercial use.
