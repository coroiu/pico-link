# ESP32 HCI controller (custom board)

ESP-IDF v5.4 example `controller_hci_uart_esp32` with our `sdkconfig.defaults`
and `main/`: dual mode (BR/EDR plus one LE link for phone control since 1.2.0; 1.1.0 was BR/EDR only), 3 Mbaud HCI, one SCO link over HCI.
Design: `.planning/design/2026-12-08-esp32-update.md`.

CI (job `esp32` in `.github/workflows/firmware.yml`) builds it twice in the
pinned container, requires identical output and uploads the `esp32-controller`
artifact. Locally:

    docker run --rm -v "$PWD:/repo:ro" -v "$PWD/out:/out" <image from firmware.yml> \
      /repo/firmware/esp32-controller/build.sh /tmp/work /out

Builds are identical for one host architecture. An arm64 host differs from CI
(amd64) in `esp32-controller.bin` only by the ELF hash in the app description and
the image digest over it, so take approved hashes from the CI artifact.

## Publishing

A release includes the ESP32 files and the manifest `esp32` entry only when the
built image is listed in `approved.sha256`. After a hardware pass of the CI
artifact, append the three lines of its `esp32-SHA256SUMS`. Any change that
alters the binaries needs a new pass.

When the settings change, bump the version in `CONFIG_APP_PROJECT_VER`.
