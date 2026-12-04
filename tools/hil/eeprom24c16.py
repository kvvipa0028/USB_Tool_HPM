#!/usr/bin/env python3
"""Destructive CH0 bench checks for a 2 KiB / 16-byte-page 24C16.

Uses the real CLI only. Each operation gets one attempt; failed or uncertain
writes are never replayed. Original EEPROM data is neither saved nor restored.
The byte/page/bank mapping is based on ST M24C16 DS9194, sections 4.5 and 5.
This does not identify the connected chip's manufacturer or measure timing.
"""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import random
import subprocess
import time

from adapters.cli import CliAdapter

ROOT = Path(__file__).resolve().parents[2]
SIZE = 2048
PAGE = 16
SPEEDS = (100_000, 400_000)
READ_LENGTHS = (1, 2, 15, 16, 17, 31, 32, 33, 55, 56, 57, 63, 64, 65,
                127, 128, 129, 239, 240, 241, 255, 256)
FINAL_IMAGE = bytes((i * 73 + (i >> 8) * 19 + 0x24) & 255 for i in range(SIZE))


def require(condition, message):
    if not condition:
        raise ValueError(message)


def address(offset):
    require(type(offset) is int and 0 <= offset < SIZE, "offset outside 0..2047")
    return 0x50 | (offset >> 8), offset & 255


def check_range(offset, length):
    address(offset)
    require(type(length) is int and 1 <= length <= SIZE - offset,
            "range must be nonempty and within 0..2047")


def page_chunks(offset, data):
    """Split a logical write without allowing a physical page to roll over."""
    check_range(offset, len(data))
    chunks = []
    while data:
        count = min(len(data), PAGE - offset % PAGE)
        chunks.append((offset, bytes(data[:count])))
        data = data[count:]
        offset += count
    return chunks


class Bench:
    def __init__(self, cli, out, rounds):
        out.mkdir(parents=True, exist_ok=False)
        self.out = out
        self.adapter = CliAdapter(cli, "usb", 8)
        self.rounds = rounds
        self.original = None
        self.last_config_generation = None
        self.case = "preflight"
        self.log = (out / "transactions.jsonl").open("w")
        self.expected = bytearray(SIZE)
        self.report = {
            "schema": "usb-i2c.24c16-bench", "schema_version": 1,
            "started_at": datetime.now(timezone.utc).isoformat(), "status": "RUNNING",
            "revision": subprocess.check_output(
                ["git", "-C", str(ROOT), "rev-parse", "HEAD"], text=True).strip(),
            "cli_sha256": hashlib.sha256(cli.read_bytes()).hexdigest(),
            "runner_sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
            "fixture": {"port": 0, "user_reported_part": "24C16", "exact_part": "unknown",
                        "capacity_under_test": SIZE, "page_size_under_test": PAGE,
                        "supply_voltage": "unconfirmed", "external_pullups": "unconfirmed",
                        "wp_pin_level": "unconfirmed"},
            "destructive": True, "original_data_backed_up": False,
            "write_wait_ms": 10, "automatic_retry_count": 0, "rounds_per_speed": rounds,
            "transactions": 0, "memory_write_requests": 0, "memory_bytes_written": 0,
            "bytes_compared": 0, "cases": [],
            "limitations": ["Requested/calculated speeds are not measured SCL frequency",
                            "No waveform, electrical, write-cycle timing or power-cycle retention proof",
                            "No write-protect pin manipulation; no GUI EEPROM page acceptance",
                            "One CLI connection per operation, not a persistent-session soak"],
        }
        self.save()

    def save(self):
        (self.out / "results.json").write_text(
            json.dumps(self.report, ensure_ascii=False, indent=2) + "\n")

    def call(self, args, speed=100_000):
        invocation = self.adapter.invoke(["--port", "0", "--speed-hz", str(speed), *args])
        self.report["transactions"] += 1
        self.log.write(json.dumps({"case": self.case, **invocation.as_dict()}) + "\n")
        self.log.flush()
        require(invocation.error is None, str(invocation.error))
        require(invocation.returncode == 0 and invocation.response["ok"], invocation.stdout)
        return invocation.response["data"]

    def run_case(self, name, operation):
        self.case = name
        row = {"id": name, "status": "RUNNING"}
        self.report["cases"].append(row)
        started = time.monotonic()
        try:
            operation()
            row["status"] = "PASS"
        except (Exception, KeyboardInterrupt) as exc:
            row.update(status="FAIL", reason=str(exc) or type(exc).__name__)
            raise
        finally:
            row["host_elapsed_seconds"] = time.monotonic() - started
            self.save()
            print(f"{row['status']}: {name}", flush=True)

    def compare(self, actual, expected, label):
        require(len(actual) == len(expected), f"{label}: length {len(actual)} != {len(expected)}")
        mismatches = [i for i, (a, e) in enumerate(zip(actual, expected)) if a != e]
        require(not mismatches, f"{label}: {len(mismatches)} mismatches; "
                f"first differences {[(i, actual[i], expected[i]) for i in mismatches[:8]]}")
        self.report["bytes_compared"] += len(actual)

    def transfer(self, command, offset, data=None, length=None, speed=100_000):
        slave, word = address(offset)
        if command == "write":
            payload = [word, *data]
            args = ["write", hex(slave), *[f"{x:02x}" for x in payload]]
            written, read_length = len(payload), 0
        else:
            require(type(length) is int and 1 <= length <= 256, "read length outside 1..256")
            args = [command, hex(slave), str(length)]
            if command == "wr":
                args.append(f"{word:02x}")
            written, read_length = (1 if command == "wr" else 0), length
        result = self.call(args, speed)
        require(result["port"] == 0 and result["address"] == slave
                and result["speed_hz"] == speed and result["written"] == written,
                f"transfer metadata mismatch: {result}")
        raw = result["data"]
        require(isinstance(raw, list) and len(raw) == read_length
                and all(type(x) is int and 0 <= x <= 255 for x in raw), "invalid read data")
        return bytes(raw)

    def raw_write(self, offset, data, speed):
        # This low-level helper also allows a deliberate in-page wrap test.
        address(offset)
        require(1 <= len(data) <= PAGE, "raw write requires 1..16 data bytes")
        self.transfer("write", offset, data=data, speed=speed)
        self.report["memory_write_requests"] += 1
        self.report["memory_bytes_written"] += len(data)
        time.sleep(0.010)  # Conservative wait; not an ACK-poll or tWR measurement.

    def write_memory(self, offset, data, speed):
        for start, part in page_chunks(offset, data):
            self.raw_write(start, part, speed)

    def read_all(self, speed):
        return b"".join(self.transfer("wr", block * 256, length=256, speed=speed)
                        for block in range(8))

    def verify_all(self, speed):
        self.compare(self.read_all(speed), self.expected, "full 2 KiB")

    def configure(self, config):
        current = self.call(["port-state"])
        if self.last_config_generation is not None:
            require(current["config_generation"] == self.last_config_generation,
                    "configuration changed externally; refusing to overwrite it")
        require(current["activity"] == "idle", "port is not idle")
        result = self.call([
            "port-config", "--role", config["role"],
            "--slave-address", str(config["slave_address"]),
            "--stretch-timeout-us", str(config["stretch_timeout_us"]),
            "--transaction-timeout-us", str(config["transaction_timeout_us"]),
            "--expected-gen", str(current["config_generation"]),
        ], config["speed_hz"])
        self.last_config_generation = result["config_generation"]
        require(result["config"] == config and result["activity"] == "idle",
                "configuration readback differs")

    def preflight(self):
        devices = self.call(["list"])["devices"]
        require(len(devices) == 1, "exactly one USB-I2C bridge is required")
        self.report["devices"] = devices
        info = self.call(["info"])
        self.report["info"] = info
        require(info["capabilities"]["max_transfer"] >= 256, "256-byte transfers required")
        self.original = self.call(["port-state"])
        require(self.original["config"]["role"] == "master"
                and self.original["activity"] == "idle", "CH0 must be an idle master")
        self.last_config_generation = self.original["config_generation"]
        self.report["original_state"] = self.original

    def scan(self, speed):
        self.configure({**self.original["config"], "speed_hz": speed})
        result = self.call(["scan"], speed)
        require(result["complete"] and not result["cancelled"] and result["probe_only"]
                and result["addresses"] == list(range(0x50, 0x58)),
                f"expected only 0x50..0x57: {result}")

    def fill(self, data, speed):
        self.write_memory(0, data, speed)
        self.expected[:] = data
        self.verify_all(speed)

    def byte_boundaries(self, speed):
        for offset in (0, 1, 14, 15, 16, 17, 254, 255, 256, 257, 2046, 2047):
            value = self.expected[offset] ^ 255
            self.write_memory(offset, bytes([value]), speed)
            self.expected[offset] = value
            self.compare(self.transfer("wr", offset, length=1, speed=speed),
                         bytes([value]), f"byte {offset:#x}")
        self.verify_all(speed)

    def page_wrap(self, speed):
        for bank in range(8):
            base = bank * 256
            data = bytes((0xA0 + bank, 0xB0 + bank, 0xC0 + bank, 0xD0 + bank))
            self.raw_write(base + 14, data, speed)
            # Explicit datasheet oracle: 0x0e,0x0f,0x00,0x01 in the same page.
            self.expected[base + 14:base + 16] = data[:2]
            self.expected[base:base + 2] = data[2:]
        self.verify_all(speed)

    def split_boundaries(self, speed):
        for offset, length in ((15, 18), (255, 18), (511, 33), (2031, 17)):
            data = bytes((i * 31 + offset) & 255 for i in range(length))
            self.write_memory(offset, data, speed)
            self.expected[offset:offset + length] = data
            self.verify_all(speed)  # Also catches unintended writes to adjacent pages/banks.

    def read_boundaries(self, speed):
        for bank in range(8):
            offset = bank * 256 + 248
            for length in READ_LENGTHS:
                expected = bytes(self.expected[(offset + i) % SIZE] for i in range(length))
                self.compare(self.transfer("wr", offset, length=length, speed=speed), expected,
                             f"sequential {offset:#x}+{length}")

    def current_reads(self, speed):
        for bank in range(8):
            offset = bank * 256 + 32
            self.compare(self.transfer("wr", offset, length=1, speed=speed),
                         self.expected[offset:offset + 1], "set current address")
            self.compare(self.transfer("read", offset, length=64, speed=speed),
                         self.expected[offset + 1:offset + 65], "current-address read")

    def random_writes(self, speed):
        rng = random.Random(0x24C16 + speed)
        for iteration in range(self.rounds):
            length = rng.choice(READ_LENGTHS)
            offset = rng.randrange(SIZE - length + 1)
            data = bytes(rng.randrange(256) for _ in range(length))
            self.write_memory(offset, data, speed)
            self.expected[offset:offset + length] = data
            self.verify_all(speed)
            if (iteration + 1) % 16 == 0:
                print(f"{speed} Hz: random read/write {iteration + 1}/{self.rounds}", flush=True)

    def final_image(self):
        self.fill(FINAL_IMAGE, 100_000)
        actual = self.read_all(100_000)
        self.compare(actual, FINAL_IMAGE, "final independent reread")
        (self.out / "final-expected.bin").write_bytes(FINAL_IMAGE)
        (self.out / "final-readback.bin").write_bytes(actual)
        self.report["final_image_sha256"] = hashlib.sha256(actual).hexdigest()

    def run(self):
        started = time.monotonic()
        try:
            self.run_case("PREFLIGHT", self.preflight)
            for speed in SPEEDS:
                self.run_case(f"{speed}-SCAN", lambda: self.scan(speed))
                patterns = {"00": bytes(SIZE), "FF": bytes([255]) * SIZE,
                            "ADDRESS": FINAL_IMAGE, "INVERSE": bytes(x ^ 255 for x in FINAL_IMAGE)}
                for name, data in patterns.items():
                    self.run_case(f"{speed}-FULL-{name}", lambda: self.fill(data, speed))
                for name, operation in (("BYTE-BOUNDARIES", self.byte_boundaries),
                                        ("PAGE-WRAP", self.page_wrap),
                                        ("SAFE-SPLIT", self.split_boundaries),
                                        ("READ-LENGTHS-BANK-WRAP", self.read_boundaries),
                                        ("CURRENT-READ", self.current_reads),
                                        ("RANDOM", self.random_writes)):
                    self.run_case(f"{speed}-{name}", lambda: operation(speed))
            self.run_case("FINAL-KNOWN-IMAGE", self.final_image)
            self.report["status"] = "DATA_FUNCTION_PASS"
        except (Exception, KeyboardInterrupt) as exc:
            self.report.update(status="FAIL", error=str(exc) or type(exc).__name__)
        finally:
            try:
                if self.last_config_generation is not None:
                    self.run_case("RESTORE-PORT-CONFIG", lambda: self.configure(self.original["config"]))
                    self.report["final_state"] = self.call(["port-state"])
                    require(self.report["final_state"]["config"] == self.original["config"],
                            "final configuration differs from original")
            except (Exception, KeyboardInterrupt) as exc:
                self.report.update(status="FAIL", cleanup_error=str(exc) or type(exc).__name__)
            self.report["host_elapsed_seconds"] = time.monotonic() - started
            self.report["finished_at"] = datetime.now(timezone.utc).isoformat()
            self.save()
            self.log.close()
        return self.report["status"] == "DATA_FUNCTION_PASS"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, default=ROOT / "host/target/release/usb-i2c")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--rounds", type=int, default=64)
    parser.add_argument("--destructive", action="store_true",
                        help="allow overwriting all 2 KiB without backup or restoration")
    args = parser.parse_args()
    if not args.destructive:
        parser.error("--destructive is required: all EEPROM contents will be overwritten")
    if not 1 <= args.rounds <= 256:
        parser.error("--rounds must be within 1..256")
    if not args.cli.is_file():
        parser.error("CLI binary does not exist")
    bench = Bench(args.cli.resolve(), args.out.resolve(), args.rounds)
    passed = bench.run()
    print(f"{bench.report['status']}: {bench.out}", flush=True)
    return 0 if passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
