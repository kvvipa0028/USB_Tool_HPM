import json
import os
import pathlib
import struct
import subprocess
import tempfile
import unittest


REPO_ROOT = pathlib.Path(__file__).resolve().parents[2]
CLI_PATH = REPO_ROOT / "host" / "target" / "release" / "usb-i2c"


class BootCliOfflineTest(unittest.TestCase):
    def test_pack_verify_tamper_and_offline_flash(self) -> None:
        if not CLI_PATH.exists():
            self.skipTest(f"CLI binary missing: {CLI_PATH}")

        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = pathlib.Path(tmp)
            raw_bin = tmp_dir / "app.bin"
            ubtfw = tmp_dir / "app.ubtfw"
            tampered = tmp_dir / "tampered.ubtfw"

            payload = struct.pack("<I", 0x48504D21) + (b"\x5a" * 4092)
            raw_bin.write_bytes(payload)

            pack = subprocess.run(
                [
                    str(CLI_PATH),
                    "--offline",
                    "--json",
                    "boot",
                    "pack",
                    "--input",
                    str(raw_bin),
                    "--output",
                    str(ubtfw),
                    "--version",
                    "0.7.0",
                    "--seq",
                    "1",
                    "--dev-key",
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(pack.returncode, 0, pack.stderr)
            pack_json = json.loads(pack.stdout)
            self.assertTrue(pack_json["ok"])
            self.assertEqual(pack_json["data"]["header"]["version"], "0.7.0")
            self.assertEqual(pack_json["data"]["total_bytes"], 256 + 4096)

            verify = subprocess.run(
                [str(CLI_PATH), "--json", "boot", "verify", str(ubtfw)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(verify.returncode, 0, verify.stderr)
            self.assertTrue(json.loads(verify.stdout)["data"]["verified"])

            bad_bytes = bytearray(ubtfw.read_bytes())
            bad_bytes[300] ^= 0xFF
            tampered.write_bytes(bytes(bad_bytes))
            bad_verify = subprocess.run(
                [str(CLI_PATH), "--json", "boot", "verify", str(tampered)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(bad_verify.returncode, 0)
            self.assertFalse(json.loads(bad_verify.stdout)["ok"])

            flash = subprocess.run(
                [str(CLI_PATH), "--offline", "--json", "boot", "flash", str(ubtfw), "--confirm"],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(flash.returncode, 0, flash.stderr)
            flash_json = json.loads(flash.stdout)
            self.assertTrue(flash_json["ok"])
            self.assertEqual(flash_json["data"]["info"]["state"], "confirmed")
            self.assertEqual(flash_json["data"]["info"]["running_version"], "0.7.0")


if __name__ == "__main__":
    unittest.main()
