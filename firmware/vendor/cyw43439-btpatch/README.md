# cyw43439-btpatch (vendored)

Source: https://github.com/coroiu/cyw43439-btpatch at commit d81e69fd326234bf40478986e3fac1b2bdaa301f (src/, LICENSE, FIX.md copied verbatim).
License: Apache-2.0 (see LICENSE). Fixes the CYW43439 BT firmware SCO/eSCO crash (pico-sdk #1461);
tied to the pico-sdk 2.1.1 BT firmware (signature-checked, a no-op returning an error otherwise).
Linked for CYW43 boards only; applied from bt.c at HCI_STATE_WORKING via pl_bt_transport_on_hci_working().
