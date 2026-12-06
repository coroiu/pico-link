#!/bin/bash
# One-command live check of the macOS source. Start music in Spotify or Music
# (or any MediaRemote player), then run this. No USB device needed.
#
#   helper/macos/try-live.sh [SECONDS=30]
#
# Prints the source's snapshots and the messages that WOULD be sent to the
# device. Set PICO_LINK_MAC_LAYER=osascript to force the AppleScript layer
# (macOS will ask for Automation permission for Spotify/Music the first time).
set -euo pipefail
cd "$(dirname "$0")/.."
[ -d "$HOME/Library/Application Support/pico-link-helper/mediaremote-adapter" ] || [ -n "${PICO_LINK_MRA_DIR:-}" ] || ./macos/fetch-mediaremote-adapter.sh
cargo build -q
./target/debug/pico-link-helper macos --dry-run &
PID=$!
sleep "${1:-30}"
kill -INT "$PID" 2>/dev/null || true
wait "$PID" 2>/dev/null || true
