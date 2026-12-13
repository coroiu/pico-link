# cyw43439-btpatch (vendored)

Source: https://github.com/coroiu/cyw43439-btpatch at tag v0.3.4 (fbc5e56); root CMakeLists.txt, src/, LICENSE,
FIX.md, SCO-OVER-HCI.md copied verbatim.
License: Apache-2.0 (see LICENSE). Fixes the CYW43439 BT firmware SCO/eSCO crash (pico-sdk #1461) and
adds SCO voice over HCI (patchram hooks: mic + playback), CVSD and transparent mSBC, plus liveness/stats/probe/poll API,
debug_force_reset and a log callback (v0.3.2), core_ready/NOT_READY/valid flags/log level (v0.3.3); v0.3.4 is docs-only (pre-power window, NOT_READY scope).
Tied to the pico-sdk 2.1.1 BT firmware (signature-checked, a no-op returning an error otherwise).
Consumed via add_subdirectory + the INTERFACE target cyw43439_bt_sco (see firmware/CMakeLists.txt);
CYW43439_BT_SCO_FIX_CYW43 must stay OFF. Applied from bt_transport_cyw43.c at HCI_STATE_WORKING
(cyw43439_bt_sco_apply_all_cyw43), recovered via cyw43439_bt_sco_poll_cyw43. Voice setting 0x60 CVSD / 0x63 mSBC.
