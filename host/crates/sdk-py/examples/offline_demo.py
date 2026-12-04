"""Offline Python SDK example (no physical USB device required)."""

from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from usb_bustool import Device

with Device.offline() as dev:
    print("Firmware:", dev.ping())
    print("Scan:", [hex(a) for a in dev.scan()])
    dev.i2c_write(0x50, b"\x00hello-py")
    print("Read back:", dev.i2c_write_read(0x50, b"\x00", 8))
