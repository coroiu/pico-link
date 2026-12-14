# Now-playing gets its own zero-endpoint USB interface (iface 7), not new iface-6 requests

Date: 2026-12-06 · Status: Proposed (Andreas to confirm) · Bead: pico-link-24wp.1
Design: [now-playing protocol](../design/2026-12-06-now-playing-protocol.md).
Amends the wording "over the iface-6 channel" in
[ADR 2026-12-06 optional host helper](2026-12-06-optional-host-helper-for-now-playing.md):
same conventions as iface 6, separate interface.

## Context
The host helper is a background program meant to run all day; the web companion
is an occasional tool. The web page claims iface 6
(web/src/transport/webusb.ts:101). Interface claims are exclusive on Windows
(WinUSB) and Linux (usbfs); macOS is probably lenient for control requests but
unverified. Every iface-6 SETUP also refreshes the EQ preview lease
(usb_config_itf.c:362-366), and HOST_OP/IMPORT share one mailbox that stalls
while busy.

## Decision
Add `ITF_NUM_NOWPLAYING` = 7: zero endpoints, CLASS requests, recipient
INTERFACE, own C class driver, own MS OS 2.0 function subset, own lease. It
reuses iface 6's conventions (core-owned formats, published snapshots, IRQ copies
bytes only) but shares none of its state. Bump bcdDevice. Art moves over control
transfers (~60 KB/s, EP0-limited at decision time; measured ~410 KB/s sustained since v0.8.7, bead 24wp.28, see the as-built note in design/2026-12-06-now-playing-protocol.md).

## Rationale
- Helper and web page coexist on every OS; neither can lock out the other.
- The helper's 1 Hz heartbeat cannot hold a closed page's EQ preview open, and
  cannot make web ops randomly busy.
- Zero endpoints: no endpoint budget, no claim needed for the helper's own
  control traffic, and a bulk endpoint can be added to iface 7 later without
  touching iface 6.

## Alternatives
- New bRequests on iface 6 (zero descriptor change): claim conflict with the web
  page on Windows/Linux, shared lease and mailbox. Rejected as the quick path
  whose cost lands on users ("quit the helper to edit an EQ").
- Bulk OUT endpoint for art now: ~10x faster art, but an endpoint pair and more
  descriptor churn to shorten a 2-3 s load already hidden behind a placeholder.
  Deferred; reversal path on iface 7.

## Consequences
- One descriptor change; Windows needs the bcdDevice bump to re-read MS OS 2.0
  descriptors and bind WinUSB to iface 7.
- Reversing later (folding into iface 6) means breaking every deployed helper,
  which is why this is an ADR.
- EP0 stays shared: transfers on iface 6 and 7 serialise; 2 KB art chunks cap
  the web page's added latency at ~35 ms.
- Unverified until measured on hardware: EP0 throughput (~60 KB/s derived; since measured ~410 KB/s, v0.8.7) and
  helper + web page coexistence on macOS and Windows.
