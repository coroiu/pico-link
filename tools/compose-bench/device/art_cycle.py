#!/usr/bin/env python3
"""Tear/impression rig (bead pico-link-3er9): cycle distinct album arts on the panel.

Every --interval seconds sends TRACK + STATE + ART (np protocol, iface 7, via
tools/usb-console/np_send.py's encoders/transport), cycling N arts: black/white
vertical bars, horizontal bars, checker, colour ramp, two album-like images.
STATE is re-sent at 1 Hz between art changes so the device lease does not expire.
Ctrl-C stops cleanly (leaves the last art up; add --clear to clear on exit).

Refuses to run when pico-link-helper is running or iface 7 is busy (EACCES),
printing the holder. It never kills anything.

  art_cycle.py --list                 # write the arts as PNGs to --outdir, no USB
  art_cycle.py --dry-run --count 2    # print the control transfers, no USB, no wait
  art_cycle.py --selftest             # loopback test of the sequence, no USB
  art_cycle.py                        # run until Ctrl-C (interval 5 s)
Needs Pillow + pyusb (use the venv from np_send.py's error text if missing).
"""
import argparse, os, subprocess, sys, tempfile, time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[2] / "tools" / "usb-console"))
import np_send as np  # noqa: E402

try:
    from PIL import Image, ImageDraw
except ImportError:
    Image = None


def _need_pil():
    if Image is None:
        sys.exit("Pillow not installed (use a venv: python3 -m venv ~/.venvs/np && ~/.venvs/np/bin/pip install pillow pyusb)")


def make_arts(w, h):
    """Return [(name, PIL.Image)] at exactly w x h (so np_send's resize is the identity)."""
    _need_pil()
    arts = []
    im = Image.new("RGB", (w, h)); d = ImageDraw.Draw(im)
    for x in range(0, w, 8):
        d.rectangle([x, 0, x + 3, h], fill=(255, 255, 255))
    arts.append(("vbars", im))
    im = Image.new("RGB", (w, h)); d = ImageDraw.Draw(im)
    for y in range(0, h, 8):
        d.rectangle([0, y, w, y + 3], fill=(255, 255, 255))
    arts.append(("hbars", im))
    im = Image.new("RGB", (w, h)); d = ImageDraw.Draw(im)
    for y in range(0, h, 16):
        for x in range(0, w, 16):
            if ((x // 16) + (y // 16)) % 2 == 0:
                d.rectangle([x, y, x + 15, y + 15], fill=(255, 255, 255))
    arts.append(("checker", im))
    # colour ramp: hue across, brightness down
    im = Image.new("RGB", (w, h))
    hsv = Image.new("HSV", (w, h))
    px = hsv.load()
    for y in range(h):
        for x in range(w):
            px[x, y] = (x * 255 // max(w - 1, 1), 255, 255 - y * 200 // max(h - 1, 1))
    arts.append(("ramp", hsv.convert("RGB")))
    # album-like 1: sunset gradient, big disc, title band
    im = Image.new("RGB", (w, h)); px = im.load()
    for y in range(h):
        t = y / (h - 1)
        for x in range(w):
            px[x, y] = (int(250 - 190 * t), int(90 + 20 * t), int(60 + 150 * t))
    d = ImageDraw.Draw(im)
    d.ellipse([w * .2, h * .15, w * .8, h * .75], fill=(255, 214, 90))
    d.rectangle([0, int(h * .8), w, h], fill=(20, 16, 40))
    d.text((8, int(h * .86)), "SUNSET DRIVE", fill=(255, 255, 255))
    arts.append(("album-sunset", im))
    # album-like 2: teal/dark with concentric rings
    im = Image.new("RGB", (w, h), (8, 24, 32)); d = ImageDraw.Draw(im)
    cx, cy = w / 2, h / 2
    for i, r in enumerate(range(int(min(w, h) * .48), 4, -12)):
        c = (0, 90 + (i * 9) % 140, 120 + (i * 13) % 120) if i % 2 == 0 else (240, 240, 230)
        d.ellipse([cx - r, cy - r, cx + r, cy + r], fill=c)
    d.text((8, 8), "CONCENTRIC", fill=(255, 255, 255))
    arts.append(("album-rings", im))
    return arts


def find_holders():
    """Processes that may hold iface 7. Informational; never killed."""
    out = subprocess.run(["ps", "-axo", "pid=,command="], capture_output=True, text=True).stdout
    me = os.getpid()
    hits = []
    for ln in out.splitlines():
        pid, _, cmd = ln.strip().partition(" ")
        if not pid.isdigit() or int(pid) == me:
            continue
        low = cmd.lower()
        if "pico-link-helper" in low or "pico_link_helper" in low:
            hits.append((int(pid), "pico-link-helper", cmd[:120]))
    return hits


def preflight(t):
    holders = find_holders()
    if holders:
        for pid, kind, cmd in holders:
            print(f"BUSY: {kind} running as pid {pid}: {cmd}", file=sys.stderr)
        sys.exit("refusing: stop the helper yourself (e.g. `brew services stop pico-link-helper` or quit it); I never kill it.")
    try:
        return np.decode_status(t.get_status())
    except Exception as e:  # usb.core.USBError et al
        en = getattr(e, "errno", None)
        if en in (13, 16):
            sys.exit(f"refusing: iface 7 busy ({e}). Holder is not visible to ps: close the Chrome web-companion tab (WebUSB) and any np_send/cdc tool.")
        sys.exit(f"status read failed: {e}")


class Loopback:
    """Fake device for --selftest: records PUT messages and chunks, answers status."""
    def __init__(self):
        self.puts, self.chunks, self.rx = [], [], 0
        self.base = bytearray((np.FIXTURE_DIR / "status-v2.bin").read_bytes())
    def get_status(self):
        return bytes(self.base)
    def put(self, data): self.puts.append(bytes(data))
    def chunk(self, i, data): self.chunks.append((i, bytes(data)))


def send_cycle(t, idx, art_path, name, interval, dry, fmt, byteorder, sleep=time.sleep, dur=200):
    tid = int(time.time()) & 0x7FFFFFFF or 1
    t0 = time.time()
    t.put(np.enc_track(tid, 1, f"Cycle {idx + 1}: {name}", "Tear test"))
    t.put(np.enc_state(tid, 2, 1000, 0, dur * 1000))
    np.send_art(t, art_path, tid, (idx % 60000) + 1, byteorder, dry, fmt)
    # host clock, TRACK put -> device reported art committed (includes the transfer)
    print(f"  TRACK->art committed: {(time.time() - t0) * 1000:.0f} ms", flush=True)
    pos = 0
    for _ in range(max(int(interval), 1)):
        sleep(1)
        pos += 1
        t.put(np.enc_state(tid, 2, 1000, pos * 1000, dur * 1000))
    return tid


def selftest():
    """Loopback: no USB. Checks art sizes, encoder output and the cycle order."""
    _need_pil()
    st = np.decode_status((np.FIXTURE_DIR / "status-v2.bin").read_bytes())
    w, h = st["art"]
    arts = make_arts(w, h)
    assert len(arts) == 6 and all(im.size == (w, h) for _, im in arts), "art sizes"
    # bars really are pure black/white (tear-visible)
    for name in ("vbars", "hbars", "checker"):
        cols = set(dict(arts)[name].getdata())
        assert cols == {(0, 0, 0), (255, 255, 255)}, (name, cols)
    for fmt in (np.FMT_RGB565, np.FMT_RGB888):
        with tempfile.TemporaryDirectory() as td:
            p = Path(td) / "a.png"; arts[0][1].save(p)
            data = np.load_art(str(p), w, h, "little", fmt)
            assert len(data) == w * h * (2 if fmt == np.FMT_RGB565 else 3), (fmt, len(data))
            if fmt == np.FMT_RGB888:
                assert data[:3] == b"\xff\xff\xff" and data[3 * 4:3 * 4 + 3] == b"\x00\x00\x00"
            else:
                assert data[:2] == b"\xff\xff"
    # sequence through the real send_cycle; dry=True skips send_art's device polling
    t = Loopback()
    with tempfile.TemporaryDirectory() as td:
        for i, (name, im) in enumerate(arts):
            p = Path(td) / f"{name}.png"; im.save(p)
            import io, contextlib
            with contextlib.redirect_stdout(io.StringIO()):
                send_cycle(t, i, str(p), name, 2, True, "auto", "little", sleep=lambda s: None)
    kinds = [m[1] for m in t.puts]
    # per cycle: TRACK, STATE, ART_BEGIN, ART_END, STATE x2
    exp = [np.MSG_TRACK, np.MSG_STATE, np.MSG_ART_BEGIN, np.MSG_ART_END, np.MSG_STATE, np.MSG_STATE] * 6
    assert kinds == exp, kinds
    assert len(t.chunks) >= 6, "chunks sent"
    print(f"selftest OK: 6 arts at {w}x{h}, {len(t.puts)} PUTs, {len(t.chunks)} chunks")
    return 0


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--interval", type=float, default=5.0, help="seconds between art changes (default 5)")
    ap.add_argument("--count", type=int, default=0, help="stop after N art changes (default: until Ctrl-C)")
    ap.add_argument("--art-format", choices=["auto", "565", "888"], default="auto")
    ap.add_argument("--outdir", default=None, help="where to write the generated PNGs (default: temp dir)")
    ap.add_argument("--list", action="store_true", help="write the arts as PNGs and exit (no USB)")
    ap.add_argument("--dry-run", action="store_true", help="print control transfers, no USB, no waiting")
    ap.add_argument("--selftest", action="store_true", help="loopback test, no USB")
    ap.add_argument("--clear", action="store_true", help="send CLEAR on exit")
    ap.add_argument("--vid", type=lambda s: int(s, 0), default=np.DEFAULT_VID)
    ap.add_argument("--pid", type=lambda s: int(s, 0), default=np.DEFAULT_PID)
    a = ap.parse_args()
    if a.selftest:
        return selftest()
    if a.interval < 1:
        ap.error("--interval must be >= 1")

    t = np.Dry() if (a.dry_run or a.list) else np.Usb(a.vid, a.pid)
    st = np.decode_status(t.get_status()) if (a.dry_run or a.list) else preflight(t)
    w, h = st["art"]
    if (w, h) == (0, 0):
        sys.exit("device reports art 0x0 (no art wanted by this firmware/layout)")
    outdir = Path(a.outdir) if a.outdir else Path(tempfile.mkdtemp(prefix="art_cycle_"))
    outdir.mkdir(parents=True, exist_ok=True)
    arts = make_arts(w, h)
    paths = []
    for name, im in arts:
        p = outdir / f"{name}.png"; im.save(p); paths.append((name, str(p)))
    print(f"{len(paths)} arts at {w}x{h} in {outdir}")
    if a.list:
        return 0
    t.put(np.enc_hello(0xC0FFEE02, "art_cycle"))
    n = 0
    try:
        while not a.count or n < a.count:
            name, p = paths[n % len(paths)]
            print(f"[{time.strftime('%H:%M:%S')}] cycle {n + 1}: {name}", flush=True)
            send_cycle(t, n, p, name, a.interval, a.dry_run, a.art_format, "little",
                       sleep=(lambda s: None) if a.dry_run else time.sleep)
            n += 1
    except KeyboardInterrupt:
        print(f"\nstopped after {n} cycles (Ctrl-C)")
    if a.clear:
        t.put(np.enc_clear(0))
    return 0


if __name__ == "__main__":
    sys.exit(main())
