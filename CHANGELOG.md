# Changelog

What changed in each Pico Link firmware release, written for people who use the
dongle. The web companion shows the entries between your installed version and
the one you are about to install.

Format: one `## [x.y.z] - YYYY-MM-DD` section per release, then `### Added`,
`### Changed` or `### Fixed` lists of `- ` items. Newest first. A release that
is not listed here simply shows no notes. `tools/make-firmware-manifest.py`
embeds this file in the release manifest.

## [0.18.0] - 2026-12-14

### Added
- A stock Raspberry Pi Pico 2 W without a screen now works as a Pico Link dongle, set up from the web companion.
- Redesigned web companion: new Home, Headphones, Sound and Dongle pages.
- The web Home page shows when the dongle is searching for or pairing with headphones.

### Changed
- Searching for new headphones now pauses while music is streaming, so audio no longer stutters during a search. Searches last 30 seconds, and the dongle does not search at power-up when it already has saved headphones.
- Pairing is saved even while the computer is streaming audio to the dongle.
- The web Home level meter matches the 32 segments and colours shown on the device.

### Fixed
- Connecting to headphones is more reliable when both sides try to connect at the same moment.
- The Bluetooth link is dropped cleanly on every restart, so headphones reconnect faster afterwards.
- The web companion no longer mistakes a Pimoroni board for the Pico Link board.

## [0.17.2] - 2026-12-14

### Changed
- The idle now-playing screen now starts in Split view, with the level meter and status bar switched on.

## [0.17.1] - 2026-12-14

### Changed
- The Settings row "Audio warnings" is now called "Show alerts".

## [0.17.0] - 2026-12-14

### Added
- Settings: "Show alerts" (off by default) hides audio fault notices.
- The cover transition now also plays in the Split view.
- The web companion accepts larger backup files.

### Changed
- The cover transition is always on for boards with the 18-bit screen, and its Debug setting is gone.
- On Home, the effect name sits on the codec row, or under the level meter when the two would overlap.

## [0.16.0] - 2026-12-14

### Added
- Microphone support on the Pimoroni Pico Plus 2 W: headset calls work over Bluetooth.

### Fixed
- Sony WH-1000XM4 headphones no longer stall while setting up a call.
- The radio on Pimoroni boards no longer drops audio when the Bluetooth chip reports a hardware error.

## [0.15.0] - 2026-12-13

### Added
- Cover transition: album art slides or fades into the next track instead of jumping. It is opt-in and can be switched on in Settings.

### Fixed
- Uploading large pictures from the web companion over USB no longer fails part-way.
