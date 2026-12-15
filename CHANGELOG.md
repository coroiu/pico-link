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
- On the Pimoroni Pico Plus 2 W and Pico 2 W, searching for new headphones pauses the music until the search ends. A search lasts 30 seconds. The dongle doesn't search at power-up when it already has saved headphones.
- Pairing is saved even while the computer is streaming audio to the dongle.
- The level meter on the web Home page now looks like the one on the device.

### Fixed
- Connecting to headphones is more reliable when both sides try to connect at the same moment.
- Before every restart, the dongle now disconnects the Bluetooth link to the headphones.
- The web companion no longer mistakes a Pimoroni board for the custom board.

## [0.17.2] - 2026-12-14

### Changed
- The idle now-playing screen now starts in Split view, with the level meter and status bar switched on.

## [0.17.1] - 2026-12-14

### Changed
- The Settings row "Audio warnings" is now called "Show alerts".

## [0.17.0] - 2026-12-14

### Added
- Settings: "Audio warnings" (off by default) hides audio fault notices.
- The cover transition now also plays in the Split view.
- The web companion accepts larger backup files.

### Changed
- On the Pico Link board, album art now always slides and fades to the next track. The switch under Settings > Debug is removed.
- On Home, the effect name sits on the codec row, or under the level meter when the two would overlap.

## [0.16.0] - 2026-12-14

### Added
- Microphone support on the Pimoroni Pico Plus 2 W: headset calls work over Bluetooth.

### Fixed
- Sony WH-1000XM4 headphones no longer stall while setting up a call.
- The radio on Pimoroni boards no longer drops audio when the Bluetooth chip reports a hardware error.

## [0.15.0] - 2026-12-13

### Added
- Cover transition: album art slides or fades into the next track instead of jumping. It is off by default; switch it on in Settings > Debug.

