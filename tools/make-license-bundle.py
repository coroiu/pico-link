#!/usr/bin/env python3
"""Writes the third-party licence bundle shipped with firmware releases (bead pico-link-2tc2.11).

Usage: make-license-bundle.py OUT
Needs PICO_SDK_PATH and cargo (crates already fetched, e.g. after a firmware build).
One bundle covers every released board. Any missing input is an error.

The C component list below is hand-kept: update it when firmware/CMakeLists.txt
links something new (check pico_link.elf.map). Rust crates are enumerated by cargo.
"""
from __future__ import annotations

import json
import os
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
TARGET = "thumbv8m.main-none-eabi"  # firmware/CMakeLists.txt UI_FFI_TARGET_TRIPLE
APACHE = "firmware/vendor/libldac/LICENSE"
# Crates that ship no licence file, covered by a sibling from the same repository.
CRATE_LICENCE_FROM = {"embedded-graphics-core": "embedded-graphics"}
LICENCE_FILE = re.compile(r"(licen[cs]e|copying|notice|unlicense)", re.I)
# u8g2 font families with a licence text below.
FONT_FAMILIES = ("u8g2_font_helv", "u8g2_font_profont", "u8g2_font_open_iconic")


def header_comment(path: pathlib.Path) -> str:
    """The leading // or /* */ comment block of a source file."""
    text = path.read_text(errors="replace")
    m = re.match(r"\s*((?://[^\n]*\n)+|/\*.*?\*/)", text, re.S)
    if not m:
        sys.exit(f"{path}: no leading licence comment")
    return m.group(1)


def rust_crates() -> list[tuple[str, str, list[pathlib.Path]]]:
    """(name, version, licence files) of every third-party crate linked into ui-ffi."""
    out = subprocess.run(
        ["cargo", "tree", "--locked", "-p", "ui-ffi", "--target", TARGET,
         "-e", "normal,no-proc-macro", "--prefix", "none", "-f", "{p}|{l}"],
        cwd=ROOT, check=True, capture_output=True, text=True,
    ).stdout
    meta = json.loads(subprocess.run(
        ["cargo", "metadata", "--locked", "--format-version", "1"],
        cwd=ROOT, check=True, capture_output=True, text=True,
    ).stdout)
    dirs = {(p["name"], p["version"]): pathlib.Path(p["manifest_path"]).parent
            for p in meta["packages"] if p["source"]}
    used = set()
    for line in out.splitlines():
        name, version = line.split("|")[0].split()[:2]
        if (name, version.lstrip("v")) in dirs:  # path crates are ours
            used.add((name, version.lstrip("v")))
    if not used:
        sys.exit("cargo tree found no third-party crates")

    def files(name: str, version: str) -> list[pathlib.Path]:
        return sorted(f for f in dirs[(name, version)].iterdir() if f.is_file() and LICENCE_FILE.match(f.name))

    result = []
    for name, version in sorted(used):
        found = files(name, version)
        if not found and name in CRATE_LICENCE_FROM:
            donor = CRATE_LICENCE_FROM[name]
            found = [f for n, v in sorted(used) if n == donor for f in files(n, v)]
        if not found:
            sys.exit(f"crate {name} {version} ships no licence file; add its text to this script")
        result.append((name, version, found))
    return result


def check_fonts() -> None:
    names = set()
    for src in (ROOT / "core" / "src").rglob("*.rs"):
        names.update(re.findall(r"\bu8g2_font_\w+", src.read_text()))
    unknown = sorted(n for n in names if not n.startswith(FONT_FAMILIES))
    if unknown:
        sys.exit(f"fonts without a licence text in the bundle: {', '.join(unknown)}")


def main() -> None:
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    sdk_env = os.environ.get("PICO_SDK_PATH")
    if not sdk_env:
        sys.exit("PICO_SDK_PATH is not set")
    sdk = pathlib.Path(sdk_env)
    check_fonts()

    def repo(p: str) -> pathlib.Path:
        return ROOT / p

    printf_c = sdk / "src/rp2_common/pico_printf/printf.c"
    sbc = sdk / "lib/btstack/3rd-party/bluedroid"
    # (title, note, files or literal texts)
    sections: list[tuple[str, str, list]] = [
        ("Pico Link", "This firmware.", [repo("LICENSE.md"), repo("NOTICE")]),
        ("Raspberry Pi pico-sdk", "BSD-3-Clause.", [sdk / "LICENSE.TXT"]),
        ("tiny printf (Marco Paland), in pico-sdk", "MIT.", [header_comment(printf_c)]),
        ("Arm CMSIS, in pico-sdk", "Apache-2.0. Copyright (c) 2009-2021 Arm Limited.",
         [sdk / "src/rp2_common/cmsis/stub/CMSIS/LICENSE.txt"]),
        ("TinyUSB", "MIT. Modified by firmware/sdk-patches.", [sdk / "lib/tinyusb/LICENSE"]),
        ("BTstack (BlueKitchen GmbH)",
         "BlueKitchen's licence, then the supplementary licence Raspberry Pi grants for its products.",
         [sdk / "lib/btstack/LICENSE", sdk / "src/rp2_common/pico_btstack/LICENSE.RP"]),
        ("SBC codec (from Android Bluedroid, in BTstack)",
         "Apache-2.0. Copyright (C) 1999-2012 Broadcom Corporation; 2014 The Android Open Source Project; "
         "2006 Open Interface North America, Inc.",
         [header_comment(sbc / "encoder/srce/sbc_encoder.c"), header_comment(sbc / "decoder/srce/decoder-sbc.c"),
          repo(APACHE)]),
        ("cyw43-driver and CYW43439 radio firmware (Pimoroni Pico Plus 2 W build only)",
         "Used under LICENSE.RP, for Raspberry Pi semiconductor devices.",
         [sdk / "lib/cyw43-driver/LICENSE.RP"]),
        ("libldac (Sony)", "Apache-2.0.",
         [repo("firmware/vendor/libldac/NOTICE"), repo("firmware/vendor/libldac/LICENSE")]),
        ("aptX and aptX HD encoders (The Android Open Source Project)",
         "Apache-2.0. Copyright (C) 2022 The Android Open Source Project. "
         "aptX and aptX HD are trademarks of Qualcomm Technologies, Inc.",
         [repo("firmware/vendor/aptx/LICENSE")]),
        ("Helvetica bitmap fonts, via U8g2", "X11 (Adobe, DEC) font licence; U8g2 licence file.",
         [repo("licenses/u8g2.txt")]),
        ("ProFont, via U8g2", "MIT.", [repo("licenses/profont.txt")]),
        ("Open Iconic, via U8g2", "Icons MIT, font SIL OFL 1.1.", [repo("licenses/open-iconic.txt")]),
        ("Geist and Geist Mono fonts (The Geist Project Authors), as baked bitmaps",
         "SIL OFL 1.1. No Reserved Font Name.",
         [repo("core/assets/fonts/LICENSES/OFL-Geist.txt"), repo("core/assets/fonts/LICENSES/OFL-GeistMono.txt")]),
        ("newlib C library (Arm GNU Toolchain)",
         "libgcc is also linked; it is covered by the GCC Runtime Library Exception.",
         [repo("licenses/newlib.txt")]),
        ("Rust standard libraries", "", [repo("licenses/rust-toolchain.txt")]),
    ]
    for name, version, files in rust_crates():
        sections.append((f"Rust crate {name} {version}", "", list(files)))

    parts = ["Pico Link firmware: licences and notices\n\nContents\n"]
    parts += [f"  {i}. {title}\n" for i, (title, _, _) in enumerate(sections, 1)]
    seen: dict[str, int] = {}  # text -> section that printed it
    for i, (title, note, items) in enumerate(sections, 1):
        parts.append(f"\n{'=' * 78}\n{i}. {title}\n{'=' * 78}\n")
        if note:
            parts.append(f"{note}\n")
        for item in items:
            text = item.read_text(errors="replace") if isinstance(item, pathlib.Path) else item
            text = text.strip("\n")
            if not text:
                sys.exit(f"{title}: empty licence text")
            label = f"--- {item.name} ---\n" if isinstance(item, pathlib.Path) else ""
            if text in seen:
                parts.append(f"\n{label}(Identical to the text in section {seen[text]}.)\n")
            else:
                seen[text] = i
                parts.append(f"\n{label}{text}\n")

    out = pathlib.Path(sys.argv[1])
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text("".join(parts))
    print(f"{out}: {len(sections)} sections, {out.stat().st_size} bytes")


if __name__ == "__main__":
    main()
