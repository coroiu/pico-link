#!/usr/bin/env python3
"""Bench driver for ESP32 updater mode (bead pico-link-zj1c.14, ESP-2).

Normal firmware: `info` (GET_INFO features), `enter` (iface-6 ENTER_ESP_UPDATER).
Updater mode (single vendor interface 0, bcdDevice 0x0200): `desc`, `status`,
`set-ui PHASE PCT [TEXT]`, `exit`, `poll SECONDS`. All control transfers; no tty,
no CDC, no interface claim. Wire layout: firmware/src/esp_updater_logic.h.

One USB tool on the bus at a time.
"""
import struct
import sys
import time

import usb.backend.libusb1
import usb.core
import usb.util

VID, PID = 0x2E8A, 0x000C
OUT, IN = 0x21, 0xA1  # CLASS | INTERFACE
CFG_ITF = 6
REQ_GET_INFO, REQ_ENTER = 0x04, 0x0A
ENTER_WVALUE = 0x4553
REQ_STATUS, REQ_SET_UI, REQ_EXIT = 0x01, 0x02, 0x03
STATUS_FMT = "<BBBBBBHIIIII"
PHASES = ["ready", "checking", "writing", "verifying", "done", "failed"]


def backend():
    for lib in (None, "/opt/homebrew/lib/libusb-1.0.dylib"):
        b = usb.backend.libusb1.get_backend(find_library=(lambda _p, l=lib: l)) if lib else usb.backend.libusb1.get_backend()
        if b:
            return b
    sys.exit("no libusb backend")


def find():
    devs = list(usb.core.find(find_all=True, idVendor=VID, idProduct=PID, backend=backend()))
    if len(devs) != 1:
        sys.exit(f"expected exactly one {VID:04x}:{PID:04x}, found {len(devs)}")
    return devs[0]


def wait_for(pred, timeout, what):
    end = time.time() + timeout
    while time.time() < end:
        try:
            devs = list(usb.core.find(find_all=True, idVendor=VID, idProduct=PID, backend=backend()))
            if len(devs) == 1 and pred(devs[0]):
                return devs[0]
        except Exception:
            pass
        time.sleep(0.25)
    sys.exit(f"timeout waiting for {what}")


def desc(dev):
    cfg = dev.get_active_configuration()
    itfs = [(i.bInterfaceNumber, i.bInterfaceClass, i.bInterfaceSubClass, i.bInterfaceProtocol, i.bNumEndpoints) for i in cfg]
    prod = usb.util.get_string(dev, dev.iProduct)
    ser = usb.util.get_string(dev, dev.iSerialNumber)
    print(f"bcdDevice={dev.bcdDevice:#06x} product={prod!r} serial={ser} bNumInterfaces={cfg.bNumInterfaces} "
          f"bLength-total={cfg.wTotalLength}")
    for i in itfs:
        print("  interface %d class=%#x sub=%#x proto=%#x eps=%d" % i)
    return itfs


def status(dev):
    raw = bytes(dev.ctrl_transfer(IN, REQ_STATUS, 0, 0, 64))
    f = struct.unpack(STATUS_FMT, raw)
    names = "ver phase last_error flags ui_pct ui_text reserved uptime_ms idle_ms timeout_ms requests chip_magic".split()
    d = dict(zip(names, f))
    d["phase"] = f"{d['phase']}({PHASES[d['phase']] if d['phase'] < len(PHASES) else '?'})"
    print(len(raw), "bytes", d)
    return d


def main():
    cmd = sys.argv[1] if len(sys.argv) > 1 else "desc"
    dev = find()
    if cmd == "desc":
        desc(dev)
    elif cmd == "info":
        raw = bytes(dev.ctrl_transfer(IN, REQ_GET_INFO, 0, CFG_ITF, 64))
        print(len(raw), "bytes; info_ver", raw[0], "features", hex(raw[-1]) if len(raw) >= 54 else "n/a")
    elif cmd == "enter":
        dev.ctrl_transfer(OUT, REQ_ENTER, ENTER_WVALUE, CFG_ITF, None)
        print("ENTER_ESP_UPDATER accepted")
        d = wait_for(lambda x: x.bcdDevice == 0x0200, 20, "updater-mode enumeration")
        desc(d)
    elif cmd == "enter-bad":
        # wrong wValue must stall
        try:
            dev.ctrl_transfer(OUT, REQ_ENTER, 0x1234, CFG_ITF, None)
            sys.exit("FAIL: bad wValue was accepted")
        except usb.core.USBError as e:
            print("bad wValue refused:", e)
    elif cmd == "status":
        status(dev)
    elif cmd == "set-ui":
        phase, pct = int(sys.argv[2]), int(sys.argv[3])
        text = int(sys.argv[4]) if len(sys.argv) > 4 else 0
        dev.ctrl_transfer(OUT, REQ_SET_UI, 0, 0, bytes([phase, pct, text]))
        status(dev)
    elif cmd == "bad":
        # expected stalls: unknown request, reserved proxy request, bad SET_UI length
        for name, rt, req, data in (("unknown 0x7f", IN, 0x7F, 8), ("STRAPS 0x10", OUT, 0x10, b"\x00"),
                                    ("ROM_RESP 0x12", IN, 0x12, 8), ("SET_UI len 2", OUT, REQ_SET_UI, b"\x00\x00")):
            try:
                dev.ctrl_transfer(rt, req, 0, 0, data)
                print("FAIL: accepted", name)
            except usb.core.USBError as e:
                print("stalled as expected:", name, "-", e)
        try:  # out-of-range phase is accepted by the transfer but must not change the screen state
            dev.ctrl_transfer(OUT, REQ_SET_UI, 0, 0, bytes([9, 0, 0]))
        except usb.core.USBError as e:
            print("SET_UI phase 9 transfer error:", e)
        status(dev)
    elif cmd == "exit":
        dev.ctrl_transfer(OUT, REQ_EXIT, 0, 0, bytes([0]))
        print("EXIT accepted")
        d = wait_for(lambda x: x.bcdDevice != 0x0200, 20, "normal firmware enumeration")
        desc(d)
    elif cmd == "poll":
        end = time.time() + float(sys.argv[2])
        while time.time() < end:
            status(dev)
            time.sleep(1)
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
