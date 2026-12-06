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

Why not a bulk endpoint now: ~10x throughput, but costs an endpoint pair, a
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
  bit in a fixed bitmap (max 75 chunks at 2 KB for 153,600 B -> 3 x u32).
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
| 19 | u8 flags | bit0 wants_metadata (HOME BLOCK or IDLE VIEW on), bit1 wants_art, bit2 helper_present, bit3 paused_dim (informational) |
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
| 2 | TRACK | u32 track_id (helper-chosen, != 0, new per track), u8 flags (bit0 art_will_follow), str title, str artist | sets current track; old art detached at once (UI rule: old art never beside a new title); same id = text correction only |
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
TRACK(id) ... wait 1 s on this track (UI 3.5: skipping must not send ten images)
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

**Throughput** (EP0 ~64 B/ms + ~3 ms SETUP/status per 2 KB chunk = ~58 KB/s;
derived, measure in P3):

| Art | Bytes | 2 KB chunks | Transfer | Ready after track start |
|---|---|---|---|---|
| Split 160x160 | 51,200 | 25 | ~0.9 s | ~1.9 s |
| Cover 240x240 | 115,200 | 57 | ~2.0 s | ~3.0 s |
| Cover 320x240 | 153,600 | 75 | ~2.6 s | ~3.6 s |

Chunk 2 KB, not larger: chunk size barely changes total time (overhead is 3 ms
in ~35 ms), but one control transfer holds EP0 for its whole length, so 2 KB
caps the web page's added telemetry latency at ~35 ms if both run, and a lost
chunk costs one re-send of 2 KB. chunk_len is device-advertised so it can move.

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
- Settings LAST SEEN: device-side timestamp of the last iface-7 SETUP, RAM only.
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
- Bulk endpoint now: 10x speed for a load already hidden behind a placeholder;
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
