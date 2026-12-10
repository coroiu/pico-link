#!/usr/bin/env bash
# Tear/impression rig (bead pico-link-3er9): build + flash named display variants of
# pico_link_hw (debug-remote builds, fresh build dirs outside the repo).
#
#   variants.sh list
#   variants.sh build  <A|B|C|D|E|all>
#   variants.sh flash  <A|B|C|D|E>      # needs a debug-remote build already flashed on the board
#   variants.sh go     <A|B|C|D|E>      # build (if missing) + flash
#   variants.sh --dry-run <cmd> <v>     # print the commands only
#
# A stock: 666 colour, SPI mode 3, panel default refresh (~60 Hz)
# B 666, SPI mode 0                      (-DPL_SPI_MODE3=OFF)
# C 565 forced, mode 3, ~60 Hz           (-DPL_DEBUG_FORCE_565=ON)
# D 565 forced, 55 Hz                    (+ -DPL_ST7789_FRAME_RATE_HZ=55)
# E 565 forced, 50 Hz                    (+ -DPL_ST7789_FRAME_RATE_HZ=50)
# Build dirs: $VARIANT_ROOT/<V> (default: ${TMPDIR:-/tmp}/pl-variants). The 565 variants
# show only the fallback aurora for art: use scene_cycle.py as the moving content.
set -euo pipefail

DRY=0
if [[ "${1:-}" == "--dry-run" ]]; then DRY=1; shift; fi
CMD="${1:-}"; V="${2:-}"

ROOT="$(git rev-parse --show-toplevel)"
HERE="$ROOT/tools/compose-bench/device"
VARIANT_ROOT="${VARIANT_ROOT:-${TMPDIR:-/tmp}/pl-variants}"
export PICO_SDK_PATH="${PICO_SDK_PATH:-/Users/andreas/.pico-sdk/sdk/2.1.1}"
TOOLCHAIN="/Applications/ArmGNUToolchain/15.2.rel1/arm-none-eabi/bin"

variant_flags() {
  case "$1" in
    A) echo "" ;;
    B) echo "-DPL_SPI_MODE3=OFF" ;;
    C) echo "-DPL_DEBUG_FORCE_565=ON" ;;
    D) echo "-DPL_DEBUG_FORCE_565=ON -DPL_ST7789_FRAME_RATE_HZ=55" ;;
    E) echo "-DPL_DEBUG_FORCE_565=ON -DPL_ST7789_FRAME_RATE_HZ=50" ;;
    *) echo "unknown variant '$1' (A-E)" >&2; return 1 ;;
  esac
}

run() { if ((DRY)); then echo "+ $*"; else "$@"; fi; }

pico_count() { python3 "$ROOT/tools/usb-console/cdc_sender.py" --list 2>/dev/null | grep -c "Pico Link" || true; }

do_build() {
  local v="$1" flags dir
  flags="$(variant_flags "$v")"
  dir="$VARIANT_ROOT/$v"
  echo "== build $v: $flags -> $dir"
  # shellcheck disable=SC2086  # flags are intentionally word-split
  run env PATH="$TOOLCHAIN:$PATH" cmake -S "$ROOT/firmware" -B "$dir" -DCMAKE_BUILD_TYPE=Release \
      -DPICO_BOARD=pico_link_hw -DPL_DEBUG_REMOTE=ON $flags
  run env PATH="$TOOLCHAIN:$PATH" cmake --build "$dir" -j
}

uf2_of() {
  local f
  f="$(ls "$VARIANT_ROOT/$1"/*.uf2 2>/dev/null | head -n1 || true)"
  [[ -n "$f" ]] || { echo "no .uf2 in $VARIANT_ROOT/$1 (build it first)" >&2; return 1; }
  echo "$f"
}

do_flash() {
  local v="$1" uf2 n
  variant_flags "$v" >/dev/null
  if ((DRY)); then
    echo "+ (check exactly one Pico Link on USB)"
    echo "+ (cd $ROOT && zsh $HERE/flash.sh $VARIANT_ROOT/$v/*.uf2)"
    return 0
  fi
  n="$(pico_count)"
  [[ "$n" == 1 ]] || { echo "STOP: $n Pico Link devices on USB (need exactly 1)"; exit 2; }
  uf2="$(uf2_of "$v")"
  echo "== flash $v: $uf2"
  (cd "$ROOT" && zsh "$HERE/flash.sh" "$uf2")
}

case "$CMD" in
  list) for v in A B C D E; do echo "$v: $(variant_flags "$v")"; done ;;
  build)
    [[ -n "$V" ]] || { echo "usage: build <A-E|all>"; exit 1; }
    if [[ "$V" == all ]]; then for v in A B C D E; do do_build "$v"; done; else variant_flags "$V" >/dev/null; do_build "$V"; fi ;;
  flash) [[ -n "$V" ]] || { echo "usage: flash <A-E>"; exit 1; }; do_flash "$V" ;;
  go)
    [[ -n "$V" ]] || { echo "usage: go <A-E>"; exit 1; }
    variant_flags "$V" >/dev/null
    if ((DRY)) || ! ls "$VARIANT_ROOT/$V"/*.uf2 >/dev/null 2>&1; then do_build "$V"; fi
    do_flash "$V" ;;
  *) sed -n '2,19p' "${BASH_SOURCE[0]}"; exit 1 ;;
esac
