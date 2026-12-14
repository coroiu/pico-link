# aptX / aptX HD encoder provenance

- **Source:** `https://android.googlesource.com/platform/packages/modules/Bluetooth`,
  branch `main`.
- **Commit:** `745ee92b87ed62b5a8a1bac47d5df8cad623bf59` (2025-03-17).
- **License:** Apache License 2.0. `LICENSE` here is the Apache-2.0 text taken
  from upstream's top-level `NOTICE` (the rest of that file covers other
  components that are not vendored). The encoder directories ship no NOTICE of
  their own.
- **What was vendored:** `include/` and `src/` of
  `system/embdrv/encoder_for_aptx/` and `system/embdrv/encoder_for_aptxhd/`,
  byte for byte (34 files). All 34 carry "Copyright (C) 2022 The Android Open
  Source Project" and the Apache-2.0 header.
- **NOT vendored:** each directory's `Android.bp` and one-line `README.md`.
  Neither carries a licence header and neither is needed to build.
- **Compiled translation units:** the four `.c` files per directory, matching
  upstream's `Android.bp` `srcs`. `CMakeLists.txt` here is ours.
- **Local patches:** none.

"aptX" and "aptX HD" are trademarks of Qualcomm Technologies, Inc.
