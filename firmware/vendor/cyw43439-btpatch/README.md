# cyw43439-btpatch (vendored)

Source: https://github.com/coroiu/cyw43439-btpatch at tag v0.3.0 (9b14342); src/, LICENSE, FIX.md, SCO-OVER-HCI.md copied verbatim.
License: Apache-2.0 (see LICENSE). Fixes the CYW43439 BT firmware SCO/eSCO crash (pico-sdk #1461) and
adds SCO voice over HCI (patchram hooks: mic + playback), CVSD and transparent mSBC, plus a liveness/stats API
(cyw43439_bt_sco_hci_read_stats_cyw43). Tied to the pico-sdk 2.1.1 BT firmware
(signature-checked, a no-op returning an error otherwise).
Linked for CYW43 boards only; compiled directly into pico_link (not via the upstream INTERFACE target, same effect);
applied from bt_transport_cyw43.c at HCI_STATE_WORKING via cyw43439_bt_sco_apply_all_cyw43(), polled ~1 Hz during SCO
and re-applied after a controller reset. Voice setting 0x60 CVSD / 0x63 mSBC.
