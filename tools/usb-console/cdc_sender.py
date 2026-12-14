#!/usr/bin/env python3
"""Direct-USB CDC command sender -- the debug remote-control host side.

Writes `NAV ...` command lines straight to the CDC-Data bulk OUT endpoint
via libusb (pyusb), the same way cdc_reader.py in this directory reads --
without ever opening a /dev/cu.usbmodem* node. See CLAUDE.md's CDC rules for
why: the tty path is implicated in kernel panics on this Mac.

Pairs with firmware/src/debug_remote.c (bead pico-link-cd3), a debug-only,
compile-gated (PL_DEBUG_REMOTE, OFF by default -- see
firmware/CMakeLists.txt) module that reads these lines from the MAIN LOOP
(never interrupt context) and injects them into the same `pl_ui_input`
event path the GPIO button scan feeds. This exists because code review on
pico-link-cz0.5.2 found no software path to trigger scan/connect, so every
on-device acceptance item needed a human physically present at the d-pad.

Wire protocol (one command per line, LF-terminated):
  NAV UP | NAV DOWN | NAV LEFT | NAV RIGHT
  NAV SELECT | NAV BACK | NAV X | NAV Y
  NAV JUMP <signed-int>
  CONNECT <addr>   -- bead pico-link-g48: bypasses GAP inquiry and connects
                       straight to a known BD_ADDR. See --connect below.
  DISCONNECT       -- bead pico-link-nb6: tears down the current A2DP
                       connection, if any. No address (there is only ever
                       one). See --disconnect below.
  SCAN             -- start a GAP inquiry (headless boards have no scan
                       button); results are the "BT: inquiry result" lines.
  CANCELCONNECT    -- bead pico-link-chc3: injects Command::CancelConnect
                       exactly as the on-device pairing wizard's B button
                       does during Connecting/NotResponding, letting an
                       unattended test drive cancel-at-stage S1-S5 without
                       a human at the d-pad. NAV BACK after a debug CONNECT
                       does NOT do this -- the debug CONNECT path bypasses
                       the wizard screen entirely, so there is nothing on
                       screen for NAV BACK to cancel. See --cancel-connect
                       below.
  CANCELCONNECT <N> -- code review 2026-09-27, testability follow-up: same
                       as bare CANCELCONNECT, but targets seq N (0..65535)
                       instead of PL_SEQ_ANY, so a stale-cancel test can hit
                       an already-live session (H4) instead of only ever
                       matching a HELD/IN_FLIGHT attempt. See --seq below.
  BOOTSEL          -- bead pico-link-vu4: reboots the board straight into
                       the USB mass-storage bootloader (reset_usb_boot),
                       so a flash-verify loop no longer needs a human
                       holding the physical BOOTSEL button. See --bootsel
                       below. Requires a PL_DEBUG_REMOTE build AND a board
                       whose main loop is actually running -- it is NOT a
                       substitute for physical BOOTSEL on a wedged/panicking
                       board, only on a healthy one you want to reflash.

Usage:
  python3 cdc_sender.py UP DOWN SELECT          # send three commands, exit
  python3 cdc_sender.py --list                  # enumerate candidate devices, exit
  python3 cdc_sender.py SELECT --delay 0.5      # 0.5s pause between commands
  python3 cdc_sender.py --raw "NAV JUMP -3"      # send a raw protocol line verbatim
  python3 cdc_sender.py --vid 0x2e8a --pid 0xc  # override device match
  python3 cdc_sender.py --connect AABBCCDDEEFF  # connect directly to a known device address
  python3 cdc_sender.py --bootsel               # reboot the board into the USB bootloader
  python3 cdc_sender.py --connect AABBCCDDEEFF --delay 0.2 --cancel-connect
                                                 # drive a connect then cancel it mid-flight,
                                                 # e.g. at whatever stage --delay lands on (S1-S5)

Command shorthand accepted (case-insensitive): UP, DOWN, LEFT, RIGHT,
SELECT, BACK, X, Y, JUMP:<n> (e.g. JUMP:-3). Each is turned into the matching
`NAV ...` protocol line.

--connect BD_ADDR (bead pico-link-g48): skips discovery entirely and asks
the firmware to connect straight to that address -- useful when the target
headset is on but not in pairing mode (so it will never show up in a scan)
and you already know its address. The address is a CLI argument ONLY: it
is read from argv, put on the wire, and never written to any file, default,
or constant by this script or the firmware it talks to (the firmware
persists no link keys either -- see firmware/src/bt.h's doc comment on
pl_bt_debug_connect). Expect this to often end in a clean BTstack refusal
against a device the board was never (or is no longer) paired with -- that
is a valid, informative result, not a bug in this channel.

Confirmation (bead pico-link-007). A release build has no command parser but
still enumerates and takes the bytes, so a successful write proves nothing.
Before sending, this tool asks `VOL GET` (read-only) and waits for the
firmware's answer. With no answer it warns, still sends, and exits 3. For
BOOTSEL/REBOOT the proof is the device leaving the bus instead. --no-confirm
skips both checks.

Exit codes: 0 confirmed (or --no-confirm), 1 no usable device, 2 usage,
3 sent or partly sent but nothing shows it was acted on, 75 --max-seconds.

Requires: `pip3 install pyusb` and libusb (`brew install libusb`). No sudo.
"""
from __future__ import annotations

import argparse
import sys
import time

import hardwall

try:
    import usb.core
    import usb.util
    import usb.backend.libusb1
except ImportError:
    print(
        "pyusb is not installed. Run: pip3 install pyusb\n"
        "(also needs libusb: brew install libusb)",
        file=sys.stderr,
    )
    sys.exit(2)

# Matches cdc_reader.py's defaults -- same composite device, same VID/PID
# (M3, bd pico-link-cz0.4).
DEFAULT_VID = 0x2E8A
DEFAULT_PID = 0x000C

CDC_DATA_CLASS = 0x0A
CDC_COMM_CLASS = 0x02

EXIT_UNCONFIRMED = 3

# VOL GET changes nothing, and its "vol c0" answer goes through the firmware's
# priority slot (pl_prio.h), which log congestion cannot drop. Only
# debug_remote.c prints either marker.
PROBE_LINE = "VOL GET"
ACK_MARKERS = (b"debug-remote:", b"vol c0 ")
STALE_DRAIN_SECS = 0.3
REBOOT_LINES = ("BOOTSEL", "REBOOT")
# The firmware drops Bluetooth first, so the reset lands up to ~0.6 s later.
REBOOT_WAIT_SECS = 5.0

_SHORTHAND = {
    "UP": "NAV UP",
    "DOWN": "NAV DOWN",
    "LEFT": "NAV LEFT",
    "RIGHT": "NAV RIGHT",
    "SELECT": "NAV SELECT",
    "BACK": "NAV BACK",
    "X": "NAV X",
    "Y": "NAV Y",
}


def to_protocol_line(token: str) -> str:
    """Turn one CLI token into a `NAV ...` protocol line, or raise ValueError."""
    upper = token.strip().upper()
    if upper in _SHORTHAND:
        return _SHORTHAND[upper]
    if upper.startswith("JUMP:") or upper.startswith("JUMP "):
        n = upper[5:].strip()
        try:
            int(n)
        except ValueError:
            raise ValueError(f"JUMP needs a signed integer, got {n!r}")
        return f"NAV JUMP {n}"
    raise ValueError(
        f"unrecognized command {token!r} -- expected one of "
        f"UP/DOWN/LEFT/RIGHT/SELECT/BACK/X/Y/JUMP:<n>"
    )


def to_connect_line(addr: str) -> str:
    """Turn a BD_ADDR string (bead pico-link-g48) into a `CONNECT ...`
    protocol line. Accepts "AABBCCDDEEFF" or "AA:BB:CC:DD:EE:FF" /
    "AA-BB-CC-DD-EE-FF". Raises ValueError on anything else -- this is
    deliberately strict (exactly 6 bytes of hex) rather than best-effort,
    since a malformed address silently truncated or padded would connect
    to the wrong device.

    The address is a CLI argument only -- it is read from argv, placed on
    the wire, and discarded. Nothing in this file stores it as a default,
    a constant, or writes it to any file (see bt.h's doc comment on the
    firmware side, pl_bt_debug_connect, for why that matters)."""
    hex_only = addr.strip().replace(":", "").replace("-", "")
    if len(hex_only) != 12 or not all(c in "0123456789abcdefABCDEF" for c in hex_only):
        raise ValueError(
            f"--connect needs a 6-byte BD_ADDR, got {addr!r} "
            f"(expected e.g. AABBCCDDEEFF or AA:BB:CC:DD:EE:FF)"
        )
    return f"CONNECT {hex_only.upper()}"


def get_backend():
    for candidate in (
        None,
        "/opt/homebrew/lib/libusb-1.0.dylib",
        "/usr/local/lib/libusb-1.0.dylib",
    ):
        find_library = (lambda path: path) if candidate is None else (lambda _p, c=candidate: c)
        backend = usb.backend.libusb1.get_backend(find_library=find_library) if candidate else usb.backend.libusb1.get_backend()
        if backend is not None:
            return backend
    return None


def find_cdc_data_interface(dev):
    """Return (config, data_iface, out_ep) -- the bulk OUT endpoint on the
    CDC-Data interface, mirroring cdc_reader.py's IN-endpoint lookup."""
    for cfg in dev:
        data_iface = None
        for intf in cfg:
            if intf.bInterfaceClass == CDC_DATA_CLASS and data_iface is None:
                data_iface = intf
        if data_iface is not None:
            out_ep = None
            for ep in data_iface:
                if usb.util.endpoint_direction(ep.bEndpointAddress) == usb.util.ENDPOINT_OUT:
                    out_ep = ep
                    break
            if out_ep is not None:
                return cfg, data_iface, out_ep
    return None, None, None


def read_chunk(dev, in_ep):
    """One short bulk IN read; b"" when nothing arrived."""
    try:
        return bytes(dev.read(in_ep.bEndpointAddress, 512, timeout=100))
    except usb.core.USBError as e:
        # ETIMEDOUT: macOS 60, Linux 110.
        if isinstance(e, usb.core.USBTimeoutError) or e.errno in (60, 110):
            return b""
        raise


def probe_parser(dev, in_ep, out_ep, timeout):
    """Ask the firmware to answer one command. Returns (answered, bytes_seen),
    where bytes_seen counts console output received after the question."""
    # Throw away backlog so an old answer is not taken for this one.
    end = time.monotonic() + STALE_DRAIN_SECS
    while time.monotonic() < end and read_chunk(dev, in_ep):
        pass

    dev.write(out_ep.bEndpointAddress, (PROBE_LINE + "\n").encode("ascii"), timeout=1000)
    seen, tail = 0, b""
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        chunk = read_chunk(dev, in_ep)
        seen += len(chunk)
        window = tail + chunk
        if any(marker in window for marker in ACK_MARKERS):
            return True, seen
        tail = window[-32:]  # a marker can straddle two reads
    return False, seen


def unconfirmed_message(bytes_seen):
    if bytes_seen:
        return (
            f"WARNING: no answer to {PROBE_LINE}, but the board is printing ({bytes_seen} bytes).\n"
            "Most likely a release build (no PL_DEBUG_REMOTE): it accepts commands and\n"
            "nothing acts on them. Flash a -DPL_DEBUG_REMOTE=ON build (physical BOOTSEL)."
        )
    return (
        f"WARNING: no answer to {PROBE_LINE} and no console output at all, so nothing shows\n"
        "these commands are acted on. Either the console TX is dead (pico-link-007; commands\n"
        "may still work, look at the screen) or the firmware is not running."
    )


def wait_until_gone(dev, backend, timeout):
    """True once `dev` (this bus address) has left the bus."""
    identity = (dev.bus, dev.address)
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        present = candidate_devices(dev.idVendor, dev.idProduct, backend)
        if all((d.bus, d.address) != identity for d in present):
            return True
        time.sleep(0.05)
    return False


def candidate_devices(vid, pid, backend):
    kwargs = {"backend": backend}
    if vid is not None:
        kwargs["idVendor"] = vid
    if pid is not None:
        kwargs["idProduct"] = pid
    return list(usb.core.find(find_all=True, **kwargs))


def describe(dev):
    try:
        manu = usb.util.get_string(dev, dev.iManufacturer) if dev.iManufacturer else "?"
        prod = usb.util.get_string(dev, dev.iProduct) if dev.iProduct else "?"
        serial = usb.util.get_string(dev, dev.iSerialNumber) if dev.iSerialNumber else "?"
    except Exception:
        manu, prod, serial = "<unreadable>", "<unreadable>", "<unreadable>"
    return f"{dev.idVendor:#06x}:{dev.idProduct:#06x} {manu!r} / {prod!r} (serial {serial})"


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("commands", nargs="*", help="commands to send: UP/DOWN/LEFT/RIGHT/SELECT/BACK/X/Y/JUMP:<n>")
    ap.add_argument("--raw", action="append", default=[], help="send a raw protocol line verbatim (repeatable, interleaved in order given after positional commands)")
    ap.add_argument(
        "--connect",
        default=None,
        metavar="BD_ADDR",
        help=(
            "bead pico-link-g48: connect directly to this BD_ADDR, bypassing GAP inquiry "
            "(e.g. --connect AABBCCDDEEFF or AA:BB:CC:DD:EE:FF). Sent last, after any "
            "positional commands/--raw lines. The address is a CLI argument only -- never "
            "stored anywhere by this tool."
        ),
    )
    ap.add_argument(
        "--scan",
        action="store_true",
        help="start a Bluetooth inquiry; results appear in the console log. Sent before --connect.",
    )
    ap.add_argument(
        "--disconnect",
        action="store_true",
        help=(
            "bead pico-link-nb6: tear down the current A2DP connection, if any -- "
            "no address needed (there is only ever one). Lets unattended hardware "
            "testing re-establish a fresh STREAM_ESTABLISHED without a human "
            "power-cycling the headset. Sent after --connect, before --bootsel."
        ),
    )
    ap.add_argument(
        "--cancel-connect",
        action="store_true",
        help=(
            "bead pico-link-chc3: inject Command::CancelConnect, exactly as the on-device "
            "wizard's B button does during Connecting/NotResponding -- lets an unattended "
            "test cancel a --connect mid-flight (S1-S5, per the design's per-stage abort "
            "table) by tuning --delay. Sent after --connect/--disconnect, before --bootsel. "
            "PL_DEBUG_REMOTE-only, like every other command in this file except NAV. With no "
            "--seq, sends bare CANCELCONNECT (PL_SEQ_ANY -- cancels whatever is HELD/IN_FLIGHT, "
            "never a live session). Pass --seq to target a specific session instead (see --seq)."
        ),
    )
    ap.add_argument(
        "--seq",
        type=int,
        default=None,
        metavar="N",
        help=(
            "code review 2026-09-27, testability follow-up (bead pico-link-chc3): only "
            "meaningful with --cancel-connect. Targets an explicit seq (0..65535) instead of "
            "PL_SEQ_ANY, so a stale cancel can be tested against an already-live session (H4) "
            "-- e.g. the seq a prior debug --connect logged over the console (firmware now "
            "allocates a real, distinct seq per debug CONNECT from a2dp.h's "
            "PL_A2DP_DEBUG_SEQ_MIN..MAX range, logged as 'seq=N'). Sends 'CANCELCONNECT N' "
            "instead of bare 'CANCELCONNECT'. Requires --cancel-connect; ignored otherwise."
        ),
    )
    ap.add_argument(
        "--bootsel",
        action="store_true",
        help=(
            "bead pico-link-vu4: reboot the board into the USB mass-storage bootloader "
            "(reset_usb_boot over the CDC bulk path, not the STALLing vendor control "
            "transfer -- see pico-link-d74). Sent last, after any other commands. Needs "
            "a PL_DEBUG_REMOTE build and a board whose main loop is actually running -- "
            "NOT a substitute for physical BOOTSEL on a wedged or panicking board."
        ),
    )
    ap.add_argument("--vid", type=lambda s: int(s, 0), default=None, help=f"USB vendor ID (default {DEFAULT_VID:#06x} if neither --vid nor --pid is given)")
    ap.add_argument("--pid", type=lambda s: int(s, 0), default=None, help=f"USB product ID (default {DEFAULT_PID:#06x} if neither --vid nor --pid is given)")
    ap.add_argument("--list", action="store_true", help="enumerate candidate devices and exit")
    ap.add_argument("--delay", type=float, default=0.3, help="seconds to sleep between commands (default 0.3 -- gives a frame or two to render)")
    ap.add_argument("--quiet", action="store_true", help="suppress the banner/per-command echo")
    ap.add_argument(
        "--no-confirm",
        action="store_true",
        help="send without checking that anything is acting on the commands (exit 0 once written)",
    )
    ap.add_argument(
        "--confirm-timeout",
        type=float,
        default=2.0,
        help="seconds to wait for the firmware to answer before warning (default 2)",
    )
    ap.add_argument(
        "--max-seconds",
        type=float,
        default=None,
        help="hard wall-clock self-kill, exit 75 (default: computed from the commands; 0 disables)",
    )
    args = ap.parse_args(argv)

    backend = get_backend()
    if backend is None:
        print("Could not load a libusb1 backend. Is libusb installed? (brew install libusb)", file=sys.stderr)
        sys.exit(2)

    vid, pid = args.vid, args.pid
    # With no filter, only the board: an unfiltered search takes whatever
    # USB device enumerates first. --list still shows everything.
    if vid is None and pid is None and not args.list:
        vid, pid = DEFAULT_VID, DEFAULT_PID
    devs = candidate_devices(vid, pid, backend)

    if args.list:
        if not devs:
            print("No matching USB devices found.")
        for d in devs:
            print(describe(d))
        return

    if not devs:
        print(
            "No matching USB device found. Is the board plugged in and enumerated?\n"
            "Try --list with no --vid/--pid to see everything, or pass --vid/--pid explicitly.",
            file=sys.stderr,
        )
        sys.exit(1)
    if len(devs) > 1:
        print(f"Warning: {len(devs)} matching devices found, using the first: {describe(devs[0])}", file=sys.stderr)

    lines = []
    try:
        for tok in args.commands:
            lines.append(to_protocol_line(tok))
        for raw in args.raw:
            lines.append(raw.strip())
        if args.scan:
            lines.append("SCAN")
        if args.connect is not None:
            lines.append(to_connect_line(args.connect))
        if args.disconnect:
            lines.append("DISCONNECT")
        if args.seq is not None and not args.cancel_connect:
            raise ValueError("--seq requires --cancel-connect")
        if args.cancel_connect:
            if args.seq is not None:
                if not (0 <= args.seq <= 0xFFFF):
                    raise ValueError(f"--seq must be 0..65535, got {args.seq}")
                lines.append(f"CANCELCONNECT {args.seq}")
            else:
                lines.append("CANCELCONNECT")
        if args.bootsel:
            # Sent last and unconditionally last of all -- reset_usb_boot()
            # on the firmware side is noreturn, so anything queued after it
            # would never be seen anyway.
            lines.append("BOOTSEL")
    except ValueError as e:
        print(f"error: {e}", file=sys.stderr)
        sys.exit(2)

    if not lines:
        print(
            "No commands given -- nothing to send. Pass e.g. UP DOWN SELECT, --raw 'NAV JUMP -3', "
            "--connect AABBCCDDEEFF, --disconnect, --cancel-connect, or --bootsel.",
            file=sys.stderr,
        )
        sys.exit(2)

    dev = devs[0]
    cfg, data_iface, out_ep = find_cdc_data_interface(dev)
    if data_iface is None:
        print(f"No CDC-Data interface (class 0x0A) with a bulk OUT endpoint found on {describe(dev)}.", file=sys.stderr)
        sys.exit(1)

    iface_num = data_iface.bInterfaceNumber

    in_ep = None
    if not args.no_confirm:
        in_ep = next(
            (ep for ep in data_iface if usb.util.endpoint_direction(ep.bEndpointAddress) == usb.util.ENDPOINT_IN),
            None,
        )
        if in_ep is None:
            print(f"No bulk IN endpoint on {describe(dev)}; use --no-confirm to send blind.", file=sys.stderr)
            sys.exit(1)

    max_seconds = args.max_seconds
    if max_seconds is None:
        max_seconds = 15.0 + args.confirm_timeout + len(lines) * (max(args.delay, 0) + 1.0)
    hardwall.arm(max_seconds)

    status = 0
    try:
        try:
            if dev.is_kernel_driver_active(iface_num):
                try:
                    dev.detach_kernel_driver(iface_num)
                except Exception:
                    pass
        except (NotImplementedError, usb.core.USBError):
            pass

        usb.util.claim_interface(dev, iface_num)

        if not args.quiet:
            print(f"# direct-USB CDC sender -- claimed iface {iface_num} on {describe(dev)}", file=sys.stderr)

        try:
            answered = True
            if in_ep is not None:
                answered, bytes_seen = probe_parser(dev, in_ep, out_ep, args.confirm_timeout)
                if not answered:
                    print(unconfirmed_message(bytes_seen), file=sys.stderr)

            for i, line in enumerate(lines):
                payload = (line + "\n").encode("ascii")
                dev.write(out_ep.bEndpointAddress, payload, timeout=1000)
                if not args.quiet:
                    print(f"# sent: {line}", file=sys.stderr)
                if i < len(lines) - 1 and args.delay > 0:
                    time.sleep(args.delay)
        except usb.core.USBError as e:
            # A release build never reads its CDC input, so after 256 bytes
            # (counted across runs) writes start timing out.
            print(
                f"ERROR: USB transfer failed, not everything was sent: {e}\n"
                "If it is a timeout, the board is not reading its input: a release build\n"
                "(no PL_DEBUG_REMOTE) or a hung main loop.",
                file=sys.stderr,
            )
            status = EXIT_UNCONFIRMED
        else:
            if in_ep is not None and any(line in REBOOT_LINES for line in lines):
                # Leaving the bus is better proof than any console line, and
                # works with a dead console TX.
                if wait_until_gone(dev, backend, REBOOT_WAIT_SECS):
                    if not args.quiet:
                        print("# confirmed: the board left the bus", file=sys.stderr)
                else:
                    print(
                        f"ERROR: the board did not reboot within {REBOOT_WAIT_SECS:.0f}s. "
                        "Use physical BOOTSEL.",
                        file=sys.stderr,
                    )
                    status = EXIT_UNCONFIRMED
            elif not answered:
                status = EXIT_UNCONFIRMED
    finally:
        # After --bootsel the board has dropped off the bus, so release/dispose
        # below can throw, which is expected.
        try:
            usb.util.release_interface(dev, iface_num)
        except Exception:
            pass
        try:
            usb.util.dispose_resources(dev)
        except Exception:
            pass
        if not args.quiet:
            print("# released interface, no tty was ever opened", file=sys.stderr)

    if status:
        sys.exit(status)


if __name__ == "__main__":
    main()
