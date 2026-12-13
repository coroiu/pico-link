# cyw43439-btpatch (vendored)

Source: https://github.com/coroiu/cyw43439-btpatch at commit b0709c5 (src/, LICENSE, FIX.md, SCO-OVER-HCI.md copied verbatim).
License: Apache-2.0 (see LICENSE). Fixes the CYW43439 BT firmware SCO/eSCO crash (pico-sdk #1461) and
adds SCO voice over HCI (five patchram hooks: mic + playback). Tied to the pico-sdk 2.1.1 BT firmware
(signature-checked, a no-op returning an error otherwise).
Linked for CYW43 boards only; applied from bt_transport_cyw43.c at HCI_STATE_WORKING via
cyw43439_bt_sco_apply_all_cyw43(). Host requirements: CVSD only (voice setting 0x60, 60-byte packets).
