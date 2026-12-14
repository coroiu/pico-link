#!/usr/bin/env python3
"""Combined send-and-read CDC tool (bead pico-link-tq04).

One process claims the CDC-Data interface, reads for the whole duration, and
writes the given command lines after --send-after seconds. Use this instead of
running cdc_sender.py then cdc_reader.py: the firmware drops console output
while no reader is attached, so responses to a separate send are lost.

  python3 cdc_rw.py --duration 8 "PSRAM TEST" "UI DUMP"
  python3 cdc_rw.py --duration 5            # read only

A hard wall (--max-seconds, default --duration + 10) kills the process with
exit 75 if a USB call never returns, so the interface is not held forever.
"""
import argparse
import sys
import time

import usb.core
import usb.util

import hardwall


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("commands", nargs="*", help="raw protocol lines to send (LF appended)")
    ap.add_argument("--duration", type=float, default=6.0, help="total seconds to read")
    ap.add_argument("--send-after", type=float, default=2.0, help="seconds to read before sending")
    ap.add_argument("--delay", type=float, default=0.3, help="seconds between commands")
    ap.add_argument("--vid", type=lambda x: int(x, 0), default=0x2E8A)
    ap.add_argument("--pid", type=lambda x: int(x, 0), default=0x000C)
    ap.add_argument("--iface", type=int, default=3, help="CDC-Data interface number")
    ap.add_argument(
        "--max-seconds",
        type=float,
        default=None,
        help="hard wall-clock self-kill, exit 75 (default: --duration + 10; 0 disables)",
    )
    a = ap.parse_args(argv)
    hardwall.arm(a.duration + 10.0 if a.max_seconds is None else a.max_seconds)

    dev = usb.core.find(idVendor=a.vid, idProduct=a.pid)
    if dev is None:
        sys.exit("device not found")
    usb.util.claim_interface(dev, a.iface)
    try:
        cfg = dev.get_active_configuration()[(a.iface, 0)]
        ep_in = next(e for e in cfg if usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_IN)
        ep_out = next(e for e in cfg if usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_OUT)
        t0 = time.time()
        next_send = a.send_after
        pending = list(a.commands)
        while time.time() - t0 < a.duration:
            now = time.time() - t0
            if pending and now >= next_send:
                ep_out.write((pending.pop(0) + "\n").encode())
                next_send = now + a.delay
            try:
                sys.stdout.write(bytes(ep_in.read(512, timeout=100)).decode(errors="replace"))
                sys.stdout.flush()
            except usb.core.USBTimeoutError:
                pass
        if pending:
            print(f"cdc_rw: {len(pending)} command(s) not sent (duration too short)", file=sys.stderr)
    finally:
        usb.util.release_interface(dev, a.iface)


if __name__ == "__main__":
    main()
