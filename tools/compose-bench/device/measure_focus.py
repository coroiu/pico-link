#!/usr/bin/env python3
"""usage: measure_focus.py <out.log>

Focus-move render (bead pico-link-w45u): in the menu, RBLOG 1 then alternate
NAV DOWN / NAV UP 24 times, 1 s apart. Read the b=2 `rb:` lines with
analyze_focus.py. CDC bulk via pyusb only; one tool on the bus.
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

    def send(cmd):
        ep_out.write((cmd + "\n").encode())
        out.write(f"\n@@ {cmd}\n".encode())

    pump(3.0)
    send("NAV Y")
    pump(4.0)
    send("RBLOG 1")
    pump(1.0)
    for i in range(24):
        send("NAV DOWN" if i % 2 == 0 else "NAV UP")
        pump(1.0)
    send("RBLOG 0")
    pump(1.0)
finally:
    usb.util.release_interface(dev, 3)
    out.close()
