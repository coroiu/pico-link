#!/usr/bin/env python3
"""Now-playing test sender (iface 7) -- the stand-in for the Rust helper.

Speaks the protocol in .planning/design/2026-12-06-now-playing-protocol.md
over CLASS/INTERFACE control transfers (wIndex = 7), using pyusb/libusb like
pl_eq_ops.py. Never opens a /dev/cu.usbmodem* node. Only one USB tool on the
bus at a time (do not run alongside cdc_reader.py / cdc_sender.py / the web page
unless you are deliberately testing coexistence).

Byte-exact source of truth: fixtures/nowplaying/*.bin. `--selftest` encodes every
message and compares to them; it needs no USB and no pyusb. `--dry-run` prints
the control transfers instead of issuing them.

Usage:
  np_send.py --selftest
  np_send.py --status [--dry-run]
  np_send.py --track "Title" "Artist" [--duration S --position S --state playing]
  np_send.py --art cover.png [--track ...]   # reads status for art_w/h, converts
  np_send.py --art cover.png --art-format 888|565   # default auto: device's preference
  np_send.py --clear [--reason 0|1|2]
  np_send.py --heartbeat 10                  # 1 Hz STATE for 10 s
  np_send.py --demo
"""
from __future__ import annotations

import argparse
import struct
import sys
import tempfile
import time
from pathlib import Path

DEFAULT_VID = 0x2E8A
DEFAULT_PID = 0x000C
ITF_NUM_NOWPLAYING = 7

REQ_GET_STATUS = 0x01
REQ_PUT = 0x02
REQ_ART_CHUNK = 0x03
BM_OUT = 0x21  # host-to-device | class | interface
BM_IN = 0xA1  # device-to-host | class | interface

NP_PROTO = 1
MSG_HELLO, MSG_TRACK, MSG_STATE, MSG_ART_BEGIN, MSG_ART_END, MSG_ART_NONE, MSG_CLEAR = range(1, 8)
STATUS_LEN = 58  # the minimum (old firmware); 60 adds the art format fields
STATUS_READ_LEN = 128  # the device answers min(wLength, len)
FMT_RGB565, FMT_RGB888 = 1, 2
MAX_TEXT = 128
POS_UNKNOWN = 0xFFFFFFFF
PLAY_STATES = {"none": 0, "stopped": 1, "playing": 2, "paused": 3}
RX_STATES = ["idle", "receiving", "committed", "rejected", "aborted"]
ERRORS = ["ok", "BAD_PROTO", "BAD_LEN", "UNKNOWN_MSG", "TEXT_TOO_LONG", "NOT_CURRENT_TRACK",
          "ART_NOT_WANTED", "ART_SIZE_MISMATCH", "XFER_UNKNOWN", "INCOMPLETE", "ABORTED"]
FIXTURE_DIR = Path(__file__).resolve().parents[2] / "fixtures" / "nowplaying"

# --- encoders (pure; no USB) -------------------------------------------------


def _s(text: str, cap: int = MAX_TEXT) -> bytes:
    """u8 len + UTF-8. Truncates at a char boundary (device rejects over-cap)."""
    b = text.encode("utf-8")
    if len(b) > cap:
        b = b[:cap]
        while b and (b[-1] & 0xC0) == 0x80:  # drop partial trailing sequence
            b = b[:-1]
        # b[-1] may now be a lead byte of the cut char; decode-ignore handles it
        b = b.decode("utf-8", "ignore").encode("utf-8")
    return bytes([len(b)]) + b


def _msg(msg: int, body: bytes) -> bytes:
    return struct.pack("<BBH", NP_PROTO, msg, len(body)) + body


def enc_hello(nonce: int, host: str) -> bytes:
    return _msg(MSG_HELLO, struct.pack("<I", nonce) + _s(host, 32))


def enc_track(track_id: int, flags: int, title: str, artist: str) -> bytes:
    return _msg(MSG_TRACK, struct.pack("<IB", track_id, flags) + _s(title) + _s(artist))


def enc_state(track_id: int, play_state: int, rate_permille: int, position_ms: int, duration_ms: int) -> bytes:
    return _msg(MSG_STATE, struct.pack("<IBHII", track_id, play_state, rate_permille, position_ms, duration_ms))


def enc_art_begin(track_id: int, xfer_id: int, w: int, h: int, fmt: int) -> bytes:
    return _msg(MSG_ART_BEGIN, struct.pack("<IHHHB", track_id, xfer_id, w, h, fmt))


def enc_art_end(xfer_id: int) -> bytes:
    return _msg(MSG_ART_END, struct.pack("<H", xfer_id))


def enc_art_none(track_id: int) -> bytes:
    return _msg(MSG_ART_NONE, struct.pack("<I", track_id))


def enc_clear(reason: int) -> bytes:
    return _msg(MSG_CLEAR, bytes([reason]))


def decode_status(b: bytes) -> dict:
    if len(b) < STATUS_LEN:
        raise ValueError(f"status is {len(b)} B, need >= {STATUS_LEN}")
    (proto, _r, ln, boot_id, rev, mask, fw, fh, charset, flags, aw, ah, afmt, maxtext, chunk_len,
     art_max, art_req_seq, have_id, xfer, rx_state, rx_err, done, total, seen, rejects, last_err,
     _r2, lease, hb) = struct.unpack_from("<BBHIHIHHBBHHBBHIHIHBBHHIHBBHH", b)
    pref, mask_f = (b[58], b[59]) if ln >= 60 and len(b) >= 60 else (None, None)
    return dict(art_format_pref=pref, art_formats_mask=mask_f, np_proto=proto, len=ln, boot_id=boot_id, status_rev=rev, msg_mask=mask, face=(fw, fh),
                charset=charset, flags=flags, art=(aw, ah), art_format=afmt, max_text_bytes=maxtext,
                chunk_len=chunk_len, art_max_bytes=art_max, art_req_seq=art_req_seq,
                art_have_track_id=have_id, rx_xfer_id=xfer, rx_state=rx_state, rx_error=rx_err,
                rx_chunks=(done, total), track_id_seen=seen, put_rejects=rejects,
                last_put_error=last_err, lease_ms=lease, heartbeat_ms=hb)


def format_status(s: dict) -> str:
    def err(c): return ERRORS[c] if c < len(ERRORS) else f"?{c}"
    f = s["flags"]
    flags = [n for bit, n in ((0, "wants_metadata"), (1, "wants_art"), (2, "helper_present"), (3, "paused_dim")) if f >> bit & 1]
    rx = RX_STATES[s["rx_state"]] if s["rx_state"] < len(RX_STATES) else f"?{s['rx_state']}"
    return "\n".join([
        f"np_proto {s['np_proto']}  len {s['len']}  boot_id {s['boot_id']:#010x}  status_rev {s['status_rev']}",
        f"msg_mask {s['msg_mask']:#x}  face {s['face'][0]}x{s['face'][1]}  charset {s['charset']}  flags {s['flags']:#x} [{' '.join(flags)}]",
        f"art {s['art'][0]}x{s['art'][1]} fmt {s['art_format']}  max_text {s['max_text_bytes']}  chunk_len {s['chunk_len']}  art_max_bytes {s['art_max_bytes']}  art_req_seq {s['art_req_seq']}",
        "art_format_pref -  art_formats_mask - (old firmware)" if s["art_format_pref"] is None
        else f"art_format_pref {s['art_format_pref']}  art_formats_mask {s['art_formats_mask']:#x}",
        f"art_have_track_id {s['art_have_track_id']}  track_id_seen {s['track_id_seen']}",
        f"rx xfer {s['rx_xfer_id']} state {rx} err {err(s['rx_error'])} chunks {s['rx_chunks'][0]}/{s['rx_chunks'][1]}",
        f"put_rejects {s['put_rejects']}  last_put_error {err(s['last_put_error'])}  lease {s['lease_ms']} ms  heartbeat {s['heartbeat_ms']} ms",
    ])


def rgb565_bytes(img, byteorder: str = "little") -> bytes:
    """RGB image -> RGB565 u16 per pixel. Device views the buffer as &[u16] (LE on M33)."""
    px = img.convert("RGB").tobytes()
    out = bytearray()
    pack = "<H" if byteorder == "little" else ">H"
    for i in range(0, len(px), 3):
        r, g, b = px[i], px[i + 1], px[i + 2]
        out += struct.pack(pack, (r >> 3) << 11 | (g >> 2) << 5 | b >> 3)
    return bytes(out)


def choose_art_format(status: dict, requested: str = "auto") -> int:
    """auto = the device's preference, else the legacy offset-24 format."""
    if requested != "auto":
        return {"565": FMT_RGB565, "888": FMT_RGB888}[requested]
    return status["art_format_pref"] or status["art_format"] or FMT_RGB565


def load_art(path: str, w: int, h: int, byteorder: str, fmt: int = FMT_RGB565) -> bytes:
    try:
        from PIL import Image
    except ImportError:
        sys.exit("Pillow is not installed. Do NOT pip install into system Python; use a venv:\n"
                 "  python3 -m venv ~/.venvs/np && ~/.venvs/np/bin/pip install pillow pyusb\n"
                 "  ~/.venvs/np/bin/python np_send.py --art ...")
    img = Image.open(path).convert("RGB")
    # centre-crop to the wanted aspect, then resize
    sw, sh = img.size
    want = w / h
    if sw / sh > want:
        nw = int(sh * want); img = img.crop(((sw - nw) // 2, 0, (sw - nw) // 2 + nw, sh))
    else:
        nh = int(sw / want); img = img.crop((0, (sh - nh) // 2, sw, (sh - nh) // 2 + nh))
    img = img.resize((w, h), Image.LANCZOS)
    if fmt == FMT_RGB888:
        return img.tobytes()  # R, G, B per pixel
    return rgb565_bytes(img, byteorder)


# --- selftest ----------------------------------------------------------------


LAST_ID_FILE = Path(tempfile.gettempdir()) / "np_send_last_track_id"


def resolve_track_id(explicit, has_track, state_file=LAST_ID_FILE, now=None):
    """Pick the track id for this run.

    The device rejects STATE/ART for any id that is not the current TRACK
    (NOT_CURRENT_TRACK), and HELLO with an unchanged nonce keeps the old
    track. So a run that sends STATE/ART WITHOUT a TRACK (--heartbeat or
    --art alone) must reuse the id the previous --track run announced; a
    fresh time-derived id there is guaranteed to be rejected every second.
    Returns (id, remember). A run that sends TRACK records its id.
    """
    if explicit:
        return explicit, True
    if not has_track:
        try:
            v = int(Path(state_file).read_text().strip())
            if v:
                return v, False
        except (OSError, ValueError):
            pass
    t = int(time.time() if now is None else now)
    return (t & 0x7FFFFFFF) or 1, True


def _selftest_ids() -> int:
    import tempfile as _tf
    with _tf.TemporaryDirectory() as d:
        f = Path(d) / "id"
        a, rem = resolve_track_id(None, True, f, now=1000)
        f.write_text(str(a))
        b, _ = resolve_track_id(None, False, f, now=2000)  # heartbeat-only run later
        c, _ = resolve_track_id(None, True, f, now=3000)   # new --track run: new id
        d_, _ = resolve_track_id(77, False, f, now=4000)   # explicit wins
        e, _ = resolve_track_id(None, False, Path(d) / "none", now=5000)  # no history: fresh
        ok = (a, b, c, d_, e) == (1000, 1000, 3000, 77, 5000) and rem
    print(f"{'ok  ' if ok else 'FAIL'} heartbeat/art-only runs reuse the last TRACK id")
    return 0 if ok else 1


def selftest() -> int:
    cases = {
        "put-hello": enc_hello(0xDEADBEEF, "Mac"),
        "put-track": enc_track(1, 1, "Song", "Band"),
        "put-track-utf8": enc_track(2, 0, "Café 日本", "Ångström"),
        "put-state-playing": enc_state(1, 2, 1000, 5000, 200000),
        "put-state-paused": enc_state(1, 3, 0, 5000, 200000),
        "put-art-begin": enc_art_begin(1, 9, 160, 160, 1),
        "put-art-begin-888": enc_art_begin(1, 9, 160, 160, 2),
        "reject-art-format-0": enc_art_begin(1, 9, 160, 160, 0),
        "reject-art-format-3": enc_art_begin(1, 9, 160, 160, 3),
        "reject-art-size-888": enc_art_begin(1, 9, 240, 240, 2),
        "put-art-end": enc_art_end(9),
        "put-art-none": enc_art_none(1),
        "put-clear": enc_clear(0),
    }
    bad = 0
    for name, got in cases.items():
        want = (FIXTURE_DIR / f"{name}.bin").read_bytes()
        ok = got == want
        bad += not ok
        print(f"{'ok  ' if ok else 'FAIL'} {name} ({len(got)} B)" + ("" if ok else f"\n  got  {got.hex()}\n  want {want.hex()}"))
    # status decoder: must parse the fixture and agree with the documented layout
    st = decode_status((FIXTURE_DIR / "status-v1.bin").read_bytes())
    exp = dict(np_proto=1, len=58, art=(160, 160), chunk_len=2048, lease_ms=3000, heartbeat_ms=1000, max_text_bytes=128, face=(320, 240))
    sok = all(st[k] == v for k, v in exp.items())
    bad += not sok
    sok = sok and st["art_format_pref"] is None and choose_art_format(st) == FMT_RGB565
    print(f"{'ok  ' if sok else 'FAIL'} status-v1 decode (old firmware: 565)")
    v2 = decode_status((FIXTURE_DIR / "status-v2.bin").read_bytes())
    exp2 = dict(len=60, art=(160, 160), art_format=1, art_format_pref=2, art_formats_mask=0b110, art_max_bytes=230400)
    ok2 = all(v2[k] == v for k, v in exp2.items()) and choose_art_format(v2) == FMT_RGB888 \
        and choose_art_format(v2, "565") == FMT_RGB565
    bad += not ok2
    print(f"{'ok  ' if ok2 else 'FAIL'} status-v2 decode")
    print(format_status(v2))
    # errors fixtures are device-side rejects; just confirm they exist and the encoder can't make them by accident
    errs = sorted(p.name for p in FIXTURE_DIR.glob("err-*.bin"))
    print(f"(info) {len(errs)} err-*.bin fixtures present; device-reject cases, not produced by this encoder")
    bad += _selftest_ids()
    print("SELFTEST " + ("PASS" if not bad else f"FAIL ({bad})"))
    return 1 if bad else 0


# --- transport ---------------------------------------------------------------


class Dry:
    """Prints the control transfers; GET_STATUS answers with the status-v2 fixture."""

    def get_status(self) -> bytes:
        print(f"CTRL IN  bm={BM_IN:#04x} bReq={REQ_GET_STATUS:#04x} wValue=0 wIndex={ITF_NUM_NOWPLAYING} wLength={STATUS_READ_LEN}")
        return (FIXTURE_DIR / "status-v2.bin").read_bytes()

    def put(self, data: bytes) -> None:
        print(f"CTRL OUT bm={BM_OUT:#04x} bReq={REQ_PUT:#04x} wValue=0 wIndex={ITF_NUM_NOWPLAYING} len={len(data)} data={data.hex()}")

    def chunk(self, idx: int, data: bytes) -> None:
        print(f"CTRL OUT bm={BM_OUT:#04x} bReq={REQ_ART_CHUNK:#04x} wValue={idx} wIndex={ITF_NUM_NOWPLAYING} len={len(data)}")


class Usb:
    def __init__(self, vid, pid):
        try:
            import usb.core, usb.backend.libusb1  # noqa: E401
        except ImportError:
            sys.exit("pyusb is not installed. Run: pip3 install pyusb (venv recommended; also brew install libusb)")
        backend = None
        for lib in (None, "/opt/homebrew/lib/libusb-1.0.dylib", "/usr/local/lib/libusb-1.0.dylib"):
            backend = usb.backend.libusb1.get_backend(**({} if lib is None else {"find_library": lambda _p, l=lib: l}))
            if backend:
                break
        if backend is None:
            sys.exit("No libusb backend found. Try: brew install libusb")
        self.dev = usb.core.find(idVendor=vid, idProduct=pid, backend=backend)
        if self.dev is None:
            sys.exit(f"device {vid:#06x}:{pid:#06x} not found")

    def get_status(self) -> bytes:
        return bytes(self.dev.ctrl_transfer(BM_IN, REQ_GET_STATUS, 0, ITF_NUM_NOWPLAYING, STATUS_READ_LEN, timeout=1000))

    def put(self, data: bytes) -> None:
        self.dev.ctrl_transfer(BM_OUT, REQ_PUT, 0, ITF_NUM_NOWPLAYING, data, timeout=1000)

    def chunk(self, idx: int, data: bytes) -> None:
        self.dev.ctrl_transfer(BM_OUT, REQ_ART_CHUNK, idx, ITF_NUM_NOWPLAYING, data, timeout=1000)


def send_art(t, path: str, track_id: int, xfer_id: int, byteorder: str, dry: bool, requested: str = "auto") -> None:
    st = decode_status(t.get_status())
    w, h = st["art"]
    if (w, h) == (0, 0):
        print("device wants no art (art 0x0); sending ART_NONE")
        t.put(enc_art_none(track_id))
        return
    fmt = choose_art_format(st, requested)
    data = load_art(path, w, h, byteorder, fmt)
    n = st["chunk_len"]
    print(f"art {w}x{h} format {fmt} ({len(data)} B, {(len(data) + n - 1) // n} chunks)")
    t.put(enc_art_begin(track_id, xfer_id, w, h, fmt))
    if not dry:
        for _ in range(50):  # poll until receiving/rejected
            s = decode_status(t.get_status())
            if s["rx_xfer_id"] == xfer_id and s["rx_state"] in (1, 3):
                break
            time.sleep(0.01)
        if s["rx_state"] != 1:
            sys.exit(f"ART_BEGIN not accepted: {format_status(s)}")
    for i in range(0, len(data), n):
        t.chunk(i // n, data[i:i + n])
    t.put(enc_art_end(xfer_id))
    if not dry:
        for _ in range(100):
            s = decode_status(t.get_status())
            if s["rx_state"] in (2, 3):
                break
            time.sleep(0.01)
        print(f"art result: {RX_STATES[s['rx_state']]} err {ERRORS[s['rx_error']]}")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--vid", type=lambda s: int(s, 0), default=DEFAULT_VID)
    ap.add_argument("--pid", type=lambda s: int(s, 0), default=DEFAULT_PID)
    ap.add_argument("--selftest", action="store_true", help="encode all messages, compare to fixtures; no USB")
    ap.add_argument("--dry-run", action="store_true", help="print control transfers instead of issuing them")
    ap.add_argument("--status", action="store_true")
    ap.add_argument("--track", nargs=2, metavar=("TITLE", "ARTIST"))
    ap.add_argument("--duration", type=float, default=0.0, help="seconds (0 = unknown/live)")
    ap.add_argument("--position", type=float, default=0.0, help="seconds")
    ap.add_argument("--state", choices=["playing", "paused", "stopped"], default="playing")
    ap.add_argument("--track-id", type=int, default=None, help="default: derived from time")
    ap.add_argument("--art", metavar="FILE")
    ap.add_argument("--art-format", choices=["auto", "565", "888"], default="auto",
                    help="auto = the device's preference (565 on old firmware)")
    ap.add_argument("--art-byteorder", choices=["little", "big"], default="little",
                    help="RGB565 u16 byte order (device reads &[u16]; little matches Cortex-M)")
    ap.add_argument("--clear", action="store_true")
    ap.add_argument("--reason", type=int, choices=[0, 1, 2], default=0)
    ap.add_argument("--heartbeat", type=int, metavar="N")
    ap.add_argument("--demo", action="store_true")
    a = ap.parse_args()

    if a.selftest:
        return selftest()
    if not any([a.status, a.track, a.art, a.clear, a.heartbeat, a.demo]):
        ap.error("nothing to do")

    t = Dry() if a.dry_run else Usb(a.vid, a.pid)
    tid, remember = resolve_track_id(a.track_id, bool(a.track))
    if not a.track and (a.heartbeat or a.art) and not a.track_id:
        print(f"(info) no --track this run: using track id {tid} ({'last TRACK sent' if not remember else 'no history, fresh; expect NOT_CURRENT_TRACK'})")
    if remember and a.track and not a.dry_run:
        try:
            LAST_ID_FILE.write_text(str(tid))
        except OSError:
            pass
    ms = lambda s: int(s * 1000)
    ps = PLAY_STATES[a.state]
    rate = 1000 if a.state == "playing" else 0

    def state_msg(track_id, pos, dur, state=ps, r=rate):
        return enc_state(track_id, state, r, ms(pos), ms(dur))

    if a.status:
        print(format_status(decode_status(t.get_status())))
    if a.track or a.art or a.heartbeat or a.demo:
        t.put(enc_hello(0xC0FFEE01, "np_send"))
    if a.track:
        t.put(enc_track(tid, 1 if a.art else 0, *a.track))
        t.put(state_msg(tid, a.position, a.duration))
    if a.art:
        send_art(t, a.art, tid, 1, a.art_byteorder, a.dry_run, a.art_format)
    if a.heartbeat:
        pos = a.position
        for i in range(a.heartbeat):
            t.put(state_msg(tid, pos, a.duration))
            if not a.dry_run:
                time.sleep(1)
            pos += 1 if a.state == "playing" else 0
    if a.clear:
        t.put(enc_clear(a.reason))
    if a.demo:
        tracks = [("Song", "Band", 200), ("Café 日本", "Ångström", 95), ("Live Stream", "Radio", 0)]
        for n, (title, artist, dur) in enumerate(tracks, 1):
            t.put(enc_track(n, 0, title, artist))
            for sec in range(3):
                t.put(state_msg(n, sec, dur, 2, 1000))
                if not a.dry_run:
                    time.sleep(1)
            t.put(state_msg(n, 3, dur, 3, 0))
        t.put(enc_clear(0))
    return 0


if __name__ == "__main__":
    sys.exit(main())
