# macOS source for the helper

`pico-link-helper macos [--dry-run]` reads the system now-playing session.

Layers (chosen once at startup, reason logged on stderr):
1. **MediaRemote via ungive/mediaremote-adapter** (any player, artwork, works on 15.4+) when the adapter is installed and its own `test` passes.
2. **AppleScript** for Spotify then Music, polled at 1 Hz. Needs Automation permission (System Settings > Privacy & Security > Automation). Spotify artwork is fetched with `curl` once per track from its https URL.

If layer 1 fails 3 polls in a row at run time it degrades to layer 2 (logged).

## The adapter (third party, BSD-3-Clause)
Not vendored. `macos/fetch-mediaremote-adapter.sh` clones https://github.com/ungive/mediaremote-adapter at the pinned commit in that script, builds it, and installs to `~/Library/Application Support/pico-link-helper/mediaremote-adapter` (override with `PICO_LINK_MRA_DIR`), copying its `LICENSE` next to the binaries. BSD-3 requires the copyright notice and licence text to travel with any redistributed copy; if the helper is ever packaged with the adapter bundled, ship that `LICENSE` and mention it in the about/notices. Bumping the pin is a review step: read the diff first. Apple can break this route at any macOS update; the self test and the AppleScript fallback exist for that reason.

Env: `PICO_LINK_MRA_DIR`, `PICO_LINK_MAC_LAYER=osascript`.

## Try it
`helper/macos/try-live.sh 30` while music plays (dry run, no USB).
