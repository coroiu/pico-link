#!/usr/bin/env python3
"""usage: measure_toast.py <out.log>

T6 (pico-link-h8zz): volume-toast frames on real, unforced frames. Uses the
debug-remote `RBLOG 1` (rb: line per real frame, b=2) and `VOLEV <lvl> <mute>
<src>` (pushes Event::VolumeChanged). Per scene: navigate, prime a first
reading (never toasts), then step buckets. Markers `@@ step <scene> <name>`
and a sidecar <out>.idx of (monotonic time, byte offset) per read chunk.
CDC bulk via pyusb only; one tool on the bus.
"""
import sys, time
import usb.core, usb.util

SCENES = [  # (scene, nav commands from the previous scene)
    ("menu", ["NAV Y"]),
    ("settings", ["NAV DOWN", "NAV DOWN", "NAV SELECT"]),
    ("headphones", ["NAV BACK", "NAV BACK", "NAV SELECT"]),
]
devs = list(usb.core.find(find_all=True, idVendor=0x2E8A, idProduct=0x000C))
if len(devs) != 1:
    sys.exit(f"STOP: {len(devs)} devices")
dev = devs[0]
usb.util.claim_interface(dev, 3)
out = open(sys.argv[1], "wb")
idx = open(sys.argv[1] + ".idx", "w")
try:
    cfg = dev.get_active_configuration()[(3, 0)]
    ep_in = next(e for e in cfg if usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_IN)
    ep_out = next(e for e in cfg if usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_OUT)

    def pump(seconds):
        end = time.time() + seconds
        while time.time() < end:
            try:
                b = bytes(ep_in.read(512, timeout=20))
            except usb.core.USBTimeoutError:
                continue
            idx.write(f"{time.monotonic():.4f} {out.tell()}\n")
            out.write(b)

    def mark(s):
        out.write(f"\n@@ {s}\n".encode())
        idx.write(f"{time.monotonic():.4f} {out.tell()} MARK {s}\n")

    def send(cmd):
        ep_out.write((cmd + "\n").encode())
        mark(f"send {cmd}")

    pump(3.0)
    send("RBLOG 1")
    for scene, navs in SCENES:
        for c in navs:
            pump(0.6)
            send(c)
        pump(4.0)
        mark(f"step {scene} baseline_idle")
        pump(1.0)
        send("VOLEV 50 0 1"); pump(2.0)  # first reading: never toasts
        mark(f"step {scene} single")
        send("VOLEV 56 0 1"); pump(3.0)
        mark(f"step {scene} burst10")
        for i in range(10):
            send(f"VOLEV {57 + i} 0 1"); pump(0.1)
        pump(3.0)
        mark(f"step {scene} mute")
        send("VOLEV 66 1 1"); pump(3.0)
        mark(f"step {scene} unmute")
        send("VOLEV 66 0 1"); pump(3.0)
        mark(f"step {scene} zero")
        send("VOLEV 0 0 1"); pump(3.0)
        mark(f"step {scene} back50")
        send("VOLEV 50 0 1"); pump(3.0)
        mark(f"step {scene} end")
    # forced full frames for baseline comparison on the last scene
    send("RBLOG 0"); send("RBENCH 15"); pump(3.0)
    mark("step headphones_forced_end")
finally:
    usb.util.release_interface(dev, 3)
    out.close(); idx.close()
