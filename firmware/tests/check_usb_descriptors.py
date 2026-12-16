#!/usr/bin/env python3
"""Checks the configuration descriptor actually linked into a firmware ELF
(bead pico-link-1q4u.5): lengths, frozen interface numbers, endpoints, and the
USB DPRAM the endpoints will take.

Usage: check_usb_descriptors.py path/to/pico_link.elf [--mic | --no-mic]
Needs arm-none-eabi-nm/objcopy on PATH or in ARM_TOOLCHAIN_BIN.
"""
import os
import struct
import subprocess
import sys
import tempfile

BIN = os.environ.get("ARM_TOOLCHAIN_BIN", "/Applications/ArmGNUToolchain/15.2.rel1/arm-none-eabi/bin")

# RP2350 DPRAM: 4096 bytes less 0x180 of registers and EP0 buffers
# (usb_dpram.h epx_data).
DPRAM_EPX = 4096 - 0x180
ISO, BULK = 1, 2


def tool(name):
    path = os.path.join(BIN, "arm-none-eabi-" + name)
    return path if os.path.exists(path) else "arm-none-eabi-" + name


def symbol_bytes(elf, name):
    syms = subprocess.check_output([tool("nm"), "-S", elf], text=True)
    addr = size = None
    for line in syms.splitlines():
        parts = line.split()
        if len(parts) == 4 and parts[3] == name:
            addr, size = int(parts[0], 16), int(parts[1], 16)
    assert addr is not None, f"{name} not found in {elf}"
    with tempfile.TemporaryDirectory() as tmp:
        raw = os.path.join(tmp, "flash.bin")
        # rodata is in flash; the binary image starts at the XIP base.
        subprocess.check_call([tool("objcopy"), "-O", "binary", "-j", ".text", "-j", ".rodata", elf, raw])
        headers = subprocess.check_output([tool("objdump"), "-h", elf], text=True)
        bases = []
        for line in headers.splitlines():
            parts = line.split()
            if len(parts) > 4 and parts[1] in (".text", ".rodata"):
                bases.append(int(parts[3], 16))
        with open(raw, "rb") as f:
            image = f.read()
    off = addr - min(bases)
    return image[off:off + size]


def walk(blob):
    i = 0
    while i < len(blob):
        n = blob[i]
        assert n >= 2 and i + n <= len(blob), f"bad bLength {n} at offset {i}"
        yield blob[i:i + n]
        i += n


def check_hidden(elf, presented):
    """Hidden personality (bead pico-link-dag6.1): no audio, placeholders at 0/1,
    every other interface byte-for-byte where it was, own bcdDevice, own MS OS 2.0 set."""
    cfg = symbol_bytes(elf, "usbd_desc_cfg_hidden")
    dev = symbol_bytes(elf, "usbd_desc_device_hidden")
    total, n_itf = struct.unpack_from("<HB", cfg, 2)
    assert total == len(cfg), (total, len(cfg))
    itfs, eps, cur = {}, {}, None
    for d in walk(cfg):
        if d[1] == 4:
            cur = (d[2], d[3])
            assert cur not in itfs
            itfs[cur] = (d[5], d[6], d[7], d[4])
        elif d[1] == 5:
            eps[d[2]] = struct.unpack_from("<H", d, 4)[0]
        else:
            assert d[1] in (2, 11, 0x21, 0x24), f"unexpected descriptor {d[1]:#x} in hidden config"
    assert sorted(itfs) == [(n, 0) for n in range(8)] and n_itf == 8, sorted(itfs)
    for n in (0, 1):
        assert itfs[(n, 0)] == (0xFF, 4, 1, 0), (n, itfs[(n, 0)])
    # Interfaces 2-7 keep their number, class, subclass and endpoint count.
    for n in range(2, 8):
        assert itfs[(n, 0)][:2] == presented[(n, 0)][:2] and itfs[(n, 0)][3] == presented[(n, 0)][2], n
    assert not any(a in eps for a in (0x01, 0x81, 0x85, 0x86)), "audio/mic endpoint in the hidden config"
    assert struct.unpack_from("<H", dev, 12)[0] == 0x0300
    # MS OS 2.0 set: function subsets name exactly interfaces 0, 1, 4, 6, 7, WINUSB each.
    ms = symbol_bytes(elf, "desc_ms_os_20_hidden")
    assert struct.unpack_from("<H", ms, 8)[0] == len(ms)
    funcs, i = [], 18
    while i < len(ms):
        hdr_len, kind, itf, _, subset_len = struct.unpack_from("<HHBBH", ms, i)
        assert hdr_len == 8 and kind == 2 and ms[i + 12:i + 18] == b"WINUSB", (i, kind)
        funcs.append(itf)
        i += subset_len
    assert funcs == [0, 1, 4, 6, 7], funcs
    bos = symbol_bytes(elf, "desc_bos_hidden")
    assert struct.unpack_from("<H", bos, 2)[0] == len(bos)
    assert struct.unpack_from("<H", bos, len(bos) - 4)[0] == len(ms)
    return f"hidden: wTotalLength={total} interfaces={n_itf} bcdDevice=0x0300 msos={len(ms)}B funcs={funcs}"


def main():
    elf = sys.argv[1]
    mic = "--no-mic" not in sys.argv[2:]
    cfg = symbol_bytes(elf, "usbd_desc_cfg")
    dev = symbol_bytes(elf, "usbd_desc_device")

    total, n_itf = struct.unpack_from("<HB", cfg, 2)
    assert cfg[1] == 2 and total == len(cfg), (total, len(cfg))

    itfs = {}  # (number, alt) -> (class, subclass, n_eps)
    iads = []
    eps = {}  # address -> (transfer type, max packet)
    ac_headers = []  # (offset, declared total)
    cur = None
    off = 0
    declared_eps = {}
    for d in walk(cfg):
        kind = d[1]
        if kind == 4:
            cur = (d[2], d[3])
            assert cur not in itfs, f"duplicate interface {cur}"
            itfs[cur] = (d[5], d[6], d[4])
            declared_eps[cur] = 0
        elif kind == 11:
            iads.append((d[2], d[3]))
        elif kind == 5:
            addr, attr, mps = d[2], d[3], struct.unpack_from("<H", d, 4)[0]
            assert addr not in eps, f"endpoint {addr:#x} used twice"
            eps[addr] = (attr & 3, mps)
            declared_eps[cur] += 1
        elif kind == 0x24 and itfs[cur][:2] == (1, 1) and d[2] == 1:
            ac_headers.append((off, struct.unpack_from("<H", d, 6)[0], len(d)))
        off += len(d)

    for key, (_, _, n) in itfs.items():
        assert declared_eps[key] == n, f"interface {key}: bNumEndpoints {n} != {declared_eps[key]}"

    # Each UAC2 AC header's wTotalLength covers itself plus the unit and
    # terminal descriptors (up to the next standard descriptor).
    for start, declared, _ in ac_headers:
        i, span = start, 0
        while i < len(cfg) and cfg[i + 1] == 0x24:
            span += cfg[i]
            i += cfg[i]
        assert span == declared, f"AC header at {start}: wTotalLength {declared} != {span}"

    numbers = sorted({n for n, _ in itfs})
    assert numbers == list(range(n_itf)), (numbers, n_itf)

    # Interfaces 0-7 are addressed by number from tools, web and helper.
    frozen = [(1, 1), (1, 2), (2, 2), (10, 0), (0xFF, 0), (3, 0), (0xFF, 1), (0xFF, 2)]
    for num, (cls, sub) in enumerate(frozen):
        got = itfs[(num, 0)][:2]
        assert got[0] == cls and (cls != 0xFF or got[1] == sub) and (cls != 1 or got[1] == sub), (num, got)

    bcd = struct.unpack_from("<H", dev, 12)[0]
    if mic:
        assert n_itf == 10 and bcd == 0x0106, (n_itf, hex(bcd))
        assert iads.count((8, 2)) == 1, iads
        assert itfs[(8, 0)][:2] == (1, 1) and itfs[(8, 0)][2] == 0
        assert itfs[(9, 0)] == (1, 2, 0) and itfs[(9, 1)] == (1, 2, 1)
        assert eps[0x86] == (ISO, 34), eps.get(0x86)
    else:
        assert n_itf == 8 and bcd == 0x0105 and 0x86 not in eps, (n_itf, hex(bcd))
    assert 0x81 not in eps, "feedback endpoint is back"

    hidden = check_hidden(elf, itfs)

    # dcd_rp2040.c hw_endpoint_alloc: round to 64, double for bulk.
    dpram = sum(((mps + 63) // 64 * 64) * (2 if xfer == BULK else 1) for xfer, mps in eps.values())
    assert dpram < DPRAM_EPX, (dpram, DPRAM_EPX)
    iso_bytes = sum(mps for xfer, mps in eps.values() if xfer == ISO)

    print(f"OK: wTotalLength={total} interfaces={n_itf} bcdDevice={bcd:#06x} "
          f"DPRAM={dpram}/{DPRAM_EPX} isoBytesPerFrame={iso_bytes}")
    print("    " + hidden)
    print("    endpoints: " + " ".join(f"{a:#04x}:{m}" for a, (_, m) in sorted(eps.items())))


if __name__ == "__main__":
    main()
