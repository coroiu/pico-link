#!/bin/bash
# Render Formula/pico-link-helper.rb from the template.
# Usage: render-formula.sh VERSION SHA256 [URL] [OUT_DIR]
#   URL defaults to the GitHub release asset; pass file:///... to test locally.
#   OUT_DIR defaults to ./Formula next to the current directory; the file is OUT_DIR/pico-link-helper.rb.
set -euo pipefail
VERSION="${1:?usage: render-formula.sh VERSION SHA256 [URL] [OUT_DIR]}"
SHA="${2:?usage: render-formula.sh VERSION SHA256 [URL] [OUT_DIR]}"
URL="${3:-https://github.com/coroiu/pico-link/releases/download/helper-v$VERSION/pico-link-helper-$VERSION-macos-universal.tar.gz}"
OUT="${4:-Formula}"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "bad VERSION '$VERSION'" >&2; exit 1; }
[[ "$SHA" =~ ^[0-9a-f]{64}$ ]] || { echo "bad SHA256 '$SHA'" >&2; exit 1; }
HERE="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$OUT"
sed -e "s|@URL@|$URL|" -e "s|@VERSION@|$VERSION|" -e "s|@SHA256@|$SHA|" "$HERE/pico-link-helper.rb.in" > "$OUT/pico-link-helper.rb"
echo "rendered $OUT/pico-link-helper.rb"
