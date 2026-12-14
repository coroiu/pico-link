#!/usr/bin/env python3
"""usage: panel_proof.py <outprefix> [soak_seconds]

Panel proof for PL_SPI_MODE3 (bead pico-link-dv01): drives Home, menu, Settings,
Headphones over the CDC bulk endpoint (pyusb, never a tty), grabs a webcam still
of each scene (ffmpeg avfoundation), then runs RBENCH 15 per scene (same log
format as measure.py). With soak_seconds, keeps navigating and takes a still
every 60 s. One tool on the bus.
"""
import sys, time, subprocess
import usb.core, usb.util

prefix = sys.argv[1]
soak = int(sys.argv[2]) if len(sys.argv) > 2 else 0
SCHED = [("home", []), ("menu", ["NAV Y"]),
         ("settings", ["NAV DOWN", "NAV DOWN", "NAV SELECT"]),
         ("headphones", ["NAV BACK", "NAV BACK", "NAV SELECT"]),
         ("home2", ["NAV BACK"])]
devs = list(usb.core.find(find_all=True, idVendor=0x2E8A, idProduct=0x000C))
if len(devs) != 1:
    sys.exit(f"STOP: {len(devs)} devices")
dev = devs[0]
usb.util.claim_interface(dev, 3)
out = open(prefix + ".log", "wb")
cfg = dev.get_active_configuration()[(3, 0)]
ep_in = next(e for e in cfg if usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_IN)
ep_out = next(e for e in cfg if usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_OUT)

def pump(s):
    end = time.time() + s
    while time.time() < end:
        try: out.write(bytes(ep_in.read(512, timeout=100)))
        except usb.core.USBTimeoutError: pass
def send(c):
    ep_out.write((c + "\n").encode()); out.write(f"\n@@ {c}\n".encode())
def shot(name):
    subprocess.run(["ffmpeg", "-y", "-loglevel", "error", "-f", "avfoundation", "-framerate", "30",
                    "-video_size", "1920x1080", "-i", "0", "-frames:v", "20", "-update", "1",
                    f"{prefix}-{name}.png"], check=False)

pump(8.0)
for scene, navs in SCHED:
    for c in navs:
        pump(0.6); send(c)
    pump(2.5)
    shot(scene)
    out.write(f"\n@@ scene {scene}\n".encode()); send("RBENCH 15"); pump(3.0)
if soak:
    t0 = time.time(); i = 0
    cyc = ["NAV Y", "NAV DOWN", "NAV SELECT", "NAV BACK", "NAV BACK", "NAV SELECT", "NAV BACK"]
    nxt = 60
    while time.time() - t0 < soak:
        send(cyc[i % len(cyc)]); i += 1; pump(1.5)
        if time.time() - t0 >= nxt:
            shot(f"soak{nxt:04d}"); nxt += 60
    shot("soakend")
out.close()
