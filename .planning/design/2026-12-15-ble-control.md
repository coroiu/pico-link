# BLE control from a phone (Web Bluetooth)

Ada, 2026-12-15, bead `pico-link-l838.1` (epic `pico-link-l838`). Desk design: nothing
was built or flashed. Items marked VERIFY need hardware or a real phone.

Already decided by Andreas, not reopened here: control and status only over BLE; art,
firmware update, ESP32 update and backup/restore stay on USB. Order: stock Pico 2 W
(headless) first, then Pimoroni (both CYW43), custom board later via an ESP32 BTDM
controller (`.6`).

## TL;DR

- **Tunnel, don't remodel.** One GATT service carries the existing iface-6 request
  model (bRequest, direction, wValue, length, payload) in a small fragment frame. The
  web gets a `BleTransport` behind its existing `Transport` interface
  (`web/src/transport/types.ts`); core's wire formats are reused byte for byte.
- **Extract a transport-neutral request router from `usb_config_itf.c` first.** The
  BLE GATT handler and the USB class driver become thin shells over it. Copying the
  864-line dispatch into a BLE file is the quick fix to refuse (section 3).
- **Firmware decides what is USB-only.** The router has a per-transport allow list.
  Over BLE, GET_INFO reports an `op_mask` without the backup bits and no ESP-updater
  feature, so most web gating already follows from the existing op_mask checks.
- **Security:** LE Secure Connections, bonding, Just Works, plus an authorisation
  window. New bonds are accepted only while a 60 s "Allow a phone" window is open.
  The window opens from the button (new action, default Double on boards without
  voice), from the USB web page, from an already bonded phone, or from the screen on
  display boards. At most 4 phones. Revoke from USB or from a bonded phone.
- **Advertise only when someone could use it:** no bonded phone and no open window
  means no advertising, zero airtime. Fast (100 ms) inside the window, slow (1.28 s)
  otherwise. Advertising stops while a GAP inquiry runs and while a phone is connected.
- **Poll, don't push (v1).** Responses arrive as notifications. Telemetry stays
  host-polled, at 5 Hz over BLE instead of 30 Hz. Push subscriptions are a v2 only if
  the soak says polling airtime matters.
- **Go/no-go is the soak (`.2`).** Section 9 lists what it measures and the numbers
  that decide it, plus a fallback ladder short of a no-go.
- Build knob `PL_BLE_CONTROL`, default OFF until `.2` passes and `.7` proves it. `PL_BLE_DEV_OPEN` (debug builds only) is a temporary bring-up switch that bypasses bonding until `.4`.

## 1. Facts this design rests on (checked)

| Fact | Evidence |
|---|---|
| No LE in the firmware today | `firmware/src/btstack_config.h`: `ENABLE_CLASSIC` only; no `ENABLE_BLE`, no SM/ATT; `pico_btstack_classic` linked (CMakeLists.txt ~1244) |
| One HCI connection on CYW43 builds | `btstack_config.h`: `MAX_NR_HCI_CONNECTIONS 1` unless `PICO_LINK_HW` or `PL_CYW43_VOICE` (then 2). An LE link needs a second slot |
| SDK BTstack is v1.6.2 with LE support | `~/.pico-sdk/sdk/2.1.1/lib/btstack` `git describe` = v1.6.2-1; `pico_btstack_ble` library and `pico_btstack_make_gatt_header` (compile_gatt.py) exist in `src/rp2_common/pico_btstack/CMakeLists.txt` |
| Request model is request/response over EP0 | `usb_config_itf.h:43-129`, `usb_config_itf.c:564-844`: CLASS requests 0x01-0x0A, IN replies copied from published buffers, OUT into one 1 KB mailbox with a pending flag |
| The SETUP path never calls Rust | `usb_config_itf.c:534-537` (IRQ context). Snapshots are published by the thread-context superloop (`pl_config_itf_poll_*`) under `save_and_disable_interrupts` |
| BTstack callbacks also run in interrupt context | `persist.h` module doc: BTstack runs on the cyw43 `async_context` background IRQ, not thread context |
| Bonds would share the persist TLV bank | `persist.c:797-803`: one `btstack_tlv_flash_bank` (2 x 4 KB) shared by BTstack's link keys and our records. `le_device_db_tlv` would add its own tags there |
| BTstack writes bonds to flash synchronously | `lib/btstack/src/ble/le_device_db_tlv.c:126-132,265,324`; called from `sm.c:1544-1552` at key distribution. This bypasses `persist.c`'s "never write while streaming" gate, the same way link keys already do (g40i.13 accepted that for pairing) |
| Web transport seam already exists | `web/src/transport/types.ts`: `Transport { open, controlIn(bRequest, wValue, length), controlOut(bRequest, wValue, bytes), close, onDisconnect }` |
| A GAP inquiry blocks the media path and stalls EP0 | bead `pico-link-t2js` (Tex 2026-12-14): `acl_can_send=0` for the whole 10.24 s inquiry, recovers within about 2 s; every iface-6 control transfer STALLs during the inquiry. g40i.13 added `PL_A2DP_HOLD_SCAN` (`bt.c:2008-2056`, `a2dp.h:327-336`) |
| Button actions and defaults | `core/src/app/hw_button.rs:70-72`: Single = PlayPause, Double = VoiceToggle, Hold = PairNew. `board.h:213-218`: CYW43 boards have no voice unless `PL_CYW43_VOICE`, so Double does nothing on a stock Pico 2 W |
| SRAM headroom on a Pico 2 W build | `firmware/build-pico2w-test/pico_link.elf` (14 Dec): `__bss_end__` 0x20068660, heap limit 0x20080000, so about 94 KB free. Custom board SRAM is effectively full (CLAUDE.md) |

## 2. GATT service and framing

### 2.1 Service shape

One primary service, **Pico Link Control**, UUID `642d021e-28db-47d5-a828-64fbf702ca54`.

| Characteristic | UUID | Properties | Security | Purpose |
|---|---|---|---|---|
| `hello` | `c96f5fc6-02be-495b-8488-78a8fd4b0a98` | Read | none | 8 bytes: `ble_proto` (1), `max_frag` (u16, current ATT MTU - 3, capped at 244), `state` bits (bit0 this link is bonded and encrypted, bit1 allow window open, bit2 phone slots full), bytes 4-5 current connection interval (1.25 ms units, 0 unknown), byte 6 peripheral latency, byte 7 reserved (the interval and latency let the web pace polling on a slow link; l838.3) |
| `rpc_in` | `a184202b-e2a7-463f-8844-a44d34d0f42d` | Write (with response) | encrypted, bonded | Request fragments |
| `rpc_out` | `7ea002db-417b-4634-bba4-65483d55245f` | Notify | encrypted, bonded (CCCD write) | Response fragments |

Plus the mandatory GAP service (name "Pico Link") and a **GATT service with Service
Changed and Database Hash**.

Decisions:
- **`hello` is the only unauthenticated attribute.** It leaks one protocol byte and
  whether pairing is possible right now. That buys a usable web flow: read `hello`,
  and if the phone is not bonded and the window is closed, show "press the button
  twice on the dongle" instead of starting an OS pairing that the dongle will refuse
  with no explanation.
- **Service Changed and Database Hash from day one.** Android caches the GATT table
  of bonded devices. Without these, the first firmware update that moves a handle
  breaks every bonded phone until the user unpairs it in Android settings. Cheap now,
  painful to retrofit.
- **No per-feature characteristics** (no "volume" or "codec" characteristics). Every
  format is owned by core and already decoded by the web. A native GATT schema would
  be a second definition of each format in the C GATT DB that drifts from core. That
  is the load-bearing reason for tunnelling.
- Write with response, not write without response: it gives ordering and flow control
  for free, and the request rate is low.

### 2.2 Frame format (ble_proto 1, little-endian)

**Request** (written to `rpc_in`, one fragment per write, at most `max_frag` bytes):

| Bytes | First fragment | Later fragments |
|---|---|---|
| 0 | `flags`: bit0 FIRST, bit1 LAST | same |
| 1 | `tag` (host-chosen, echoed back) | same |
| 2 | `bRequest` (the iface-6 value, 0x01-0x0A) | payload... |
| 3 | `dir` (0 OUT, 1 IN) | |
| 4-5 | `wValue` | |
| 6-7 | `length`: OUT = total payload bytes; IN = max reply bytes (the USB `wLength`) | |
| 8.. | OUT payload | |

**Response** (notified on `rpc_out`, at most `max_frag` bytes each):

| Bytes | First fragment | Later fragments |
|---|---|---|
| 0 | `flags` FIRST/LAST | same |
| 1 | `tag` | same |
| 2 | `status`: 0 OK, 1 STALL (what USB would stall on), 2 BUSY (mailbox pending, retry), 3 USB_ONLY, 4 BAD_FRAME, 5 REFUSED (guarded op declined, try again later; not an error) | payload... |
| 3-4 | `total_len` of the reply payload (0 for OUT) | |
| 5.. | reply payload | |

Rules:
- **One request in flight per connection**, the EP0 rule. A FIRST fragment while one
  is in progress aborts the old one (the host gave up on it). The web transport already
  serialises calls.
- **Fragment size:** `max_frag` = min(ATT_MTU - 3, 244). 244 is one LE Data Length
  Extension PDU (251 LL bytes - 4 L2CAP - 3 ATT), so one fragment is one radio packet
  when DLE is on. Firmware asks for ATT MTU 247. Web Bluetooth does not expose the
  MTU, which is why `hello` reports it; the web re-reads `hello` after encryption.
  Any MTU >= 23 works, just slower (1 KB is 52 writes at MTU 23).
- **Never rely on ATT long writes (prepared writes).** Chrome would silently use them
  for writes larger than MTU - 3, so the web must never write more than `max_frag`.
- **Responses snapshot at request time**, exactly as the SETUP handler does: the IN
  bytes are copied from the published buffer when the last request fragment arrives,
  then notified out over however many connection events that takes.
- **OUT requests are acknowledged** with a status-only response, the equivalent of the
  USB status stage or stall.
- Largest payloads: HOST_OP and IMPORT_PRESET 1024 B in (5 fragments at 244), GET_LIBRARY
  1035 B out (5 notifications). Telemetry page 0 is 169 B, which fits one fragment.

### 2.3 Where the work runs

- The ATT write callback runs in the BTstack `async_context` (interrupt context). Like
  the USB SETUP handler it **never calls Rust**: it reassembles into a 1 KB BLE receive
  buffer, then calls the router (section 3), which either copies a published snapshot
  into a 1.5 KB BLE transmit buffer or claims the shared mailbox for the superloop.
- Notifications go out through `att_server_request_can_send_now_event`, one fragment
  per `ATT_EVENT_CAN_SEND_NOW`.
- HOST_OP and IMPORT_PRESET keep their existing completion model: the host polls
  GET_OP_STATUS / GET_STATUS until its `seq` comes back. No new semantics.

### 2.4 Telemetry: poll in v1

The USB page polls GET_TELEMETRY at about 30 Hz and generation is gated on poll recency
(`usb_config_itf.c:270-340`). Over BLE the web polls at **5 Hz** (library and radio
stay rev-driven, as today). Cost: one request and one 169 B notification every 200 ms,
which is a small fraction of a 30-50 ms connection interval schedule.

Push (a subscribe request plus firmware-driven notifications) saves about half the
packets but adds subscription state and rate control to C, and gives up the
"self-heals, not a delta log" model that every reply uses today. Not worth it unless
arm E of the soak shows the poll traffic itself hurts LDAC. The meter at 5 Hz is a UX
question for Uma/Fern (hide it, or interpolate in the page).

## 3. Firmware structure: extract the router (the anti-quick-fix call)

**Quick path:** a new `ble_config.c` with its own copy of the request switch from
`configd_control_xfer_cb`. Future cost: every new request or op_mask change has to be
made twice; the two copies drift (stall vs. short-reply rules, lease stamping, the
mailbox gate), and the drift shows up only as one transport misbehaving in the field.
Ten bRequests and five published buffers make this a lot of surface to keep in sync.

**Sustainable path (recommended):** split `usb_config_itf.c` into:
- `cfg_router.c/.h` (transport-neutral): owns the mailbox, the published buffers, the
  poll-recency stamps, the preview lease and all the `pl_config_itf_poll_*` superloop
  functions. Entry point, roughly:
  `pl_cfg_route(transport, bRequest, dir, wValue, length, out_payload, reply_buf, reply_cap) -> {status, reply_len}`
  plus `pl_cfg_out_complete(transport, ...)` for the mailbox hand-off.
- `usb_config_itf.c`: the TinyUSB class driver only, mapping `status` to stall or
  `tud_control_xfer`.
- `ble_control.c` (behind `PL_BLE_CONTROL`): GATT DB, frame reassembly, notifications,
  window and advertising policy.

Present cost: a no-behaviour-change refactor of a working, release-critical file. It is
contained by the existing fixtures (`fixtures/telemetry/info-v*.bin`, web fixture tests)
and a short USB regression on hardware. It does **not** depend on the soak, so it can
start now.

Router rules that change because there are now two callers:
- **The mailbox claim becomes atomic.** USB SETUP (user IRQ 0xC0) and BTstack
  (async_context IRQ) can preempt each other, so `if (!pending) pending = true` must
  run under `save_and_disable_interrupts`. A losing claim is STALL on USB and BUSY on
  BLE.
- **Every BLE request stamps the host lease**, the same as a SETUP. An LE disconnect
  sets the same "drop leases now" flag as `configd_reset`, but only if USB has not
  stamped within the lease period, so unplugging the phone does not end a USB page's
  preview.
- **Per-transport allow list** (section 4) lives in the router, not in the shells.
- **GET_INFO is per transport.** It moves to **info_ver 7** (v6 is the USB class state, 53wk.3) with an append: `u8 transport`
  (0 USB, 1 BLE), `u8 ble_proto` (0 means not built), `u8 phone_max`. The op_mask is
  filtered per transport, and `features` gains `PL_CFG_FEATURE_BLE` (bit 4, BLE control
  built and enabled on this board). As built (l838.3): only a `PL_BLE_CONTROL` build speaks
  v7 (65 bytes); a build without the option replies v6, unchanged. Only 4 bits remain in
  the u32 host-op mask (28-31).

## 4. USB-only commands and how the web gates them

| Request / op | Over BLE | Why |
|---|---|---|
| 0x02-0x05, 0x07, 0x08 (status, telemetry, info, library, op status, radio) | allowed | read-only |
| 0x01 IMPORT_PRESET, HOST_OP 1-6 (effects) | allowed | small, control |
| HOST_OP 7-13 (scan, connect, disconnect, forget, quality, cancel) | allowed | this is how a screenless user pairs headphones from the phone |
| HOST_OP 21-26 (brightness, voice, codec, button map, cushion, ABR floor) | allowed | control |
| HOST_OP 28-29 (allow/forget a phone, section 5; l838.4) | allowed | a bonded phone may add or revoke phones. Renumbered 2026-12-15: 27 is SET_USB_CLASS (53wk) |
| HOST_OP 27 SET_USB_CLASS | allowed, **rate-limited** | Andreas 2026-12-15: switching a dongle plugged into a console is a primary BLE use case (supersedes the l838.3 USB_ONLY decision). The firmware refuses it over BLE with status 5 REFUSED (no reboot) only within 60 s of boot (`pl_uc_ble_switch_refusal`, usb_class_logic.h), so a bonded phone cannot reboot-loop the dongle. Bead l838.16 (Andreas 2026-12-16) removed the earlier refusals while an A2DP stream is active (the user expects the sound to cut) and while a trial is pending (a trial boot with no USB host never resolves, which dead-ended the phone). The commit is board-side: the USB host's audio-class request commits the trial within 15 s, otherwise the board reboots and reverts after two tries; the BLE session need not survive the reboot (Web Bluetooth does not auto-reconnect: the page tells the user to press Connect). The page shows 'try again later' on REFUSED |
| 0x09 GET_BACKUP, HOST_OP 14-20 (backup/restore) | **USB_ONLY** | agreed: backup stays on USB. It also carries pairing state and should not be exportable over the air |
| 0x0A ENTER_ESP_UPDATER | **USB_ONLY** | reboots into a flashing personality; must never be reachable over the air |
| Art (usb_np_itf), firmware update (PICOBOOT) | not in the tunnel at all | different interfaces |

Gating in the web (`.5`):
- `Transport` gets `readonly kind: "usb" | "ble"`.
- Op-level features already gate on GET_INFO's `op_mask`. Over BLE the mask lacks bits
  14-20 and `features` lacks ESP_UPDATER, so Backup and the ESP update hide without new
  logic.
- Things outside the op_mask (firmware update, art, the companion helper) gate on
  `kind === "ble"` and show one message: "Connect with a USB cable to do this".
- The firmware is the authority. A USB_ONLY status reaching the web is a web bug, and
  should be logged as one, not shown to the user as a device error.

## 5. Security

### 5.1 Pairing and authorisation

- **LE Secure Connections only, bonding required** (`sm_set_secure_connections_only_mode`,
  `SM_AUTHREQ_SECURE_CONNECTION | SM_AUTHREQ_BONDING`). Legacy pairing is refused.
- **IO capability NoInputNoOutput, so Just Works.** The Pico 2 W cannot show or type a
  passkey. Just Works with Secure Connections protects against passive eavesdropping
  but not against an active man in the middle during the pairing itself. The window
  below is what limits that exposure: an attacker has to be present, in range, and
  pairing during the same 60 s in which the owner has physically pressed the button.
- **Authorisation window:** new bonds are accepted only while the window is open. Out
  of the window, firmware declines the pairing request
  (`SM_EVENT_JUST_WORKS_REQUEST` -> `sm_bonding_decline`). Bonded phones re-encrypt at
  any time. The window lasts 60 s, accepts one new phone and closes after the first
  successful bond.
- **Every attribute except `hello` needs an encrypted link from a bonded device**
  (ATT security flags plus an explicit "is this handle bonded" check in the write
  callback, so a misdeclared permission bit cannot open the service).
- **Display boards (Pimoroni, custom), later:** switch to DisplayYesNo and show the
  numeric-comparison code on the screen. That gives real MITM protection. It is not
  in v1, so that one pairing path gets proven first. Follow-up bead under `.4`.

### 5.2 Opening the window

| Board | How |
|---|---|
| Pico 2 W (headless) | New button action **8 "Allow a phone"**. Default on boards without voice: **Double = Allow a phone** (today Double = Voice, which does nothing there). A persisted `PL:S:11` map wins over the default. LED cue: a distinct slow pattern while the window is open (Uma) |
| Any board, from USB web | HOST_OP 28 `PHONE_ALLOW` |
| Any board, from a bonded phone | the same op over BLE |
| Pimoroni / custom | Settings > Phones > "Allow a phone" on the screen (Uma) |

`PHONE_ALLOW` fails with `STORE_FULL` when 4 phones are bonded (the button gives the
Reject cue). No silent eviction: dropping a phone that has bonded is a user decision.

### 5.3 Listing and revoking

- HOST_OP 29 `PHONE_FORGET`, body `slot` (`u8`, 0xFF = all). It disconnects that phone
  if connected and deletes its bond (`le_device_db_remove` / `gap_delete_bonding`).
- The phone list is an **append to the GET_LIBRARY tail** (lib_proto 3), so it rides
  the existing rev-driven fetch: `u8 window_state, u8 count`, then per phone
  `{u8 slot, u8 flags (bit0 connected, bit1 "this is you" on the asking link), u8 id_tail[2]}`.
  The board has no clock, so there are no "added on" dates; the web may let the user
  name slots locally.
- C keeps the bond list (BTstack owns it) and pushes changes into core; core owns the
  wire encoding, as with every other format (the design invariant of
  `2026-09-27-iface6-eq-management-protocol.md` sec 1).
- **Bonds are not in the backup image.** LE keys are bound to this controller and
  restoring them onto another board would be wrong. Restore leaves phones alone.
- USB is always the recovery path: whoever holds the dongle can revoke every phone.

### 5.4 Nobody bonded

No advertising, no connectable LE state, zero airtime. The only cost is code size. The
first press of "Allow a phone" is the only way in.

## 6. Advertising policy

Advertise (connectable undirected, ADV_IND) only when **all** of these are true:
1. `PL_BLE_CONTROL` is built and the board has an LE-capable controller.
2. At least one phone is bonded **or** the window is open.
3. No LE connection is up (one phone at a time; a second phone waits).
4. No GAP inquiry is running or wanted (`s_inquiry_active || s_scan_gate.wanted`).
   That covers the button's "Pair new headphones", on-device scans and web scans. The
   media hold already takes audio down then; LE adds no work to an already starved
   controller.

| State | Interval | Why |
|---|---|---|
| Window open | 100 ms, for the 60 s | fast discovery in the Android chooser |
| Bonded, idle | 1.28 s | about 0.1% airtime; a bonded phone connects in 1-3 s |

- Payload: flags, the 128-bit service UUID (so the Web Bluetooth `filters: [{services}]`
  chooser finds it), and "Pico Link" in the scan response.
- **No gating on a USB host being present.** The target case (a TV or a car) is a USB
  host too.
- Power is not a constraint: the dongle is bus powered and the radio is already on for
  BR/EDR. Airtime is the constraint, and that is what the soak measures.
- The address is the controller's public address, the same one the headphones see.
  Phones use resolvable private addresses; SM resolves them through the bond's IRK.

### 6.1 Connection parameters (revised after soak round 2, l838.2)

A 45 ms interval while connected starved LDAC 990 even with no traffic (resync drops
+7328 in 480 s). 375 ms interval, latency 4, timeout 6 s with 5 Hz writes passed. So
the peripheral requests, **immediately after connect**: **interval 240-300 units
(300-375 ms), peripheral latency 4, supervision timeout 600 (6 s)**, by the L2CAP
connection parameter update request. If the central refuses, or no slow interval
(>= 160 units) shows up within 3 s, it issues the LL connection update; it gives up
after 10 s ("the phone decides"; the Mac accepted in 1.4 s). The first seconds at the
phone's own interval are a known cost. If the phone refuses outright, the fallback is
BLE-only-while-idle (section 9 ladder). Consequences, as built:
- one response in flight; a new request cancels an unfinished response and an
  unfinished OUT reassembly (the host has given up on them);
- the web must pace polls from `hello` bytes 4-6 (about one round trip per interval);
- an OUT reassembly is abandoned after 4 s (below the router's 5 s mailbox claim
  timeout), so a late fragment never writes into a mailbox USB has taken over.
Unproven before l838.7: full 5 Hz notifications, an Android phone, slow advertising,
a 15+ min soak at the long interval.

## 7. Coexistence with A2DP/LDAC on CYW43 (the risks)

| # | Risk | Mechanism | Mitigation / what `.2` checks |
|---|---|---|---|
| R1 | LDAC 990 loses airtime | LE connection events take slots from the 2/3-DH5 media packets; the baseline already has 0.7% resync drops (`2rte`) | arms D/E vs A; interval and poll rate are the knobs |
| R2 | LE starves A2DP of ACL credits | if `HCI_LE_Read_Buffer_Size` returns 0, LE shares the BR/EDR ACL buffer pool, and a burst of notifications can hold `acl_can_send=0` for the media channel | record the LE buffer size at boot. If shared, cap BLE to 1 in-flight notification (BTstack's can-send-now does this per connection; verify the counts) |
| R3 | Controller wedge or crash | a controller firmware fault like the inquiry case (`t2js`, `pvsy`). The wedge detector reboots on frozen grants (`bt_wedge_logic.h`) | any wedge or reboot in any arm is a stop |
| R4 | Flash write while streaming | SM writes the bond to the TLV bank synchronously, outside `persist.c`'s streaming gate | user initiated and rare (accepted precedent: g40i.13 link keys). VERIFY that a bonded **reconnect** writes nothing; if it does, that is a blip on every phone reconnect and must be fixed |
| R5 | Inquiry kills the LE link | 10.24 s of starved scheduling vs. a 6 s supervision timeout | arm F |
| R6 | Topology | dongle is BR/EDR central to the headphones and LE peripheral to the phone at the same time | if unsupported, it shows as connection failures in D |
| R7 | TLV bank space | four LE bond entries are added to a 4 KB bank shared with presets, devices, settings and link keys | measure bank fill with 8 devices, 8 presets and 4 phones; it must not trigger compaction during streaming more often than today |
| R8 | EP0 stall analogue | USB control transfers stall for the whole inquiry (`t2js`). BLE replies will be similarly late | the web tolerates up to 15 s over BLE as it does over USB (g40i.2 fix) |

## 8. RAM / flash budget (estimates; `.3` measures with `arm-none-eabi-size`)

| Item | Flash | SRAM |
|---|---|---|
| BTstack LE: ATT server, ATT DB, SM, le_device_db_tlv, L2CAP LE | ~30-40 KB | ~3-4 KB (SM and ATT state, 2nd `hci_connection_t`) |
| Secure Connections ECDH (micro-ecc, unless the controller does P-256: VERIFY) | ~5-8 KB | ~1 KB transient |
| GATT DB (compile_gatt output) | <1 KB | 0 (const) |
| `ble_control.c` buffers: 1 KB rx reassembly + 1.5 KB tx + state | ~4 KB | ~2.6 KB |
| `MAX_NR_HCI_CONNECTIONS` 1 -> 2 on CYW43 builds | | ~0.3 KB |
| **Total** | **~40-55 KB** | **~7-9 KB** |

- Pico 2 W: about 94 KB free SRAM, 4 MB flash with a 1.4 MB image. Fits easily.
- Pimoroni: same SRAM picture (same 240x240 heap); 16 MB flash. Fits.
- **Custom board: SRAM is effectively full** (320x240 heap). `.6` has to find about
  9 KB, or move the BLE buffers to PSRAM (the transmit buffer is not timing critical).
  Flagged now so `.6` does not discover it late.
- `.3` must refuse static buffers with no `_Static_assert` tying them to the router's
  reply sizes (the `PL_CONFIG_LIBRARY_BUF_LEN` pattern).

## 9. What the soak spike (`.2`) must measure

Pico 2 W, `PL_CYW43_VOICE=OFF` (the default; say so in the report), a dummy GATT
service with no protocol work, an Android phone running a generic BLE app or a tiny
Web Bluetooth page. **Same RF environment, alternating arms**, 15 min per arm,
LDAC 990 fixed (Adaptive off, so drops are not hidden by ABR), then one SBC pass of arm E.

| Arm | Condition |
|---|---|
| A | BLE compiled out (baseline, otherwise the same build) |
| B | slow advertising, 1.28 s, no connection |
| C | fast advertising, 100 ms |
| D | LE connected, 30-50 ms interval, idle |
| E | LE connected, 5 Hz 200 B request + 170 B notify, plus a 1 KB burst every 5 s |
| F | arm D plus a full 10.24 s inquiry every 60 s (5 inquiries) |

Record per arm: resync drops (ratio and count), ring underruns or starves, longest
`acl_can_send=0` stretch, wedge or reboot count, HCI hardware-error events, LE
disconnect reasons. Once per board: `HCI_LE_Read_Buffer_Size`, LE features (DLE, 2M
PHY), the ATT MTU, DLE and interval Android actually negotiates, whether a bonded
reconnect writes flash (count TLV `store_tag` calls), and the free SRAM delta.
Andreas listens once, to arm E only (seconds, not a session).

**Go:** zero wedges and reboots in every arm; arm D/E resync drops at most 1.25x arm A
(about 0.9% against today's 0.7%); no audible artefact in arm E; in arm F the LE link
either survives or reconnects within 5 s after the inquiry ends.

**Not a straight no-go, a ladder** (take the first rung that passes, re-run only E):
1. Interval 75-100 ms and a 2 Hz telemetry poll.
2. Hold BLE polling while A2DP streams (the web shows the last snapshot, and control ops
   still go through).
3. Advertise and accept connections only while nothing streams. A degraded mode, but
   still useful for "pair my headphones from the phone".
4. No-go: close the epic and leave the knob OFF.

Any wedge or reboot attributable to LE, even once, skips the ladder: a no-go until the
cause is understood.

## 10. Web Bluetooth support

| Browser | Status |
|---|---|
| Chrome on Android | yes. The target |
| Chrome / Edge desktop (macOS, Windows, ChromeOS, Linux) | yes, but USB is the better path there |
| Safari on iOS / macOS | no. Bluefy (a third-party browser) implements Web Bluetooth; note it in the page, best effort, not tested in CI |
| Firefox | no |

- Needs HTTPS and a user gesture for `requestDevice` (the chooser), like WebUSB.
- Reconnecting without a gesture after a reload needs `navigator.bluetooth.getDevices()`
  (VERIFY its status on current Android Chrome). The fallback is one "Reconnect" button.
  Do not build on `watchAdvertisements`.
- Pairing is driven by Android: the first access to an encrypted characteristic
  triggers the OS pairing prompt. The web expects one retry after that first access
  fails (VERIFY the exact error in `.7`).
- The page cannot see the MTU. It reads `hello`.

## 11. Tasks (map onto the existing beads)

| # | Work | Bead | Owner | Depends on |
|---|---|---|---|---|
| T0 | Extract `cfg_router` out of `usb_config_itf.c`, no behaviour change, USB regression on hardware | **new child of l838** (recommended; it unblocks .3 and needs no soak) | Ruby | this design |
| T1 | Soak spike per section 9 | `.2` | Tex or Tess | (none) |
| T2 | `ble_control.c`: GATT DB, framing, router shell, advertising policy, connection parameters, `PL_BLE_CONTROL` knob, `btstack_config.h` LE block (ENABLE_BLE, LE peripheral, SC, DLE, 2 HCI connections, 4 LE DB entries), GET_INFO v6 | `.3` | Ruby | T0, T1 go |
| T3 | Window, SM policy, HOST_OP 28/29, button action 8 + default per board, LED cue, phone list in GET_LIBRARY (core + FFI + C) | `.4` | Ruby | this design (core side can start now); C side after T2 |
| T4 | `Transport.kind`, `BleTransport` (framing, `hello`, retries, 15 s tolerance), pacing per transport, USB-only messages, phones card, iOS note | `.5` | Ruby (web), Fern reviews the transport seam | this design; can build against a `FakeTransport` with kind "ble" before T2 lands |
| T5 | UX: LED window cue, Settings > Phones on display boards, web Phones card, the "press the button" prompt, the meter at 5 Hz | **new, Uma** | Uma | this design |
| T6 | Phone end-to-end on hardware | `.7` | Tess | T2-T4 |
| T7 | ESP32 BTDM controller + custom board SRAM budget | `.6` | Ruby | T6 |
| T8 | Numeric comparison on display boards | new, later | Ruby | T6 |

## 12. Open questions for Andreas (with recommendations)

1. **Default Double = "Allow a phone" on boards without voice?** Recommended: yes. The
   alternative, a fixed gesture outside the map (for example five presses), is always
   reachable but undiscoverable.
2. **At most 4 phones, refuse rather than evict?** Recommended: yes.
3. **Should a bonded phone be able to allow another phone?** Recommended: yes. A bonded
   phone is already trusted with forget and connect, and the headless case may have no
   computer nearby.
