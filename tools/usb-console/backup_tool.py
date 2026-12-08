#!/usr/bin/env python3
"""Backup / restore a Pico Link's device state over the iface-6 config
interface, without the web UI (bead pico-link-vu67.7, S5 hardware proof tool).

Built to the wire contract in
.planning/design/2026-12-06-backup-wire-protocol.md: HOST_OP ops 14-20 plus
GET_BACKUP (bRequest 0x09, IN, wValue = byte offset). Single process, direct
libusb via pyusb (CLASS/INTERFACE control transfers on wIndex 6) -- it never
opens a /dev/cu.usbmodem* node. Reuses the transport helpers in pl_eq_ops.py
(same interface, same discipline). One tool on the bus at a time: do not run
it alongside cdc_reader.py / cdc_sender.py.

Commands:
  python3 backup_tool.py info                 # GET_INFO: info_ver, op_mask bits 14-20, backup_max_len
  python3 backup_tool.py export FILE          # BACKUP_PREPARE + paged GET_BACKUP; verifies len and crc32
  python3 backup_tool.py plan FILE            # BEGIN + CHUNKs + PLAN; prints the plan, writes nothing
  python3 backup_tool.py apply FILE [--yes]   # plan, then APPLY, then poll RESTORE_STATUS to completion
  python3 backup_tool.py status               # RESTORE_STATUS once
  python3 backup_tool.py abort                # RESTORE_ABORT
  python3 backup_tool.py selftest             # decoders vs fixtures/host_op (no hardware)

Exit status: 0 ok, 1 device/protocol failure (including a partial restore),
2 usage/environment.
"""
from __future__ import annotations

import argparse
import random
import struct
import sys
import time
import zlib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import pl_eq_ops as ops  # noqa: E402  (also exits 2 with a hint if pyusb is missing)

REQ_GET_INFO = 0x04
REQ_GET_BACKUP = 0x09

OP_BACKUP_PREPARE = 14
OP_RESTORE_BEGIN = 15
OP_RESTORE_CHUNK = 16
OP_RESTORE_PLAN = 17
OP_RESTORE_APPLY = 18
OP_RESTORE_ABORT = 19
OP_RESTORE_STATUS = 20

OP_NAMES = {
    14: "BACKUP_PREPARE", 15: "RESTORE_BEGIN", 16: "RESTORE_CHUNK", 17: "RESTORE_PLAN",
    18: "RESTORE_APPLY", 19: "RESTORE_ABORT", 20: "RESTORE_STATUS",
}

# fixtures/host_op/op-errors.json (the contract), by ordinal.
ERRORS = {
    0: "NONE", 1: "INVALID_REQUEST", 2: "UNKNOWN_OP", 3: "NOT_READY", 4: "STORE_FULL",
    5: "NOT_FOUND", 6: "CONFLICT", 7: "EDITOR_OPEN", 8: "NAME_TAKEN", 9: "NAME_INVALID",
    10: "BLOB_VERSION", 11: "BAND_COUNT", 12: "RESERVED_BAND_KIND", 13: "GAIN_RANGE",
    14: "FREQ_RANGE", 15: "Q_RANGE", 16: "PREAMP_RANGE", 17: "UNKNOWN_DEVICE",
    18: "PARSE_ERROR", 19: "APO_TOO_LARGE", 20: "DEVICE_BUSY", 21: "RADIO_BUSY",
    22: "NOT_CONNECTED", 23: "PAIRED_FULL", 24: "NO_SESSION",
}

RESTORE_STATES = {0: "idle", 1: "receiving", 2: "planned", 3: "applying", 4: "complete"}
DECISIONS = {1: "new (keyless)", 2: "update (bonded here)", 3: "update (keyless)"}
FAILED_KINDS = {0: "-", 1: "effect", 2: "device"}

PAGE = 512          # GET_BACKUP page size
CHUNK = 1000        # RESTORE_CHUNK data bytes (wire max)
MAX_IMAGE = 4096    # RESTORE_BEGIN total_len upper bound
APPLY_TIMEOUT_S = 30.0


class ToolError(Exception):
    pass


# Random start per process: a fixed start collides with the previous process's
# last GET_OP_STATUS seq and reads a stale result as ours.
_seq = random.SystemRandom().randrange(0, 255)


def next_seq() -> int:
    global _seq
    _seq = (_seq % 255) + 1  # never 0
    return _seq


# --- decoders (pure, used by selftest) --------------------------------------


def decode_prepare(payload: bytes) -> dict:
    if len(payload) < 8:
        raise ToolError(f"BACKUP_PREPARE payload is {len(payload)} bytes, expected 8")
    length, crc, seq = struct.unpack("<HIH", payload[:8])
    return {"len": length, "crc32": crc, "backup_seq": seq}


def decode_plan(payload: bytes) -> dict:
    if len(payload) < 11:
        raise ToolError(f"RESTORE_PLAN payload is {len(payload)} bytes, expected >= 11")
    (settings_changed, effects_create, effects_overwrite, devices_new, devices_update,
     devices_need_pairing, skipped_unknown, store_full, device_count) = struct.unpack("<9B", payload[:9])
    if len(payload) < 9 + device_count + 2:
        raise ToolError("RESTORE_PLAN payload shorter than its device_count says")
    decisions = list(payload[9:9 + device_count])
    (token,) = struct.unpack("<H", payload[9 + device_count:11 + device_count])
    return {
        "settings_changed": settings_changed, "effects_create": effects_create,
        "effects_overwrite": effects_overwrite, "devices_new": devices_new,
        "devices_update": devices_update, "devices_need_pairing": devices_need_pairing,
        "skipped_unknown": skipped_unknown, "store_full": store_full,
        "decisions": decisions, "plan_token": token,
    }


def decode_restore_status(payload: bytes) -> dict:
    if len(payload) < 6:
        raise ToolError(f"RESTORE_STATUS payload is {len(payload)} bytes, expected 6")
    state, done, total, failed, failed_kind, failed_index = struct.unpack("<6B", payload[:6])
    return {"state": state, "done": done, "total": total, "failed": failed,
            "failed_kind": failed_kind, "failed_index": failed_index}


def fmt_plan(p: dict) -> str:
    lines = [
        f"settings changed : {p['settings_changed']}",
        f"effects          : {p['effects_create']} create, {p['effects_overwrite']} overwrite",
        f"devices          : {p['devices_new']} new, {p['devices_update']} update, "
        f"{p['devices_need_pairing']} need pairing",
        f"skipped unknown  : {p['skipped_unknown']}",
        f"plan_token       : {p['plan_token']:#06x}",
    ]
    for i, d in enumerate(p["decisions"]):
        lines.append(f"  device[{i}] -> {DECISIONS.get(d, f'unknown({d})')}")
    return "\n".join(lines)


# --- device ops ---------------------------------------------------------------


def run_op(dev, op: int, body: bytes = b"", timeout: float = 5.0) -> dict:
    """Sends one HOST_OP and polls GET_OP_STATUS for ITS seq. Raises ToolError on
    a rejected result, with the error name (and any per-record detail)."""
    seq = next_seq()
    ops.send_host_op(dev, op, seq, 0, body)
    status = ops.poll_op_status(dev, seq, timeout=timeout, interval=0.02)
    if status.get("seq") != seq or status.get("state", 0) == 0:
        raise ToolError(f"{OP_NAMES[op]}: no result for seq {seq} within {timeout}s (last status: {status})")
    if status["state"] == 2:
        err = ERRORS.get(status["error"], f"unknown({status['error']})")
        detail = ""
        if status["line"] or status["band"] or status["effect_id"]:
            detail = (f" [section={status['effect_id']} record={status['line']} "
                      f"band/value={status['band']}/{status['value']:.3g}]")
        if status["error"] == 4 and len(status["payload"]) >= 2:
            detail += f" [delete {status['payload'][0]} effect(s) / {status['payload'][1]} device(s) first]"
        raise ToolError(f"{OP_NAMES[op]} rejected: {err}{detail}")
    return status


def get_info(dev) -> bytes:
    return bytes(dev.ctrl_transfer(ops.BM_REQUEST_TYPE_IN, REQ_GET_INFO, 0, ops.ITF_NUM_CONFIG, 64))


def decode_info(buf: bytes) -> dict:
    if len(buf) < 51:
        raise ToolError(f"GET_INFO returned {len(buf)} bytes (expected at least 51)")
    info_ver = buf[0]
    op_mask = struct.unpack("<I", buf[45:49])[0]
    out = {"info_ver": info_ver, "op_mask": op_mask, "version": buf[9:9 + buf[8]].decode("utf-8", "replace")}
    out["backup_max_len"] = struct.unpack("<H", buf[51:53])[0] if len(buf) >= 53 else None
    return out


def cmd_info(args) -> int:
    dev = ops.connect(args.vid, args.pid)
    info = decode_info(get_info(dev))
    have = [n for n in range(14, 21) if info["op_mask"] & (1 << n)]
    print(f"info_ver={info['info_ver']} fw={info['version']!r} op_mask={info['op_mask']:#010x} "
          f"backup ops present: {have} backup_max_len={info['backup_max_len']}")
    return 0 if len(have) == 7 and info["backup_max_len"] else 1


def do_export(dev) -> bytes:
    prep = decode_prepare(run_op(dev, OP_BACKUP_PREPARE)["payload"])
    print(f"prepared: len={prep['len']} crc32={prep['crc32']:#010x} backup_seq={prep['backup_seq']}")
    image = bytearray()
    while len(image) < prep["len"]:
        want = min(PAGE, prep["len"] - len(image))
        page = bytes(dev.ctrl_transfer(ops.BM_REQUEST_TYPE_IN, REQ_GET_BACKUP, len(image), ops.ITF_NUM_CONFIG, want))
        if not page:
            raise ToolError(f"GET_BACKUP returned 0 bytes at offset {len(image)} of {prep['len']}")
        image += page
    tail = bytes(dev.ctrl_transfer(ops.BM_REQUEST_TYPE_IN, REQ_GET_BACKUP, prep["len"], ops.ITF_NUM_CONFIG, 16))
    if tail:
        raise ToolError(f"GET_BACKUP at offset==len returned {len(tail)} bytes, expected 0")
    crc = zlib.crc32(bytes(image)) & 0xFFFFFFFF
    if len(image) != prep["len"] or crc != prep["crc32"]:
        raise ToolError(f"image mismatch: got len={len(image)} crc32={crc:#010x}, "
                        f"prepare said len={prep['len']} crc32={prep['crc32']:#010x}")
    return bytes(image)


def cmd_export(args) -> int:
    dev = ops.connect(args.vid, args.pid)
    image = do_export(dev)
    Path(args.file).write_bytes(image)
    print(f"wrote {args.file}: {len(image)} bytes, crc32 verified")
    return 0


def stage(dev, image: bytes) -> dict:
    if not 1 <= len(image) <= MAX_IMAGE:
        raise ToolError(f"image is {len(image)} bytes, RESTORE_BEGIN accepts 1..={MAX_IMAGE}")
    crc = zlib.crc32(image) & 0xFFFFFFFF
    run_op(dev, OP_RESTORE_BEGIN, struct.pack("<HI", len(image), crc))
    for off in range(0, len(image), CHUNK):
        run_op(dev, OP_RESTORE_CHUNK, struct.pack("<H", off) + image[off:off + CHUNK])
    plan = decode_plan(run_op(dev, OP_RESTORE_PLAN)["payload"])
    print(fmt_plan(plan))
    return plan


def cmd_plan(args) -> int:
    dev = ops.connect(args.vid, args.pid)
    stage(dev, Path(args.file).read_bytes())
    print("plan only: nothing was written (run `abort` to drop the staged session, or it expires after 2 s idle)")
    return 0


def cmd_apply(args) -> int:
    dev = ops.connect(args.vid, args.pid)
    plan = stage(dev, Path(args.file).read_bytes())
    if not args.yes:
        print("re-run with --yes to APPLY this plan (audio may drop out briefly while it is written)")
        run_op(dev, OP_RESTORE_ABORT)
        return 0
    run_op(dev, OP_RESTORE_APPLY, struct.pack("<H", plan["plan_token"]))
    print("applying ...")
    deadline = time.monotonic() + APPLY_TIMEOUT_S
    st = decode_restore_status(run_op(dev, OP_RESTORE_STATUS)["payload"])
    while st["state"] == 3 and time.monotonic() < deadline:
        time.sleep(0.25)
        st = decode_restore_status(run_op(dev, OP_RESTORE_STATUS)["payload"])
        print(f"  state={RESTORE_STATES[st['state']]} done={st['done']}/{st['total']} failed={st['failed']}")
    print(fmt_status(st))
    if st["state"] != 4:
        raise ToolError("restore did not reach `complete` before the timeout")
    if st["failed"]:
        raise ToolError("PARTIAL RESTORE: re-run the same file (merge is idempotent)")
    print("restore complete, no failures")
    return 0


def fmt_status(st: dict) -> str:
    return (f"state={RESTORE_STATES.get(st['state'], st['state'])} done={st['done']}/{st['total']} "
            f"failed={st['failed']} failed_kind={FAILED_KINDS.get(st['failed_kind'], st['failed_kind'])} "
            f"failed_index={st['failed_index']}")


def cmd_status(args) -> int:
    dev = ops.connect(args.vid, args.pid)
    print(fmt_status(decode_restore_status(run_op(dev, OP_RESTORE_STATUS)["payload"])))
    return 0


def cmd_abort(args) -> int:
    dev = ops.connect(args.vid, args.pid)
    run_op(dev, OP_RESTORE_ABORT)
    print("aborted")
    return 0


def cmd_selftest(_args) -> int:
    fx = Path(__file__).resolve().parents[2] / "fixtures" / "host_op"
    prep = (fx / "status-backup-prepare.bin").read_bytes()
    p = decode_prepare(prep[ops.OP_STATUS_HEADER_LEN:])
    assert p == {"len": 0x138, "crc32": 0x7FEACDAE, "backup_seq": 1}, p
    # RESTORE_BEGIN request fixture: header(4) + u16 len + u32 crc
    begin = (fx / "request-restore-begin.bin").read_bytes()
    assert begin[4:] == struct.pack("<HI", p["len"], p["crc32"]), begin.hex()
    apply_req = (fx / "request-restore-apply.bin").read_bytes()
    assert apply_req[:2] == bytes([1, OP_RESTORE_APPLY]) and len(apply_req) == 6
    plan = decode_plan((fx / "status-restore-plan.bin").read_bytes()[ops.OP_STATUS_HEADER_LEN:])
    assert plan["plan_token"] != 0 and len(plan["decisions"]) <= 8, plan
    st = decode_restore_status((fx / "status-restore-status-complete.bin").read_bytes()[ops.OP_STATUS_HEADER_LEN:])
    assert st["state"] == 4, st
    chunk = (fx / "request-restore-chunk.bin").read_bytes()
    assert chunk[:2] == bytes([1, OP_RESTORE_CHUNK]) and chunk[6:10] == b"PLBK", chunk[:12].hex()
    print("selftest ok: decoders match fixtures/host_op")
    print(fmt_plan(plan))
    print(fmt_status(st))
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)

    def common(p):
        p.add_argument("--vid", type=lambda s: int(s, 0), default=ops.DEFAULT_VID)
        p.add_argument("--pid", type=lambda s: int(s, 0), default=ops.DEFAULT_PID)

    for name, fn, needs_file in (("info", cmd_info, False), ("export", cmd_export, True), ("plan", cmd_plan, True),
                                 ("apply", cmd_apply, True), ("status", cmd_status, False), ("abort", cmd_abort, False)):
        p = sub.add_parser(name)
        common(p)
        if needs_file:
            p.add_argument("file")
        if name == "apply":
            p.add_argument("--yes", action="store_true", help="actually APPLY (default: plan, print, abort)")
        p.set_defaults(fn=fn)
    p = sub.add_parser("selftest")
    p.set_defaults(fn=cmd_selftest)

    args = ap.parse_args()
    try:
        return args.fn(args)
    except ToolError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1
    except ops.usb.core.USBError as exc:
        print(f"USB error: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
