#!/usr/bin/env python3
"""usage: measure.py <out.log> ; drives scenes, captures console."""
import sys, time
import usb.core, usb.util
N = 15
SCHED = [  # (delay before, command)
    (3.0, f"RBENCH {N}"),
    (4.0, "NAV Y"), (1.5, f"RBENCH {N}"),
    (4.0, "NAV DOWN"), (0.5, "NAV DOWN"), (0.5, "NAV SELECT"), (1.5, f"RBENCH {N}"),
    (4.0, "NAV BACK"), (0.7, "NAV BACK"), (1.0, "NAV SELECT"), (1.5, f"RBENCH {N}"),
    (4.0, "NAV BACK"), (1.5, f"RBENCH {N}"),
    (4.0, None),
]
devs = list(usb.core.find(find_all=True, idVendor=0x2E8A, idProduct=0x000C))
if len(devs) != 1:
    sys.exit(f"STOP: {len(devs)} devices")
dev = devs[0]
usb.util.claim_interface(dev, 3)
out = open(sys.argv[1], "wb")
try:
    cfg = dev.get_active_configuration()[(3, 0)]
    ep_in = next(e for e in cfg if usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_IN)
    ep_out = next(e for e in cfg if usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_OUT)
    for delay, cmd in SCHED:
        t_end = time.time() + delay
        while time.time() < t_end:
            try:
                out.write(bytes(ep_in.read(512, timeout=100)))
            except usb.core.USBTimeoutError:
                pass
        if cmd:
            ep_out.write((cmd + "\n").encode())
            out.write(f"\n@@ {cmd}\n".encode())
finally:
    usb.util.release_interface(dev, 3)
    out.close()
