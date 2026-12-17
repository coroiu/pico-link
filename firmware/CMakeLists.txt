cmake_minimum_required(VERSION 3.13)

# Board must be set before the SDK import. PICO_BOARD is THE board flag:
#   (default)                  pimoroni_pico_plus2_w_rp2350 -- Pimoroni Pico
#                              Plus 2 W + Waveshare Pico-LCD-1.3
#   -DPICO_BOARD=pico_link_hw  the custom board (github.com/coroiu/pico-link-hw),
#                              header in boards/pico_link_hw.h
# Use a separate build directory per board. The C side keys its pin map on
# the board header's detection macro (src/board.h).
set(PICO_BOARD pimoroni_pico_plus2_w_rp2350 CACHE STRING "Board type")
list(APPEND PICO_BOARD_HEADER_DIRS ${CMAKE_CURRENT_LIST_DIR}/boards)

include(pico_sdk_import.cmake)

project(pico_link_firmware C CXX ASM)

set(CMAKE_C_STANDARD 11)
set(CMAKE_CXX_STANDARD 17)

pico_sdk_init()

# Bead pico-link-iu5o (EXPERIMENT): raised system clock for measurement on a
# sacrificial board. 150 (default) changes nothing. 200/250 need
# PL_DEBUG_REMOTE=ON and are never a shipping configuration. Flash stays
# <= 75 MHz (divider 3 / 4). NOTE: 200 MHz gives a 100 MHz SPI, which FAILS on the
# panel (colour noise); 180 (SPI 90) is the highest panel-clean point
# (.planning/design/2026-12-10-panel-speed.md Step 2). VREG is raised per hardware_vreg limits (<= 1.30 V).
set(PL_SYS_CLK_MHZ 150 CACHE STRING "EXPERIMENT: clk_sys in MHz (150, 200 or 250)")
if(NOT PL_SYS_CLK_MHZ EQUAL 150)
    if(NOT PL_DEBUG_REMOTE)
        message(FATAL_ERROR "PL_SYS_CLK_MHZ != 150 is an experiment and requires PL_DEBUG_REMOTE=ON")
    endif()
    if(PL_SYS_CLK_MHZ EQUAL 200)
        set(_pl_vreg VREG_VOLTAGE_1_15)
        set(_pl_flashdiv 3)
    elseif(PL_SYS_CLK_MHZ EQUAL 160 OR PL_SYS_CLK_MHZ EQUAL 180)
        # bead pico-link-vxci: odd points so clk_sys/2 gives an SPI rate between 75 and 100.
        set(_pl_vreg VREG_VOLTAGE_1_15)
        set(_pl_flashdiv 3)
    elseif(PL_SYS_CLK_MHZ EQUAL 250)
        set(_pl_vreg VREG_VOLTAGE_1_25)
        set(_pl_flashdiv 4)
    else()
        message(FATAL_ERROR "PL_SYS_CLK_MHZ must be 150, 160, 180, 200 or 250")
    endif()
    # 12 MHz XOSC: 200 = 1200 MHz VCO / 6 / 1; 250 = 1500 MHz VCO / 6 / 1.
    if(PL_SYS_CLK_MHZ EQUAL 200)
        set(_pl_vco 1200000000)
    elseif(PL_SYS_CLK_MHZ EQUAL 160)
        set(_pl_vco 960000000)
    elseif(PL_SYS_CLK_MHZ EQUAL 180)
        set(_pl_vco 1080000000)
    else()
        set(_pl_vco 1500000000)
    endif()
    add_compile_definitions(
        SYS_CLK_MHZ=${PL_SYS_CLK_MHZ}
        PLL_SYS_VCO_FREQ_HZ=${_pl_vco}
        PLL_SYS_POSTDIV1=6
        PLL_SYS_POSTDIV2=1
        SYS_CLK_VREG_VOLTAGE_AUTO_ADJUST=1
        SYS_CLK_VREG_VOLTAGE_MIN=${_pl_vreg}
        PICO_FLASH_SPI_CLKDIV=${_pl_flashdiv}
        PL_SYS_CLK_EXPERIMENT=1
    )
    message(WARNING "pico-link: EXPERIMENT clk_sys=${PL_SYS_CLK_MHZ} MHz, vreg ${_pl_vreg}, flash div ${_pl_flashdiv}")
endif()

# --- Vendored SDK patch enforcement (bead pico-link-06m) -------------------
# The SDK lives OUTSIDE this repo, so a patch we depend on is untracked and
# machine-local. Silent divergence between "the SDK on one laptop" and "the
# SDK in version control" is exactly the trap this check exists to prevent, so
# this is a FATAL_ERROR and not a warning: an unpatched build boots, runs, and
# then hard-locks in an IRQ path on the first arm/complete race, which is
# indistinguishable from any other wedge and costs a physical BOOTSEL press.
# See firmware/sdk-patches/README.md.
set(_pl_rp2040_usb "${PICO_SDK_PATH}/lib/tinyusb/src/portable/raspberrypi/rp2040/rp2040_usb.c")
if(NOT EXISTS "${_pl_rp2040_usb}")
    message(FATAL_ERROR "Cannot find ${_pl_rp2040_usb} -- is PICO_SDK_PATH right?")
endif()
file(READ "${_pl_rp2040_usb}" _pl_rp2040_usb_src)
foreach(_pl_mark pl_ep_double_arm_count pl_ep_inactive_xfer_count)
string(FIND "${_pl_rp2040_usb_src}" "${_pl_mark}" _pl_patch_pos)
if(_pl_patch_pos EQUAL -1)
    message(FATAL_ERROR
        "pico-sdk is MISSING a vendored patch (marker ${_pl_mark}).\n"
        "  Run:  tools/apply-sdk-patches.sh\n"
        "Without it, TinyUSB panic()s from an IRQ path on an endpoint\n"
        "double-arm and the board hard-locks, needing a physical BOOTSEL press.\n"
        "See firmware/sdk-patches/README.md.")
endif()
endforeach()
message(STATUS "pico-link: vendored SDK patches 01+02 (rp2040_usb.c) are applied")

# Bead pico-link-wbq: patch 03 (usbd.c) -- samples the ISO-OUT AVAIL bit in
# true ISR context instead of the worker-dispatched tud_sof_cb, which
# measured AVAIL at the wrong phase (see firmware/sdk-patches/README.md).
# Missing this patch does not crash the build or the board -- it silently
# reverts pico-link-2ap's hw_unavail discriminator to the mis-phased
# reading, which is exactly the ambiguity this bead exists to remove, so it
# is still a FATAL_ERROR rather than a warning.
set(_pl_usbd "${PICO_SDK_PATH}/lib/tinyusb/src/device/usbd.c")
if(NOT EXISTS "${_pl_usbd}")
    message(FATAL_ERROR "Cannot find ${_pl_usbd} -- is PICO_SDK_PATH right?")
endif()
file(READ "${_pl_usbd}" _pl_usbd_src)
string(FIND "${_pl_usbd_src}" "pl_usb_sof_isr_sample" _pl_patch3_pos)
if(_pl_patch3_pos EQUAL -1)
    message(FATAL_ERROR
        "pico-sdk is MISSING a vendored patch (marker pl_usb_sof_isr_sample).\n"
        "  Run:  tools/apply-sdk-patches.sh\n"
        "Without it, the pico-link-2ap ISO-OUT discriminator is sampled from\n"
        "worker context (wrong phase), not true SOF ISR context.\n"
        "See firmware/sdk-patches/README.md.")
endif()
message(STATUS "pico-link: vendored SDK patch 03 (usbd.c) is applied")

# Bead pico-link-2ap.6 (EXPERIMENT): patches 04 (usbd_pvt.h/usbd.c/
# audio_device.h/audio_device.c) and 05 (dcd_rp2040.c) -- the ISO-OUT
# xfer_isr backport and its required RP2040 reorder fix (upstream PR
# #3203). Missing either does not crash the build -- PL_USB_ISO_XFER_ISR
# defaults to 0 (firmware/src/tusb_config.h) so audiod_xfer_isr() is a
# no-op either way -- but a silent revert here would mean this bead's A/B
# test was never actually built, so it is FATAL_ERROR like 01-03.
set(_pl_dcd_rp2040 "${PICO_SDK_PATH}/lib/tinyusb/src/portable/raspberrypi/rp2040/dcd_rp2040.c")
if(NOT EXISTS "${_pl_dcd_rp2040}")
    message(FATAL_ERROR "Cannot find ${_pl_dcd_rp2040} -- is PICO_SDK_PATH right?")
endif()
file(READ "${_pl_usbd}" _pl_usbd_src2)
file(READ "${_pl_dcd_rp2040}" _pl_dcd_rp2040_src)
foreach(_pl_mark4 "audiod_xfer_isr")
string(FIND "${_pl_usbd_src2}" "${_pl_mark4}" _pl_patch4_pos)
if(_pl_patch4_pos EQUAL -1)
    message(FATAL_ERROR
        "pico-sdk is MISSING a vendored patch (marker ${_pl_mark4} in usbd.c).\n"
        "  Run:  tools/apply-sdk-patches.sh\n"
        "See firmware/sdk-patches/README.md (patch 04).")
endif()
endforeach()
string(FIND "${_pl_dcd_rp2040_src}" "const uint16_t xferred_len = ep->xferred_len" _pl_patch5_pos)
if(_pl_patch5_pos EQUAL -1)
    message(FATAL_ERROR
        "pico-sdk is MISSING a vendored patch (marker in dcd_rp2040.c).\n"
        "  Run:  tools/apply-sdk-patches.sh\n"
        "See firmware/sdk-patches/README.md (patch 05).")
endif()
message(STATUS "pico-link: vendored SDK patches 04+05 (ISO xfer_isr backport) are applied")

# Bead pico-link-9ziq (F2): patch 06 (audio_device.c) -- counts bytes
# tu_fifo_write_n() silently drops in audiod_xfer_isr (a partial write, FIFO
# had room for some but not all of xferred_bytes, makes the old
# `if (!tu_fifo_write_n(...))` test alone miss it). Measurement only, but a
# silent revert here would make this bead's usb_lost_bytes/shortfall
# counters read 0 even when loss is real -- see zero-readings-are-not-passes
# in project memory -- so FATAL_ERROR like the others.
set(_pl_audio_device_c "${PICO_SDK_PATH}/lib/tinyusb/src/class/audio/audio_device.c")
if(NOT EXISTS "${_pl_audio_device_c}")
    message(FATAL_ERROR "Cannot find ${_pl_audio_device_c} -- is PICO_SDK_PATH right?")
endif()
file(READ "${_pl_audio_device_c}" _pl_audio_device_c_src)
string(FIND "${_pl_audio_device_c_src}" "pl_usb_fifo_shortfall_bytes" _pl_patch6_pos)
if(_pl_patch6_pos EQUAL -1)
    message(FATAL_ERROR
        "pico-sdk is MISSING a vendored patch (marker pl_usb_fifo_shortfall_bytes in audio_device.c).\n"
        "  Run:  tools/apply-sdk-patches.sh\n"
        "See firmware/sdk-patches/README.md (patch 06).")
endif()
message(STATUS "pico-link: vendored SDK patch 06 (audio_device.c FIFO shortfall counter) is applied")

# Bead pico-link-1q4u.11: patch 07 (audio_device.c) -- the ISO-IN half of the
# xfer_isr move, i.e. re-arming the mic's isochronous IN endpoint from true
# USB ISR context instead of tud_task(). This one is a real behaviour fix, not
# measurement: without it the endpoint is periodically unarmed at the host's
# IN token, the host logs a transaction error and AppleUSBAudio resets the
# input engine mid-recording. A silent revert would bring the bug back with no
# build-time sign, so FATAL_ERROR like the others.
string(FIND "${_pl_audio_device_c_src}" "pl_usb_mic_isr_loads" _pl_patch7_pos)
if(_pl_patch7_pos EQUAL -1)
    message(FATAL_ERROR
        "pico-sdk is MISSING a vendored patch (marker pl_usb_mic_isr_loads in audio_device.c).\n"
        "  Run:  tools/apply-sdk-patches.sh\n"
        "Without it the USB mic's ISO IN endpoint is re-armed from tud_task()\n"
        "context and host-side capture breaks intermittently.\n"
        "See firmware/sdk-patches/README.md (patch 07).")
endif()
message(STATUS "pico-link: vendored SDK patch 07 (audio_device.c ISO-IN ISR re-arm) is applied")

# Bead pico-link-tn0q: patch 11 (audio_device.c) -- TinyUSB 0.18.0's audio
# driver is UAC2-only. Without it the UAC1 descriptor set enumerates but the host
# gets no audio function. Inert for a UAC2 descriptor (read exactly as before).
string(FIND "${_pl_audio_device_c_src}" "pl_ac_total_len" _pl_patch11_pos)
if(_pl_patch11_pos EQUAL -1)
    message(FATAL_ERROR
        "pico-sdk is MISSING a vendored patch (marker pl_ac_total_len in audio_device.c).\n"
        "  Run:  tools/apply-sdk-patches.sh\n"
        "See firmware/sdk-patches/README.md (patch 11).")
endif()
message(STATUS "pico-link: vendored SDK patch 11 (audio_device.c UAC1 header) is applied")

# Bead pico-link-f8f8: patch 10 (hfp_ag.c) -- HFP AG run-loop re-entrancy
# guard. Without it a headset that pipelines AT commands (Sony WH-1000XM4)
# never completes the HFP service-level connection, so no voice is offered.
set(_pl_hfp_ag_c "${PICO_SDK_PATH}/lib/btstack/src/classic/hfp_ag.c")
if(NOT EXISTS "${_pl_hfp_ag_c}")
    message(FATAL_ERROR "Cannot find ${_pl_hfp_ag_c} -- is PICO_SDK_PATH right?")
endif()
file(READ "${_pl_hfp_ag_c}" _pl_hfp_ag_c_src)
string(FIND "${_pl_hfp_ag_c_src}" "pl_hfp_ag_run_active" _pl_patch10_pos)
if(_pl_patch10_pos EQUAL -1)
    message(FATAL_ERROR
        "pico-sdk is MISSING a vendored patch (marker pl_hfp_ag_run_active in hfp_ag.c).\n"
        "  Run:  tools/apply-sdk-patches.sh\n"
        "Without it the HFP AG answers one AT command with several OKs and the\n"
        "WH-1000XM4 never completes the HFP service-level connection.\n"
        "See firmware/sdk-patches/README.md (patch 10).")
endif()
message(STATUS "pico-link: vendored SDK patch 10 (hfp_ag.c run-loop re-entrancy guard) is applied")

# Bead pico-link-g40i.5: patch 12 (hci.c) -- HCI connection collision. 11 is
# taken by an unmerged branch that the shared SDK may already carry.
set(_pl_hci_c "${PICO_SDK_PATH}/lib/btstack/src/hci.c")
if(NOT EXISTS "${_pl_hci_c}")
    message(FATAL_ERROR "Cannot find ${_pl_hci_c} -- is PICO_SDK_PATH right?")
endif()
file(READ "${_pl_hci_c}" _pl_hci_c_src)
string(FIND "${_pl_hci_c_src}" "pl_hci_collision_ignored" _pl_patch12_pos)
if(_pl_patch12_pos EQUAL -1)
    message(FATAL_ERROR
        "pico-sdk is MISSING a vendored patch (marker pl_hci_collision_ignored in hci.c).\n"
        "  Run:  tools/apply-sdk-patches.sh\n"
        "Without it, paging a headset while it pages us leaves a link only the\n"
        "controller knows, and every connect fails with 0x0b until power-off.\n"
        "See firmware/sdk-patches/README.md (patch 12).")
endif()
message(STATUS "pico-link: vendored SDK patch 12 (hci.c connection collision) is applied")
# ---------------------------------------------------------------------------

# --- Board capabilities ------------------------------------------------------
# The Bluetooth stack is reached through the CYW43 radio (pico_cyw43_arch +
# pico_btstack_cyw43). The custom board has no CYW43 -- its Bluetooth will be
# an ESP32 over UART, not implemented yet -- and on it the Pico 2 W radio
# pins (GPIO23/24/25/29) are an encoder line, two buttons and the LCD chip
# select. So for a board without CYW43: the cyw43 libraries are not linked at
# all (pico-sdk does not even define them when the board header lacks
# PICO_CYW43_SUPPORTED), and PL_DIAG_SKIP_BT is forced on so main.c never
# runs the Bluetooth bring-up. main.c #errors if that ever gets bypassed.
# (Superseded for pico_link_hw by bead pico-link-6r79.2: its Bluetooth is the
# ESP32 over HCI UART and is no longer forced off -- PL_DIAG_SKIP_BT is a
# plain diagnostic option on both boards. See target_sources below.)
if(PICO_BOARD STREQUAL "pico_link_hw")
    if(PICO_CYW43_SUPPORTED)
        message(FATAL_ERROR "pico-link: PICO_BOARD=pico_link_hw must not have PICO_CYW43_SUPPORTED set")
    endif()
    set(PL_BOARD_HAS_CYW43 OFF)
elseif(PICO_CYW43_SUPPORTED AND PICO_PLATFORM MATCHES "^rp2350")
    set(PL_BOARD_HAS_CYW43 ON)
else()
    message(FATAL_ERROR
        "pico-link: PICO_BOARD=${PICO_BOARD} is neither pico_link_hw nor an RP2350 CYW43 board. "
        "src/board.h only has profiles for pico_link_hw, the Pico form factor "
        "(Pimoroni Pico Plus 2 W + Waveshare Pico-LCD-1.3) and the headless pico2_w.")
endif()
if(PL_BOARD_HAS_CYW43)
    set(PL_LIB_BTSTACK_CYW43 pico_btstack_cyw43)
    set(PL_LIB_CYW43_ARCH pico_cyw43_arch_threadsafe_background)
else()
    set(PL_LIB_BTSTACK_CYW43 "")
    set(PL_LIB_CYW43_ARCH "")
endif()
message(STATUS "pico-link: PICO_BOARD=${PICO_BOARD}, CYW43 radio: ${PL_BOARD_HAS_CYW43}")
# ---------------------------------------------------------------------------

# Bead pico-link-cd3: debug-only NavIntent injection over the CDC console,
# so an agent can drive scan/connect without a human pressing the d-pad.
# OFF by default -- must never be on in a shipping build. Enable with
# `cmake -B build -DPL_DEBUG_REMOTE=ON`. See src/debug_remote.h.
option(PL_DEBUG_REMOTE "Enable debug NavIntent injection over the CDC console (unattended hardware testing only)" OFF)

# Bead pico-link-2ap.6 (EXPERIMENT): moves ISO-OUT re-arm from tud_task()
# context into true USB ISR context (sdk-patches/04+05, gated no-op when
# OFF). Default OFF -- this A/B tests a candidate mechanism for the
# pico-link-2ap halving, not a shipping behaviour change. See
# firmware/src/tusb_config.h and firmware/sdk-patches/README.md.
option(PL_USB_ISO_XFER_ISR "Re-arm ISO-OUT from true USB ISR context instead of tud_task() -- the pico-link-2ap halving fix, ON by default since bead pico-link-2ap.6" ON)

# Bead pico-link-1q4u.11: the same for the MIC's ISO IN endpoint
# (sdk-patches/07). ON by default -- it is the fix for the intermittent
# capture breakage, not an experiment. Gated separately from
# PL_USB_ISO_XFER_ISR purely so the IN half can be A/B'd on its own.
option(PL_USB_MIC_XFER_ISR "Re-arm the mic's ISO IN from true USB ISR context instead of tud_task() -- the pico-link-1q4u.11 capture fix" ON)

# Bead pico-link-ufh: software+hardware watchdog supervisor. Armed by
# default in EVERY build, including debug -- a watchdog only armed in
# release is a watchdog whose behaviour is never exercised before it ships
# (see .planning/design/2026-08-30-watchdog.md, "Debug vs release").
# Deliberately NOT gated on PL_DEBUG_REMOTE -- that is a flash-tooling flag
# and coupling watchdog arming to it would be exactly the accidental
# coupling this seam should not acquire.
option(PL_WATCHDOG "Arm the hardware watchdog + software supervisor" ON)

# Bead pico-link-ukk: reusable diagnostics gated in main.c behind
# PL_DIAG_* #ifdefs. All previously documented as "pass -DPL_DIAG_FOO via
# CMAKE_C_FLAGS/CMAKE_CXX_FLAGS" -- that recipe is broken, because passing
# -DCMAKE_C_FLAGS=... bare on the cmake command line REPLACES the pico-sdk
# toolchain file's seeded -mcpu/-march flags instead of appending to them,
# so the build either fails outright or silently compiles for the wrong
# architecture. Real option()s + target_compile_definitions below instead,
# same pattern as PL_WATCHDOG/PL_WDT_OBSERVE_ONLY above -- enable with e.g.
# `cmake -B build -DPL_DIAG_LDAC_BENCH=ON`, never via CMAKE_C_FLAGS.
option(PL_DIAG_COLOR_TEST "Halt-forever colour exposure test (pico-link-14l)" OFF)
option(PL_DIAG_MADCTL_TEST "Halt-forever MADCTL rotation/mirroring test (pico-link-zzq)" OFF)
option(PL_DIAG_LDAC_BENCH "Run the LDAC encoder CPU/heap benchmark at boot, then continue (pico-link-cz0.5.4)" OFF)
option(PL_DIAG_APTX_BENCH "Run the aptX / aptX HD encoder benchmark on core1 at boot (pico-link-2tc2.4)" OFF)
set(PL_DIAG_FORCE_CODEC_ID "" CACHE STRING "Diagnostic: try this PL_CODEC_ID_* first during codec negotiation (empty = off)")
option(PL_DIAG_AAC_BENCH "Run the AAC-LC encoder benchmark on core1 at boot; needs PL_FDK_AAC_DIR, never for release (pico-link-2tc2.12)" OFF)
set(PL_FDK_AAC_DIR "" CACHE PATH "Extracted Fedora fdk-aac-free tree, outside this repository")
option(PL_DIAG_SKIP_BT "Skip cyw43_arch_init/pl_bt_init at boot (BT-free diagnostic builds)" OFF)
option(PL_DIAG_WINDOW_TEST "Halt-forever CASET/RASET window transform test (pico-link-7h5.1, M-1)" OFF)

# --- The Rust FFI seam (M1b, C-first pivot) ---
#
# `ui-ffi` is a `no_std` + `alloc` Rust staticlib (../ui-ffi) depending on
# the platform-free `pico-link-core` render/navigation crate (../core).
# Built here via `add_custom_command` + `add_library(... IMPORTED)` rather
# than Corrosion: zero new CMake dependencies, ~30 legible lines, failure
# modes are ours to read directly. `firmware/include/pico_link_ui.h` is
# cbindgen-generated from `ui-ffi/src/lib.rs` as its own build step, so it
# can never hand-drift from the real FFI surface -- a hand-written header is
# the most common source of silent FFI ABI bugs.
set(PICO_LINK_WORKSPACE_ROOT ${CMAKE_SOURCE_DIR}/..)
set(UI_FFI_DIR ${PICO_LINK_WORKSPACE_ROOT}/ui-ffi)
# NOT the "hf" (hard-float, VFP-register-argument ABI) variant: pico-sdk
# builds this board's C code softfp (integer-register float arguments,
# hardware FPU instructions still usable for the arithmetic itself -- see
# its `thumb/v8-m.main+fp/softfp` object path). Rust's plain
# `thumbv8m.main-none-eabi` target is soft-float (no hardware FPU
# instructions emitted at all), which is a strict subset of softfp's
# calling convention -- integer registers for float args either way, so the
# two link cleanly. Mixing eabihf Rust objects with this softfp C build
# fails link with "uses VFP register arguments, pico_link.elf does not".
set(UI_FFI_TARGET_TRIPLE thumbv8m.main-none-eabi)
set(UI_FFI_CARGO_TARGET_DIR ${PICO_LINK_WORKSPACE_ROOT}/target)
if(PL_CORE1_COMPOSE)
    # Its own cargo target dir: the feature changes the library, and every
    # build dir shares the default path, so an OFF build dir would otherwise
    # link a library an ON dir built (or the reverse).
    set(UI_FFI_CARGO_TARGET_DIR ${CMAKE_BINARY_DIR}/ui_ffi_target)
endif()
set(UI_FFI_LIB ${UI_FFI_CARGO_TARGET_DIR}/${UI_FFI_TARGET_TRIPLE}/release/libui_ffi.a)
set(PICO_LINK_UI_HEADER_DIR ${CMAKE_SOURCE_DIR}/include)
set(PICO_LINK_UI_HEADER ${PICO_LINK_UI_HEADER_DIR}/pico_link_ui.h)

file(MAKE_DIRECTORY ${PICO_LINK_UI_HEADER_DIR})

# PL_CORE1_COMPOSE (declared further down) also moves the Rust compose kernels
# into SRAM: a cargo feature, so the OFF build's Rust is untouched.
if(PL_CORE1_COMPOSE)
    set(PL_UI_FFI_CARGO_FEATURES --features core1-compose)
endif()
# PL_CHASE (declared further down; needs PL_CORE1_COMPOSE): pl_ui_render_chase.
if(PL_CHASE)
    set(PL_UI_FFI_CARGO_FEATURES --features chase)
endif()
# Bead pico-link-0f36: debug-only art-swap sub-phase timers (the "ab:" line).
# Default OFF; a cargo feature of core + ui-ffi, so the OFF build is untouched.
option(PL_ART_PROFILE "Debug: per-sub-phase timers of the first frame after an art swap, logged as ab: (needs PL_DEBUG_REMOTE; pico-link-0f36)" OFF)
if(PL_ART_PROFILE)
    if(NOT PL_DEBUG_REMOTE)
        message(FATAL_ERROR "PL_ART_PROFILE=ON requires PL_DEBUG_REMOTE=ON")
    endif()
    set(UI_FFI_CARGO_TARGET_DIR ${CMAKE_BINARY_DIR}/ui_ffi_target_prof)
    set(UI_FFI_LIB ${UI_FFI_CARGO_TARGET_DIR}/${UI_FFI_TARGET_TRIPLE}/release/libui_ffi.a)
    list(APPEND PL_UI_FFI_CARGO_FEATURES --features art-profile)
endif()
# Bead pico-link-u4vc.2: in-situ PSRAM staging probe (DWT cycle brackets around the real
# keys_to_art666 row staging + experiment modes). Debug-only, default OFF; OFF builds identical.
option(PL_STAGING_PROBE "Debug: in-situ PSRAM staging probe, stg: lines + STGPROBE command (needs PL_DEBUG_REMOTE; pico-link-u4vc.2)" OFF)
if(PL_STAGING_PROBE)
    if(NOT PL_DEBUG_REMOTE)
        message(FATAL_ERROR "PL_STAGING_PROBE=ON requires PL_DEBUG_REMOTE=ON")
    endif()
    if(PL_ART_PROFILE)
        message(FATAL_ERROR "PL_STAGING_PROBE and PL_ART_PROFILE are mutually exclusive (separate Rust builds)")
    endif()
    set(UI_FFI_CARGO_TARGET_DIR ${CMAKE_BINARY_DIR}/ui_ffi_target_stgprobe)
    set(UI_FFI_LIB ${UI_FFI_CARGO_TARGET_DIR}/${UI_FFI_TARGET_TRIPLE}/release/libui_ffi.a)
    list(APPEND PL_UI_FFI_CARGO_FEATURES --features staging-probe)
endif()

# Bead pico-link-u4vc.7: DWT cycle counters inside the production art-row prefetch (sdp= field of
# the rb: line, STAGEDMA ?). Debug-only, default OFF; OFF builds identical. Separate Rust build dir.
option(PL_STAGE_PROFILE "Debug: wait/spin/fetch cycle counters of the art-row prefetch in rb: (needs PL_DEBUG_REMOTE; pico-link-u4vc.7)" OFF)
if(PL_STAGE_PROFILE)
    if(NOT PL_DEBUG_REMOTE)
        message(FATAL_ERROR "PL_STAGE_PROFILE=ON requires PL_DEBUG_REMOTE=ON")
    endif()
    set(UI_FFI_CARGO_TARGET_DIR ${CMAKE_BINARY_DIR}/ui_ffi_target_stgdma)
    set(UI_FFI_LIB ${UI_FFI_CARGO_TARGET_DIR}/${UI_FFI_TARGET_TRIPLE}/release/libui_ffi.a)
    list(APPEND PL_UI_FFI_CARGO_FEATURES --features stage-profile)
endif()

file(GLOB_RECURSE UI_FFI_RUST_SOURCES CONFIGURE_DEPENDS
    ${UI_FFI_DIR}/src/*.rs
    ${PICO_LINK_WORKSPACE_ROOT}/core/src/*.rs
)

# `cargo build -p ui-ffi` (not a plain `cargo build`): this workspace's
# `default-members` deliberately excludes `ui-ffi` (see ../Cargo.toml) so a
# host-native `cargo build`/`cargo test` never touches this no_std cross
# target -- this is the one place that opts back in explicitly.
add_custom_command(
    OUTPUT ${UI_FFI_LIB}
    COMMAND rustup target add ${UI_FFI_TARGET_TRIPLE}
    COMMAND cargo build -p ui-ffi --release --target ${UI_FFI_TARGET_TRIPLE} --target-dir ${UI_FFI_CARGO_TARGET_DIR} ${PL_UI_FFI_CARGO_FEATURES}
    WORKING_DIRECTORY ${PICO_LINK_WORKSPACE_ROOT}
    DEPENDS ${UI_FFI_RUST_SOURCES} ${UI_FFI_DIR}/Cargo.toml ${PICO_LINK_WORKSPACE_ROOT}/core/Cargo.toml ${PICO_LINK_WORKSPACE_ROOT}/Cargo.toml
    COMMENT "cargo build -p ui-ffi --release --target ${UI_FFI_TARGET_TRIPLE}"
    VERBATIM
)
add_custom_target(ui_ffi_build DEPENDS ${UI_FFI_LIB})

add_custom_command(
    OUTPUT ${PICO_LINK_UI_HEADER}
    COMMAND cbindgen --config cbindgen.toml --crate ui-ffi --output ${PICO_LINK_UI_HEADER}
    WORKING_DIRECTORY ${UI_FFI_DIR}
    DEPENDS ${UI_FFI_DIR}/src/lib.rs ${UI_FFI_DIR}/cbindgen.toml
    COMMENT "cbindgen -> firmware/include/pico_link_ui.h"
    VERBATIM
)
add_custom_target(pico_link_ui_header DEPENDS ${PICO_LINK_UI_HEADER})

add_library(ui_ffi STATIC IMPORTED GLOBAL)
set_target_properties(ui_ffi PROPERTIES IMPORTED_LOCATION ${UI_FFI_LIB})
add_dependencies(ui_ffi ui_ffi_build)

# Bead pico-link-cz0.5.4 (LDAC L0): Sony/libldac (Apache-2.0), encoder only,
# vendored under firmware/vendor/libldac -- see that directory's
# PROVENANCE.md. Linked alongside pico_btstack_sbc_encoder below. NOT wired
# into the A2DP media path yet (design doc .planning/design/2026-08-30-ldac.md
# Q1 -- that is L3, pico-link-cz0.5.6).
add_subdirectory(vendor/libldac)

# Bead pico-link-nli.9 (P2, Ada's design on nli.8): force libldac's .text/
# .rodata out of flash (XIP) into RAM via the .time_critical.* section
# convention pico-sdk's own linker script already honors
# (memmap_default.ld places *(.time_critical*) in RAM .data). Ada's design:
# core1's LDAC encode stalls on XIP cache evictions caused by core0 running
# concurrently on the same 16KB shared XIP cache libldac's 28.4KB .text+
# .rodata is 1.8x the size of; objcopy renaming our own build OUTPUT is the
# least invasive seam available -- pico-sdk 2.1.1 has no linker-fragment
# hook, and vendor/libldac must not be forked (see
# vendor/libldac/PROVENANCE.md). Runs UNCONDITIONALLY, not gated on
# PL_ENCODER_ON_CORE1: it helps core0's own encode path too (fewer XIP
# evictions either way) and keeps one memory layout for both builds.
#
# Relies on libldac being built WITHOUT -ffunction-sections, i.e. exactly
# one plain .text and one plain .rodata section per object file (verified
# against the linker map -- see nli.8's design comment). If that assumption
# ever breaks (upstream changes, a toolchain flag change), --rename-section
# silently does nothing to the extra per-function sections it doesn't name,
# so those functions stay in flash -- hence the post-link check below on
# pico_link itself, which FAILS THE BUILD (not just a warning) if that
# happens instead of silently reverting to the slow path.
#
# NOTE: this is an OUTPUT-based custom command, not a TARGET POST_BUILD one
# -- CMake requires add_custom_command(TARGET ...) to run in the SAME
# directory scope the target was created in, and pl_ldac_enc is created in
# vendor/libldac/CMakeLists.txt (must not be edited, see above). An
# OUTPUT-based command plus a stamp file and add_dependencies() below has
# no such restriction and orders correctly against the archive build.
set(PL_LDAC_SRAM_STAMP ${CMAKE_CURRENT_BINARY_DIR}/pl_ldac_enc_sram.stamp)
add_custom_command(
    OUTPUT ${PL_LDAC_SRAM_STAMP}
    COMMAND ${CMAKE_OBJCOPY}
        --rename-section .text=.time_critical.pl_ldac_text
        --rename-section .rodata=.time_critical.pl_ldac_rodata
        $<TARGET_FILE:pl_ldac_enc>
    COMMAND ${CMAKE_COMMAND} -E touch ${PL_LDAC_SRAM_STAMP}
    DEPENDS pl_ldac_enc
    COMMENT "pico-link-nli.9: renaming libldac .text/.rodata into .time_critical (SRAM-resident)"
    VERBATIM
)
add_custom_target(pl_ldac_enc_sram ALL DEPENDS ${PL_LDAC_SRAM_STAMP})

# Bead pico-link-2tc2.3: AOSP aptX / aptX HD encoders, vendored under
# firmware/vendor/aptx. Moved to SRAM the same way as libldac above, for the
# same reason. The check inspects the archives, not the .elf: an encoder whose
# codec row the link cap leaves out of the table need not be linked at all.
add_subdirectory(vendor/aptx)
foreach(pl_lib pl_aptx_enc pl_aptxhd_enc)
    set(pl_stamp ${CMAKE_CURRENT_BINARY_DIR}/${pl_lib}_sram.stamp)
    add_custom_command(
        OUTPUT ${pl_stamp}
        COMMAND ${CMAKE_OBJCOPY}
            --rename-section .text=.time_critical.${pl_lib}_text
            --rename-section .rodata=.time_critical.${pl_lib}_rodata
            # The swversion string lands in its own mergeable section.
            --rename-section .rodata.str1.4=.time_critical.${pl_lib}_str
            $<TARGET_FILE:${pl_lib}>
        COMMAND ${CMAKE_COMMAND}
            -DARCHIVE=$<TARGET_FILE:${pl_lib}>
            -DOBJDUMP=${CMAKE_OBJDUMP}
            -P ${CMAKE_CURRENT_SOURCE_DIR}/cmake/check_archive_in_sram.cmake
        COMMAND ${CMAKE_COMMAND} -E touch ${pl_stamp}
        DEPENDS ${pl_lib} ${CMAKE_CURRENT_SOURCE_DIR}/cmake/check_archive_in_sram.cmake
        COMMENT "pico-link-2tc2.3: renaming ${pl_lib} .text/.rodata into .time_critical"
        VERBATIM
    )
    add_custom_target(${pl_lib}_sram ALL DEPENDS ${pl_stamp})
endforeach()

if(PL_BOARD_HAS_CYW43)
    set(PL_BT_TRANSPORT_SRC src/bt_transport_cyw43.c)
else()
    set(PL_BT_TRANSPORT_SRC src/bt_transport_esp32.c)
endif()

add_executable(pico_link
    src/main.c
    src/esp_updater.c
    src/st7789.c
    src/input.c
    src/quadrature.c
    src/bt.c
    ${PL_BT_TRANSPORT_SRC}
    src/a2dp.c
    src/codec_table.c
    src/codec_sbc.c
    src/codec_aptx.c
    src/codec_aptx_hd.c
    src/codec_ldac.c
    src/panic_recorder.c
    src/boot_health.c
    src/sbrk_cap.c
    src/stack_guard.c
    src/usb_class.c
    src/usb_descriptors.c
    src/usb_audio.c
    src/usb_mic.c
    src/usb_mic_ring.c
    src/usb_pump.c
    # Bead pico-link-ycm2.7.1, design sec 2b/7 step 1: the drain-rate PI
    # servo moved out of usb_audio.c -- see drain_servo.h's module doc.
    src/drain_servo.c
    # Bead pico-link-ycm2.7.1.1: independent host-clock-offset reference,
    # a second instrument that does not depend on the drain servo -- see
    # host_clock_ref.h's module doc.
    src/host_clock_ref.c
    src/pl_log_ring.c
    src/pl_prio.c
    src/pl_loop_prof.c
    src/pcm_ring.c
    # Bead pico-link-9eq2.3.2, design .planning/design/2026-09-07-audio-
    # fault-model.md: the audio fault evaluator -- see fault.h's module doc.
    src/fault.c
    src/usb_reset.c
    src/reboot.c
    src/watchdog_sup.c
    src/persist.c
    # Bead pico-link-nli.2 (G1): the multicore flash-write lockout -- see
    # flash_lockout.c's module doc. Compiled unconditionally: it must be
    # correct on every build, single-core or not, since it overrides
    # pico-sdk's weak get_flash_safety_helper() for ALL flash writes,
    # including BTstack's own link-key saves.
    src/flash_lockout.c
    # Bead pico-link-47z.2 (media keys T2): the HID consumer-control
    # ring/drain/safety-timeout. Compiled unconditionally (unlike
    # debug_remote.c below) because T3's AVRCP handler is a second producer
    # into this module's ring, independent of PL_DEBUG_REMOTE.
    src/media_keys.c
    # Bead pico-link-4v2.2 (VT2 of the volume-sync epic pico-link-4v2): the
    # canonical volume state, loop-breaking rule and circuit breaker -- see
    # volume.h's module doc. Compiled unconditionally (like media_keys.c
    # above), not gated on PL_DEBUG_REMOTE: T3/T4's real USB/AVRCP
    # producers will call into it independent of the debug console.
    src/volume.c
    # Bead pico-link-cz0.5.4 (LDAC L0): temporary on-target benchmark, see
    # ldac_bench.h's module doc. Always compiled in (like codec_sbc.c);
    # pl_ldac_bench_run() is only ever CALLED under PL_DIAG_LDAC_BENCH
    # (main.c), so it costs flash but changes no runtime behaviour when the
    # flag is off.
    src/ldac_bench.c
    # Bead pico-link-ryw.1 (design .planning/design/2026-09-25-dsp-effects-
    # stage.md sec 1-3): the DSP effects fixed-rate stage -- see dsp.h's
    # module doc. Compiled unconditionally: the realtime kernel and bank
    # handoff exist in every build (a program is simply never submitted in
    # a shipping build until ryw.5/ryw.6 land); only the canned debug-
    # program loader inside dsp.c is PL_DEBUG_REMOTE-gated.
    src/dsp.c
    # Bead pico-link-ryw.12.5 (design comment on pico-link-ryw.12, section
    # 1): "Pico Link Config", the zero-endpoint vendor interface for
    # host->device preset import -- see usb_config_itf.h's module doc.
    # Compiled unconditionally, NOT gated on PL_DEBUG_REMOTE: the whole
    # point of this transport is that it exists in release builds.
    src/usb_config_itf.c
    # Bead pico-link-l838.8: transport-neutral iface-6 request router (USB + BLE shells).
    src/cfg_router.c
    src/usb_presence.c
    src/usb_presence_env.c
    # Bead pico-link-24wp.19: iface 7 now-playing class driver, see usb_np_itf.h.
    src/usb_np_itf.c
    # Bead pico-link-24wp.9: PSRAM (QMI CS1) bring-up + fixed art region
    # table, see psram.h. Compiled unconditionally on both boards (same part
    # on GPIO47). Init is called from main() before tusb_init.
    src/psram.c
    # Bead pico-link-u4vc.3: DMA prefetch of the next art row (custom board's 666 path).
    src/stage_dma.c
    # Bead pico-link-r1l6: logs the live flash window timing.
    src/flash_clk.c
)

# Bead pico-link-r1l6: flash at 75 MHz instead of the bootrom's 50 MHz (an
# RP2350 build embeds no XIP setup by default, so PICO_FLASH_SPI_CLKDIV alone
# does nothing). On by default for every board (hardware-proven on both); see
# src/boot2_pl_xip.S. -DPL_FLASH_FAST_XIP=OFF reverts. On pico_link_hw boot2
# runs before its knob-to-BOOTSEL hook and its BOOTSEL button faces into the
# PCB, so there boot2 itself samples the knob and, if held, keeps the bootrom's
# CLKDIV 3 (pico-link-c56b) so the hook can then enter BOOTSEL.
set(_pl_fast_xip_default ON)
option(PL_FLASH_FAST_XIP "Embed our XIP setup: flash at clk_sys / PICO_FLASH_SPI_CLKDIV" ${_pl_fast_xip_default})
if(PL_FLASH_FAST_XIP)
    pico_define_boot_stage2(pl_boot2 ${CMAKE_CURRENT_LIST_DIR}/src/boot2_pl_xip.S)
    pico_set_boot_stage2(pico_link pl_boot2)
    # boot2_pl_xip.S includes board.h (knob pin, PICO_LINK_HW safe mode).
    target_include_directories(pl_boot2 PRIVATE ${CMAKE_CURRENT_LIST_DIR}/src)
    option(PL_BOOT2_KNOB_INVERT_TEST "BENCH ONLY: boot2 takes the safe flash timing when the knob is NOT held" OFF)
    if(PL_BOOT2_KNOB_INVERT_TEST AND DEFINED ENV{CI})
        message(FATAL_ERROR "PL_BOOT2_KNOB_INVERT_TEST is a bench-only option and must not be set in CI")
    endif()
    if(PL_BOOT2_KNOB_INVERT_TEST)
        target_compile_definitions(pl_boot2 PRIVATE PL_BOOT2_KNOB_INVERT_TEST=1)
    endif()
    target_compile_definitions(pico_link PRIVATE PICO_EMBED_XIP_SETUP=1)
endif()
message(STATUS "pico-link: fast flash XIP: ${PL_FLASH_FAST_XIP}")

if(PL_DEBUG_REMOTE)
    target_sources(pico_link PRIVATE src/debug_remote.c)
endif()

# Bead pico-link-l838.3: BLE control transport (design
# .planning/design/2026-12-15-ble-control.md). A GATT service on the CYW43 radio
# that tunnels the iface-6 request protocol through the shared router. Default ON
# where the board has a CYW43 radio (v0.19.0, pico-link-rzpk), OFF elsewhere (the
# custom board's ESP32 controller is BR/EDR only until the pl-ctrl 1.2.0 image is
# approved, l838.6); -DPL_BLE_CONTROL=ON works there too (l838.6.1) and checks at
# boot that the controller does LE, else phone control stays off. OFF builds are
# identical to a tree without this option.
if(PL_BOARD_HAS_CYW43)
    set(_pl_ble_control_default ON)
else()
    set(_pl_ble_control_default OFF)
endif()
option(PL_BLE_CONTROL "BLE control transport (default ON on CYW43 boards; needs an LE-capable controller; pico-link-l838.3)" ${_pl_ble_control_default})
# Temporary dev switch for bring-up before the l838.4 bond policy exists: every
# link counts as authorised and every Just Works pairing is accepted.
option(PL_BLE_DEV_OPEN "DEV ONLY: BLE control open to any phone, no bonding policy (needs PL_BLE_CONTROL and PL_DEBUG_REMOTE; pico-link-l838.3)" OFF)
if(PL_BLE_DEV_OPEN AND NOT PL_BLE_CONTROL)
    message(FATAL_ERROR "PL_BLE_DEV_OPEN=ON requires PL_BLE_CONTROL=ON")
endif()
if(PL_BLE_DEV_OPEN AND NOT PL_DEBUG_REMOTE)
    message(FATAL_ERROR "PL_BLE_DEV_OPEN=ON opens the control channel to anyone and is never a release configuration: it requires PL_DEBUG_REMOTE=ON")
endif()
if(PL_BLE_CONTROL)
    target_compile_definitions(pico_link PRIVATE PL_BLE_CONTROL=1)
    target_sources(pico_link PRIVATE src/ble_control.c)
    target_link_libraries(pico_link pico_btstack_ble)
    pico_btstack_make_gatt_header(pico_link PRIVATE "${CMAKE_CURRENT_LIST_DIR}/src/ble_control_db.gatt")
    if(PL_BLE_DEV_OPEN)
        target_compile_definitions(pico_link PRIVATE PL_BLE_DEV_OPEN=1)
    endif()
else()
    target_compile_definitions(pico_link PRIVATE PL_BLE_CONTROL=0)
endif()

# Bead pico-link-g40i.5: boot with SDK patch 12's collision handling disabled,
# to test the orphan-ACL recovery on its own. Never a shipping configuration.
option(PL_DEBUG_COLLPATCH_OFF "Debug: disable the HCI collision patch at boot (needs PL_DEBUG_REMOTE; pico-link-g40i.5)" OFF)
if(PL_DEBUG_COLLPATCH_OFF)
    if(NOT PL_DEBUG_REMOTE)
        message(FATAL_ERROR "PL_DEBUG_COLLPATCH_OFF=ON requires PL_DEBUG_REMOTE=ON")
    endif()
    target_compile_definitions(pico_link PRIVATE PL_DEBUG_COLLPATCH_OFF)
endif()

# Stock Pico 2 W, headless (bead pico-link-g40i.1): status on the onboard LED.
if(PICO_BOARD STREQUAL "pico2_w")
    target_sources(pico_link PRIVATE src/status_led.c)
endif()

# Bead pico-link-g40i.4: the BOOTSEL button sampler. Built for pico2_w, where
# it is the board's button; PL_BOOTSEL_PROBE adds it to another CYW43 board as a
# timing instrument only (BTNRATE/BTNSTAT, no button actions, off until BTNRATE).
option(PL_BOOTSEL_PROBE "Debug: BOOTSEL sampling timing probe on a board without the button (needs PL_DEBUG_REMOTE; pico-link-g40i.4)" OFF)
if(PL_BOOTSEL_PROBE)
    if(NOT PL_DEBUG_REMOTE OR NOT PL_BOARD_HAS_CYW43 OR PICO_BOARD STREQUAL "pico2_w")
        message(FATAL_ERROR "PL_BOOTSEL_PROBE needs PL_DEBUG_REMOTE=ON and a CYW43 board other than pico2_w")
    endif()
    target_compile_definitions(pico_link PRIVATE PL_BOOTSEL_PROBE=1)
endif()
if(PICO_BOARD STREQUAL "pico2_w" OR PL_BOOTSEL_PROBE)
    set(PL_BOOTSEL_SAMPLER ON)
    target_sources(pico_link PRIVATE src/bootsel_button.c)
endif()

# Bead pico-link-yw8j.2 (E0): debug-only per-chunk EP0 timing split for iface-7 art
# chunks (SETUP->ACK, ACK->next SETUP, worker runs, dropped worker runs), one
# "usb-np: e0 ..." line at ART_END. Default OFF; OFF builds are byte-identical.
option(PL_NP_E0_TIMING "Debug: per-chunk EP0 art timing summary at ART_END (needs PL_DEBUG_REMOTE; pico-link-yw8j.2)" OFF)
if(PL_NP_E0_TIMING)
    if(NOT PL_DEBUG_REMOTE)
        message(FATAL_ERROR "PL_NP_E0_TIMING=ON requires PL_DEBUG_REMOTE=ON")
    endif()
    target_compile_definitions(pico_link PRIVATE PL_NP_E0_TIMING=1)
    # Bead pico-link-yw8j.5: EP0 buffer-control event ring (debug instrument).
    # Added to the sources only when ON so an OFF build stays byte-identical
    # even in object-file link order.
    target_sources(pico_link PRIVATE src/usb_ep0_dbg.c)
endif()

# Bead pico-link-6cd0.7: silences ALL BTstack log_info, keeping ENABLE_LOG_ERROR.
# OFF by default. The hfp_ag.c flood that motivated it is now handled per file
# on the custom board (pico-link-1q4u.12, below).
option(PL_BTSTACK_QUIET "Silence BTstack log_info, keeping log_error (diagnostic builds)" OFF)
if(PL_BTSTACK_QUIET)
    target_compile_definitions(pico_link PRIVATE PL_BTSTACK_QUIET=1)
endif()

# Bead pico-link-24wp.9: PSRAM hardware bring-up test hook (design
# .planning/design/2026-12-06-psram-bringup.md T2-T4). OFF in normal builds;
# adds the "PSRAM TEST|BENCH|FLASH|STRESS" console commands, so it needs the
# debug console.
option(PL_PSRAM_TEST "Build the PSRAM bring-up test commands (needs PL_DEBUG_REMOTE=ON)" OFF)
# T5: pretend the PSRAM ID check failed, to exercise the art-disabled path.
option(PL_PSRAM_FORCE_FAIL "Force PSRAM init to fail (T5 failure-path test)" OFF)
if(PL_PSRAM_TEST)
    if(NOT PL_DEBUG_REMOTE)
        message(FATAL_ERROR "PL_PSRAM_TEST=ON requires PL_DEBUG_REMOTE=ON")
    endif()
    target_sources(pico_link PRIVATE src/psram_test.c)
    target_compile_definitions(pico_link PRIVATE PL_PSRAM_TEST=1)
endif()
if(PL_PSRAM_FORCE_FAIL)
    target_compile_definitions(pico_link PRIVATE PL_PSRAM_FORCE_FAIL=1)
endif()

# Voice (HFP AG over SCO-over-HCI, mSBC/CVSD): custom board always; CYW43
# boards via PL_CYW43_VOICE, which also links the pico-sdk #1461 SCO fix
# (bead pico-link-06yd). Define consumed by board.h (PL_BOARD_HAS_VOICE) and
# btstack_config.h.
# HFP test harnesses (pico-link-f1rf.9). Both used to ride PL_DEBUG_REMOTE and cost
# ~14.5 KB of .bss on the voice board (hfp_loopback.c s_dec_ctx/s_enc_ctx/ring 10.6 KB,
# hfp_batt.c s_tap 3.8 KB), RAM the Hi-res PCM ring needs. Off by default; turn on only
# when working on SCO/HFP, and let the build's stack check say whether it still fits.
#   PL_HFP_LOOPBACK  "SCO START|START CVSD|STOP" console loopback (hfp_loopback.c)
#   PL_HFP_BATT_TAP  lossless HFP log tap printed as hfp_tap: lines (hfp_batt.c)
# No script or workflow in this repo uses either (checked 2026-12-15); the other debug
# builds are unaffected.
option(PL_HFP_LOOPBACK "Debug: SCO loopback console commands (needs PL_DEBUG_REMOTE and a voice board; pico-link-f1rf.9)" OFF)
option(PL_HFP_BATT_TAP "Debug: lossless HFP log tap, hfp_tap: lines (needs PL_DEBUG_REMOTE and a voice board; pico-link-f1rf.9)" OFF)
if((PL_HFP_LOOPBACK OR PL_HFP_BATT_TAP) AND NOT PL_DEBUG_REMOTE)
    message(FATAL_ERROR "PL_HFP_LOOPBACK / PL_HFP_BATT_TAP require PL_DEBUG_REMOTE=ON")
endif()
option(PL_CYW43_VOICE "Enable HFP/SCO voice + USB mic on CYW43 boards (needs the vendored SCO fix)" ON)
if(PL_BOARD_HAS_CYW43 AND PL_CYW43_VOICE)
    target_compile_definitions(pico_link PRIVATE PL_CYW43_VOICE=1)
endif()
if(NOT PL_BOARD_HAS_CYW43 OR PL_CYW43_VOICE)
    target_sources(pico_link PRIVATE
        src/hfp_batt.c
        # HD voice: HFP AG audio (SCO). hfp_codec.c is not in any
        # pico_btstack_* target.
        src/hfp_audio.c
        src/voice.c
        src/voice_dsp.c
        src/voice_ui.c
        ${PICO_BTSTACK_PATH}/src/classic/hfp_codec.c
    )
    target_link_libraries(pico_link pico_btstack_sbc_decoder)
    # pico-link-1q4u.12: hfp_ag.c runs its state machine on EVERY HCI event, and
    # log_infos "request can send" each time RFCOMM cannot send (hfp_ag.c:2362)
    # whether or not anything is pending -- ~1000 lines/s with audio flowing,
    # overrunning the CDC log ring. Not a busy loop: rfcomm.c ignores a channel
    # without credits and does not re-arm. Drop log_info for this one file only
    # (AT RX/TX lines come from hfp.c and stay; log_error stays).
    set_source_files_properties(${PICO_BTSTACK_PATH}/src/classic/hfp_ag.c
        PROPERTIES COMPILE_DEFINITIONS PL_BTSTACK_QUIET=1)
    if(PL_HFP_LOOPBACK)
        # "SCO START|START CVSD|STOP" console loopback.
        target_sources(pico_link PRIVATE src/hfp_loopback.c)
        target_compile_definitions(pico_link PRIVATE PL_HFP_LOOPBACK=1)
    endif()
    if(PL_HFP_BATT_TAP)
        target_compile_definitions(pico_link PRIVATE PL_HFP_BATT_TAP=1)
    endif()
endif()
if(PL_BOARD_HAS_CYW43 AND PL_CYW43_VOICE)
    # Consume upstream as intended: add_subdirectory + INTERFACE target (sources compile inside pico_link).
    add_subdirectory(${CMAKE_CURRENT_LIST_DIR}/vendor/cyw43439-btpatch ${CMAKE_CURRENT_BINARY_DIR}/cyw43439-btpatch)
    target_link_libraries(pico_link cyw43439_bt_sco)
endif()

if(NOT PL_BOARD_HAS_CYW43)
    # Custom board Bluetooth (bead pico-link-6r79.2): BTstack's H4 transport +
    # block UART adapter are in the vendored btstack but not compiled by any
    # pico_btstack_* target; our own async_context replaces cyw43_arch's.
    target_sources(pico_link PRIVATE
        src/hal_uart_dma_rp2350.c
        ${PICO_BTSTACK_PATH}/src/hci_transport_h4.c
        ${PICO_BTSTACK_PATH}/platform/embedded/btstack_uart_block_embedded.c
    )
    target_compile_definitions(pico_link PRIVATE PL_BT_TRANSPORT_H4=1 HAVE_UART_DMA_SET_FLOWCONTROL=1)
    if(DEFINED PL_ESP32_HCI_BAUD)
        target_compile_definitions(pico_link PRIVATE PL_ESP32_HCI_BAUD=${PL_ESP32_HCI_BAUD})
    endif()
    if(DEFINED PL_BT_LDAC_MAX_KBPS)
        target_compile_definitions(pico_link PRIVATE PL_BT_LDAC_MAX_KBPS=${PL_BT_LDAC_MAX_KBPS})
    endif()
    if(DEFINED PL_ESP32_BOOT_MS)
        target_compile_definitions(pico_link PRIVATE PL_ESP32_BOOT_MS=${PL_ESP32_BOOT_MS})
    endif()
    target_link_libraries(pico_link
        pico_btstack_run_loop_async_context
        pico_async_context_threadsafe_background
        hardware_uart
        hardware_dma
    )
endif()

if(PICO_BOARD STREQUAL "pico_link_hw")
    # Custom board only: pre-main() runtime init hook -- safe states for the
    # PSRAM chip select and the ESP32 straps, and "encoder knob held at
    # power-up -> USB bootloader" (bead pico-link-rcvf). See the file.
    target_sources(pico_link PRIVATE src/board_early_init.c)
endif()

if(PL_WATCHDOG)
    # Rollout step 6 (design doc): observe-only first flash. pl_wdt_service()
    # feeds unconditionally and only REPORTS staleness -- never trips a
    # reset -- until step 7 explicitly undefines this after a hardware
    # session has turned the deadline table from judgement into
    # measurement. Flip by removing this option or building with
    # -DPL_WDT_OBSERVE_ONLY=OFF once step 7 is ready (see watchdog_sup.c).
    option(PL_WDT_OBSERVE_ONLY "Watchdog supervisor reports staleness but never trips a reset" ON)
    target_compile_definitions(pico_link PRIVATE PL_WATCHDOG=1)
    if(PL_WDT_OBSERVE_ONLY)
        target_compile_definitions(pico_link PRIVATE PL_WDT_OBSERVE_ONLY=1)
    endif()
endif()

# Bead pico-link-nli.4 (G3, epic pico-link-nli, "LDAC encoder on core1"):
# moves the LDAC encoder + pcm-ring fill loop to core1. Default ON as of
# 2026-09-23 (pico-link-nli.10) -- this is the bead's whole point -- kept a
# real option per the epic's own design doc sec 8 ("Behind a compile-time
# PL_ENCODER_ON_CORE1 so a bad build is one flag from reverting"). It was
# OFF by default from its introduction (pico-link-gmy) until 2026-09-23 as a
# P0 mitigation while the root cause of core1's render-cost regression was
# unknown; that root cause is now understood (nli.8/nli.9: libldac's .text
# fighting core0's XIP cache -- see the objcopy-rename comment above) and
# fixed on the core1 side (quzf: core1-safe resync trim; 9ziq: USB drain
# moved outside pl_usb_mutex; rzqd: resume-edge credit reset + edge-counted
# underruns), so ON is now the default. OFF remains a real, demoted A/B
# fallback (-DPL_ENCODER_ON_CORE1=OFF) -- not deleted, per Ada's quzf
# design -- and reproduces the exact pre-G3 single-core behaviour:
# pl_a2dp_seal_head() calls
# a2dp_source_stream_endpoint_request_can_send_now() directly again, the
# media timer's credit-clock/dwell-budget/fill()/level-push call sites are
# all restored, and core1 is never launched (pl_a2dp_launch_core1 does not
# even exist in that build). pico_multicore is already linked below
# unconditionally (G1, pico-link-nli.2, for the flash lockout) regardless of
# this flag.
option(PL_ENCODER_ON_CORE1 "Run the LDAC encoder on core1 instead of core0's media timer" ON)
if(PL_ENCODER_ON_CORE1)
    target_compile_definitions(pico_link PRIVATE PL_ENCODER_ON_CORE1=1)
endif()

add_dependencies(pico_link pico_link_ui_header)
target_include_directories(pico_link PRIVATE ${PICO_LINK_UI_HEADER_DIR})

# btstack_config.h lives alongside bt.c/main.c -- BTstack's own headers
# #include "btstack_config.h" unqualified and expect it on the include
# path, same as any other project-supplied BTstack config.
target_include_directories(pico_link PRIVATE ${CMAKE_CURRENT_LIST_DIR}/src)

pico_set_program_name(pico_link "pico_link")
pico_set_program_version(pico_link "0.1.0")

# USB CDC stdio: gives us a console AND lets `picotool reboot -f -u` reset a
# running board into BOOTSEL with no button press, for free.
pico_enable_stdio_usb(pico_link 1)
pico_enable_stdio_uart(pico_link 0)
target_compile_definitions(pico_link PRIVATE
    # Bead pico-link-l60: pico-sdk's own reset_interface.c is now compiled
    # down to nothing (this flag guards its ENTIRE #if block, including the
    # usbd_app_driver_get_cb definition) -- this project owns the reset
    # class driver directly in src/usb_reset.c instead, unconditionally,
    # because reset_interface.c's BOOTSEL/FLASH branches were silently
    # compiled OUT by this project's own tusb_config.h replacing
    # pico_stdio_usb's (see usb_reset.h's module doc for the full
    # mechanism). Setting this to 0 also frees the strong
    # usbd_app_driver_get_cb symbol for usb_reset.c to provide -- two
    # definitions would be a link error.
    PICO_STDIO_USB_ENABLE_RESET_VIA_VENDOR_INTERFACE=0
    # pico-sdk's stdio_usb gates ALL console output on DTR by default
    # (stdio_usb_connected() checks tud_cdc_connected(), which tracks DTR) --
    # stdio_usb_out_chars() silently drops everything while that's false.
    # tools/usb-console/cdc_reader.py, this project's standard capture path,
    # cannot assert DTR on macOS (claiming the CDC-Communication interface
    # fails with EACCES -- see bead pico-link-4mc), so without this flag a
    # perfectly healthy board is indistinguishable from a hung one: the
    # console just never speaks. This makes stdio_usb_connected() return
    # tud_ready() instead (device configured, no DTR needed) -- see
    # pico_stdio_usb/stdio_usb.c. Root-caused 2026-08-28 after a control-test
    # flash of the M1b baseline reproduced the exact same "zero CDC bytes"
    # symptom as M2 despite the panel visibly rendering, which is what
    # exposed this as a tooling gap rather than a firmware hang.
    PICO_STDIO_USB_CONNECTION_WITHOUT_DTR=1
    # Bead pico-link-tfj: pico_stdio_usb's own stdio_usb_out_chars() spins
    # for up to PICO_STDIO_USB_STDOUT_TIMEOUT_US (default 500000, i.e.
    # 500ms) waiting for tud_cdc_write_available() before giving up on one
    # printf/pl_log call. Combined with PICO_STDIO_USB_CONNECTION_WITHOUT_DTR
    # above (which makes stdio_usb_connected() true even with no reader
    # attached), a listening test with no capture running could otherwise
    # block the pl_usb_mutex -- and therefore the 0xC0 worker's
    # mutex_try_enter -- for half a second on every single log line. 2ms is
    # enough slack for a real reader without holding the mutex anywhere
    # near the worker's 1ms re-arm deadline.
    PICO_STDIO_USB_STDOUT_TIMEOUT_US=2000
    # M2: Bluetooth only, no Wi-Fi -- without this, cyw43.h unconditionally
    # pulls in lwip/netif.h (a build dependency we have no use for and
    # haven't wired up). Matches USBPods' own working reference.
    CYW43_LWIP=0
    # Bead pico-link-fl24.3, design .planning/design/2026-12-15-main-stack-sizing.md:
    # the HONEST core 0 stack, 16 KiB. The older value here (0xC000, "48 KB for
    # cyw43") was fiction: pico-sdk 2.1.1's memmap_default.ld puts the stack's
    # top 8 KiB in SCRATCH_Y/SCRATCH_X and sets __StackTop = 0x20082000, so the
    # stack always started there and ran down; 0xC000 only moved the NOMINAL
    # __StackBottom into .bss/heap, where nothing noticed an overflow. With 0x4000:
    # __StackBottom = 0x2007E000 = 8 KiB scratch + the top 8 KiB of main RAM. The
    # firmware _sbrk (src/sbrk_cap.c) caps malloc at __StackBottom, MSPLIM guards it
    # (PICO_USE_STACK_GUARDS below), and cmake/check_stack_bss_overlap.cmake fails
    # the build if the stack overlaps .bss or leaves libldac's malloc no room.
    # Measured (fl24.1) on the real 8 KiB stack: custom idle peak 6976 B; Pimoroni
    # LDAC streaming peak 7420 B (91%), with the fl24.2 frame cuts already in.
    PICO_STACK_SIZE=0x4000
    # MSPLIM on core 0 (runtime_init, at __StackBottom) and core 1
    # (multicore_launch_core1_with_stack, at its stack base). An overflow raises
    # UsageFault.STKOF -> HardFault; isr_hardfault (panic_recorder.c) switches to an
    # emergency stack and records "stack overflow core N" (fl24.4).
    PICO_USE_STACK_GUARDS=1
    # Explicit rather than the SDK default (0x800/2KB) so G3 does not
    # inherit a silently-too-small core1 stack -- pico_multicore is now
    # linked (below) purely for multicore_lockout; nothing runs on core1
    # yet. core1's stack (`.stack1_dummy`) is placed in the SCRATCH_X SRAM
    # bank by the default linker script, which is a FIXED 4KB region --
    # 0x2000 (8KB) overflows it at link time (measured on this bead).
    # 0x1000 (4KB) is the practical ceiling without a linker-script change;
    # generous for the encoder loop G3 will add (libldac's working set +
    # local buffers) relative to core0's cyw43-driven 0xC000 above, since
    # core1 never touches BTstack/cyw43.
    PICO_CORE1_STACK_SIZE=0x1000
    # bd pico-link-gap, DEV AFFORDANCE (see panic_recorder.h's ship-marker
    # note): routes pico-sdk's own panic()/assert path (the one that
    # produced the bare "*** PANIC ***" banner with zero context on
    # 2026-08-28) through our recorder instead of the stock
    # puts+vprintf+_exit(1). pico_platform_panic's CMakeLists.txt adds
    # panic.c as an INTERFACE source, i.e. it compiles as part of THIS
    # target and sees this definition -- confirmed by reading
    # pico_platform_panic/CMakeLists.txt rather than assumed.
    PICO_PANIC_FUNCTION=pl_panic_c_hook
)

# Bead pico-link-cz0.6 (M5 persistence): shift the BTstack flash-bank store
# DOWN by one extra 4KB sector from pico-sdk's own default
# (PICO_FLASH_BANK_STORAGE_OFFSET = PICO_FLASH_SIZE_BYTES -
# PICO_FLASH_BANK_TOTAL_SIZE, i.e. the literal last 8KB of flash --
# pico/btstack_flash_bank.h). Measured directly from this board's own
# pico_link.uf2 (`python3 -c` decoding its UF2 blocks): pico-sdk 2.x's
# `pico_add_extra_outputs` appends a 256-byte "absolute" family/metadata
# block (UF2 family id 0xe48bff57) at the FIXED address 0x10FFFF00 -- the
# very last 256 bytes of this 16MB part's flash -- on every build, and (per
# the RP2350 UF2/PICOBOOT convention this implements) that block is written
# to physical flash by the mass-storage BOOTSEL drag-and-drop path on every
# reflash, not just interpreted in transit. The stock last-8KB TLV window
# ([FLASH_SIZE-8KB, FLASH_SIZE)) has that block sitting INSIDE its second
# (higher-address) bank, so a reflash could silently clobber the tail of our
# own store, or a TLV write could clobber picotool/bootrom's own metadata --
# exactly the "reflash requirement not met" failure mode this bead's
# acceptance criterion warns against. Moving the whole 8KB window one more
# sector earlier leaves that block's sector entirely untouched by either
# side. PICO_FLASH_BANK_TOTAL_SIZE is left at its default (2 sectors, 8KB) --
# only the offset moves.
# Derived from the board header's flash size (16 MB: 0xFFD000; 4 MB pico2_w:
# 0x3FD000, leaving the last sector for the same metadata block, which aliases).
if(NOT PICO_FLASH_SIZE_BYTES)
    message(FATAL_ERROR "pico-link: board ${PICO_BOARD} does not set PICO_FLASH_SIZE_BYTES")
endif()
math(EXPR PL_FLASH_BANK_STORAGE_OFFSET "${PICO_FLASH_SIZE_BYTES} - 3 * 4096")
target_compile_definitions(pico_link PRIVATE
    PICO_FLASH_BANK_STORAGE_OFFSET=${PL_FLASH_BANK_STORAGE_OFFSET}u
)

# Bead pico-link-zj1c.19 (ESP-7): the "ESP update in progress" record lives in
# the 4KB sector directly below the persist bank (0x00FFC000-0x00FFD000 on a
# 16MB part). It is deliberately NOT a tag in the persist TLV store: updater
# mode runs without BTstack, and the persist schema stays untouched. Nothing
# else maps there (the firmware image is far smaller, the ESP32 staging area of
# the whole-package design starts at 0x00C00000), and a UF2 reflash only erases
# the blocks it writes, so the record survives a firmware update. Only the
# custom board (ESP32) ever writes it; esp_updater.c static-asserts the layout.
math(EXPR PL_ESP_RECORD_FLASH_OFFSET "${PL_FLASH_BANK_STORAGE_OFFSET} - 4096")
target_compile_definitions(pico_link PRIVATE
    PL_ESP_RECORD_FLASH_OFFSET=${PL_ESP_RECORD_FLASH_OFFSET}u
)

# Compose-speed measurement (beads pico-link-ey4q, pico-link-737a; design
# .planning/design/2026-12-10-compose-speed.md section 5): time the in-place
# 565 path on a board that composes 18-bit. Debug builds only, because the
# per-frame "rb:" line and RBENCH it is read with exist only under
# PL_DEBUG_REMOTE.
# ST7789 SPI mode 3 (CPOL=1, CPHA=1) instead of mode 0: removes the PL022's
# inter-frame dead time. ON since the Pimoroni+Waveshare webcam proof (pico-link-dv01, 2026-12-10).
# Bead pico-link-vxci (EXPERIMENTS, default OFF, need PL_DEBUG_REMOTE=ON).
# PL_SPI_MHZ: ST7789 SPI baud request in MHz, independent of PL_SYS_CLK_MHZ
# (the SPI divider is clk_peri/even, clk_peri follows clk_sys: 200 -> 100 MHz).
# PANEL LIMIT (ledger .planning/design/2026-12-10-panel-speed.md Step 2): 100 MHz
# FAILS on the custom-board panel (heavy colour noise); 90 MHz (sys clk 180) is the
# highest verified clean point; 75 is stock. Values > 90 warn.
# PL_ST7789_FRAME_RATE_HZ: write FRCTRL2 (C6h) after init (39..119 Hz table).
set(PL_SPI_MHZ 0 CACHE STRING "EXPERIMENT: SPI MHz request (0 = off, 75 stock, 90 highest panel-clean, 100 panel-FAIL)")
if(NOT PL_SPI_MHZ EQUAL 0)
    if(NOT PL_DEBUG_REMOTE)
        message(FATAL_ERROR "PL_SPI_MHZ requires PL_DEBUG_REMOTE=ON")
    endif()
    if(PL_SPI_MHZ GREATER 90)
        message(WARNING "pico-link: PL_SPI_MHZ=${PL_SPI_MHZ} exceeds 90 MHz, the highest panel-clean point; 100 MHz FAILS with heavy colour noise on the custom-board panel (see .planning/design/2026-12-10-panel-speed.md Step 2). Experiments only.")
    endif()
    target_compile_definitions(pico_link PRIVATE PL_SPI_MHZ=${PL_SPI_MHZ})
endif()
set(PL_ST7789_FRAME_RATE_HZ 0 CACHE STRING "EXPERIMENT: panel refresh Hz via FRCTRL2 (0 = off)")
if(NOT PL_ST7789_FRAME_RATE_HZ EQUAL 0)
    if(NOT PL_DEBUG_REMOTE)
        message(FATAL_ERROR "PL_ST7789_FRAME_RATE_HZ requires PL_DEBUG_REMOTE=ON")
    endif()
    target_compile_definitions(pico_link PRIVATE PL_ST7789_FRAME_RATE_HZ=${PL_ST7789_FRAME_RATE_HZ})
endif()
option(PL_SPI_MODE3 "ST7789 blit in SPI mode 3 (pico-link-dv01; panel-proven on Pimoroni+Waveshare 2026-12-10 at webcam resolution)" ON)
if(PL_SPI_MODE3)
    target_compile_definitions(pico_link PRIVATE PL_SPI_MODE3=1)
endif()
# Bead pico-link-naq0 (P1 of the core-1 compose chase, design
# .planning/design/2026-12-10-fps-next-lever.md 14.3): compose the 666 strips on
# core 1 and feed the SPI DMA from there, core 0 waiting. OFF by default; OFF is
# byte-identical to a build without it. Needs core 1 running (PL_ENCODER_ON_CORE1,
# Bluetooth not skipped); otherwise the blit falls back to core 0.
option(PL_CORE1_COMPOSE "Compose the 18-bit strips on core 1 (pico-link-naq0; experimental)" OFF)
# Debug: CRC-32 of every strip as sent, a per-frame "c1:" line; with
# PL_CORE1_COMPOSE also the core-0 reference CRC for the same strips.
option(PL_BLIT_CRC "Debug: CRC-32 audit of the 666 strips (needs PL_DEBUG_REMOTE=ON)" OFF)
# Debug: C1SYN console command, a synthetic encoder load on core 1.
option(PL_CORE1_COMPOSE_SYNTH "Debug: synthetic encoder load on core 1 (needs PL_CORE1_COMPOSE and PL_DEBUG_REMOTE)" OFF)
if(PL_CORE1_COMPOSE)
    if(NOT PL_ENCODER_ON_CORE1)
        message(FATAL_ERROR "PL_CORE1_COMPOSE=ON requires PL_ENCODER_ON_CORE1=ON (core 1 is launched with it)")
    endif()
    target_compile_definitions(pico_link PRIVATE PL_CORE1_COMPOSE=1)
endif()
if(PL_BLIT_CRC)
    if(NOT PL_DEBUG_REMOTE)
        message(FATAL_ERROR "PL_BLIT_CRC=ON requires PL_DEBUG_REMOTE=ON")
    endif()
    target_compile_definitions(pico_link PRIVATE PL_BLIT_CRC=1)
endif()
# Bead pico-link-0t5h: the core-1 chase -- core 1 composes and sends the rows a
# render has released while core 0 still renders the later ones.
option(PL_CHASE "Core-1 compose chases the render via row finality (pico-link-0t5h; needs PL_CORE1_COMPOSE)" OFF)
option(PL_CHASE_AUDIT "Debug: hash each chased strip's source rows on core 1 and again after the render (needs PL_CHASE and PL_DEBUG_REMOTE)" OFF)
if(PL_CHASE)
    if(NOT PL_CORE1_COMPOSE)
        message(FATAL_ERROR "PL_CHASE=ON requires PL_CORE1_COMPOSE=ON")
    endif()
    target_compile_definitions(pico_link PRIVATE PL_CHASE=1)
endif()
if(PL_ART_PROFILE)
    target_compile_definitions(pico_link PRIVATE PL_ART_PROFILE=1)
endif()
if(PL_STAGE_PROFILE)
    target_compile_definitions(pico_link PRIVATE PL_STAGE_PROFILE=1)
endif()
if(PL_STAGING_PROBE)
    target_sources(pico_link PRIVATE src/stgprobe.c)
    target_compile_definitions(pico_link PRIVATE PL_STAGING_PROBE=1)
endif()
if(PL_CHASE_AUDIT)
    if(NOT PL_CHASE OR NOT PL_DEBUG_REMOTE)
        message(FATAL_ERROR "PL_CHASE_AUDIT=ON requires PL_CHASE=ON and PL_DEBUG_REMOTE=ON")
    endif()
    target_compile_definitions(pico_link PRIVATE PL_CHASE_AUDIT=1)
endif()
# ju78 J3: buffered-frame delivery for compose-bound full repaints (art swap):
# compose into PSRAM invisibly, then wipe the panel from PSRAM at wire speed.
# Design 2026-12-10-buffered-frame.md. pico-link-pq40: ON is a compiled-in
# capability only; the runtime toggle (Settings > Debug > Buffered frame) is
# RAM-only and defaults Off, so default behaviour streams as before. The
# default is ON unless PL_CORE1_COMPOSE/PL_CHASE own the strips; explicit
# -DPL_BUFFERED_FRAME=ON with either is still a FATAL_ERROR.
if(PL_CORE1_COMPOSE OR PL_CHASE)
    set(_pl_bf_default OFF)
else()
    set(_pl_bf_default ON)
endif()
option(PL_BUFFERED_FRAME "Buffered frame delivery for art swaps (pico-link-ju78; needs PSRAM)" ${_pl_bf_default})
if(PL_BUFFERED_FRAME)
    if(PL_CORE1_COMPOSE OR PL_CHASE)
        message(FATAL_ERROR "PL_BUFFERED_FRAME=ON is incompatible with PL_CORE1_COMPOSE/PL_CHASE (they own the strips)")
    endif()
    target_compile_definitions(pico_link PRIVATE PL_BUFFERED_FRAME=1)
endif()
# u4vc: the animated Cover transition (design 2026-12-13-cover-transition.md):
# two pre-composed covers in PSRAM, blended into the strips at blit time. ON is
# always on where the panel is 18-bit and PSRAM works (pico-link-8033); the
# debug remote's XFADE 0 turns it off until reboot. Default ON unless
# PL_CORE1_COMPOSE/PL_CHASE own the strips and bypass the fill.
if(PL_CORE1_COMPOSE OR PL_CHASE)
    set(_pl_xf_default OFF)
else()
    set(_pl_xf_default ON)
endif()
option(PL_XFADE "Cover transition capability (pico-link-u4vc; needs PSRAM)" ${_pl_xf_default})
if(PL_XFADE)
    if(PL_CORE1_COMPOSE OR PL_CHASE)
        message(FATAL_ERROR "PL_XFADE=ON is incompatible with PL_CORE1_COMPOSE/PL_CHASE (they own the strips)")
    endif()
    target_compile_definitions(pico_link PRIVATE PL_XFADE=1)
endif()
if(PL_CORE1_COMPOSE_SYNTH)
    if(NOT PL_CORE1_COMPOSE OR NOT PL_DEBUG_REMOTE)
        message(FATAL_ERROR "PL_CORE1_COMPOSE_SYNTH=ON requires PL_CORE1_COMPOSE=ON and PL_DEBUG_REMOTE=ON")
    endif()
    target_compile_definitions(pico_link PRIVATE PL_CORE1_COMPOSE_SYNTH=1)
endif()
option(PL_DEBUG_FORCE_565 "Debug: force PL_BOARD_LCD_ART666 to 0 (needs PL_DEBUG_REMOTE=ON)" OFF)
if(PL_DEBUG_FORCE_565)
    if(NOT PL_DEBUG_REMOTE)
        message(FATAL_ERROR "PL_DEBUG_FORCE_565=ON requires PL_DEBUG_REMOTE=ON")
    endif()
    target_compile_definitions(pico_link PRIVATE PL_DEBUG_FORCE_565=1)
endif()

if(PL_DEBUG_REMOTE)
    # Gates main.c's call into debug_remote.c (only compiled in above when
    # PL_DEBUG_REMOTE is ON) -- see src/debug_remote.h's module doc.
    target_compile_definitions(pico_link PRIVATE PL_DEBUG_REMOTE=1)
endif()

# Bead pico-link-1q4u.5: USB microphone (second audio function, ifaces 8/9).
# Fed by HFP SCO: always on the custom board; on CYW43 boards only with the
# SCO fix (PL_CYW43_VOICE, bead pico-link-06yd).
# The USB audio class (UAC2 or UAC1) is a RUNTIME choice, not a build option
# (bead pico-link-53wk; src/usb_class.h). Both descriptor sets are in every image.
# Which class a VIRGIN store (fresh flash, factory reset) starts on. Existing
# installs are pinned to UAC2 on their first boot (design sec 5); flipping this
# to UAC1 is the D8 gate, not this bead.
set(PL_USB_UAC_DEFAULT "UAC2" CACHE STRING "USB audio class for a virgin settings store: UAC2 or UAC1")
set_property(CACHE PL_USB_UAC_DEFAULT PROPERTY STRINGS UAC2 UAC1)
if(PL_USB_UAC_DEFAULT STREQUAL "UAC1")
    target_compile_definitions(pico_link PRIVATE PL_USB_UAC_DEFAULT=1)
elseif(PL_USB_UAC_DEFAULT STREQUAL "UAC2")
    target_compile_definitions(pico_link PRIVATE PL_USB_UAC_DEFAULT=2)
else()
    message(FATAL_ERROR "PL_USB_UAC_DEFAULT must be UAC2 or UAC1")
endif()
message(STATUS "pico-link: USB audio class default for a virgin store: ${PL_USB_UAC_DEFAULT}")
# Beads pico-link-f1rf.4/.16.3: the 96 kHz USB setting (a toggle, not a class; the class
# stays UAC1/UAC2). Default ON on all boards. OFF is byte-identical to the pre-f1rf.4
# firmware (descriptors for both classes, TinyUSB buffers, GET_INFO modes = 0x06).
# ON adds the 96 kHz descriptor sets (UAC2: 388 B endpoint + two-subrange clock
# RANGE; UAC1: two-rate Type I format + endpoint frequency control), 960 B of TinyUSB
# .bss, and the converters/ring switch.
option(PL_HIRES_USB "Compile the 96 kHz USB setting: both classes can offer 48 kHz + 96 kHz (descriptors, rate answers, ring switch)" ON)
if(PL_HIRES_USB)
    target_compile_definitions(pico_link PRIVATE PL_HIRES_USB=1)
    # Bead pico-link-f1rf.5: the 96 -> 48 kHz half-band decimator (pl_dsp_rt_decim96_*,
    # covered by check_dsp_not_in_flash by its name prefix). Only a 96 kHz ring needs
    # it, so OFF builds keep today's RAM and code exactly.
    # Bead pico-link-f1rf.16.2: its mirror, 48 -> 96 kHz (pl_dsp_rt_interp48_*).
    target_sources(pico_link PRIVATE src/decim96.c src/interp48.c)
endif()
message(STATUS "pico-link: PL_HIRES_USB=${PL_HIRES_USB}")
if(PL_BOARD_HAS_CYW43 AND NOT PL_CYW43_VOICE)
    set(_pl_usb_mic_default OFF)
else()
    set(_pl_usb_mic_default ON)
endif()
option(PL_USB_MIC "Enumerate the USB headset microphone" ${_pl_usb_mic_default})
if(PL_USB_MIC)
    target_compile_definitions(pico_link PRIVATE PL_USB_MIC=1)
endif()
message(STATUS "pico-link: USB mic: ${PL_USB_MIC}")

if(PL_USB_ISO_XFER_ISR)
    # Bead pico-link-2ap.6: overrides tusb_config.h's #ifndef-guarded
    # default (0). pico_link compiles TinyUSB's sources itself (see the
    # build output -- audio_device.c/usbd.c land under
    # CMakeFiles/pico_link.dir/..., not a separate library target), so this
    # -D reaches src/tusb_config.h for every translation unit that includes
    # it, tinyusb's own included.
    target_compile_definitions(pico_link PRIVATE PL_USB_ISO_XFER_ISR=1)
endif()

# Bead pico-link-1q4u.11: same mechanism as above, for the mic's ISO IN
# endpoint. Passed explicitly in BOTH directions because tusb_config.h's
# default is 1 -- an OFF build has to actively say 0 to reach the A/B control.
if(PL_USB_MIC_XFER_ISR)
    target_compile_definitions(pico_link PRIVATE PL_USB_MIC_XFER_ISR=1)
else()
    target_compile_definitions(pico_link PRIVATE PL_USB_MIC_XFER_ISR=0)
endif()
message(STATUS "pico-link: mic ISO-IN ISR re-arm: ${PL_USB_MIC_XFER_ISR}")

# Bead pico-link-yw8j.3 (E2): iface-7 art chunks (EP0 control OUT) are received
# as ONE multi-packet DCD transfer continued in the USB ISR (sdk-patches/08)
# instead of one tud_task() round trip per 64 B packet. DEFAULT OFF until the
# hardware proof; OFF builds are byte-identical to a tree without it and do not
# need the patch applied. ON advertises status flags bit4 "fast_rx".
option(PL_USB_EP0_OUT_DIRECT "Receive iface-7 EP0 OUT data stages as one multi-packet transfer continued in the USB ISR (sdk-patch 08, pico-link-yw8j.3)" OFF)
if(PL_USB_EP0_OUT_DIRECT)
    set(_pl_usbd_control "${PICO_SDK_PATH}/lib/tinyusb/src/device/usbd_control.c")
    if(NOT EXISTS "${_pl_usbd_control}")
        message(FATAL_ERROR "Cannot find ${_pl_usbd_control} -- is PICO_SDK_PATH right?")
    endif()
    file(READ "${_pl_usbd_control}" _pl_usbd_control_src)
    string(FIND "${_pl_usbd_control_src}" "pl_ep0_direct_arms" _pl_patch8_pos)
    if(_pl_patch8_pos EQUAL -1)
        message(FATAL_ERROR
            "pico-sdk is MISSING a vendored patch (marker pl_ep0_direct_arms in usbd_control.c).\n"
            "  Run:  tools/apply-sdk-patches.sh\n"
            "See firmware/sdk-patches/README.md (patch 08).")
    endif()
    # Patch 09 (bead pico-link-yw8j.5) is what makes patch 08 actually work:
    # without it the DCD ends a multi-packet EP0 OUT transfer after its first
    # 64 B packet. Same gate, so check both.
    set(_pl_rp2040_usb "${PICO_SDK_PATH}/lib/tinyusb/src/portable/raspberrypi/rp2040/rp2040_usb.c")
    if(NOT EXISTS "${_pl_rp2040_usb}")
        message(FATAL_ERROR "Cannot find ${_pl_rp2040_usb} -- is PICO_SDK_PATH right?")
    endif()
    file(READ "${_pl_rp2040_usb}" _pl_rp2040_usb_src)
    string(FIND "${_pl_rp2040_usb_src}" "patch 09" _pl_patch9_pos)
    if(_pl_patch9_pos EQUAL -1)
        message(FATAL_ERROR
            "pico-sdk is MISSING a vendored patch (marker \"patch 09\" in rp2040_usb.c).\n"
            "  Run:  tools/apply-sdk-patches.sh\n"
            "See firmware/sdk-patches/README.md (patch 09).")
    endif()
    target_compile_definitions(pico_link PRIVATE PL_USB_EP0_OUT_DIRECT=1)
endif()
message(STATUS "pico-link: EP0 OUT direct (iface 7 art): ${PL_USB_EP0_OUT_DIRECT}")

# Bead pico-link-ukk: PL_DIAG_* reusable diagnostics -- see the option()
# block near the top of this file for why these are real CMake options
# rather than CMAKE_C_FLAGS defines.
if(PL_DIAG_COLOR_TEST)
    target_compile_definitions(pico_link PRIVATE PL_DIAG_COLOR_TEST=1)
endif()
if(PL_DIAG_MADCTL_TEST)
    target_compile_definitions(pico_link PRIVATE PL_DIAG_MADCTL_TEST=1)
endif()
if(PL_DIAG_LDAC_BENCH)
    target_compile_definitions(pico_link PRIVATE PL_DIAG_LDAC_BENCH=1)
endif()
if(PL_DIAG_APTX_BENCH)
    target_sources(pico_link PRIVATE src/aptx_bench.c)
    target_compile_definitions(pico_link PRIVATE PL_DIAG_APTX_BENCH=1)
endif()
if(NOT PL_DIAG_FORCE_CODEC_ID STREQUAL "")
    target_compile_definitions(pico_link PRIVATE PL_DIAG_FORCE_CODEC_ID=${PL_DIAG_FORCE_CODEC_ID})
    message(STATUS "pico-link: DIAG forced codec id ${PL_DIAG_FORCE_CODEC_ID}")
endif()
if(PL_DIAG_SKIP_BT)
    set(PL_BT_SKIPPED ON)
    target_compile_definitions(pico_link PRIVATE PL_DIAG_SKIP_BT=1)
else()
    set(PL_BT_SKIPPED OFF)
endif()
if(PL_DIAG_WINDOW_TEST)
    target_compile_definitions(pico_link PRIVATE PL_DIAG_WINDOW_TEST=1)
endif()

# Bead pico-link-vxc: the dirty-gate backstop. `pl_ui_dirty()` lets main.c
# skip a render+blit when nothing changed, but the dirty flag cannot see
# panel-side corruption (an SPI fault, a truncated DMA, a brownout) -- the
# unconditional blit it replaces has been silently self-healing that within
# 33ms for weeks. This bounds any such miss to at most this many
# milliseconds instead, forcing a repaint on a timer regardless of the
# dirty flag. 0 disables the backstop entirely (never force-repaint) -- see
# .planning/design/2026-09-02-dirty-gate-across-the-ffi-seam.md §5 for why
# 1000ms and why this lives in C, not core (it defends the ST7789's GRAM,
# a platform artifact core cannot know about and the emulator does not
# have).
# Not a boolean `option()` like the flags above -- a tunable period, so a
# plain cache variable (settable via `-DPL_FORCED_REPAINT_MS=0` the same
# way the booleans above take `-DPL_x=ON/OFF`) rather than `option()`,
# which CMake reserves for ON/OFF switches.
set(PL_FORCED_REPAINT_MS "1000" CACHE STRING "Repaint the panel at least this often, 0 = never")
target_compile_definitions(pico_link PRIVATE PL_FORCED_REPAINT_MS=${PL_FORCED_REPAINT_MS})

# Bead pico-link-g4l1: firmware version string reported by the config
# interface's GET_INFO (usb_config_itf.c/.h, PL_FW_VERSION_STRING, default
# "dev"). CI overrides this from the release tag (e.g.
# `-DPL_FW_VERSION_STRING=v1.2.3`); local/dev builds keep the "dev" default.
# A plain CACHE STRING, same pattern as PL_FORCED_REPAINT_MS above, not a
# CMAKE_C_FLAGS define -- see that variable's own comment for why bare
# CMAKE_C_FLAGS on the command line replaces pico-sdk's seeded arch flags
# instead of appending to them.
set(PL_FW_VERSION_STRING "dev" CACHE STRING "Firmware version string reported over the config interface (GET_INFO)")
target_compile_definitions(pico_link PRIVATE PL_FW_VERSION_STRING="${PL_FW_VERSION_STRING}")

# After PL_FW_VERSION_STRING: the file refuses release versions.
if(PL_DIAG_AAC_BENCH)
    include(cmake/aac_bench.cmake)
endif()

target_link_libraries(pico_link
    pico_stdlib
    pico_rand
    # Bead pico-link-ryw.1: dsp.c's pl_dsp_rt_core1_init() calls the CMSIS
    # core intrinsics __get_FPSCR/__set_FPSCR (via RP2350.h) directly --
    # nothing else in this codebase has needed CMSIS's own headers before
    # (everything else goes through pico-sdk's hardware/regs/* wrappers),
    # so this target needs an explicit dependency on the interface library
    # that supplies RP2350.h's include path.
    cmsis_core
    hardware_spi
    hardware_dma
    hardware_gpio
    hardware_pwm
    hardware_clocks
    hardware_adc
    hardware_vreg
    hardware_watchdog
    ui_ffi
    # Bead pico-link-nli.2 (G1): needed ONLY for multicore_lockout_* (see
    # flash_lockout.c) and to reserve core1's stack (PICO_CORE1_STACK_SIZE
    # above). Linking this flips on
    # PICO_FLASH_SAFE_EXECUTE_PICO_SUPPORT_MULTICORE_LOCKOUT for pico-sdk's
    # flash_safe_execute() tree-wide, which is exactly why flash_lockout.c
    # overrides get_flash_safety_helper() rather than relying on the SDK
    # default -- see that file's module doc. multicore_launch_core1() is
    # NOT called anywhere yet; that is G3 (pico-link-nli.4).
    pico_multicore
    # M2: the ready-made HCI transport this C-first pivot exists to use
    # (see bt.c's module doc). pico_btstack_cyw43 pulls in
    # pico_btstack_hci_transport_cyw43 and pico_btstack_base transitively.
    pico_btstack_classic
    # Empty on a board without CYW43 -- see "Board capabilities" above.
    ${PL_LIB_BTSTACK_CYW43}
    # Bead pico-link-cz0.6 (M5 persistence): pico_flash_bank_instance() --
    # links pico_flash transitively. btstack_tlv_flash_bank.c and
    # btstack_link_key_db_tlv.c are already compiled into
    # pico_btstack_base/pico_btstack_classic (verified by reading
    # src/rp2_common/pico_btstack/CMakeLists.txt); this target supplies only
    # the RP2350-specific hal_flash_bank_t implementation persist.c calls.
    pico_btstack_flash_bank
    # M4 S1 (bead pico-link-cz0.5.2): BTstack's own bluedroid-derived SBC
    # encoder, ships in the pico-sdk (rp2_common/pico_btstack/CMakeLists.txt)
    # -- no new fetch, no new submodule (design sec 11.6).
    pico_btstack_sbc_encoder
    # Bead pico-link-cz0.5.4 (LDAC L0): the vendored Sony/libldac encoder
    # (firmware/vendor/libldac). Originally linked for the offline
    # on-target benchmark only (PL_DIAG_LDAC_BENCH in main.c); bead
    # pico-link-cz0.5.6 (LDAC L3) adds the real A2DP codec row
    # (src/codec_ldac.c) on top of the same library.
    pl_ldac_enc
    # Bead pico-link-2tc2.3: AOSP aptX / aptX HD encoders (codec_aptx{,_hd}.c).
    pl_aptx_enc
    pl_aptxhd_enc
    # Empty on a board without CYW43 -- see "Board capabilities" above.
    ${PL_LIB_CYW43_ARCH}
    # M3: link the MARKED tinyusb_device target (not just the
    # tinyusb_device_unmarked that pico_enable_stdio_usb pulls in on its
    # own) -- this is what sets the LIB_TINYUSB_DEVICE=1 compile definition
    # that tells pico_stdio_usb "the app owns tud_init()/descriptors now",
    # compiling OUT its own default tusb_config.h and descriptor callbacks
    # (see firmware/src/tusb_config.h's module doc) while KEEPING its
    # stdio_usb.c I/O glue linked in for the CDC console. The reset vendor-
    # interface driver is now src/usb_reset.c, this project's own (bead
    # pico-link-l60) -- pico-sdk's reset_interface.c is compiled to nothing
    # via PICO_STDIO_USB_ENABLE_RESET_VIA_VENDOR_INTERFACE=0 above.
    tinyusb_device
)

# Bead pico-link-nli.9 (P2): pico_link must not link pl_ldac_enc's archive
# before the objcopy rename above has run on it -- target_link_libraries
# above only orders against pl_ldac_enc's own build, not this extra step.
add_dependencies(pico_link pl_ldac_enc_sram pl_aptx_enc_sram pl_aptxhd_enc_sram)

pico_add_extra_outputs(pico_link)

# Bead pico-link-nli.9 (P2): fail the BUILD (not just warn) if any libldac
# object file (ldacBT.c.o / ldaclib.c.o) still has code or data placed in
# flash (0x10xxxxxx) in the final link, i.e. the POST_BUILD rename above
# didn't take for some symbol. Checks the linked .elf directly with nm --
# no dependency on a .map file existing. See that rename's own comment for
# why this can silently fail to catch everything (-ffunction-sections) and
# why a hard build failure, not a warning, is the right response.
add_custom_command(TARGET pico_link POST_BUILD
    COMMAND ${CMAKE_COMMAND}
        -DELF_FILE=$<TARGET_FILE:pico_link>
        -DNM=${CMAKE_NM}
        -DOBJCOPY=${CMAKE_OBJCOPY}
        -DLDAC_ARCHIVE=$<TARGET_FILE:pl_ldac_enc>
        -P ${CMAKE_CURRENT_SOURCE_DIR}/cmake/check_ldac_not_in_flash.cmake
    COMMENT "pico-link-nli.9: verifying libldac is not resident in flash"
    VERBATIM
)

# Bead pico-link-fl24.3: the main stack must not overlap .bss, and libldac's
# malloc must fit between __end__ and __StackBottom (the _sbrk cap).
add_custom_command(TARGET pico_link POST_BUILD
    COMMAND ${CMAKE_COMMAND}
        -DELF_FILE=$<TARGET_FILE:pico_link>
        -DNM=${CMAKE_NM}
        -P ${CMAKE_CURRENT_SOURCE_DIR}/cmake/check_stack_bss_overlap.cmake
    COMMENT "pico-link-fl24.3: verifying main stack vs .bss and libldac malloc room"
    VERBATIM
)

# Bead pico-link-g40i.4: the BOOTSEL read runs with XIP unusable.
if(PL_BOOTSEL_SAMPLER)
add_custom_command(TARGET pico_link POST_BUILD
    COMMAND ${CMAKE_COMMAND}
        -DELF_FILE=$<TARGET_FILE:pico_link>
        -DNM=${CMAKE_NM}
        -DOBJDUMP=${CMAKE_OBJDUMP}
        -P ${CMAKE_CURRENT_SOURCE_DIR}/cmake/check_bootsel_not_in_flash.cmake
    COMMENT "pico-link-g40i.4: verifying the BOOTSEL read is not resident in flash"
    VERBATIM
)
endif()

# Bead pico-link-24wp.9, design sec 4 task 3: the PSRAM QMI direct-mode code
# must run from SRAM (direct mode turns XIP off). Name-prefix check, same
# approach as the DSP check below.
# pico2_w never initialises PSRAM, so the linker drops those functions.
if(NOT PICO_BOARD STREQUAL "pico2_w")
add_custom_command(TARGET pico_link POST_BUILD
    COMMAND ${CMAKE_COMMAND}
        -DELF_FILE=$<TARGET_FILE:pico_link>
        -DNM=${CMAKE_NM}
        -P ${CMAKE_CURRENT_SOURCE_DIR}/cmake/check_psram_not_in_flash.cmake
    COMMENT "pico-link-24wp.9: verifying PSRAM direct-mode code is not resident in flash"
    VERBATIM
)
endif()

if(PL_CORE1_COMPOSE)
add_custom_command(TARGET pico_link POST_BUILD
    COMMAND ${CMAKE_COMMAND}
        -DELF_FILE=$<TARGET_FILE:pico_link>
        -DNM=${CMAKE_NM}
        -P ${CMAKE_CURRENT_SOURCE_DIR}/cmake/check_c1c_not_in_flash.cmake
    # The transitive check: every function core 1 can reach from its entry points
    # (call graph from the ELF disassembly), not a list of names.
    COMMAND python3 ${PICO_LINK_WORKSPACE_ROOT}/tools/compose-bench/device/c1c_callgraph.py
        $<TARGET_FILE:pico_link> ${CMAKE_OBJDUMP} --quiet
    COMMENT "pico-link-naq0: verifying the core-1 compose kernel (and everything it calls) is not resident in flash"
    VERBATIM
)
endif()

# Bead pico-link-ryw.1, design sec 1.2: sibling check for the DSP realtime
# kernel -- see cmake/check_dsp_not_in_flash.cmake's own header comment
# for why this needs no archive cross-reference the way the libldac check
# does.
#
# Skipped when Bluetooth is skipped (PL_DIAG_SKIP_BT): core1 is never launched then, so the linker drops every
# pl_dsp_rt_* function and the check would fail on "zero symbols found"
# with nothing left to check.
if(NOT PL_BT_SKIPPED)
add_custom_command(TARGET pico_link POST_BUILD
    COMMAND ${CMAKE_COMMAND}
        -DELF_FILE=$<TARGET_FILE:pico_link>
        -DNM=${CMAKE_NM}
        -P ${CMAKE_CURRENT_SOURCE_DIR}/cmake/check_dsp_not_in_flash.cmake
    COMMENT "pico-link-ryw.1: verifying the DSP realtime kernel is not resident in flash"
    VERBATIM
)
endif()
