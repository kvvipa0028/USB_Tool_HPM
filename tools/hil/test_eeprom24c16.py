"""24C16 write-boundary guards; no USB device is opened by these tests."""
import unittest
from unittest.mock import Mock

from eeprom24c16 import Bench, address, page_chunks


class EepromMappingTests(unittest.TestCase):
    def test_bank_and_capacity_endpoints(self):
        for offset, expected in ((0, (0x50, 0)), (255, (0x50, 255)),
                                 (256, (0x51, 0)), (2047, (0x57, 255))):
            self.assertEqual(address(offset), expected)
        for offset in (-1, 2048, True):
            with self.assertRaises(ValueError):
                address(offset)

    def test_page_crossing_and_bank_crossing(self):
        data = bytes(range(18))
        self.assertEqual(page_chunks(15, data), [(15, data[:1]), (16, data[1:17]), (32, data[17:])])
        self.assertEqual(page_chunks(255, data), [(255, data[:1]), (256, data[1:17]), (272, data[17:])])

    def test_last_page_is_inclusive_but_capacity_overrun_is_rejected(self):
        data = bytes(range(17))
        self.assertEqual(page_chunks(2031, data), [(2031, data[:1]), (2032, data[1:])])
        for offset, payload in ((2047, b"ab"), (0, b""), (0, bytes(2049))):
            with self.assertRaises(ValueError):
                page_chunks(offset, payload)

    def test_invalid_range_performs_no_write(self):
        bench = Bench.__new__(Bench)
        bench.raw_write = Mock()
        with self.assertRaises(ValueError):
            bench.write_memory(2047, b"ab", 100_000)
        bench.raw_write.assert_not_called()

    def test_failed_write_stops_without_replay_or_later_page(self):
        bench = Bench.__new__(Bench)
        bench.raw_write = Mock(side_effect=ValueError("result unknown"))
        with self.assertRaisesRegex(ValueError, "result unknown"):
            bench.write_memory(15, bytes(range(18)), 100_000)
        bench.raw_write.assert_called_once_with(15, b"\x00", 100_000)


if __name__ == "__main__":
    unittest.main()
