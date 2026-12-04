"""Contract tests verifying tools/hil/adapters/sdk.py against usb-bustool-c."""

from __future__ import annotations

from pathlib import Path
import sys
import unittest

HIL_DIR = Path(__file__).resolve().parent
if str(HIL_DIR) not in sys.path:
    sys.path.insert(0, str(HIL_DIR))

from adapters.sdk import ErrorCode, SdkAdapter  # noqa: E402
from usb_bustool import DeviceError, PortRole, _ffi  # noqa: E402


class SdkAdapterTests(unittest.TestCase):
    def setUp(self) -> None:
        try:
            _ffi.get_lib()
        except Exception as exc:  # pragma: no cover
            self.fail(f"usb_bustool shared library must be built before running HIL tests: {exc}")

    def test_invalid_mode_is_rejected_without_fallback(self) -> None:
        with self.assertRaises(ValueError):
            SdkAdapter("auto")

    def test_offline_adapter_covers_control_cas_and_unsupported_buses(self) -> None:
        adapter = SdkAdapter("offline")
        with adapter.open() as dev:
            caps = dev.capabilities()
            self.assertEqual(caps.port_count, 1)
            dev.i2c_write(0x50, b"\x00\xab\xcd")
            self.assertEqual(dev.i2c_write_read(0x50, b"\x00", 2), b"\xab\xcd")
            self.assertEqual(dev.scan(), [0x50])
            self.assertEqual(dev.recover().reason, 0)

            st = dev.port_state()
            cfg = st.config
            cfg.role = PortRole.SLAVE
            st = dev.configure_port(cfg, expected_generation=st.config_generation)
            dev.table_write(0, b"\x11\x22", expected_generation=0)
            conflict = adapter.run_step(
                "stale_cas", lambda: dev.table_write(0, b"\x33\x44", expected_generation=0)
            )
            self.assertFalse(conflict.ok)
            self.assertEqual(conflict.evidence, "model")
            self.assertEqual(conflict.status, 7)
            self.assertFalse(conflict.result_unknown)
            self.assertFalse(conflict.session_invalidated)

            for label, call in (("gpio", dev.gpio_caps), ("uart", dev.uart_caps)):
                res = adapter.run_step(label, call)
                self.assertFalse(res.ok)
                self.assertIn("USB", res.detail)

        with self.assertRaises(DeviceError) as cm:
            dev.ping()
        self.assertEqual(cm.exception.code, ErrorCode.NULL_HANDLE)


if __name__ == "__main__":
    unittest.main()
