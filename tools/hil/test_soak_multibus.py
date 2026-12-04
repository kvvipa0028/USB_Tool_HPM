"""Offline contract test for tools/hil/soak_multibus.py."""

from __future__ import annotations

import json
from pathlib import Path
import sys
import tempfile
import unittest

HIL_DIR = Path(__file__).resolve().parent
if str(HIL_DIR) not in sys.path:
    sys.path.insert(0, str(HIL_DIR))

import soak_multibus  # noqa: E402


class SoakMultibusTests(unittest.TestCase):
    def test_offline_short_soak_writes_json_and_markdown_reports(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            rc = soak_multibus.main(
                [
                    "--mode",
                    "offline",
                    "--duration-sec",
                    "0.3",
                    "--interval-ms",
                    "10",
                    "--progress-sec",
                    "0.1",
                    "--report-dir",
                    tmp,
                ]
            )
            self.assertEqual(rc, 0)
            json_path = Path(tmp) / "soak_result.json"
            md_path = Path(tmp) / "验证报告.md"
            self.assertTrue(json_path.is_file())
            self.assertTrue(md_path.is_file())
            data = json.loads(json_path.read_text(encoding="utf-8"))
            self.assertEqual(data["mode"], "offline")
            self.assertEqual(data["verdict"], "PASS")
            self.assertGreater(data["rounds"], 0)
            self.assertEqual(data["buses"]["offline_i2c_eeprom"]["fail"], 0)
            self.assertEqual(data["buses"]["offline_i2c_eeprom"]["ok"], data["rounds"])
