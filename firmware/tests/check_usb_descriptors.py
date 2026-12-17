#!/usr/bin/env python3
"""Checks the configuration descriptor actually linked into a firmware ELF
(bead pico-link-1q4u.5): lengths, frozen interface numbers, endpoints, and the
USB DPRAM the endpoints will take.

Usage: check_usb_descriptors.py path/to/pico_link.elf [--no-mic]
       check_usb_descriptors.py path/to/pico_link.elf --write-golden
One image carries both USB audio class descriptor sets (bead pico-link-53wk).
Both are checked from the one ELF, plus what must NOT change between them:
interface numbers, endpoint addresses, every non-audio interface byte, the
device descriptor (bar bcdDevice bit 7), BOS and the MS OS 2.0 set.
The UAC2 configuration/device descriptors and the BOS/MS OS 2.0 bytes are also
compared byte for byte against firmware/tests/golden/ (captured from main
before the runtime switch); --write-golden rewrites those files from this ELF,
which a descriptor change that is meant to be visible to hosts must do on
purpose. The mic is expected unless --no-mic.
Needs arm-none-eabi-nm/objcopy on PATH or in ARM_TOOLCHAIN_BIN.
"""
import json
import os
import struct
import subprocess
import sys
import tempfile

BIN = os.environ.get("ARM_TOOLCHAIN_BIN", "/Applications/ArmGNUToolchain/15.2.rel1/arm-none-eabi/bin")

# RP2350 DPRAM: 4096 bytes less 0x180 of registers and EP0 buffers
# (usb_dpram.h epx_data).
TUD_CONFIG_LEN = 9
DPRAM_EPX = 4096 - 0x180
ISO, BULK, INT = 1, 2, 3

# The whole UAC1 speaker function, IAD through CS endpoint
# (.planning/design/2026-12-14-uac1.md section 4), plus the AC status
# interrupt endpoint 0x85 of bead pico-link-53wk.9 (UAC1 spec 4.4.2: 9 bytes,
# wMaxPacketSize 2 = one status word, bInterval 1).
UAC1_FUNCTION = bytes.fromhex(
    "080b000201010000"
    "090400000101010004"
    "092401" "0001" "2b00" "0101"
    "0c2402" "01" "0101" "00" "02" "0300" "0000"
    "0d2406" "02" "01" "02" "0300" "0000" "0000" "00"
    "092403" "03" "0403" "00" "02" "00"
    "090585" "03" "0200" "01" "00" "00"
    "090401000001020000"
    "090401010101020000"
    "072401" "01" "01" "0100"
    "0b2402" "01" "02" "02" "10" "01" "80bb00"
    "090501" "09" "c400" "01" "00" "00"
    "072501" "00" "01" "0100")

# The same function with the 96 kHz setting on (bead pico-link-f1rf.16.3): the Type I
# format lists 48000 then 96000 (bLength 14, bSamFreqType 2), the CS ISO endpoint
# declares the sampling-frequency control (bmAttributes bit 0), and the speaker
# endpoint is 388 B (0x0184). Everything else is the 48 kHz-only bytes above.
UAC1_FUNCTION_96 = bytes.fromhex(
    "080b000201010000"
    "090400000101010004"
    "092401" "0001" "2b00" "0101"
    "0c2402" "01" "0101" "00" "02" "0300" "0000"
    "0d2406" "02" "01" "02" "0300" "0000" "0000" "00"
    "092403" "03" "0403" "00" "02" "00"
    "090585" "03" "0200" "01" "00" "00"
    "090401000001020000"
    "090401010101020000"
    "072401" "01" "01" "0100"
    "0e2402" "01" "02" "02" "10" "02" "80bb00" "007701"
    "090501" "09" "8401" "01" "00" "00"
    "072501" "01" "01" "0100")

# The whole UAC1 microphone function
# (.planning/design/2026-12-14-uac1-mic.md section 2).
UAC1_MIC_FUNCTION = bytes.fromhex(
    "080b080201010000"
    "09040800000101000a"
    "092401" "0001" "2900" "0109"
    "0c2402" "01" "0102" "00" "01" "0000" "0000"
    "0b2406" "02" "01" "02" "0300" "0000" "00"
    "092403" "03" "0101" "00" "02" "00"
    "090409000001020000"
    "090409010101020000"
    "072401" "03" "01" "0100"
    "0b2402" "01" "01" "02" "10" "01" "803e00"
    "090586" "05" "2200" "01" "00" "00"
    "072501" "00" "01" "0100")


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


def check_function(cfg, at, want, name):
    got = cfg[at:at + len(want)]
    diff = [i for i, (x, y) in enumerate(zip(got, want)) if x != y]
    assert got == want, f"UAC1 {name} function differs at offsets {diff}: {got.hex()}"


GOLDEN_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "golden")


def read_any(elf, *names):
    """First symbol that exists: the runtime-switch name, then main's old one."""
    for name in names:
        try:
            return symbol_bytes(elf, name)
        except AssertionError:
            pass
    raise AssertionError(f"none of {names} found in {elf}")


def parse(cfg, dev, uac1, mic, hires=False):
    """Per-class structural checks. Returns (itfs, eps, offsets of the audio functions)."""
    total, n_itf = struct.unpack_from("<HB", cfg, 2)
    assert cfg[1] == 2 and total == len(cfg), (total, len(cfg))

    itfs = {}  # (number, alt) -> (class, subclass, n_eps)
    iads = []
    eps = {}  # address -> (transfer type, max packet)
    ac_headers = []  # (offset, declared total)
    cur = None
    off = 0
    declared_eps = {}
    iad_offsets = {}
    for d in walk(cfg):
        kind = d[1]
        if kind == 4:
            cur = (d[2], d[3])
            assert cur not in itfs, f"duplicate interface {cur}"
            itfs[cur] = (d[5], d[6], d[4])
            declared_eps[cur] = 0
        elif kind == 11:
            iads.append((d[2], d[3]))
            iad_offsets[d[2]] = off
        elif kind == 5:
            addr, attr, mps = d[2], d[3], struct.unpack_from("<H", d, 4)[0]
            assert addr not in eps, f"endpoint {addr:#x} used twice"
            eps[addr] = (attr & 3, mps)
            declared_eps[cur] += 1
        elif kind == 0x24 and itfs[cur][:2] == (1, 1) and d[2] == 1:
            # UAC1 (bcdADC < 2.00) has no bCategory: wTotalLength moves up one.
            at = 5 if struct.unpack_from("<H", d, 3)[0] < 0x0200 else 6
            ac_headers.append((off, struct.unpack_from("<H", d, at)[0], len(d)))
        off += len(d)

    for key, (_, _, n) in itfs.items():
        assert declared_eps[key] == n, f"interface {key}: bNumEndpoints {n} != {declared_eps[key]}"

    # Each AC header's wTotalLength covers itself plus the unit and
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
    want_bcd = (0x0106 if mic else 0x0105) | (0x0080 if uac1 else 0) | (0x0040 if hires else 0)
    assert bcd == want_bcd, (hex(bcd), hex(want_bcd))
    if mic:
        assert n_itf == 10, n_itf
        assert iads.count((8, 2)) == 1, iads
        assert itfs[(8, 0)][:2] == (1, 1) and itfs[(8, 0)][2] == 0
        assert itfs[(9, 0)] == (1, 2, 0) and itfs[(9, 1)] == (1, 2, 1)
        assert eps[0x86] == (ISO, 34), eps.get(0x86)
    else:
        assert n_itf == 8 and 0x86 not in eps, n_itf
    if uac1:
        speaker = UAC1_FUNCTION_96 if hires else UAC1_FUNCTION
        assert len(UAC1_FUNCTION) == 121 and len(UAC1_FUNCTION_96) == 124
        check_function(cfg, 9, speaker, "speaker")
        if mic:
            assert len(UAC1_MIC_FUNCTION) == 110
            check_function(cfg, iad_offsets[8], UAC1_MIC_FUNCTION, "mic")
        assert itfs[(0, 0)][2] == 1 and eps[0x85] == (INT, 2), "UAC1 status interrupt: one 2-byte endpoint"
    else:
        assert itfs[(0, 0)][2] == 1 and eps[0x85] == (INT, 6), "UAC2 status interrupt: one 6-byte endpoint"
    assert 0x81 not in eps, "feedback endpoint is back"
    # Speaker endpoint: 49 frames x 4 B at 48 kHz, 97 x 4 at 96 kHz (design 2026-12-15-ldac-96khz sec 2).
    assert eps[0x01] == (ISO, 388 if hires else 196), f"speaker endpoint {eps[0x01]}"

    # dcd_rp2040.c hw_endpoint_alloc: round to 64, double for bulk.
    dpram = sum(((mps + 63) // 64 * 64) * (2 if xfer == BULK else 1) for xfer, mps in eps.values())
    assert dpram < DPRAM_EPX, (dpram, DPRAM_EPX)
    iso_bytes = sum(mps for xfer, mps in eps.values() if xfer == ISO)
    return itfs, eps, iad_offsets, (total, n_itf, bcd, dpram, iso_bytes)


def non_audio_bytes(cfg, iad_offsets, mic):
    """The configuration with the audio functions cut out, header minus
    bNumInterfaces/wTotalLength-independent fields kept: what must be
    byte-identical between the two classes."""
    speaker_end = iad_offsets[8] if mic else len(cfg)
    # Everything between the speaker function's end and the mic IAD (or the
    # end): CDC, reset, HID, config, now playing. The speaker function ends
    # where the CDC IAD begins.
    at, off = None, 0
    for d in walk(cfg):
        if d[1] == 11 and d[2] == 2:  # CDC's IAD, first interface 2
            at = off
        off += len(d)
    assert at is not None, "CDC IAD not found"
    return cfg[at:speaker_end]


def ms_os_function_interfaces(msos):
    """First-interface numbers of the MS OS 2.0 function subsets."""
    out, i = [], 0
    while i < len(msos):
        length, kind = struct.unpack_from("<HH", msos, i)
        if kind == 2:  # MS_OS_20_SUBSET_HEADER_FUNCTION
            out.append(msos[i + 4])
        i += length if kind != 1 else 8  # step into the configuration subset
    return out


def check_hidden(elf, cfg_presented, iad_offsets, mic):
    """Hidden personality (bead pico-link-dag6.1): no audio, placeholders at 0/1,
    the non-audio interfaces byte-identical to BOTH presented classes, own
    bcdDevice, own MS OS 2.0 set. Class-independent by construction."""
    cfg = symbol_bytes(elf, "usbd_desc_cfg_hidden")
    dev = symbol_bytes(elf, "usbd_desc_device_hidden")
    total, n_itf = struct.unpack_from("<HB", cfg, 2)
    assert cfg[1] == 2 and total == len(cfg), (total, len(cfg))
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
    assert not any(a in eps for a in (0x01, 0x81, 0x85, 0x86)), "audio/mic endpoint in the hidden config"
    # CDC .. Now Playing are the same bytes as in the presented configurations.
    hidden_tail = cfg[TUD_CONFIG_LEN + 2 * 9:]
    assert hidden_tail == non_audio_bytes(cfg_presented, iad_offsets, mic), "hidden non-audio bytes differ from presented"
    assert struct.unpack_from("<H", dev, 12)[0] == 0x0300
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
    return f"hidden: wTotalLength={total} interfaces={n_itf} bcdDevice=0x0300 msos={len(ms)}B funcs={funcs}, tail == UAC1 == UAC2"


def check_hires(elf, cfg2, dev2, iad2, cfg1, dev1, iad1, mic, eps2, eps1):
    """96 kHz offered (beads pico-link-f1rf.4, .16.3), present only in a PL_HIRES_USB
    build. UAC2+96: the UAC2 set with a 388 B speaker endpoint, bcdDevice | 0x0040,
    nothing else (the two rates are the clock RANGE answer). UAC1+96: the UAC1 set
    with the 124 B speaker function (UAC1_FUNCTION_96), bcdDevice | 0x0040.
    Returns report lines, or [] when the image has no 96 kHz sets."""
    try:
        cfgh = symbol_bytes(elf, "usbd_desc_cfg_hires")
        devh = symbol_bytes(elf, "usbd_desc_device_hires")
        cfg1h = symbol_bytes(elf, "usbd_desc_cfg_uac1_hires")
        dev1h = symbol_bytes(elf, "usbd_desc_device_uac1_hires")
    except AssertionError:
        return []
    itfsh, epsh, iadh, infoh = parse(cfgh, devh, False, mic, hires=True)
    assert len(cfgh) == len(cfg2), "UAC2+96 set must have the UAC2 length"
    diff = [i for i, (x, y) in enumerate(zip(cfgh, cfg2)) if x != y]
    # Exactly the speaker endpoint's wMaxPacketSize differs: 196 (c4 00) -> 388 (84 01), nothing else.
    assert len(diff) == 2 and diff[1] == diff[0] + 1, f"UAC2+96 differs from UAC2 beyond the endpoint size at {diff}"
    assert cfg2[diff[0]:diff[0] + 2] == bytes([0xC4, 0x00]) and cfgh[diff[0]:diff[0] + 2] == bytes([0x84, 0x01]), (diff, cfgh.hex())
    assert {a: m for a, m in epsh.items() if a != 0x01} == {a: m for a, m in eps2.items() if a != 0x01}, "UAC2+96 endpoints differ beyond 0x01"
    assert sorted(itfsh) == sorted(itfs_of(cfg2)), "interface/alt set differs"
    assert devh[:12] == dev2[:12] and devh[14:] == dev2[14:], "UAC2+96 device descriptor differs beyond bcdDevice"
    assert struct.unpack_from("<H", devh, 12)[0] == struct.unpack_from("<H", dev2, 12)[0] | 0x0040
    assert non_audio_bytes(cfgh, iadh, mic) == non_audio_bytes(cfg2, iad2, mic), "UAC2+96 non-audio bytes differ"
    total, n_itf, bcd, dpram, iso_bytes = infoh
    lines = [f"UAC2+96: wTotalLength={total} bcdDevice={bcd:#06x} speaker EP 0x01 = 388 B, DPRAM={dpram}/{DPRAM_EPX} "
             f"isoBytesPerFrame={iso_bytes}; differs from UAC2 only in the endpoint size (RANGE is a request answer)"]

    itfs1h, eps1h, iad1h, info1h = parse(cfg1h, dev1h, True, mic, hires=True)
    assert len(cfg1h) == len(cfg1) + 3, "UAC1+96 set must be UAC1 + 3 bytes"
    assert cfg1h[:2] == cfg1[:2] and cfg1h[4:9] == cfg1[4:9], "UAC1+96 config header differs beyond wTotalLength"
    assert cfg1h[9 + len(UAC1_FUNCTION_96):] == cfg1[9 + len(UAC1_FUNCTION):], "UAC1+96 bytes after the speaker function differ"
    assert sorted(itfs1h) == sorted(itfs_of(cfg1)), "UAC1+96 interface/alt set differs"
    assert {a: m for a, m in eps1h.items() if a != 0x01} == {a: m for a, m in eps1.items() if a != 0x01}, "UAC1+96 endpoints differ beyond 0x01"
    assert dev1h[:12] == dev1[:12] and dev1h[14:] == dev1[14:], "UAC1+96 device descriptor differs beyond bcdDevice"
    assert struct.unpack_from("<H", dev1h, 12)[0] == struct.unpack_from("<H", dev1, 12)[0] | 0x0040
    assert non_audio_bytes(cfg1h, iad1h, mic) == non_audio_bytes(cfg2, iad2, mic), "UAC1+96 non-audio bytes differ"
    total, n_itf, bcd, dpram, iso_bytes = info1h
    lines.append(f"UAC1+96: wTotalLength={total} bcdDevice={bcd:#06x} speaker EP 0x01 = 388 B, DPRAM={dpram}/{DPRAM_EPX} "
                 f"isoBytesPerFrame={iso_bytes}; Type I format 48000+96000, CS ISO endpoint frequency control")
    return lines


def itfs_of(cfg):
    out, cur = set(), None
    for d in walk(cfg):
        if d[1] == 4:
            out.add((d[2], d[3]))
    return out


def main():
    elf = sys.argv[1]
    mic = "--no-mic" not in sys.argv[2:]
    variant = "mic" if mic else "nomic"

    cfg2 = read_any(elf, "usbd_desc_cfg_uac2", "usbd_desc_cfg")
    dev2 = read_any(elf, "usbd_desc_device_uac2", "usbd_desc_device")
    bos = symbol_bytes(elf, "desc_bos")
    msos = symbol_bytes(elf, "desc_ms_os_20")
    golden_path = os.path.join(GOLDEN_DIR, f"uac2-{variant}.json")
    current = {"cfg": cfg2.hex(), "dev": dev2.hex(), "bos": bos.hex(), "msos": msos.hex()}

    if "--write-golden" in sys.argv[2:]:
        os.makedirs(GOLDEN_DIR, exist_ok=True)
        with open(golden_path, "w") as f:
            json.dump(current, f, indent=1, sort_keys=True)
            f.write("\n")
        print(f"wrote {golden_path}")
        return

    with open(golden_path) as f:
        golden = json.load(f)
    for key in ("cfg", "dev", "bos", "msos"):
        assert golden[key] == current[key], (
            f"UAC2 {key} descriptor differs from {golden_path} (main before the runtime switch): "
            f"{current[key]} != {golden[key]}")

    cfg1 = symbol_bytes(elf, "usbd_desc_cfg_uac1")
    dev1 = symbol_bytes(elf, "usbd_desc_device_uac1")
    itfs2, eps2, iad2, info2 = parse(cfg2, dev2, False, mic)
    itfs1, eps1, iad1, info1 = parse(cfg1, dev1, True, mic)

    # What must not move between modes (design sec 3 D3).
    assert sorted(itfs1) == sorted(itfs2), "interface/alt set differs between modes"
    for key in itfs2:
        if key == (0, 0):
            assert itfs1[key][:2] == itfs2[key][:2], "audio control interface class differs"
        else:
            assert itfs1[key] == itfs2[key], f"interface {key}: UAC1 {itfs1[key]} vs UAC2 {itfs2[key]}"
    assert {a: v for a, v in eps2.items() if a != 0x85} == {a: v for a, v in eps1.items() if a != 0x85}, \
        "endpoints differ beyond the status interrupt EP 0x85"
    assert sorted(eps1) == sorted(eps2), "endpoint address set differs between modes"
    assert non_audio_bytes(cfg1, iad1, mic) == non_audio_bytes(cfg2, iad2, mic), \
        "non-audio interfaces (CDC, reset, HID, config, now playing) differ between modes"
    assert dev1[:12] == dev2[:12] and dev1[14:] == dev2[14:], "device descriptors differ beyond bcdDevice"
    assert struct.unpack_from("<H", dev1, 12)[0] == struct.unpack_from("<H", dev2, 12)[0] | 0x0080
    # BOS and MS OS 2.0 are single, class-independent descriptors. The vendor
    # interfaces they bind WinUSB to must be vendor class in both configurations.
    winusb_itfs = ms_os_function_interfaces(msos)
    assert sorted(winusb_itfs) == [4, 6, 7], winusb_itfs
    for itfs in (itfs1, itfs2):
        for n in winusb_itfs:
            assert itfs[(n, 0)][0] == 0xFF, f"MS OS 2.0 interface {n} is not vendor class"

    hires_lines = check_hires(elf, cfg2, dev2, iad2, cfg1, dev1, iad1, mic, eps2, eps1)
    hidden = check_hidden(elf, cfg2, iad2, mic)
    assert non_audio_bytes(cfg1, iad1, mic) == non_audio_bytes(cfg2, iad2, mic)

    for name, (total, n_itf, bcd, dpram, iso_bytes) in (("UAC2", info2), ("UAC1", info1)):
        print(f"OK {name}: wTotalLength={total} interfaces={n_itf} bcdDevice={bcd:#06x} "
              f"DPRAM={dpram}/{DPRAM_EPX} isoBytesPerFrame={iso_bytes}")
    print("    UAC2 endpoints: " + " ".join(f"{a:#04x}:{m}" for a, (_, m) in sorted(eps2.items())))
    print("    UAC1 endpoints: " + " ".join(f"{a:#04x}:{m}" for a, (_, m) in sorted(eps1.items())))
    for line in hires_lines:
        print("    " + line)
    print("    " + hidden)
    print(f"    non-audio bytes identical, BOS/MS OS 2.0 ({winusb_itfs}) identical, UAC2 == golden/{os.path.basename(golden_path)}")


if __name__ == "__main__":
    main()
