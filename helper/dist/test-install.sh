#!/bin/bash
# Tests install.sh against a faked tarball dir. Touches no launchd. Run: helper/dist/test-install.sh
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
mk() { # version
  rm -rf "$T/tb"; mkdir -p "$T/tb/bin" "$T/tb/libexec/mediaremote-adapter"
  printf '#!/bin/sh\necho "stub %s"\n' "$1" > "$T/tb/bin/pico-link-helper"; chmod 755 "$T/tb/bin/pico-link-helper"
  echo "$1" > "$T/tb/libexec/mediaremote-adapter/PIN"
  cp "$HERE/install.sh" "$T/tb/install.sh"
}
export HOME="$T/home"; mkdir -p "$HOME"
export PICO_LINK_PREFIX="$T/prefix/pico-link-helper" PICO_LINK_BIN_DIR="$T/bin" PICO_LINK_NO_AUTOSTART=1

mk v1; "$T/tb/install.sh" >"$T/out1"
[ -x "$PICO_LINK_PREFIX/bin/pico-link-helper" ] || fail "binary missing"
[ -f "$PICO_LINK_PREFIX/libexec/mediaremote-adapter/PIN" ] || fail "libexec missing"
[ -L "$T/bin/pico-link-helper" ] || fail "symlink missing"
[ "$("$T/bin/pico-link-helper")" = "stub v1" ] || fail "symlink does not run v1"
grep -q "not in your PATH" "$T/out1" || fail "PATH hint missing"
grep -q "Library/Logs/pico-link-helper/helper.log" "$T/out1" || fail "log path missing"
grep -q "Automation" "$T/out1" || fail "automation note missing"

"$T/tb/install.sh" >/dev/null || fail "second run failed"
[ "$("$T/bin/pico-link-helper")" = "stub v1" ] || fail "idempotent run broke it"
[ "$(find "$T/prefix" -mindepth 1 -maxdepth 1 | wc -l | tr -d " ")" = 1 ] || fail "leftover staging dirs"

mk v2; "$T/tb/install.sh" >/dev/null
[ "$("$T/bin/pico-link-helper")" = "stub v2" ] || fail "update did not replace binary"
[ "$(cat "$PICO_LINK_PREFIX/libexec/mediaremote-adapter/PIN")" = v2 ] || fail "update did not replace libexec"

mkdir -p "$HOME/Library/Application Support/pico-link-helper" "$HOME/Library/Logs/pico-link-helper"
UOUT="$("$T/tb/install.sh" --uninstall)"; grep -q "Automation" <<<"$UOUT" || fail "uninstall note missing"
[ ! -e "$PICO_LINK_PREFIX" ] && [ ! -e "$T/bin/pico-link-helper" ] && [ ! -L "$T/bin/pico-link-helper" ] || fail "uninstall left files"
[ ! -e "$HOME/Library/Application Support/pico-link-helper" ] && [ ! -e "$HOME/Library/Logs/pico-link-helper" ] || fail "uninstall left data/logs"
"$T/tb/install.sh" --uninstall >/dev/null || fail "uninstall not idempotent"

PICO_LINK_FORCE_OS=Linux "$T/tb/install.sh" 2>"$T/err" && fail "linux should refuse"
grep -q "macOS only" "$T/err" || fail "linux message"
echo "test-install.sh: all passed"
