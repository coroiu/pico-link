# Now-playing wire protocol (host helper -> device)

Ada, 2026-12-06, bead `pico-link-24wp.1` (Milestone G). Unblocks 24wp.4, .5, .7.
Inputs: UI design `2026-12-06-now-playing-ui.md` (sections 1.5, 2.2, 3.1-3.5),
ADR 2026-12-06 (optional host helper), iface-6 design
`2026-09-27-iface6-eq-management-protocol.md`, code on main `d5defa7`
(`usb_config_itf.[ch]`, `usb_pump.[ch]`, `usb_descriptors.[ch]`, `theme.rs`).
Hard-to-reverse choice: [ADR 2026-12-06 now-playing gets its own interface](../decisions/2026-12-06-now-playing-own-usb-interface.md).

## 1. Ground truth this is built on (verified in code)

- iface 6 is a **zero-endpoint, control-only** class-request interface. Every
  request is CLASS / recipient INTERFACE (VENDOR never reaches a class driver,
  usb_config_itf.h:42-46). Reads are published snapshots that the SETUP handler
  memcpys; writes land in a mailbox drained by the superloop; the IRQ side never
  calls Rust (usb_config_itf.h:32-41). Core owns every wire format; C copies bytes.
- **The web page claims iface 6** (`web/src/transport/webusb.ts:101`
  `claimInterface(PL_CONFIG_INTERFACE_NUMBER)`). Claims are exclusive per
  interface on Windows (WinUSB: one open handle) and Linux (usbfs claim; an
  interface-recipient control request from a second process gets EBUSY). macOS
  is probably lenient for control requests (libusb falls back to non-exclusive
  device access) but that is unverified. This is why section 2 exists.
- **tud_task() runs once per 1 ms tick** in the 0xC0 worker (usb_pump.h:16-24,
  usb_pump.c:436-458). TinyUSB's EP0 data stage arms one 64 B packet at a time
  and re-arms from tud_task (usbd_control.c `_data_stage_xact`). So **EP0 moves
  at most ~64 B/ms, about 60 KB/s** after per-transfer overhead. Derived, not
  measured (task P3 measures it). This is the art bandwidth ceiling.
  **As built (superseded since v0.8.7, bead 24wp.28):** the ~60 KB/s ceiling held only
  for the original tick-limited build. Measured now: ~410 KB/s sustained (fit: ~30 ms
  fixed + bytes / ~410 KB/s), 230,400 B in 544-752 ms, median ~375 KB/s. See the
  as-built note at the end of the Throughput section.
- The DCD copies OUT packet bytes into the buffer given to tud_control_xfer
  inside USBCTRL_IRQ. Flash writes run with core-0 interrupts off and core 1
  parked (flash_lockout.c), so no USB IRQ can touch PSRAM while QMI is in
  direct mode. P3 must keep it that way (section 9).
- Every iface-6 SETUP stamps the 2 s preview lease (usb_config_itf.c:362-366).
  Helper traffic on iface 6 would keep a closed web page's EQ preview alive
  forever. Another reason now-playing must not share that stamp.
- Fonts are u8g2 `_tf` (theme.rs:130-210): glyphs 32-255, i.e. ISO-8859-1,
  with `with_ignore_unknown_chars(true)`: anything else is silently dropped
  today, so a Japanese title would render as an empty string.
- Interface numbers are identical in debug and release builds (CDC is always
  present); new interfaces append after ITF_NUM_CONFIG (usb_descriptors.h:51-78).
  bcdDevice was bumped for the last interface add (usb_descriptors.c:78-83).

## 2. Transport: a second zero-endpoint interface, iface 7

**Decision (ADR):** now-playing lives on a new interface, `ITF_NUM_NOWPLAYING`
= 7, "Pico Link Now Playing": zero endpoints, CLASS requests, recipient
INTERFACE, wIndex = 7, own class driver (`usb_np_itf.c`), own MS OS 2.0
function subset (WinUSB binding, own DeviceInterfaceGUID). It copies iface 6's
conventions exactly (core-owned formats, published snapshots, IRQ copies bytes
only, superloop drains) but none of its state.

Why not new bRequests on iface 6 (the quick path, zero descriptor change):

- The helper is a background program that runs all day; the web page is an
  occasional tool. On one interface, on Windows and Linux, whichever opens
  first locks the other out. Users would have to quit the helper to edit an EQ.
- Shared lease: helper heartbeats would hold a web preview open (section 1).
- Shared mailbox: HOST_OP and IMPORT_PRESET stall while one is pending; a 1 Hz
  helper put would make the web page's ops randomly "busy".

Why not a bulk endpoint now: (~10x throughput was estimated against the ~60 KB/s derived
figure; measured EP0 is now ~410 KB/s, so the gain over EP0 is far smaller) but costs an endpoint pair, a
claim on macOS too, and more descriptor churn, to shorten a 2-3 s art load
that already happens behind a placeholder. Reversal path kept: iface 7 can grow
a bulk OUT endpoint later behind a capability bit, without touching iface 6.

Cost: one descriptor change (bcdDevice bump so Windows re-reads MS OS 2.0, else
WinUSB never binds iface 7 on PCs that saw the old descriptor), ~150 B of
descriptors, a second small C driver. EP0 is still shared, so transfers on both
interfaces serialise (section 6).

## 3. Request set (iface 7, own bRequest namespace)

| bReq | Name | Dir | wValue | Data stage |
|---|---|---|---|---|
| 0x01 | NP_GET_STATUS | IN | 0 | status snapshot (sec 4), min(wLength, len) |
| 0x02 | NP_PUT | OUT | 0 | one message (sec 5), 4..512 B |
| 0x03 | NP_ART_CHUNK | OUT | chunk index | raw pixel bytes, chunk_len (last may be short) |

SETUP stall rules (C, integer checks only, no payload parsing):
- NP_PUT: wLength < 4 or > 512, or put ring full (4 slots).
- NP_ART_CHUNK: no receive open; index >= chunks_total; wLength > chunk_len;
  wLength != chunk_len for a non-final index; index*chunk_len + wLength >
  total_len. Only then is tud_control_xfer armed at
  `rx_buf + index * chunk_len`. On data-stage completion C sets the chunk's
  bit in a fixed bitmap (max 75 chunks at 2 KB for 153,600 B -> 3 x u32; as built, RGB888 230,400 B = 113 chunks -> `[u32; 4]`).
- Every iface-7 SETUP stamps the **helper lease** (sec 7), never iface 6's.

Discovery: helper finds the device by VID/PID, the interface by number 7 and
string "Pico Link Now Playing", then reads NP_GET_STATUS. A stall there means
old firmware: helper idles and retries every 10 s.

## 4. NP_GET_STATUS snapshot, np_proto 1 (device -> helper)

Little-endian, append-only within np_proto (host reads `len`, ignores tail).
Rust encodes in the superloop with encode-compare `status_rev` (same scheme as
library_rev); C publishes; SETUP memcpys. Generated only while an iface-7 SETUP
arrived within the lease, so no helper costs nothing.

| Off | Field | Meaning |
|---|---|---|
| 0 | u8 np_proto = 1 | |
| 1 | u8 reserved | |
| 2 | u16 len | bytes in this snapshot |
| 4 | u32 boot_id | random per boot; change = device rebooted, helper resends everything |
| 8 | u16 status_rev | bumps on any byte change |
| 10 | u32 msg_mask | bit N = NP_PUT msg N supported |
| 14 | u16 face_w, u16 face_h | 240x240 or 320x240 |
| 18 | u8 charset | 1 = ISO-8859-1 (what the fonts render) |
| 19 | u8 flags | bit0 wants_metadata (HOME BLOCK or IDLE VIEW on), bit1 wants_art, bit2 helper_present, bit3 paused_dim (informational), bit4 fast_rx (set by C, only in firmware built with PL_USB_EP0_OUT_DIRECT, yw8j.3: ART_CHUNK data stages continue in the USB ISR; the gate for helper pipelining; older helpers ignore it) |
| 20 | u16 art_w, u16 art_h | the ONE size the active style wants (sec 3.1 of UI doc); 0x0 = no art |
| 24 | u8 art_format | 0 none, 1 RGB565 in core's framebuffer storage order (fixture-defined) |
| 25 | u8 max_text_bytes | 128 |
| 26 | u16 chunk_len | 2048 |
| 28 | u32 art_max_bytes | rx buffer capacity (153,600 on 320x240, 115,200 on 240x240) |
| 32 | u16 art_req_seq | bumps when art_w/h/format or wants_art changes; "resend for current track" |
| 34 | u32 art_have_track_id | track whose art is displayed, 0 none |
| 38 | u16 rx_xfer_id | last ART_BEGIN's id |
| 40 | u8 rx_state | 0 idle, 1 receiving, 2 committed, 3 rejected, 4 aborted |
| 41 | u8 rx_error | sec 8 codes |
| 42 | u16 rx_chunks_done, u16 rx_chunks_total | progress, debugging |
| 46 | u32 track_id_seen | last TRACK accepted |
| 50 | u16 put_rejects | malformed NP_PUTs since boot |
| 52 | u8 last_put_error | |
| 53 | u8 reserved | |
| 54 | u16 lease_ms = 3000, u16 heartbeat_ms = 1000 | device-dictated timing |

Since bead pico-link-x6pg.5 the snapshot is 60 B (58 `u8 art_format_pref`, 59
`u8 art_formats_mask`) and `art_max_bytes` is the RGB888 size of the face; see
`2026-12-07-art-18bit.md` sec 3. The original text below describes the 58 B form.

Length 58. Fixture `fixtures/nowplaying/status-v1.bin` emitted by core tests
(`encode_status`, allocation-free into a 58-byte array). Notes on semantics as
built: `rx_xfer_id` is set by every ART_BEGIN, accepted or rejected, so the
helper's poll sees `rejected`; `rx_state` 4 (aborted) is set when an open
receive is dropped (new track, CLEAR, ART_NONE, lease loss, art size change);
`rx_chunks_done/total` keep the last transfer's progress; `art_have_track_id`
is the current track's id while its art is displayed, else 0; `track_id_seen`
is the last TRACK accepted. `status_rev` is not part of the change compare:
ui-ffi re-encodes, compares every other byte with the last published snapshot,
and only then bumps it. `boot_id`, `wants_metadata` and `paused_dim` come from
C/UI via `pl_ui_np_configure`; face size from `pl_ui_create`.

## 5. NP_PUT messages (helper -> device)

Header 4 B: `u8 np_proto=1, u8 msg, u16 body_len`. Body per msg. Strings are
`u8 len` + UTF-8 bytes, len <= 128 (max_text_bytes); over-cap = message
rejected (the helper must truncate at a char boundary; reject, never clamp, as
on iface 6). Unknown msg = rejected and counted. Messages are idempotent and
self-contained: no per-message ack; the 1 Hz STATE resend heals any loss.

| msg | Name | Body | Device effect |
|---|---|---|---|
| 1 | HELLO | u32 helper_nonce, u8 host_name_len, host_name (<= 32, e.g. "Mac") | helper present, name for the Settings HELPER row; a new nonce resets track/art state |
| 2 | TRACK | u32 track_id (helper-chosen, != 0, new per track), u8 flags (bit0 art_will_follow), str title, str artist | sets current track; the display may hold the previous title+art as a pair until the new art commits (bounded, device-side: 1.5 s without a transfer, 3 s at most; UI rule: old art never beside a new title); STATE/ART_* still validate against the new id; same id = text correction only |
| 3 | STATE | u32 track_id, u8 play_state (0 no session, 1 stopped, 2 playing, 3 paused), u16 rate_permille (1000 normal, 0 paused), u32 position_ms (0xFFFFFFFF unknown), u32 duration_ms (0 unknown/live, bar omitted) | play state + extrapolation anchor; also the heartbeat, sent >= 1 Hz |
| 4 | ART_BEGIN | u32 track_id, u16 xfer_id, u16 w, u16 h, u8 format | opens receive iff track_id is current, wants_art, and (w,h,format) == wanted; device computes total_len = w*h*2 itself, never reads a length from the wire |
| 5 | ART_END | u16 xfer_id | commit iff xfer_id is open and every chunk bit is set; swap buffers; else rejected |
| 6 | ART_NONE | u32 track_id | this track has no art: placeholder, stop expecting |
| 7 | CLEAR | u8 reason (0 nothing playing, 1 helper exiting, 2 user privacy) | track block and view removed immediately, no grace; reason 1 also drops helper_present |

**Strictness rules (as implemented in core; the tables above are the shape, these
are the edge cases).**
- `NP_PUT` total length must equal `4 + body_len` exactly, else BAD_LEN.
- Invalid enum values have no dedicated code and are BAD_LEN: STATE play_state
  > 3, CLEAR reason > 2, TRACK track_id 0.
- STATE for a track id that is not the current one is NOT_CURRENT_TRACK, except
  play_state 0 (no session), which is accepted with any id because no track
  need exist.
- Art chunks: every chunk, including the last, must be exactly
  `min(chunk_len, total_len - index*chunk_len)` bytes; a short last chunk would
  leave pixels unwritten, so it is BAD_LEN (the stall rule in sec 3 is only the
  upper bound).
- TRACK bytes after `artist` are skipped (forward compat for a future album
  tail); other messages must have no trailing bytes.

Album is deliberately not sent in v1: no screen draws it. Append as a TRACK
tail if one ever does (body_len lets old firmware skip it).

**Position, no cross-clock timestamp.** The helper converts the OS's
(position, timestamp) pair (MediaRemote elapsed+timestamp, MPRIS Position,
GSMTC Timeline LastUpdatedTime) into position-at-send. The device stamps
receipt with its own monotonic clock: shown = position_ms + (now - t_rx) *
rate_permille / 1000, clamped to [0, duration]. USB latency is a few ms, so no
clock sync is needed and neither side ever interprets the other's clock. Snap
to a received position only on track/state change or when |predicted -
received| > 1000 ms, so the m:ss label never steps backwards on jitter.

## 6. Art transfer

**Helper owns all image work**: decode, scale to exactly (art_w, art_h),
compose the 320x240 Cover pillarbox + ambient fill, gamma-correct dither to
RGB565, byte order per art_format. The device never resamples or decodes, so
no image codec and no decoder attack surface lives on the device.

**Sequence** (single-threaded helper, EP0 serialises everything):

```
TRACK(id) ... no settle wait (removed in helper 0.2.1, user decision 2026-12-08)
ART_BEGIN(id, xfer, w, h, fmt)
poll NP_GET_STATUS until rx_xfer_id == xfer && rx_state in {receiving, rejected}
NP_ART_CHUNK x N  (index 0..N-1, any order, re-sending one is harmless)
ART_END(xfer)
poll until rx_state in {committed, rejected}
```

The poll after BEGIN is the flow control: BEGIN is validated by Rust in the
superloop, so chunks before that would stall. One poll costs ~2 ms.

**Reconciliation, not a request/response protocol.** On every status read the
helper resends art if the current track has art and (art_have_track_id !=
track_id or art_req_seq changed since its last send). Covers VIEW STYLE change,
ALBUM ART turned on, device reboot (boot_id), torn transfer. At most 2 attempts
per (track_id, art_req_seq) so a bad image cannot loop.

**Throughput** (ORIGINAL DESIGN ESTIMATE, superseded: EP0 ~64 B/ms + ~3 ms SETUP/status
per 2 KB chunk = ~58 KB/s; derived. Byte counts below are RGB565; art is RGB888 since
x6pg.5, see the as-built note after this section):

| Art | Bytes | 2 KB chunks | Transfer | Ready after track start |
|---|---|---|---|---|
| Split 160x160 | 51,200 | 25 | ~0.9 s | ~1.9 s |
| Cover 240x240 | 115,200 | 57 | ~2.0 s | ~3.0 s |
| Cover 320x240 | 153,600 | 75 | ~2.6 s | ~3.6 s |

Chunk 2 KB, not larger: (design-time estimate, no longer true: measured per-chunk
cost is ~4.9 ms per 2 KB chunk, with ~30 ms fixed per transfer) but one control transfer holds EP0 for its whole length, so 2 KB
caps the web page's added telemetry latency at ~35 ms if both run, and a lost
chunk costs one re-send of 2 KB. chunk_len is device-advertised so it can move.

**As built (measured, supersedes the table above).** Since v0.8.7 (24wp.28:
`tud_event_hook_cb` pends the 0xC0 worker on SETUP/XFER_COMPLETE during an art receive,
hold-instead-of-STALL on a full ring, 500 us chunk drain in the pacing sleep) EP0 art
transfer is ~410 KB/s sustained, not ~58 KB/s. Fit across sizes: time = ~30 ms fixed +
bytes / ~410 KB/s (~4.9 ms per 2 KB chunk). Art is RGB888 (x6pg.5), so the Cover 320x240
transfer is 230,400 B = 113 chunks. Measured points:

- 230,400 B (320x240 RGB888): 544-752 ms, 299-413 KB/s, median ~375 KB/s, 20 runs, custom
  board, v0.12-v0.13 era, held=0 (`tools/compose-bench/device/captures/*.log`, lines
  `usb-np: art committed`).
- 184-223 KB/s (1006-1217 ms) in 3 further runs (naq0-off-1.log, main-b0-2.log,
  pmnd-base.log): held=13-15, hold_max_us 33-39 ms; the superloop drain was the limit.
- 153,600 B in 400 ms = 375 KB/s (`captures/vxci/s1-f565.log`); 30,752 B in 96-112 ms =
  268-312 KB/s (`captures/dv01-panel/mode0.log`, `mode3.log`).
- 36,992 B in 141-153 ms = 236-256 KB/s, Pimoroni, 2026-12-08, d0f09aa (bead 24wp.28
  comment); small images are dominated by the ~30 ms fixed cost.
- Not confirmed: large art while USB audio streams (every 230,400 B capture has no
  `usb-audio: streaming` line; only the two 30,752 B runs were under streaming).
- Commit times are quantised to the 16 ms frame (+-16 ms per run). Design follow-up:
  bead pico-link-yw8j.

**Competition with audio.** Bus: the ISO OUT stream is periodic and scheduled
first by the host (~200-300 B of a 1500 B FS frame); control uses the
remainder and is capped by the device at ~64 B/frame anyway. Device: each EP0
packet is one extra event in the 0xC0 worker's tud_task and a 64 B copy into
PSRAM in USBCTRL_IRQ, microseconds against a 1 ms tick whose worst interval was
measured ~1.03 ms. Expected cost is noise; P3 proves it with an A/B (worker
worst interval and audio fault counters with an art transfer looping during
LDAC streaming). Nothing art-related ever runs on core 1.

**Buffers.** Two PSRAM buffers (displayed + receive), allocated **once at
boot at the face's maximum art size** (2 x 115,200 or 2 x 153,600, 2.9-3.7% of
8 MB) from 24wp.2's allocator. Never resized on style change, never sized from
the wire: removes the realloc-while-IRQ-writes race entirely. Ownership
contract (C side owns both, Rust borrows one):
- receive buffer: written only by the USB IRQ between rx open and ART_END;
  Rust never reads it.
- displayed buffer: read only by Rust's renderer; C never writes it.
- swap happens in thread context in the iface-7 poll, which then calls
  `pl_ui_np_art_committed(ui, xfer_id, ptr, len)`; Rust drops its previous view
  in that call. Render and poll both run on the core-0 superloop, so a swap can
  never land mid-frame.

**Torn transfers**: a new ART_BEGIN aborts any open receive (displayed art
untouched); TRACK with a new id, CLEAR, lease expiry, bus reset and suspend
abort it too; ART_END with missing bits rejects. A half-received image is never
displayed, because only a complete bitmap swaps. No CRC: USB already CRCs each
packet; the failure mode is missing chunks, which the bitmap catches.

## 7. Helper presence and disconnect

- **Lease 3 s** on any iface-7 SETUP (own timestamp, not iface 6's). STATE at
  1 Hz is the heartbeat; NP_GET_STATUS also counts.
- Lease expiry -> helper absent -> track block and view **cleared at once**;
  the 3 s lease is itself the restart grace. Uma's 10 s grace stays for
  play_state = stopped / no session (track gaps). See decision D2.
- Immediate clear, no lease wait: CLEAR, USB bus reset (driver reset hook),
  suspend (host asleep), unmount.
- Settings LAST SEEN: device-side timestamp of the last iface-7 SETUP from a
  helper that said HELLO, RAM only; kept after it leaves and shown as an age.
  Nothing from this protocol is ever written to flash (privacy; also no
  write-amplification from a 1 Hz source).

## 8. Validation and untrusted-input limits

All checks in core (one decode function per message, strict, fixture-tested);
C does only the SETUP integer checks of section 3.

- Every length checked against a compile-time cap before use; storage is fixed
  arrays (title/artist 128 B, host name 32 B). No allocation is ever sized from
  a wire value. Art size is derived from the device's own wanted (w,h,format),
  and must equal the request, not merely fit.
- UTF-8 decoded lossily (invalid -> U+FFFD); C0/C1 controls and line breaks
  become a space (a newline must not break layout).
- Codepoints outside `charset` render as one fallback glyph (`?`), not
  silently dropped as `with_ignore_unknown_chars(true)` does today, so a
  string never renders as empty.
- Put ring of 4 x 512 B slots, all drained per superloop iteration; a flood
  only stalls SETUPs, it cannot starve the loop.
- Error codes (rx_error / last_put_error), core-owned and fixture-emitted:
  1 BAD_PROTO, 2 BAD_LEN, 3 UNKNOWN_MSG, 4 TEXT_TOO_LONG, 5 NOT_CURRENT_TRACK,
  6 ART_NOT_WANTED, 7 ART_SIZE_MISMATCH, 8 XFER_UNKNOWN, 9 INCOMPLETE,
  10 ABORTED.
- Threat model: any host program can drive this interface; the host already
  owns the USB device, so impersonation is out of scope. What must hold is
  memory safety and bounded work under hostile input, which the above gives.
- Two helpers at once interleave and are unsupported: the helper takes a
  host-side single-instance lock. Last HELLO wins on the device.

## 9. Text: who handles Latin-1

Wire is always UTF-8 (truthful, future-proof). The device advertises
`charset`; the **helper transliterates** to it (the `deunicode` crate on the
host costs nothing; tables on the device would cost flash). The device's `?`
fallback is the safety net, not the quality layer. A future font with more
glyphs changes `charset`, and helpers adapt with no protocol change.
Open: how far to transliterate non-Latin scripts (decision D3).

## 10. FFI and model (for Fern and Ruby)

- core: `app::now_playing` with `NowPlayingModel` (helper presence + name +
  last seen, track id/title/artist, play state, extrapolation anchor, art
  association), the strict decoder, the status encoder, fixtures. Pure, no
  platform types. The renderer reads art through a plain `&[u16]` view handed
  in by ui-ffi; core never sees a pointer.
- ui-ffi: `pl_ui_np_put(ui, buf, len, *PlNpAction) -> u8 err` (action tells C
  "open rx {xfer_id, total_len}" or "abort rx"; C re-checks total_len <= its
  capacity), `pl_ui_np_status(ui, buf, cap) -> len` (0 when unchanged or cap < 58), `pl_ui_np_configure(ui, boot_id, wants_metadata, paused_dim)`,
  `pl_ui_np_art_committed(ui, xfer_id, ptr, len)`, `pl_ui_np_art_rejected(ui,
  xfer_id, err)`, `pl_ui_np_link(ui, present, reason)` for lease/reset/suspend.
  No PlEvent/PlCommand change: iface 6 precedent of direct calls from the poll.
- Emulator: core owns decode, so the emulator can replay fixture message
  streams (and a fake helper later) with no firmware.
- New settings rows (ALBUM ART, VIEW STYLE, HOME BLOCK, IDLE VIEW) feed the
  status flags/art size; they are UI-owned state, the protocol only reports them.

## 11. Tasks (ordered; one bead each)

- P1 core: now_playing model + decoder + status encoder + extrapolation + text
  sanitiser and `?` fallback in the font path + fixtures (status-v1, every msg,
  every error) -> Ruby. Blocks 24wp.4/.5 model work and 24wp.7.
- P2 ui-ffi: the five calls above, header regen (dep P1) -> Ruby.
- P3 C: iface 7 descriptor + MS OS 2.0 subset + bcdDevice bump, `usb_np_itf.c`
  (put ring, chunk SETUP checks, bitmap, rx open/abort/commit/swap, own 3 s
  lease, clear on reset/suspend), PSRAM buffers from 24wp.2 (dep P2, 24wp.2) ->
  Ruby; then Tess: measure EP0 throughput (art 160/240/320 times), worker worst
  interval + audio faults A/B with art looping during LDAC, web page and a test
  sender attached at once on macOS, Windows if available.
- P4 `tools/usb-console/np_send.py`: HELLO/TRACK/STATE/art-from-PNG, the
  hardware test sender before the Rust helper exists (dep P3).
- 24wp.7 helper transport: discovery, 1 Hz STATE, reconciliation loop, art
  pipeline, deunicode, single-instance lock (deps P1 fixtures; parallel with P3).

## 12. Rejected

- Same interface, new bRequests: claim conflict with the web page on
  Windows/Linux, shared lease and mailbox (sec 2). The quick path.
- Bulk endpoint now: (was est. 10x; see as-built note) for a load already hidden behind a placeholder;
  kept as the reversal path on iface 7.
- Art through the Rust mailbox (superloop copy per chunk): a stall per chunk
  whenever a frame renders, and Rust touching IRQ-written memory.
- Device-side scaling/decoding (PNG/JPEG): flash, CPU, attack surface; the
  helper has all of it for free.
- Host timestamp on the wire: needs clock sync for nothing; receipt stamping
  is exact to a few ms.
- Per-message acks: STATE heals at 1 Hz; only art needs confirmation and gets
  it via status.
- Persisting anything: privacy and flash wear.

## 13. As built, C side (bead pico-link-24wp.19) and hardware test plan

**Built:** `firmware/src/usb_np_itf.[ch]`. iface 7 = subclass 0x02 / protocol 0x01
(iface 6 is 0x01/0x01, so neither driver's `open` can claim the other),
string "Pico Link Now Playing", bcdDevice 0x0103 -> 0x0104, third MS OS 2.0
function subset (own GUID, descriptor 338 -> 498 B), config descriptor +9 B.
`ITF_NUM_RESET` stays 4 and `ITF_NUM_CONFIG` stays 6; iface 7 is appended last, so
the BOOTSEL transfer (iface 4) and the web EQ page (iface 6) are untouched. Audio
(0-1), CDC (2-3), reset (4), HID (5) are unchanged; Windows composite grouping for
vendor interfaces without IAD is the same shape iface 6 already uses.

**Context.** `tud_task` runs in the 0xC0 worker IRQ, so the control callback is IRQ
context (bead 6o2): it only does integer checks and lets TinyUSB copy bytes into
one ordered ring of 4 x 2 KB SRAM slots (puts and chunks share the ring so
ART_END cannot overtake its chunks). `pl_np_itf_poll` (superloop, after
`pl_config_itf_poll`) is the only caller of `pl_ui_np_*`: link-lost, touch,
`take_action` (once, before draining), drain in order (`pl_ui_np_put`,
`pl_ui_np_art_chunk` into the PSRAM receive buffer), status publish (every 2 ms
while a SETUP was seen in the last 4 s, else every 250 ms so a first read is never
stale). Chunks are staged in SRAM, not written to PSRAM from the IRQ (PSRAM doc:
no PSRAM access from IRQ). SETUP stalls: put wLength outside 4..512, chunk with no
receive open / index or length past the receive total, ring full (the helper
retries; ring depth is the only back-pressure). Old firmware vs new: status read
before first publish returns a zero-length reply, not a stall.
Bus reset, suspend and unmount call `pl_ui_np_link_lost` and discard the ring.

**Art buffers.** `PL_PSRAM_ART0/ART1` (153,600 B each), roles swap on
`ART_COMMITTED`, then `pl_ui_np_art_committed`. Renderer API (bead .24):
`pl_np_itf_set_art_wanted(ui,w,h)` (refuses without PSRAM or if over a buffer),
`pl_np_itf_art_capable()`, `pl_np_itf_displayed_art()`. No PSRAM -> wanted stays
none -> status art 0x0 and flags bit1 clear, so the helper sends ART_NONE. Note
core still reports `art_max_bytes` from the face size even with no PSRAM; the
helper must key on art_w/art_h/wants_art, not art_max_bytes.
`wants_metadata` = HOME BLOCK or IDLE VIEW on, fed from the PL:S:4 byte at boot and
from `PL_CMD_SET_NOW_PLAYING_SETTINGS`; `paused_dim` is always 0 (no such setting yet).

**RGB565 byte order (resolved).** Core reads the displayed buffer as native `&[u16]`
(`np_art_view`), identical to the framebuffer storage form (`as_raw_u16`, which the
ST7789 path byte-swaps on output). Cortex-M33 is little-endian, so the wire/memory
order is low byte first: `np_send.py` and the helper default (little) are correct.
`--art-byteorder big` would produce byte-swapped colours; keep it only as a debug flag.

**Test build.** Until bead .24 asks for art, build with
`-DPL_NP_TEST_ART_W=240 -DPL_NP_TEST_ART_H=240` (320/240 on pico_link_hw); the poll
then sets that wanted size at boot if PSRAM is OK. Add `-DPL_DEBUG_REMOTE=ON` for
CDC BOOTSEL reflash. Log prefix `usb-np:`.

**Hardware test plan (Tess; one agent on the board; nothing was flashed by the
implementer).**
1. Enumeration: board shows the UAC2 card, CDC, and a 8th interface "Pico Link
   Now Playing" (`ioreg`/`system_profiler`, bcdDevice 1.04); `pl_eq_import.py
   --info` or the web page still works (iface 6); the iface-4 BOOTSEL transfer still
   reboots. Windows if available: WinUSB binds iface 7 and 6 separately.
2. `np_send.py --status`: expect np_proto 1, len 58, boot_id non-zero and different
   after a reboot, face 240x240 (or 320x240), chunk_len 2048, art 240x240 fmt 1 and
   wants_art only with the test build (else art 0x0), put_rejects 0. Log shows
   `usb-np: ready boot_id=...`.
3. Text: `--track "Song" "Artist" --state playing --duration 200 --position 5`, then
   `--heartbeat 10`: status shows helper_present, track_id_seen set; panel shows the
   block. Stop heartbeats: helper_present clears ~3 s later. `--clear` removes
   immediately. Replug/bus reset clears it.
4. Art: `--track ... --art some.png` (test build). Expect `usb-np: art open`, then
   `art committed ... KB/s` in the log and `art result: committed`. Record the logged
   KB/s for 160x160 (51,200 B, 25 chunks), 240x240 (115,200 B, 57) and 320x240 on the
   hw board (153,600 B, 75), 5 runs each. Design expectation ~58 KB/s (superseded; measured ~410 KB/s sustained since v0.8.7); the log figure
   spans ART_BEGIN to commit and includes status polls. Zero committed with a non-zero
   chunk count in the summary line is a failure, and a missing summary line means the
   test did not run.
5. Negative cases: wrong-size ART_BEGIN -> rejected (rx_error 7); skip one chunk then
   ART_END -> rejected INCOMPLETE; new TRACK mid-transfer -> aborted; floods of puts ->
   `stall full` counter rises, board stays responsive; art on a PSRAM-fail build
   (`-DPL_PSRAM_FORCE_FAIL=ON`) -> status art 0x0 and `usb-np: no PSRAM`.
6. Audio impact (must be A/B in the same RF environment): LDAC streaming to the test
   headphones, arm A idle iface 7, arm B `np_send.py --art` looping continuously
   (new xfer each pass) for 5 min. Pass: USB pump worst interval < 2 ms (baseline
   ~1.03 ms), no new PCM ring underruns/overflows, A2DP drops or fault-strip entries,
   no crackle by ear. Counters must be non-zero where they count work (`commits`,
   `chunk ok`); zero is "did not run", not a pass.
7. Coexistence: web page open on iface 6 (EQ preview running) while `np_send.py
   --heartbeat` runs; the preview lease must still expire 2 s after the page closes
   (iface 7 must not hold it), and neither side sees EBUSY on macOS.

## 14. As built, renderer side (bead pico-link-24wp.24)

Seam: C hands core a view once per commit (`pl_ui_np_art_committed`); `pl_ui_render_ex`
passes `ui-ffi::np_idle_art(np, view)` to `App::render_with_art` as a borrowed
`IdleArt` slice, produced only while core's own `ready_art()` still names the view's
xfer id and `w*h` matches. `pl_np_itf_displayed_art` (stale after core drops art on
track change/clear, 24wp.19 review) was removed, not patched. `pl_ui_tick` now owns the
wanted art size (`App::idle_art_wanted`: Cover = face size, Split = 160x160, none when ALBUM
ART is Off or the panel is under 240x240); C only reports `pl_ui_np_set_art_capable`
(PSRAM up). The `PL_NP_TEST_ART_W/H` build hook is gone. Layouts: `core/src/render/idle_art.rs`.
Deviation from design 3.2: no PSRAM band cache; the 23 progress rows (and band rows on a
text change) are re-derived by reading only those rows of the art (~11 KB / ~40 KB), then
shift-mask darkened in SRAM. Cover MUTED is a warning label on the artist row (the glyph
is 8 px wide, too small for the word). Not yet verified on hardware.
