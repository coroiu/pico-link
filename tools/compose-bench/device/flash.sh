#!/bin/zsh
# usage: flash.sh <uf2>   Remote BOOTSEL, copy, wait for the board to return.
# Debug-remote builds only. Stops unless exactly one Pico Link is on the bus.
R=$(git rev-parse --show-toplevel)
n=$(python3 $R/tools/usb-console/cdc_sender.py --list 2>/dev/null | grep -c "Pico Link")
[[ $n == 1 ]] || { echo "STOP: $n Pico Link devices"; exit 2; }
python3 $R/tools/usb-console/cdc_sender.py --bootsel > /dev/null 2>&1
for i in {1..40}; do [[ -d /Volumes/RP2350 ]] && break; sleep 0.5; done
[[ -d /Volumes/RP2350 ]] || { echo "STOP: no /Volumes/RP2350"; exit 3; }
sleep 1
cp -X $1 /Volumes/RP2350/ 2>/dev/null
for i in {1..60}; do
  sleep 0.5
  [[ -d /Volumes/RP2350 ]] && continue
  n=$(python3 $R/tools/usb-console/cdc_sender.py --list 2>/dev/null | grep -c "Pico Link")
  [[ $n == 1 ]] && { echo "flashed $(basename $1)"; exit 0; }
done
echo "STOP: board did not come back"; exit 4
