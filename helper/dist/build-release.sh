#!/bin/bash
# Build the macOS universal release tarball for pico-link-helper.
# Usage: helper/dist/build-release.sh VERSION OUT_DIR
# Produces OUT_DIR/pico-link-helper-VERSION-macos-universal.tar.gz and .sha256.
# Needs: rustup targets aarch64/x86_64-apple-darwin, cmake, git, cargo-about.
# Used verbatim by .github/workflows/helper-release.yml; run it locally to test.
set -euo pipefail

VERSION="${1:?usage: build-release.sh VERSION OUT_DIR}"
OUT="${2:?usage: build-release.sh VERSION OUT_DIR}"
HERE="$(cd "$(dirname "$0")" && pwd)"
HELPER="$(cd "$HERE/.." && pwd)"
ROOT="$(cd "$HELPER/.." && pwd)"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"

CARGO_VER="$(sed -n 's/^version = "\(.*\)"/\1/p' "$HELPER/Cargo.toml" | head -1)"
[ "$CARGO_VER" = "$VERSION" ] || { echo "VERSION $VERSION != helper/Cargo.toml $CARGO_VER" >&2; exit 1; }

# The pin lives in exactly one place: the developer fetch script.
PIN="$(sed -n 's/^PIN=\([0-9a-f]\{40\}\).*/\1/p' "$HELPER/macos/fetch-mediaremote-adapter.sh")"
[ -n "$PIN" ] || { echo "cannot read PIN" >&2; exit 1; }

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
NAME="pico-link-helper-$VERSION-macos-universal"
STAGE="$WORK/pico-link-helper"
mkdir -p "$STAGE/bin" "$STAGE/libexec/mediaremote-adapter"

# 1. universal helper binary
for T in aarch64-apple-darwin x86_64-apple-darwin; do
  (cd "$HELPER" && cargo build --locked --release --target "$T" --target-dir "$WORK/target")
done
lipo -create -output "$STAGE/bin/pico-link-helper" \
  "$WORK/target/aarch64-apple-darwin/release/pico-link-helper" \
  "$WORK/target/x86_64-apple-darwin/release/pico-link-helper"

# 2. universal adapter at the pin
git clone -q https://github.com/ungive/mediaremote-adapter "$WORK/mra-src"
git -C "$WORK/mra-src" checkout -q "$PIN"
[ "$(git -C "$WORK/mra-src" rev-parse HEAD)" = "$PIN" ] || { echo "adapter rev != pin" >&2; exit 1; }
cmake -S "$WORK/mra-src" -B "$WORK/mra-build" -DCMAKE_OSX_ARCHITECTURES="arm64;x86_64" >/dev/null
cmake --build "$WORK/mra-build" >/dev/null
A="$STAGE/libexec/mediaremote-adapter"
cp -R "$WORK/mra-build/MediaRemoteAdapter.framework" "$A/"
cp "$WORK/mra-build/MediaRemoteAdapterTestClient" "$WORK/mra-src/bin/mediaremote-adapter.pl" "$WORK/mra-src/LICENSE" "$A/"
echo "$PIN" > "$A/PINNED_COMMIT"
for F in "$A/MediaRemoteAdapter.framework/Versions/A/MediaRemoteAdapter" "$A/MediaRemoteAdapterTestClient"; do
  [ -e "$F" ] || continue
  lipo -info "$F" | grep -q arm64 && lipo -info "$F" | grep -q x86_64 || { echo "$F not universal" >&2; exit 1; }
done

# 3. licences (cargo-about fails on any licence outside helper/about.toml)
cp "$ROOT/LICENSE.md" "$STAGE/LICENSE.md"
cat > "$STAGE/NOTICE" <<NOTICE_EOF
Required Notice: Copyright (c) 2026 Andreas Coroiu (https://github.com/coroiu)

pico-link-helper is part of Pico Link, which is licensed under the PolyForm
Noncommercial License 1.0.0 (see LICENSE.md). Personal, non-commercial use is
permitted. Commercial use requires separate permission from the copyright
holder.

This package bundles ungive/mediaremote-adapter (BSD-3-Clause), commit $PIN,
under libexec/mediaremote-adapter/. Its copyright notice, conditions and
disclaimer are reproduced in libexec/mediaremote-adapter/LICENSE and in
THIRD_PARTY_LICENSES. The adapter's author's name is not used to promote this
product.

The Rust crates compiled into bin/pico-link-helper keep their own licences,
listed in THIRD_PARTY_LICENSES.
NOTICE_EOF
(cd "$HELPER" && cargo about generate -c about.toml about.hbs --locked -o "$STAGE/THIRD_PARTY_LICENSES")
{ printf '\n================================================================================\nungive/mediaremote-adapter (BSD-3-Clause), bundled in libexec/mediaremote-adapter\n\n'; cat "$A/LICENSE"; } >> "$STAGE/THIRD_PARTY_LICENSES"

# 4. installer (added by a separate bead; optional here)
if [ -f "$HERE/install.sh" ]; then
  cp "$HERE/install.sh" "$STAGE/install.sh"
  chmod 755 "$STAGE/install.sh"
fi

# 5. ad hoc sign nested code so arm64 will load it (not Developer ID)
codesign --force --sign - "$A/MediaRemoteAdapter.framework" 2>/dev/null || true
[ -e "$A/MediaRemoteAdapterTestClient" ] && codesign --force --sign - "$A/MediaRemoteAdapterTestClient" 2>/dev/null || true
codesign --force --sign - "$STAGE/bin/pico-link-helper"

# 6. tarball + checksum (deterministic-ish order, no extended attrs)
COPYFILE_DISABLE=1 tar -C "$WORK" -czf "$OUT/$NAME.tar.gz" pico-link-helper
(cd "$OUT" && shasum -a 256 "$NAME.tar.gz" > "$NAME.tar.gz.sha256")
echo "built $OUT/$NAME.tar.gz"
