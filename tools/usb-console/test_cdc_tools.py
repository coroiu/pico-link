#!/usr/bin/env python3
"""cdc_sender.py / cdc_rw.py against a fake board; never touches the USB bus.
Run: python3 tools/usb-console/test_cdc_tools.py"""
import contextlib
import io
import subprocess
import sys
import unittest
from pathlib import Path
from unittest import mock

import usb.core
import usb.util

import cdc_reader
import cdc_rw
import cdc_sender
import pl_eq_import
import pl_eq_ops
import pl_telemetry

HERE = Path(__file__).resolve().parent


class Ep:
    def __init__(self, address):
        self.bEndpointAddress = address


class FakeBoard:
    """kind: debug | release | silent | full (input FIFO full)."""

    idVendor, idProduct, bus, address = 0x2E8A, 0x000C, 1, 5
    iManufacturer = iProduct = iSerialNumber = 0

    def __init__(self, kind, reboots=True):
        self.kind, self.reboots = kind, reboots
        self.sent, self.pending, self.gone = [], [], False

    def is_kernel_driver_active(self, _):
        return False

    def write(self, _ep, data, timeout=None):
        if self.kind == "full":
            raise usb.core.USBTimeoutError("Operation timed out", errno=60)
        line = bytes(data).decode().strip()
        self.sent.append(line)
        if self.kind == "debug":
            if line == "VOL GET":
                # Split inside the marker: two reads must still match.
                self.pending += [b"vol ", b"c0 v=0 m=0\r\n"]
            if line in ("BOOTSEL", "REBOOT") and self.reboots:
                self.gone = True

    def read(self, _ep, _size, timeout=None):
        if self.pending:
            return self.pending.pop(0)
        if self.kind == "release" and self.sent:
            return b"ctr seq=1\r\n"
        raise usb.core.USBTimeoutError("Operation timed out", errno=60)


class SenderTest(unittest.TestCase):
    def run_sender(self, board, *argv):
        iface = [Ep(0x03), Ep(0x83)]
        iface_obj = mock.MagicMock(bInterfaceNumber=3)
        iface_obj.__iter__.side_effect = lambda: iter(iface)
        err = io.StringIO()
        with mock.patch.multiple(
            cdc_sender,
            get_backend=lambda: object(),
            candidate_devices=lambda *a: [] if board.gone else [board],
            find_cdc_data_interface=lambda d: (None, iface_obj, iface[0]),
            REBOOT_WAIT_SECS=0.1,
            STALE_DRAIN_SECS=0.05,
        ), mock.patch.multiple(
            usb.util,
            claim_interface=mock.DEFAULT,
            release_interface=mock.DEFAULT,
            dispose_resources=mock.DEFAULT,
        ), contextlib.redirect_stderr(err):
            try:
                cdc_sender.main(["--confirm-timeout", "0.1", "--delay", "0", "--max-seconds", "0", *argv])
                code = 0
            except SystemExit as e:
                code = e.code
        return code, err.getvalue()

    def test_debug_build_is_confirmed(self):
        board = FakeBoard("debug")
        code, err = self.run_sender(board, "UP")
        self.assertEqual((code, board.sent), (0, ["VOL GET", "NAV UP"]))
        self.assertNotIn("WARNING", err)

    def test_release_build_warns_and_fails(self):
        code, err = self.run_sender(FakeBoard("release"), "--quiet", "UP")
        self.assertEqual(code, 3)
        self.assertIn("release build", err)

    def test_silent_board_warns_but_still_sends(self):
        board = FakeBoard("silent")
        code, err = self.run_sender(board, "UP")
        self.assertEqual((code, board.sent), (3, ["VOL GET", "NAV UP"]))
        self.assertIn("no console output", err)

    def test_stale_answer_does_not_confirm(self):
        board = FakeBoard("release")
        board.pending = [b"debug-remote: VOL GET -> dispatched\r\n"]
        self.assertEqual(self.run_sender(board, "UP")[0], 3)

    def test_write_timeout(self):
        code, err = self.run_sender(FakeBoard("full"), "UP")
        self.assertEqual(code, 3)
        self.assertIn("not reading its input", err)

    def test_bootsel_confirmed_by_leaving_the_bus(self):
        self.assertEqual(self.run_sender(FakeBoard("debug"), "--bootsel")[0], 0)

    def test_bootsel_that_does_nothing_fails(self):
        for kind in ("release", "debug"):
            with self.subTest(kind):
                code, err = self.run_sender(FakeBoard(kind, reboots=False), "--bootsel")
                self.assertEqual(code, 3)
                self.assertIn("did not reboot", err)

    def test_no_confirm_sends_only_the_commands(self):
        board = FakeBoard("release")
        code, _ = self.run_sender(board, "--no-confirm", "UP")
        self.assertEqual((code, board.sent), (0, ["NAV UP"]))


class DeviceSelectionTest(unittest.TestCase):
    def searched(self, tool, *argv):
        with mock.patch.object(tool, "get_backend", return_value=object()), mock.patch.object(
            tool, "candidate_devices", return_value=[]
        ) as find, contextlib.redirect_stderr(io.StringIO()), contextlib.redirect_stdout(io.StringIO()):
            with contextlib.suppress(SystemExit):
                tool.main(list(argv))
        return [c.args[:2] for c in find.call_args_list]

    def test_no_filter_means_only_the_board(self):
        for tool in (cdc_sender, cdc_reader):
            with self.subTest(tool.__name__):
                # One search, never a wider one after the board is not found.
                self.assertEqual(self.searched(tool), [(0x2E8A, 0x000C)])
                self.assertEqual(self.searched(tool, "--vid", "0x1234"), [(0x1234, None)])
                self.assertEqual(self.searched(tool, "--list"), [(None, None)])


    def test_control_tools_never_widen_the_search(self):
        for tool in (pl_eq_ops, pl_eq_import, pl_telemetry):
            with self.subTest(tool.__name__), mock.patch.object(
                tool, "get_backend", return_value=object()
            ), mock.patch.object(tool, "candidate_devices", return_value=[]) as find, contextlib.redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit) as e:
                    tool.find_device(0x2E8A, 0x000C)
                self.assertEqual(e.exception.code, 1)
                self.assertEqual([c.args[:2] for c in find.call_args_list], [(0x2E8A, 0x000C)])


class HardWallTest(unittest.TestCase):
    def test_cdc_rw_exits_while_a_usb_call_hangs(self):
        script = (
            "import time, cdc_rw, usb.core\n"
            "usb.core.find = lambda **k: time.sleep(60)\n"
            "cdc_rw.main(['--max-seconds', '0.2'])\n"
        )
        p = subprocess.run([sys.executable, "-c", script], cwd=HERE, capture_output=True, timeout=30)
        self.assertEqual(p.returncode, 75)
        self.assertIn(b"HARD WALL", p.stderr)

    def test_cdc_rw_default_wall_follows_duration(self):
        with mock.patch.object(cdc_rw.hardwall, "arm") as arm, mock.patch.object(usb.core, "find", return_value=None):
            with self.assertRaises(SystemExit):
                cdc_rw.main(["--duration", "7"])
        arm.assert_called_once_with(17.0)


if __name__ == "__main__":
    unittest.main()
