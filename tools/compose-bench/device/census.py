#!/usr/bin/env python3
"""CENSUS variant (bead pico-link-rkjz): per scene 2 x (CENSUS CLR, timing pass (tick off) then RBENCH 6 + CENSUS DUMP x2).
usage: census.py <out.log> [console command ...]

Extra arguments are console commands sent once before the first scene
(e.g. "C1SYN 1500 4500" for the synthetic core-1 load, bead pico-link-naq0).

Drives the section 5 protocol of .planning/design/2026-12-10-compose-speed.md
over the CDC bulk endpoints (pyusb; never a tty): Home after boot (discarded),
menu, Settings, Headphones, Home again, `RBENCH 15` on each. A marker line
`@@ scene <name>` precedes each RBENCH so analyze.py can group frames by scene
and by sequence number. One tool on the bus: do not run beside cdc_reader.py.
"""
import sys, time
import usb.core, usb.util

N = 15
# (settle seconds, scene name, nav commands before the bench)
SCHED = [
    (3.0, "home_boot", []),
    (4.0, "menu", ["NAV Y"]),
    (4.0, "settings", ["NAV DOWN", "NAV DOWN", "NAV SELECT"]),
    (4.0, "headphones", ["NAV BACK", "NAV BACK", "NAV SELECT"]),
    (4.0, "home", ["NAV BACK"]),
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

    for cmd in sys.argv[2:]:
        send(cmd)
        pump(0.5)
    for settle, scene, navs in SCHED:
        for cmd in navs:
            pump(0.6)
            send(cmd)
        pump(settle)
        out.write(f"\n@@ scene {scene}\n".encode())
        send("CENSUS TICK 0")
        pump(0.3)
        out.write(f"\n@@ rep {scene} timing\n".encode())
        send("RBENCH 15")
        pump(3.0)
        send("CENSUS TICK 1")
        pump(0.3)
        for rep in range(2):
            send("CENSUS CLR")
            pump(0.3)
            out.write(f"\n@@ rep {scene} {rep}\n".encode())
            send("RBENCH 6")
            pump(2.0)
            for dmp in range(2):
                send("CENSUS DUMP")
                pump(6.0)
    pump(2.0)
finally:
    usb.util.release_interface(dev, 3)
    out.close()
