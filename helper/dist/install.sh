#!/bin/bash
# Pico Link helper installer (macOS, stage 0 of the distribution design).
#
# What the user runs (URL is a placeholder until a release is published):
#   curl -L <release-asset-url>/pico-link-helper-X.Y.Z-macos-universal.tar.gz | tar xz
#   ./pico-link-helper/install.sh
# Re-running the same two lines with a newer release is the update path.
#   ./pico-link-helper/install.sh --uninstall     removes everything it installed
#
# Installs bin/ and libexec/ into ~/.local/share/pico-link-helper, symlinks
# ~/.local/bin/pico-link-helper, and turns on login autostart (a LaunchAgent).
# The LaunchAgent points at the REAL installed binary, not the symlink, so the
# helper finds libexec/ next to it and the plist stays valid across updates.
#
# Environment overrides (mainly for tests):
#   PICO_LINK_PREFIX            install dir (default ~/.local/share/pico-link-helper)
#   PICO_LINK_BIN_DIR           symlink dir (default ~/.local/bin)
#   PICO_LINK_NO_AUTOSTART=1    do not touch launchd
#   PICO_LINK_AUTOSTART_LABEL   LaunchAgent label (read by the helper itself)
#   PICO_LINK_FORCE_OS          pretend `uname -s` returned this (tests only)
set -euo pipefail

OS="${PICO_LINK_FORCE_OS:-$(uname -s)}"
if [ "$OS" != "Darwin" ]; then
  echo "install.sh: this installer supports macOS only (found $OS). Windows and Linux packages are not available yet." >&2
  exit 1
fi

HOME_DIR="${HOME:?HOME is not set}"
PREFIX="${PICO_LINK_PREFIX:-$HOME_DIR/.local/share/pico-link-helper}"
BIN_DIR="${PICO_LINK_BIN_DIR:-$HOME_DIR/.local/bin}"
LINK="$BIN_DIR/pico-link-helper"
LOG="$HOME_DIR/Library/Logs/pico-link-helper/helper.log"
APPSUP="$HOME_DIR/Library/Application Support/pico-link-helper"
AUTOSTART=1
[ "${PICO_LINK_NO_AUTOSTART:-}" = "1" ] && AUTOSTART=0

# Refuse to rm -rf something silly if a prefix override is mistyped.
case "$PREFIX" in
  ""|"/"|"$HOME_DIR"|"$HOME_DIR/") echo "install.sh: refusing unsafe prefix '$PREFIX'" >&2; exit 1 ;;
esac

autostart() { # on|off, using the installed real binary if present
  [ "$AUTOSTART" = 1 ] || return 0
  "$PREFIX/bin/pico-link-helper" autostart "$1"
}

uninstall() {
  if [ -x "$PREFIX/bin/pico-link-helper" ]; then
    autostart off || echo "warning: autostart off failed; check 'launchctl list | grep picolink'" >&2
  fi
  rm -f "$LINK"
  rm -rf "$PREFIX" "$APPSUP" "$HOME_DIR/Library/Logs/pico-link-helper"
  echo "Pico Link helper removed."
  echo "Note: the macOS Automation (AppleScript) permission it was granted stays listed in"
  echo "System Settings > Privacy & Security > Automation until you remove it there."
}

if [ "${1:-}" = "--uninstall" ]; then
  uninstall
  exit 0
elif [ $# -gt 0 ]; then
  echo "usage: install.sh [--uninstall]" >&2
  exit 2
fi

SRC="$(cd "$(dirname "$0")" && pwd)"
if [ ! -x "$SRC/bin/pico-link-helper" ] || [ ! -d "$SRC/libexec" ]; then
  echo "install.sh: run it from the extracted tarball directory (bin/ and libexec/ must sit next to it)." >&2
  exit 1
fi

# Stop the old agent first so no process runs from a directory being swapped.
if [ -x "$PREFIX/bin/pico-link-helper" ]; then
  autostart off >/dev/null 2>&1 || true
fi

# Stage next to the target, then swap with two renames.
mkdir -p "$(dirname "$PREFIX")" "$BIN_DIR"
NEW="$PREFIX.new.$$"
OLD="$PREFIX.old.$$"
rm -rf "$NEW" "$OLD"
mkdir -p "$NEW"
cp -R "$SRC/bin" "$SRC/libexec" "$NEW/"
for f in LICENSE.md NOTICE THIRD_PARTY_LICENSES; do
  [ -f "$SRC/$f" ] && cp "$SRC/$f" "$NEW/"
done
# Files fetched with curl have no quarantine, but a browser download does.
xattr -dr com.apple.quarantine "$NEW" 2>/dev/null || true
[ -d "$PREFIX" ] && mv "$PREFIX" "$OLD"
mv "$NEW" "$PREFIX"
rm -rf "$OLD"

ln -sfn "$PREFIX/bin/pico-link-helper" "$LINK"

autostart off >/dev/null 2>&1 || true   # makes the re-run idempotent whatever state launchd was in
autostart on

echo
echo "Pico Link helper installed to $PREFIX"
echo "  command: $LINK"
case ":$PATH:" in
  *":$BIN_DIR:"*) ;;
  *) echo "  $BIN_DIR is not in your PATH. Add it with:"
     echo "    echo 'export PATH=\"$BIN_DIR:\$PATH\"' >> ~/.zshrc" ;;
esac
echo "  logs:    $LOG"
echo "  The first time it reads Spotify/Music via AppleScript, macOS asks once to allow"
echo "  Automation: click OK."
echo "  Check it with: pico-link-helper status"
