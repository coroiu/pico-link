# Changelog

What changed in each Pico Link firmware release, written for people who use the
dongle. The web companion shows the entries between your installed version and
the one you are about to install.

Format: one `## [x.y.z] - YYYY-MM-DD` section per release, then `### Added`,
`### Changed` or `### Fixed` lists of `- ` items. Newest first. A release that
is not listed here simply shows no notes. `tools/make-firmware-manifest.py`
embeds this file in the release manifest.

## [0.20.0] - 2026-12-18

### Added
- Phone control, a new setting, on by default. Turning it off stops Bluetooth to phones. Paired phones stay paired.
- Turn Phone control on or off in Settings on a board with a screen, or on the web Dongle page over USB. A phone can only turn it off.
- The web Dongle page has a Phones card that lists paired phones. Forget and Forget all phones remove them.
- A phone pairs over Bluetooth first. Android shows its own Pair prompt, with no code to compare.
- The dongle gives the phone access only after you press the dongle's button (Pico 2 W) or choose Allow on its screen (Pimoroni Pico Plus 2 W).
- The dongle waits 30 seconds for you to answer. The phone can ask again from the web page.
- A paired phone without access can only ask. The dongle disconnects it after a minute without an ask.
- The Pico 2 W light blinks very fast while a phone is asking.
- The web page shows a dialog that says what is happening at each step.
- The dongle keeps up to 4 phones.
- Allowing a fifth phone removes the phone used longest ago.
- Phones paired on 0.19.0 keep their access.
- The Phones card has an Allow the next phone button. For 60 seconds, the next phone that pairs gets access without a button press.
- After three asks that weren't allowed, the dongle stops taking asks for 60 seconds. The wait doubles with each further one, up to 10 minutes.
- Phone control doesn't work on the custom board yet.
- A new 96 kHz audio setting works with Standard and Compatible. It is off by default.
- With 96 kHz audio on, the dongle offers 96 kHz as well as 48 kHz. The computer picks which one to use.
- LDAC headphones that play 96 kHz get 96 kHz. Other headphones get 48 kHz.
- Turning 96 kHz audio on or off restarts the dongle.
- 96 kHz audio turns off again after two failed tries, or two crashes soon after starting.
- 96 kHz audio is tested on macOS only.
- Phone pairing is tested on the Pico 2 W with one Android phone. The Allow screens on the Pimoroni Pico Plus 2 W aren't tested on hardware in this version.

### Changed
- Pairing a phone now starts on the phone, and access needs a press of the dongle's button or Allow on its screen.
- Pressing the button twice no longer starts phone pairing. Start pairing on the phone instead.
- New button defaults: single press Voice mode, double press Play / pause, hold Pair new headphones.
- Boards where you changed the buttons keep their settings.
- On a Pico 2 W you haven't changed, a single press now does Voice mode instead of Play / pause.
- The Hi-res USB audio mode from 0.19.0 is now Standard with 96 kHz audio on. Your setting moves over on its own.

## [0.19.0] - 2026-12-17

### Added
- USB audio mode. Standard is for computers. Compatible is for game consoles and older devices. Hi-res is for 96 kHz music. Pick it in Settings on the dongle or on the web Dongle page. The dongle restarts to apply it, and goes back to the old mode if the new one doesn't work.
- In Compatible mode the volume syncs one way. Changing it on the computer or console changes the dongle volume, but the dongle's own volume doesn't change theirs.
- Standard stays the default USB audio mode.
- With Hi-res, LDAC runs at 96 kHz on headphones that support it. Other headphones get 48 kHz.
- The dongle goes back to Standard on its own if Hi-res fails twice, or if it crashes within 60 seconds of starting Hi-res, twice in a row.
- Hi-res needs a strong Bluetooth link. On a weak link it skips more than Standard.
- Hi-res is tested on macOS only.
- Control the dongle from a phone over Bluetooth, in Chrome on Android.
- Pair the phone once, in a 60-second window you open from the dongle.
- Phone control works on the Pimoroni Pico Plus 2 W and the Pico 2 W. It doesn't work on the custom board yet.
- Over Bluetooth the web page updates about once every 1-2 seconds, and more slowly while music plays.
- Over Bluetooth the level meter on the web Home page isn't shown.
- Hide USB audio, a new setting, off by default. It hides the dongle's sound card from the computer 30 seconds after the last headphones disconnect.
- It brings the sound card back when headphones connect.
- With Hide USB audio on, a playing app may switch to the computer's speakers, and Windows may play its device sound.
- With Hide USB audio on, the web page reconnects by itself when the dongle's USB drops briefly.
- Hide USB audio is tested on macOS only.
- You can leave the web pairing wizard at any step.
- The web page shows progress while it connects to the dongle.
- The web companion shows the version of the Bluetooth chip software on the custom board.
- Press Y in Settings and its pickers to read what a setting does.

### Changed
- When the Bluetooth chip software is already current, the update wizard skips it and does not restart the chip.
- Faults use the same short names on the dongle and on the web, and their explanation pages use plain words.

### Fixed
- The dongle now detects and recovers from running out of working memory instead of freezing.
- Very long words no longer run past the edge of a headline.
- After a firmware file install, the result screen stays up when the dongle reconnects.
- The web update wizard warns when the firmware doesn't match the chip.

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

