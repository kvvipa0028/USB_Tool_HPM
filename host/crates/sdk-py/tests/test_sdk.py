"""Offline and optional real-hardware (USB_BUSTOOL_RUN_HW=1) tests for usb_bustool."""

from __future__ import annotations

import os
from pathlib import Path
import sys
import threading
import time
import unittest

SDK_PY_ROOT = Path(__file__).resolve().parents[1]
if str(SDK_PY_ROOT) not in sys.path:
    sys.path.insert(0, str(SDK_PY_ROOT))

from usb_bustool import (
    BackendKind,
    CaptureStatus,
    Device,
    DeviceError,
    ErrorCode,
    GpioPull,
    PortRole,
    api_version,
    list_devices,
)


class SdkOfflineTests(unittest.TestCase):
    def test_offline_i2c_cas_conflict_and_unsupported(self) -> None:
        self.assertEqual(api_version(), 1)
        with Device.offline() as dev:
            self.assertTrue(dev.is_usable)
            self.assertEqual(dev.backend_kind, BackendKind.OFFLINE)
            self.assertIn("offline", dev.ping())
            caps = dev.capabilities()
            self.assertEqual(caps.port_count, 1)
            self.assertEqual(caps.max_transfer, 256)

            dev.i2c_write(0x50, b"\x20\x12\x34\x56")
            self.assertEqual(dev.i2c_write_read(0x50, b"\x20", 3), b"\x12\x34\x56")
            self.assertEqual(dev.scan(), [0x50])
            self.assertTrue(dev.probe(0x50))
            self.assertFalse(dev.probe(0x48))
            rec = dev.recover()
            self.assertEqual(rec.reason, 0)

            st = dev.port_state()
            cfg = st.config
            cfg.role = PortRole.SLAVE
            st = dev.configure_port(cfg, expected_generation=st.config_generation)
            self.assertEqual(st.config.role, PortRole.SLAVE)
            gen = dev.table_write(4, b"\xAA\x55", expected_generation=0)
            self.assertEqual(gen, 1)
            data, rd_gen = dev.table_read(4, 2)
            self.assertEqual(data, b"\xAA\x55")
            self.assertEqual(rd_gen, 1)

            with self.assertRaises(DeviceError) as cm:
                dev.table_write(4, b"\x00\x00", expected_generation=0)
            self.assertEqual(cm.exception.status, 7)
            self.assertFalse(cm.exception.result_unknown)
            self.assertFalse(cm.exception.session_invalidated)

            for fn in (dev.frontend_get, dev.gpio_caps, dev.uart_caps, dev.multibus_caps):
                with self.assertRaises(DeviceError) as ucm:
                    fn()
                self.assertEqual(ucm.exception.code, ErrorCode.UNSUPPORTED)

        self.assertFalse(dev.is_usable)

    def test_thread_safe_concurrent_access(self) -> None:
        errors: list[Exception] = []
        with Device.offline() as dev:
            def worker() -> None:
                try:
                    for _ in range(15):
                        self.assertEqual(dev.scan(), [0x50])
                        _ = dev.port_state()
                except Exception as exc:  # pragma: no cover
                    errors.append(exc)

            threads = [threading.Thread(target=worker) for _ in range(4)]
            for t in threads:
                t.start()
            for t in threads:
                t.join()
        self.assertEqual(errors, [])


@unittest.skipUnless(os.environ.get("USB_BUSTOOL_RUN_HW") == "1", "Set USB_BUSTOOL_RUN_HW=1 for EVK hardware tests")
class SdkHardwareTests(unittest.TestCase):
    def test_real_evk_all_connected_buses(self) -> None:
        devs = list_devices()
        self.assertGreaterEqual(len(devs), 1)
        with Device.open_usb() as dev:
            self.assertEqual(dev.backend_kind, BackendKind.USB)
            self.assertIn("usb_i2c 0.7", dev.ping())

            # I2C ADS1115 (0x48) read-only config register
            self.assertIn(0x48, dev.scan())
            cfg_reg = dev.i2c_write_read(0x48, b"\x01", 2)
            self.assertEqual(len(cfg_reg), 2)

            # SPI3 W25Q128 JEDEC ID (strictly read-only 9F)
            rx, actual_hz = dev.spi_transfer(b"\x9F\x00\x00\x00", hz=1_000_000)
            self.assertGreater(actual_hz, 0)
            self.assertEqual(rx[1:], b"\xEF\x40\x18")

            # PWM -> Capture loopback (PC09 -> PC06)
            try:
                dev.pwm_set(True, hz=1000.0, duty_percent=50.0)
                dev.capture_set(True, timeout_ms=2000)
                time.sleep(0.05)
                mb = dev.multibus_state()
                self.assertEqual(mb.capture_status, CaptureStatus.VALID)
                self.assertAlmostEqual(mb.capture_hz or 0.0, 1000.0, delta=2.0)
                self.assertAlmostEqual(mb.capture_duty_percent or 0.0, 50.0, delta=0.5)
            finally:
                dev.multibus_stop()

            # GPIO D1..D7 output + pull up/down (safe reset afterwards)
            try:
                gcaps = dev.gpio_caps()
                self.assertEqual(gcaps.pin_count, 8)
                for pin in range(1, 8):
                    st1 = dev.gpio_set_pin(pin, output=True, high=True)
                    self.assertEqual((st1.in_mask >> pin) & 1, 1)
                    st0 = dev.gpio_set_pin(pin, output=True, high=False)
                    self.assertEqual((st0.in_mask >> pin) & 1, 0)
                    su = dev.gpio_set_pin(pin, output=False, pull=GpioPull.UP)
                    self.assertEqual((su.in_mask >> pin) & 1, 1)
                    sd = dev.gpio_set_pin(pin, output=False, pull=GpioPull.DOWN)
                    self.assertEqual((sd.in_mask >> pin) & 1, 0)
            finally:
                dev.gpio_reset()

            # UART1 loopback (PC24 <-> PC25) at 115200 and 2000000
            for baud in (115_200, 2_000_000):
                opened = dev.uart_open(baud=baud)
                self.assertTrue(opened.open)
                try:
                    payload = bytes((i * 19 + 5) & 0xFF for i in range(512))
                    written, _ = dev.uart_write(payload, baud=baud)
                    self.assertEqual(written, len(payload))
                    rx_acc = bytearray()
                    deadline = time.monotonic() + 1.0
                    while len(rx_acc) < len(payload) and time.monotonic() < deadline:
                        chunk = dev.uart_read(1024)
                        self.assertEqual(chunk.rx_dropped, 0)
                        self.assertEqual(chunk.rx_errors, 0)
                        rx_acc.extend(chunk.data)
                        if len(rx_acc) < len(payload):
                            time.sleep(0.005)
                    self.assertEqual(bytes(rx_acc), payload)
                finally:
                    dev.uart_close()


if __name__ == "__main__":
    unittest.main()
