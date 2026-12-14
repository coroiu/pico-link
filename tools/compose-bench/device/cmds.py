#!/usr/bin/env python3
"""usage: cmds.py <out.log> <seconds-after-each> <cmd>...

Sends each console command over the CDC bulk endpoints (pyusb, no tty) and
logs everything read, with an `@@ cmd` marker. One tool on the bus at a time.
"""
import sys, time
import usb.core, usb.util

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

    def pump(seconds):
        end = time.time() + seconds
        while time.time() < end:
            try:
                out.write(bytes(ep_in.read(512, timeout=100)))
            except usb.core.USBTimeoutError:
                pass

    pump(1.0)
    for cmd in sys.argv[3:]:
        ep_out.write((cmd + "\n").encode())
        out.write(f"\n@@ {cmd}\n".encode())
        pump(float(sys.argv[2]))
finally:
    usb.util.release_interface(dev, 3)
    out.close()
