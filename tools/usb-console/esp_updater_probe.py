#!/usr/bin/env python3
"""Bench driver for ESP32 updater mode (bead pico-link-zj1c.14, ESP-2).

ESP-3 proxy (custom board only): `straps 0|1`, `rom HEX` (one raw ROM packet, guarded
by the RP), `resp`, `sync`, `readreg [ADDR]`, `attach`, `md5 ADDR SIZE`, `precheck FILE`,
`refuse` (guard self-test, sends nothing the ROM may act on), `ident` (the whole read-only
bench sequence with pass/fail, ends with straps 0). Proxy jobs are OUT then poll ROM_RESP.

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
REQ_STRAPS, REQ_ROM_CMD, REQ_ROM_RESP, REQ_PRECHECK = 0x10, 0x11, 0x12, 0x13
RESP_STATE = ["none", "busy", "done", "FAIL"]
PX_ERR = {0: "ok", 1: "bad_length", 2: "op_not_allowed", 3: "bad_checksum", 4: "bad_arg", 5: "region",
          6: "no_precheck", 7: "first_block_mismatch", 8: "no_session", 9: "bad_seq", 10: "end_reboot_refused",
          11: "pc_length", 12: "pc_magic", 13: "pc_chip", 14: "pc_appdesc", 15: "pc_project", 16: "pc_baud",
          20: "rom_timeout", 21: "rom_bad_frame", 22: "rom_status", 23: "no_coprocessor", 24: "busy",
          25: "bad_straps"}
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


def rom_pkt(op, data=b"", csum=0):
    return struct.pack("<BBHI", 0, op, len(data), csum) + data


def poll_resp(dev, timeout=70.0):
    end = time.time() + timeout
    while time.time() < end:
        raw = bytes(dev.ctrl_transfer(IN, REQ_ROM_RESP, 0, 0, 4 + 160))
        state, err, ln = raw[0], raw[1], raw[2] | (raw[3] << 8)
        if state != 1:
            return state, err, raw[4:4 + ln]
        time.sleep(0.01)
    sys.exit("timeout polling ROM_RESP")


def px_job(dev, req, wvalue, data):
    dev.ctrl_transfer(OUT, req, wvalue, 0, data)
    return poll_resp(dev)


def rom(dev, op, data=b"", quiet=False):
    state, err, payload = px_job(dev, REQ_ROM_CMD, 0, rom_pkt(op, data))
    if not quiet:
        print(f"op {op:#04x}: {RESP_STATE[state]} err={PX_ERR.get(err, err)} resp={payload.hex()}")
    return state, err, payload


def straps(dev, mode):
    state, err, _ = px_job(dev, REQ_STRAPS, mode, None)
    print(f"straps {mode}: {RESP_STATE[state]} err={PX_ERR.get(err, err)}")
    return state == 2


SYNC = bytes([7, 7, 0x12, 0x20]) + b"\x55" * 32


def ident(dev):
    ok = True

    def expect(name, cond):
        nonlocal ok
        print(("PASS " if cond else "FAIL ") + name)
        ok = ok and cond

    expect("straps download", straps(dev, 1))
    st = 0
    for _ in range(10):
        st, _, _ = rom(dev, 0x08, SYNC)
        if st == 2:
            break
    expect("SYNC answered", st == 2)
    if st == 2:
        st, err, p = rom(dev, 0x0A, struct.pack("<I", 0x40001000))
        magic = struct.unpack_from("<I", p, 4)[0] if len(p) >= 8 else 0
        expect(f"chip magic {magic:#010x} == 0x00f01d83", st == 2 and magic == 0x00F01D83)
        d = status(dev)
        expect("STATUS.chip_magic filled", d["chip_magic"] == 0x00F01D83)
        st, _, _ = rom(dev, 0x0D, struct.pack("<II", 0, 0))
        expect("SPI_ATTACH", st == 2)
        st, _, p = rom(dev, 0x13, struct.pack("<IIII", 0x10000, 0x60000, 0, 0))
        print("md5 of 0x10000+0x60000 (compare to image sha: md5sum of the partition-sized read, see test script):",
              p[8:8 + 32].decode(errors="replace"))
        expect("SPI_FLASH_MD5 answered", st == 2)
    expect("straps normal", straps(dev, 0))
    print("RESULT", "PASS" if ok else "FAIL")
    return ok


def refuse(dev):
    """Guard self-test: every request must be refused by the RP (state FAIL, the named err)."""
    ok = True
    cases = [
        ("WRITE_REG", rom_pkt(0x09, struct.pack("<IIII", 0x3FF5A000, 1, 0xFFFFFFFF, 0)), 2),
        ("MEM_BEGIN", rom_pkt(0x05, struct.pack("<IIII", 16, 1, 16, 0x3FFE0000)), 2),
        ("CHANGE_BAUDRATE", rom_pkt(0x0F, struct.pack("<II", 460800, 0)), 2),
        ("FLASH_BEGIN at 0x0", rom_pkt(0x02, struct.pack("<IIII", 4096, 4, 1024, 0)), 5),
        ("FLASH_BEGIN at 0x300000", rom_pkt(0x02, struct.pack("<IIII", 4096, 4, 1024, 0x300000)), 5),
        ("FLASH_BEGIN app w/o precheck", rom_pkt(0x02, struct.pack("<IIII", 0x60000, 384, 1024, 0x10000)), 6),
        ("FLASH_DATA w/o session", rom_pkt(0x03, struct.pack("<IIII", 1024, 0, 0, 0) + b"\0" * 1024, 0xEF ^ 0), 8),
        ("FLASH_END reboot", rom_pkt(0x04, struct.pack("<I", 0)), 10),
    ]
    for name, pkt, want in cases:
        state, err, _ = px_job(dev, REQ_ROM_CMD, 0, pkt)
        # With the straps still untouched the RP answers bad_straps (25) before the guard: also a refusal.
        good = state == 3 and err in (want, 25)
        print(("PASS " if good else "FAIL ") + f"{name}: {RESP_STATE[state]} err={PX_ERR.get(err, err)}")
        ok = ok and good
    print("RESULT", "PASS" if ok else "FAIL")
    return ok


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
                                    ("unknown 0x14", OUT, 0x14, b"\x00"), ("SET_UI len 2", OUT, REQ_SET_UI, b"\x00\x00")):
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
    elif cmd == "straps":
        straps(dev, int(sys.argv[2]))
    elif cmd == "rom":
        raw = bytes.fromhex(sys.argv[2])
        state, err, p = px_job(dev, REQ_ROM_CMD, 0, raw)
        print(RESP_STATE[state], PX_ERR.get(err, err), p.hex())
    elif cmd == "resp":
        state, err, p = poll_resp(dev)
        print(RESP_STATE[state], PX_ERR.get(err, err), p.hex())
    elif cmd == "sync":
        rom(dev, 0x08, SYNC)
    elif cmd == "readreg":
        rom(dev, 0x0A, struct.pack("<I", int(sys.argv[2], 0) if len(sys.argv) > 2 else 0x40001000))
    elif cmd == "attach":
        rom(dev, 0x0D, struct.pack("<II", 0, 0))
    elif cmd == "md5":
        rom(dev, 0x13, struct.pack("<IIII", int(sys.argv[2], 0), int(sys.argv[3], 0), 0, 0))
    elif cmd == "precheck":
        blk = open(sys.argv[2], "rb").read(1024)
        state, err, _ = px_job(dev, REQ_PRECHECK, 0, blk)
        print(RESP_STATE[state], PX_ERR.get(err, err))
    elif cmd == "ident":
        sys.exit(0 if ident(dev) else 1)
    elif cmd == "refuse":
        sys.exit(0 if refuse(dev) else 1)
    elif cmd == "poll":
        end = time.time() + float(sys.argv[2])
        while time.time() < end:
            status(dev)
            time.sleep(1)
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
