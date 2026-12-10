#!/usr/bin/env python3
"""Tear/impression rig (bead pico-link-3er9): move the UI through scenes every --interval s.

For the PL_DEBUG_FORCE_565 variants (C/D/E) album art shows only the fallback aurora,
so the moving content is navigation: Home -> menu -> submenu k -> back, via the debug
remote (CDC bulk, pyusb; never a tty). Debug-remote builds only. Ctrl-C stops cleanly.

Default tour (one STEP per interval; a step is a comma list of NAV words):
  HOME(hold)  Y  |  UP*3,DOWN*k,SELECT (hold; submenu k)  |  BACK,BACK (Home) ... for k = 0..N-1
Override with --tour "Y;DOWN,SELECT;BACK,BACK" (steps separated by ';').
Measured 2026-12-10 on the panel: menu = Headphones, Effects, Settings; opens with the cursor on Effects; UP/DOWN clamp (no wrap); BACK BACK from a submenu returns Home.

  scene_cycle.py --dry-run --count 6   # print the commands, no USB
  scene_cycle.py                       # until Ctrl-C
One tool on the bus at a time (claims CDC-Data iface 3): do not run with cdc_reader/cdc_sender.
"""
import argparse, sys, time

NAV_OK = {"UP", "DOWN", "LEFT", "RIGHT", "SELECT", "BACK", "X", "Y", "CW", "CCW"}


def default_tour(items):
    steps = [[]]  # Home
    for k in range(items):
        steps.append(["Y"])                          # open menu
        steps.append(["UP"] * 3 + ["DOWN"] * k + ["SELECT"])  # menu cursor starts on item 2 and clamps (no wrap): UP*3 -> top, then DOWN*k
        steps.append(["BACK", "BACK"])               # back to Home
    return steps


def parse_tour(s):
    steps = []
    for st in s.split(";"):
        words = [w.strip().upper() for w in st.split(",") if w.strip()]
        for w in words:
            if w not in NAV_OK:
                raise SystemExit(f"bad NAV word {w!r}; allowed: {sorted(NAV_OK)}")
        steps.append(words)
    return steps


class Port:
    def __init__(self):
        import usb.core, usb.util
        devs = list(usb.core.find(find_all=True, idVendor=0x2E8A, idProduct=0x000C))
        if len(devs) != 1:
            sys.exit(f"STOP: {len(devs)} Pico Link devices")
        self.usb = usb
        self.dev = devs[0]
        try:
            usb.util.claim_interface(self.dev, 3)
        except usb.core.USBError as e:
            sys.exit(f"STOP: CDC-Data iface 3 busy ({e}); another tool (cdc_reader/cdc_sender/Chrome) holds it. Not killing anything.")
        cfg = self.dev.get_active_configuration()[(3, 0)]
        self.ep_in = next(e for e in cfg if usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_IN)
        self.ep_out = next(e for e in cfg if usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_OUT)

    def send(self, cmd):
        self.ep_out.write((cmd + "\n").encode())

    def drain(self, seconds):
        """Read and discard (keeps the device's CDC TX from backing up) for `seconds`."""
        end = time.time() + seconds
        while time.time() < end:
            try:
                self.ep_in.read(512, timeout=100)
            except self.usb.core.USBTimeoutError:
                pass

    def close(self):
        try:
            self.usb.util.release_interface(self.dev, 3)
            self.usb.util.dispose_resources(self.dev)
        except Exception:
            pass


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--interval", type=float, default=5.0)
    ap.add_argument("--count", type=int, default=0, help="stop after N steps (default until Ctrl-C)")
    ap.add_argument("--items", type=int, default=3, help="submenu entries (Headphones, Effects, Settings) for the default tour")
    ap.add_argument("--tour", help='custom tour, e.g. "Y;DOWN,SELECT;BACK,BACK"')
    ap.add_argument("--dry-run", action="store_true")
    a = ap.parse_args()
    if a.interval < 1:
        ap.error("--interval must be >= 1")
    steps = parse_tour(a.tour) if a.tour else default_tour(a.items)
    port = None if a.dry_run else Port()
    n = 0
    try:
        while not a.count or n < a.count:
            step = steps[n % len(steps)]
            print(f"[{time.strftime('%H:%M:%S')}] step {n % len(steps) + 1}/{len(steps)}: {' '.join(step) or '(hold)'}", flush=True)
            for w in step:
                if port:
                    port.send(f"NAV {w}")
                    port.drain(0.4)
                else:
                    print(f"  > NAV {w}")
            if port:
                port.drain(max(a.interval - 0.4 * len(step), 0.1))
            n += 1
    except KeyboardInterrupt:
        print(f"\nstopped after {n} steps (Ctrl-C)")
    finally:
        if port:
            port.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
