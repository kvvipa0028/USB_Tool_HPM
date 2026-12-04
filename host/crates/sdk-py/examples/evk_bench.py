"""Read-only / non-destructive HPM6300EVK bench verification example."""

from pathlib import Path
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from usb_bustool import Device, list_devices

print("Devices:", list_devices())
with Device.open_usb() as dev:
    print("PING:", dev.ping())
    print("I2C scan:", [hex(a) for a in dev.scan()])
    jedec, hz = dev.spi_transfer(b"\x9F\x00\x00\x00", hz=1_000_000)
    print(f"SPI W25Q128 JEDEC @ {hz} Hz:", jedec[1:].hex(" ").upper())

    dev.uart_open(baud=115_200)
    dev.uart_write(b"py-uart1-loopback\n", baud=115_200)
    time.sleep(0.02)
    print("UART RX:", dev.uart_read(64).data)
    dev.uart_close()
