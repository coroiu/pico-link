# cyw43439-btpatch (vendored)

Source: https://github.com/coroiu/cyw43439-btpatch at tag v0.3.1 (79e361f); root CMakeLists.txt, src/, LICENSE,
FIX.md, SCO-OVER-HCI.md copied verbatim.
License: Apache-2.0 (see LICENSE). Fixes the CYW43439 BT firmware SCO/eSCO crash (pico-sdk #1461) and
adds SCO voice over HCI (patchram hooks: mic + playback), CVSD and transparent mSBC, plus liveness/stats/probe/poll API.
Tied to the pico-sdk 2.1.1 BT firmware (signature-checked, a no-op returning an error otherwise).
Consumed via add_subdirectory + the INTERFACE target cyw43439_bt_sco (see firmware/CMakeLists.txt).
Applied from bt_transport_cyw43.c at HCI_STATE_WORKING (cyw43439_bt_sco_apply_all_cyw43), recovered via
cyw43439_bt_sco_poll_cyw43 ~1 Hz during SCO. Voice setting 0x60 CVSD / 0x63 mSBC.
