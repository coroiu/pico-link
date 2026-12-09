#!/bin/zsh
# usage: build_all.sh <mode: 565|666> <name=commit>...
set -e
S=/private/tmp/claude-501/s/986540251279/scratchpad
W=/Users/andreas/code/esp32-bluetooth-tx/.worktrees/bd-pico-link-ey4q-measure
export PICO_SDK_PATH=/Users/andreas/.pico-sdk/sdk/2.1.1
export PICO_TOOLCHAIN_PATH=/Applications/ArmGNUToolchain/15.2.rel1/arm-none-eabi/bin
export PATH=/Applications/ArmGNUToolchain/15.2.rel1/arm-none-eabi/bin:$PATH
mode=$1; shift
B=$S/b$mode
extra=""
[[ $mode == 565 ]] && extra="-DPL_MEASURE_FORCE_565=ON"
if [[ ! -d $B ]]; then
  cmake -S $W/firmware -B $B -DCMAKE_BUILD_TYPE=Release -DPICO_BOARD=pico_link_hw -DPL_DEBUG_REMOTE=ON ${=extra} > $S/logs/cfg$mode.log 2>&1
fi
for nv in "$@"; do
  name=${nv%%=*}; c=${nv##*=}
  git -C $W checkout -q $c -- core
  cmake --build $B -j8 > $S/logs/build-$mode-$name.log 2>&1
  cp $B/pico_link.uf2 $S/uf2/$mode-$name.uf2
  cp $W/target/thumbv8m.main-none-eabi/release/libui_ffi.a $S/uf2/$mode-$name.a
  echo "built $mode-$name $(shasum $S/uf2/$mode-$name.uf2 | cut -c1-12)"
done
git -C $W checkout -q HEAD -- core
git -C $W status --short | head
