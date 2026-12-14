#!/usr/bin/env python3
"""usage: scene_art.py <outprefix>  -- art/toast/nav stills + 30fps clips (bead isko.21). CDC bulk via pyusb only."""
import sys, time, subprocess
import usb.core, usb.util
prefix = sys.argv[1]
devs = list(usb.core.find(find_all=True, idVendor=0x2E8A, idProduct=0x000C))
if len(devs) != 1: sys.exit(f"STOP: {len(devs)} devices")
dev = devs[0]; usb.util.claim_interface(dev, 3)
out = open(prefix + ".log", "wb")
cfg = dev.get_active_configuration()[(3, 0)]
ep_in = next(e for e in cfg if usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_IN)
ep_out = next(e for e in cfg if usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_OUT)
def pump(s):
    end = time.time() + s
    while time.time() < end:
        try: out.write(bytes(ep_in.read(512, timeout=50)))
        except usb.core.USBTimeoutError: pass
def send(c): ep_out.write((c + "\n").encode()); out.write(f"\n@@ {c}\n".encode())
FF = ["ffmpeg","-y","-loglevel","error","-f","avfoundation","-framerate","30","-video_size","1920x1080","-i","0"]
def shot(n): subprocess.run(FF + ["-frames:v","20","-update","1",f"{prefix}-{n}.png"])
def clip(n, secs): return subprocess.Popen(FF + ["-t",str(secs),f"{prefix}-{n}.mp4"])
pump(3.0)
shot("art-home")
send("RBENCH 15"); pump(3.0)
send("RBLOG 1"); pump(0.5)
send("VOLEV 50 0 1"); pump(2.0)
p = clip("toast", 6); pump(1.5)
send("VOLEV 64 0 1"); pump(1.0); shot("toast-still"); pump(2.0)
send("VOLEV 64 1 1"); pump(1.5)
p.wait()
send("VOLEV 30 0 1"); pump(3.5); shot("toast-after")
p = clip("nav", 8); pump(1.0)
for c in ["NAV Y","NAV DOWN","NAV DOWN","NAV UP","NAV DOWN","NAV BACK","NAV Y","NAV DOWN","NAV BACK"]:
    send(c); pump(0.7)
p.wait()
send("RBLOG 0"); pump(1.0)
out.close()
