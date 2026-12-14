#!/usr/bin/env bash
# Builds the ESP32 HCI controller image: stock ESP-IDF example plus our files.
# Usage: build.sh WORK_DIR OUT_DIR   (needs the ESP-IDF v5.4 environment)
# CI runs it in the pinned espressif/idf container, see .github/workflows/firmware.yml.
set -euo pipefail

SRC=$(cd "$(dirname "$0")" && pwd)
WORK=${1:?work dir}
OUT=${2:?output dir}
IDF_COMMIT=67c1de1eebe095d554d281952fde63c16ee2dca0 # tag v5.4

got=$(git -c safe.directory='*' -C "$IDF_PATH" rev-parse HEAD)
[ "$got" = "$IDF_COMMIT" ] || { echo "ESP-IDF is $got, want v5.4 ($IDF_COMMIT)" >&2; exit 1; }

if [ -e "$WORK" ]; then echo "$WORK already exists" >&2; exit 1; fi
mkdir -p "$(dirname "$WORK")" "$OUT"
OUT=$(cd "$OUT" && pwd)
cp -r "$IDF_PATH/examples/bluetooth/hci/controller_hci_uart_esp32" "$WORK"
cp "$SRC/sdkconfig.defaults" "$WORK/"
cp "$SRC"/main/*.c "$WORK/main/"
cd "$WORK"
idf.py set-target esp32 build

# The version string must describe what was built.
ver=$(sed -n 's/^CONFIG_APP_PROJECT_VER="\(.*\)"$/\1/p' sdkconfig)
baud=$(sed -n 's/^#define HCI_BAUD \([0-9]*\)$/\1/p' main/controller_hci_uart_demo.c)
sco=$(sed -n 's/^CONFIG_BTDM_CTRL_BR_EDR_MAX_SYNC_CONN=\([0-9]*\)$/\1/p' sdkconfig)
if [ "$sco" != 0 ]; then grep -q '^CONFIG_BTDM_CTRL_BR_EDR_SCO_DATA_PATH_HCI=y$' sdkconfig; fi
[[ "$ver" =~ ^pl-ctrl\ [0-9]+\.[0-9]+\.[0-9]+\ b${baud}\ sco${sco}$ ]] ||
  { echo "version '$ver' does not match baud $baud / sco $sco" >&2; exit 1; }

cp build/bootloader/bootloader.bin "$OUT/esp32-bootloader.bin"
cp build/partition_table/partition-table.bin "$OUT/esp32-partition-table.bin"
cp build/controller_hci_uart.bin "$OUT/esp32-controller.bin"
cp sdkconfig "$OUT/esp32-sdkconfig"
sed -e 's|bootloader/bootloader.bin|esp32-bootloader.bin|' \
  -e 's|partition_table/partition-table.bin|esp32-partition-table.bin|' \
  -e 's|controller_hci_uart.bin|esp32-controller.bin|' build/flash_args > "$OUT/esp32-flash_args"
cd "$OUT"
bins=(esp32-bootloader.bin esp32-partition-table.bin esp32-controller.bin)
sha256sum "${bins[@]}" > esp32-SHA256SUMS
md5sum "${bins[@]}" > esp32-MD5SUMS
cat esp32-SHA256SUMS
