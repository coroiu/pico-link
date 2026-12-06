#!/bin/bash
# Fetch and build ungive/mediaremote-adapter at a PINNED commit. Nothing from
# that repo is vendored in pico-link: this builds it on your machine from the
# exact reviewed commit. Needs git, cmake, clang (Xcode CLT).
#
# Usage: helper/macos/fetch-mediaremote-adapter.sh [INSTALL_DIR]
# Default INSTALL_DIR matches what the helper looks for (override at run time
# with PICO_LINK_MRA_DIR).
set -euo pipefail

PIN=9e9dcbe4f05e322a35e818c256b3e960c3a74f28   # 2026-12-06, BSD-3-Clause
DEST="${1:-$HOME/Library/Application Support/pico-link-helper/mediaremote-adapter}"
SRC="$(mktemp -d)"
trap 'rm -rf "$SRC"' EXIT

git clone -q https://github.com/ungive/mediaremote-adapter "$SRC/src"
git -C "$SRC/src" checkout -q "$PIN"
[ "$(git -C "$SRC/src" rev-parse HEAD)" = "$PIN" ]
cmake -S "$SRC/src" -B "$SRC/build" >/dev/null
cmake --build "$SRC/build" >/dev/null

mkdir -p "$DEST"
rm -rf "$DEST/MediaRemoteAdapter.framework"
cp -R "$SRC/build/MediaRemoteAdapter.framework" "$DEST/"
cp "$SRC/build/MediaRemoteAdapterTestClient" "$SRC/src/bin/mediaremote-adapter.pl" "$SRC/src/LICENSE" "$DEST/"
echo "$PIN" > "$DEST/PINNED_COMMIT"
echo "installed to $DEST"
/usr/bin/perl "$DEST/mediaremote-adapter.pl" "$DEST/MediaRemoteAdapter.framework" "$DEST/MediaRemoteAdapterTestClient" test && echo "self test: PASS"
