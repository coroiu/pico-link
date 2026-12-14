# USB console reader

Reads the firmware's USB-CDC debug console (boot banner, heartbeat, log
lines) for the Pico Link verification loop.

**Default / safe path: `cdc_reader.py`.** Talks directly to the CDC-Data
bulk endpoint over libusb (pyusb). It never opens a `/dev/cu.usbmodem*`
node — no tty, no AppleUSBCDC kext involvement at all.

**Fallback / risky path: `tty_fallback.py`.** Opens the tty node the normal
way. Only reach for this if the direct path doesn't work for your situation;
see "When the direct path won't work" below.

## Why this exists

USB CDC over the macOS tty path is implicated in kernel panics on this
machine ([tinygo-org/tinygo#5531](https://github.com/tinygo-org/tinygo/issues/5531)).
The linked issue documents the panics but not the mechanism, so the cause is
unknown and the risk is treated as real, not hypothetical. A crashed laptop
also loses any beads board state since the last `bd dolt push`. C-first
firmware bring-up means many more flash-and-read cycles ahead of us, so this
was made the default now rather than after it bites someone.

Bonus: a direct-USB reader claims the CDC-Data interface exclusively, so
there is structurally only ever one reader. The tty path lets two readers
(e.g. two agents, or a leftover `screen` session) silently steal bytes from
each other — fragmented lines and counter jumps that are indistinguishable
from a real firmware bug. That cost real debugging time on 2026-08-27 (see
CLAUDE.md's CDC rules).

## Setup

```bash
pip3 install pyusb
brew install libusb   # if not already installed
```

No sudo, no kernel-extension changes, no SIP toggling.

## Usage

```bash
# See what's plugged in
python3 tools/usb-console/cdc_reader.py --list

# Stream to stdout until Ctrl-C
python3 tools/usb-console/cdc_reader.py

# Bounded capture, also saved to a file
python3 tools/usb-console/cdc_reader.py --duration 5 --out /tmp/capture.log

# Override device match (firmware descriptors may change post-C-first)
python3 tools/usb-console/cdc_reader.py --vid 0x2e8a --pid 0x000a

# If the target firmware's wait_connection()-style gate needs DTR
python3 tools/usb-console/cdc_reader.py --assert-dtr
```

Exits cleanly on Ctrl-C (open-ended captures) or at `--duration` (bounded
captures); the interface is always released and the device handle disposed
on the way out, whichever path triggered exit — no lingering claim.

## What was actually measured (2026-08-27)

Against the running `pico-link (spike)` embassy-usb firmware
(`0x2e8a:0x000a`, CDC-Data interface #1, bulk IN endpoint `0x82`):

- `usb.core.find()` with the libusb1 backend enumerated the device.
- `dev.is_kernel_driver_active(1)` reported `True` (AppleUSBCDC has it).
- `dev.detach_kernel_driver(1)` failed: `[Errno 13] Access denied
  (insufficient permissions)`. This is expected on macOS without extra
  entitlements/sudo and was NOT a blocker.
- `usb.util.claim_interface(dev, 1)` **succeeded anyway**, immediately after
  the detach failure. macOS's IOKit-backed libusb driver does not require
  the detach step that Linux does.
- A subsequent bulk read (`dev.read(0x82, 64, timeout=200)`) over a 3-second
  window returned 231 bytes of real firmware output:
  `heartbeat 26 btstack_timer_fired=0\r\ns=0x7 p=0x0 l=0x0 c=0x0 d=2\r\n...`
  — genuine heartbeat/status lines from the running firmware, not garbage.
- No `/dev/cu.usbmodem*` node was opened at any point (confirmed via
  `lsof`), and the existing tty node was untouched and unopened by anyone.
- `usb.util.release_interface()` + `usb.util.dispose_resources()` cleanly
  released the claim afterward; the device was immediately available again.

**Conclusion: the direct-USB approach works on this Mac on the first
approach tried** for the thing that actually matters -- reading the
CDC-Data bulk endpoint without ever opening a tty. The `STOPPING RULE`
(stop after ~two failed approaches) was not triggered for that path.

**`--assert-dtr` is a measured partial exception.** Claiming the CDC-Data
interface (#1) and reading from it works cleanly with no sudo/entitlements.
But `SET_CONTROL_LINE_STATE` targets the CDC-*Communication* interface (#0),
which needs its own claim -- and on this Mac, claiming interface 0 fails
with `[Errno 13] Access denied` even after a `detach_kernel_driver` attempt
(also EACCES, and non-fatal by design). Two approaches were tried against a
device re-enumerated as `0x2e8a:0x0009`:
  1. Claim iface 0 directly, no detach attempt first.
  2. Attempt `detach_kernel_driver(0)` (fails EACCES, ignored), then claim.

Both fail identically with EACCES on interface 0. Per the bead's stopping
rule, this was not pursued further (e.g. no attempt was made to run as root,
which the bead's safety rationale argues against anyway -- privilege
escalation is its own risk). `cdc_reader.py --assert-dtr` reports the
failure clearly and continues without DTR rather than pretending it
succeeded; **firmware whose console blocks on DTR (embassy-usb's
`wait_connection()` style gating) will need either `tty_fallback.py`'s
`ioctl`-based DTR assert, or -- the better fix -- for the firmware itself to
not gate its console on DTR.** The C-first / TinyUSB migration is a natural
point to make that call; flag it to Ada/Ruby rather than working around it
here. This does not affect the core capture path: interface-1 reads work
without DTR against every firmware observed so far (the spike firmware
streamed heartbeats with no DTR assert at all).

One bug this surfaced and fixed: an early version of `cdc_reader.py` opened
its `--out` file *after* claiming the interface; a bad path (e.g. a
read-only filesystem) then threw before the `try/finally` that releases the
interface, leaving a stale claim. Fixed by opening the output file first and
moving the entire claim/read/release sequence inside one `try/finally`.

## When the direct path won't work

Two things to try, per the bead's stopping rule, before falling back to the
tty:

1. Pass `--vid`/`--pid` explicitly — firmware descriptors will change once
   the C-first / TinyUSB firmware lands (ADR
   `.planning/decisions/2026-08-27-usb-device-stack-returns-to-tinyusb.md`),
   and auto-detection assumes the pico-sdk default `0x2e8a:0x000a`.
2. If `claim_interface` itself fails (not just `detach_kernel_driver`,
   which is expected to fail and is handled), something else likely has the
   interface open — check `lsof /dev/cu.usbmodem*` and close it. Do not fall
   back to the tty just because `detach_kernel_driver` logged a warning.

If both genuinely fail, use `tty_fallback.py` and follow CLAUDE.md's CDC
rules (open once, DTR asserted, never two readers) without exception.

## Sending commands: `cdc_sender.py`

Writes command lines to the same CDC-Data interface `cdc_reader.py` reads
from — direct-USB bulk OUT, no tty. This is the host side of
`firmware/src/debug_remote.c` (bead pico-link-cd3), a debug-only module
compiled in only when the firmware is built with `-DPL_DEBUG_REMOTE=ON`
(off by default; never in a release build).

```bash
# Drive the on-device UI without touching the d-pad
python3 tools/usb-console/cdc_sender.py UP DOWN SELECT

# Connect straight to a known headset address, skipping GAP inquiry (pico-link-g48)
python3 tools/usb-console/cdc_sender.py --connect AABBCCDDEEFF

# Reboot the board into the USB bootloader over CDC (pico-link-vu4)
python3 tools/usb-console/cdc_sender.py --bootsel
```

**It checks that something is listening** (pico-link-007). A release build
takes the bytes and ignores them, so the sender first asks `VOL GET` and waits
for an answer. With none it warns (release build if the board is printing;
dead console TX or stopped firmware if it is silent), sends anyway and exits 3.
For `BOOTSEL`/`REBOOT` success means the board left the bus. `--no-confirm`
skips both checks. The warning cannot prove the cause; it only says that
nothing confirmed the commands.

**`--bootsel`: unattended flashing, with a real limit.** It sends the
`BOOTSEL` protocol line; the firmware disconnects any Bluetooth link first and
then drops into the `RP2350` mass-storage bootloader, up to about 0.6 s later,
without anyone touching it (`firmware/src/reboot.h`; `REBOOT` restarts the
firmware the same way, and `PANIC` exercises the crash path). This exists because the vendor
CONTROL-transfer route (`picotool reboot`/`picotool load`, bead
pico-link-d74) STALLs on a healthy board and forces a physical unplug;
`BOOTSEL` over CDC rides the bulk data path instead, a different endpoint
entirely, so it isn't subject to that stall.

**It is not a substitute for physical BOOTSEL.** `debug_remote.c` is only
ever reached from the running main loop — a board that's wedged, panicking,
or hasn't gotten far enough into `main()` to poll the debug channel will
never see this command at all. If `--bootsel` doesn't work, treat that as
confirmation the board is stuck, not as a new mystery to chase; go press
the physical button. Only expect this to work against a board you already
know is alive (e.g. it's been logging heartbeats).

## Send and read in one process: `cdc_rw.py`

The firmware drops console output while no reader is attached, so running
`cdc_sender.py` and then `cdc_reader.py` separately loses the response
(bead pico-link-tq04). `cdc_rw.py` claims the interface once, reads for the
whole run, and writes the given raw lines after `--send-after` seconds.

```bash
python3 tools/usb-console/cdc_rw.py --duration 8 "PSRAM TEST" "UI DUMP"
python3 tools/usb-console/cdc_rw.py --duration 5      # read only
```

A hard wall (`--max-seconds`, default `--duration` + 10) exits 75 if a USB call
hangs, so the tool cannot keep holding the interface.

Same one-tool-on-the-bus rule as the others. The firmware also logs
`INPUT n=.. up=.. down=.. ...` lines (one per superloop drain, not per detent)
for physical encoder/button edges on every board.

## Coordinating with a flashing agent

Never run either script while another agent is actively flashing the board
(it will be enumerated as `0x2e8a:0x0009`, the RP2 BOOTSEL bootloader, or
simply vanish and re-enumerate). Check first:

```bash
system_profiler SPUSBDataType 2>/dev/null | grep -A6 "0x2e8a"
```

If you see product `Pico` / PID `0x0009`, the board is in BOOTSEL mode —
wait for it to re-enumerate as the CDC device before reading.

## Now-playing test sender: `np_send.py`

Stand-in for the Rust helper (bead pico-link-24wp.20): speaks the iface-7
now-playing protocol (`.planning/design/2026-12-06-now-playing-protocol.md`) via
CLASS/INTERFACE control transfers, wIndex 7. pyusb only, no tty. One tool on the
bus at a time.

```bash
python3 np_send.py --selftest            # encoders vs fixtures/nowplaying/*.bin, no USB
python3 np_send.py --dry-run --status --track Song Band --duration 200 --heartbeat 2
python3 np_send.py --status              # read + pretty-print the 58-byte status
python3 np_send.py --track "Song" "Band" --duration 200 --position 5 --state playing
python3 np_send.py --art cover.png --track Song Band   # converted to the art_w x art_h the status asks for
python3 np_send.py --heartbeat 10        # 1 Hz STATE for 10 s
python3 np_send.py --clear [--reason 0|1|2]
python3 np_send.py --demo                # scripted track list, then CLEAR
```

- `--art` needs Pillow (centre-crop, resize, RGB565 little-endian by default;
  `--art-byteorder big` if the device turns out to want the other order: the
  protocol only says "core's storage order"). Do not `pip install` into system
  Python; use a venv: `python3 -m venv ~/.venvs/np && ~/.venvs/np/bin/pip install pillow pyusb`.
- iface 7 firmware (24wp P3) is not built yet: only `--selftest` and `--dry-run`
  are verified; the live paths are unexercised against hardware.
