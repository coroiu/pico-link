#!/usr/bin/env python3
"""Checks pl_eq_ops.py's GET_RADIO decoder against fixtures/radio/* (written
by core's own tests). Run: python3 tools/usb-console/test_pl_radio.py"""
import json
import unittest
from pathlib import Path

from pl_eq_ops import decode_info, decode_radio

FIXTURES = Path(__file__).resolve().parents[2] / "fixtures"


class RadioDecodeTest(unittest.TestCase):
    def test_every_radio_fixture(self):
        paths = sorted((FIXTURES / "radio").glob("radio-*.bin"))
        self.assertTrue(paths)
        for path in paths:
            with self.subTest(path.name):
                expected = json.loads(path.with_suffix(".json").read_text())
                got = decode_radio(path.read_bytes())
                self.assertIsNotNone(got)
                self.assertEqual({k: got[k] for k in expected}, expected)

    def test_empty_reply_is_not_a_snapshot(self):
        self.assertIsNone(decode_radio(b""))

    def test_info_v5(self):
        info = decode_info((FIXTURES / "telemetry" / "info-v5.bin").read_bytes())
        self.assertEqual((info["info_ver"], info["radio_proto"], info["radio_max_len"]), (5, 1, 540))
        self.assertEqual(info["op_mask"] & (0x7F << 7), 0x7F << 7)


if __name__ == "__main__":
    unittest.main()
