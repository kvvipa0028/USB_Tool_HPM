#!/usr/bin/env python3
"""Real USB bench checks for one HPM6360 + 128x64 SSD1306 on CH0/0x3c.

This changes volatile configuration/tables and screen contents. It restores
configuration, saved tables, and the text demo. It cannot certify all
hardware acceptance cases; each invocation retains its exact evidence level.
"""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import platform
import subprocess
import time

from adapters.cli import CliAdapter
from run import assert_subset

ROOT = Path(__file__).resolve().parents[2]
INIT = [0x00, 0xAE, 0xD5, 0x80, 0xA8, 0x3F, 0xD3, 0, 0x40,
        0x8D, 0x14, 0x20, 2, 0xA1, 0xC8, 0xDA, 0x12, 0x81, 0x7F,
        0xD9, 0xF1, 0xDB, 0x20, 0xA4, 0xA6, 0x2E]
SPEEDS = [10_000, 50_000, 100_000, 123_456, 200_000, 400_000]
LENGTHS = [1, 2, 3, 4, 5, 8, 16, 31, 32, 33, 55, 56, 57,
           63, 64, 65, 127, 128, 129, 239, 240, 241, 255, 256]


def hexes(data):
    return [f"{b:02x}" for b in data]


def pgm_frame(raw: bytes) -> bytes:
    header = b"P5\n128 64\n255\n"
    if not raw.startswith(header) or len(raw) != len(header) + 8192:
        raise ValueError("expected a 128x64, 8-bit binary PGM from ssd1306_text")
    pixels = raw[len(header):]
    return bytes(sum((pixels[(page * 8 + bit) * 128 + x] != 0) << bit
                     for bit in range(8)) for page in range(8) for x in range(128))


class Bench:
    def __init__(self, cli: Path, demo: Path, out: Path):
        self.cli, self.demo, self.out = cli, demo, out
        out.mkdir(parents=True, exist_ok=False)
        self.adapter = CliAdapter(cli, "usb", 10)
        self.original = []
        self.tables = {}
        self.report = {
            "schema": "usb-i2c.ssd1306-bench", "schema_version": 1,
            "started_at": datetime.now(timezone.utc).isoformat(),
            "host": platform.platform(), "status": "RUNNING", "retry_count": 0,
            "fixture": {"board": "HPM6360/HPM6300EVK", "scl": "PC13", "sda": "PC14",
                        "vcc": "3.3V", "address_7bit": 60, "resolution": [128, 64],
                        "ch1": "unconnected; only absence/control paths tested"},
            "cli_sha256": hashlib.sha256(cli.read_bytes()).hexdigest(),
            "revision": subprocess.check_output(["git", "-C", str(ROOT), "rev-parse", "HEAD"], text=True).strip(),
            "results": [], "cleanup": [],
            "limitations": ["No waveform measurement or independent data readback from SSD1306",
                            "No external master, programmable stretch peer, or second independent target",
                            "Request size near 64 B is not proof of USB full-speed operation",
                            "Configuration generations remain monotonic after restoration"],
        }

    def save(self):
        (self.out / "results.json").write_text(json.dumps(self.report, ensure_ascii=False, indent=2) + "\n")

    def check(self, name, args, expected=None, code=0, evidence="device_control", contains=None):
        call = self.adapter.invoke(args)
        row = {"id": name, "evidence": evidence, "status": "FAIL", "invocation": call.as_dict()}
        self.report["results"].append(row)
        try:
            if call.error:
                raise AssertionError(call.error)
            assert call.returncode == code, (call.returncode, code, call.stdout)
            assert_subset(call.response, expected or {"ok": True})
            if contains:
                assert contains in call.response["error"]["message"], call.response
            row["status"] = "PASS"
        except (AssertionError, KeyError, TypeError) as exc:
            row["reason"] = str(exc)
            self.save()
            raise
        self.save()
        return call.response["data"]

    def state(self, port, label="STATE"):
        return self.check(f"{label}-CH{port}", ["--port", str(port), "port-state"])

    def config(self, port, label, values):
        state = self.state(port, label + "-BEFORE")
        args = ["--port", str(port), "--speed-hz", str(values["speed_hz"]), "port-config",
                "--role", values["role"], "--slave-address", str(values["slave_address"]),
                "--stretch-timeout-us", str(values["stretch_timeout_us"]),
                "--transaction-timeout-us", str(values["transaction_timeout_us"]),
                "--expected-gen", str(state["config_generation"])]
        return self.check(label, args, {"ok": True, "data": {
            "config": values, "config_generation": state["config_generation"] + 1,
            "activity": "idle", "measured_speed_hz": None, "speed_evidence": "register_calculation"}})

    def write(self, name, data, speed=100_000, address=0x3C):
        return self.check(name, ["--port", "0", "--speed-hz", str(speed), "write",
                                hex(address), *hexes(data)], evidence="i2c_device_reply")

    def observe_unsupported_read(self, name, args):
        # SSD1306 section 8.1.5 only defines write mode. ACK/NACK and data in
        # read mode have no fixture oracle; preserve them without calling PASS.
        call = self.adapter.invoke(args)
        row = {"id": name, "evidence": "unsupported_fixture_read", "status": "OBSERVED",
               "reason": "No specified I2C read-data oracle for this fixture", "invocation": call.as_dict()}
        self.report["results"].append(row)
        self.save()
        assert call.error is None, call.error
        assert call.returncode in (0, 1), call.stdout
        if not call.response["ok"]:
            assert not call.response["error"]["session_invalidated"], call.stdout
            assert "Nack" in call.response["error"]["message"], call.stdout

    def frame(self, speed):
        path = self.out / f"expected-{speed}.pgm"
        subprocess.run([str(self.demo), "--preview-only", str(path), "--line", "I2C TEST",
                        "--line", f"RATE {speed} HZ", "--line", "SSD1306 128X64",
                        "--line", "LENGTH 1..256 OK"], check=True, capture_output=True, text=True)
        frame = pgm_frame(path.read_bytes())
        self.write(f"FRAME-{speed}-INIT", INIT, speed)
        for page in range(8):
            self.write(f"FRAME-{speed}-PAGE-{page}", [0, 0xB0 + page, 0, 0x10], speed)
            self.write(f"FRAME-{speed}-DATA-{page}", [0x40, *frame[page * 128:(page + 1) * 128]], speed)
        self.write(f"FRAME-{speed}-ON", [0, 0xAF], speed)

    def run(self, skip_io=False):
        devices = self.check("ENUM", ["list"], evidence="usb_protocol")["devices"]
        assert len(devices) == 1, "exactly one bridge is required"
        self.check("INFO", ["info"], {"ok": True, "data": {"capabilities": {
            "port_count": 1, "supports_port_transfer": True}}}, evidence="usb_protocol")
        self.original = [self.state(p, "ORIGINAL") for p in range(1)]
        assert all(s["activity"] == "idle" and s["config"]["role"] == "master" for s in self.original)
        self.check("KNOWN-ADDRESS", ["--port", "0", "scan"], {"ok": True, "data": {
            "addresses": [60], "complete": True, "cancelled": False, "probe_only": True}}, evidence="i2c_device_reply")
        self.check("CH1-REJECTED", ["--port", "1", "scan"],
                   {"ok": False, "error": {"code": "invalid_argument",
                    "session_invalidated": False, "result_unknown": False}}, 2, "host_validation")
        print("Preflight: one real bridge, SSD1306 at 0x3c on CH0", flush=True)

        for speed in ([] if skip_io else SPEEDS):
            config = {**self.original[0]["config"], "speed_hz": speed}
            self.config(0, f"SPEED-{speed}", config)
            self.check(f"SCAN-{speed}", ["scan"], {"ok": True, "data": {
                "addresses": [60], "complete": True}}, evidence="i2c_device_reply")
            for length in LENGTHS:
                self.write(f"WRITE-{speed}-{length}", [0] + [0xE3] * (length - 1), speed)
            self.frame(speed)
            print(f"CH0 {speed} Hz requested: 24 write lengths + scan + full frame passed", flush=True)
        self.config(0, "SPEED-RESTORE", self.original[0]["config"])

        for name, args in [
            ("ABSENT-WRITE", ["write", "0x3d", "00", "e3"]),
            ("ABSENT-READ-1", ["read", "0x3d", "1"]),
            ("ABSENT-READ-256", ["read", "0x3d", "256"]),
            ("WR-ADDRESS-NACK", ["wr", "0x3d", "1", "00", "e3"]),
        ]:
            self.check(name, args, {"ok": False, "error": {"session_invalidated": False}}, 1,
                       "i2c_device_reply", "Nack")
            self.write(name + "-FOLLOWING-WRITE", [0, 0xE3])
        for name, args in [("OBSERVE-READ-1", ["read", "0x3c", "1"]),
                           ("OBSERVE-READ-256", ["read", "0x3c", "256"]),
                           ("OBSERVE-WR-READ", ["wr", "0x3c", "1", "00", "e3"])]:
            self.observe_unsupported_read(name, args)
            self.write(name + "-FOLLOWING-WRITE", [0, 0xE3])
        print("NACK and combined-transfer error paths passed", flush=True)

        for role in ("slave", "master"):
            self.config(0, f"ROLE-{role}", {
                **self.original[0]["config"], "role": role, "slave_address": 0x51})
            if role == "master":
                self.write("ROLE-MASTER-OLED", [0, 0xE3])
            else:
                self.check("ROLE-SLAVE-SCAN-REJECT", ["scan"],
                           {"ok": False, "data": {"complete": False, "addresses": [],
                            "error": {"status": "wrong_role"}}}, 1)

        for port in range(1):
            prefix = ["--port", str(port)]
            cfg = {**self.original[port]["config"], "role": "slave", "slave_address": 0x51 + port}
            state = self.config(port, f"TABLE-SLAVE-CH{port}", cfg)
            self.check(f"CONFIG-CAS-STALE-CH{port}", [*prefix, "port-config", "--role", "slave",
                       "--expected-gen", str(state["config_generation"] - 1)],
                       {"ok": False, "error": {"status": "conflict", "result_unknown": False}}, 1)
            self.tables[port] = self.check(f"TABLE-SAVE-CH{port}", [*prefix, "table-read", "0", "256"])["data"]
            model = self.tables[port].copy()
            for offset, count in [(0, 256), (1, 16), (255, 1), (127, 2)]:
                before = self.check(f"TABLE-BEFORE-{port}-{offset}", [*prefix, "table-read", "0", "256"])
                values = [(i * 37 + offset + 17 * port) & 255 for i in range(count)]
                committed = self.check(f"TABLE-COMMIT-{port}-{offset}-{count}", [*prefix, "table-write", str(offset),
                    *hexes(values), "--expected-gen", str(before["generation"])], {"ok": True, "data": {
                        "generation": before["generation"] + 1, "len": count, "offset": offset}})
                model[offset:offset + count] = values
                self.check(f"TABLE-CAS-CONFLICT-{port}-{offset}", [*prefix, "table-write", str(offset), "00",
                    "--expected-gen", str(before["generation"])], {"ok": False, "error": {"status": "conflict"}}, 1)
                self.check(f"TABLE-EXACT-{port}-{offset}", [*prefix, "table-read", "0", "256"],
                           {"ok": True, "data": {"data": model, "generation": committed["generation"]}})
                self.check(f"TABLE-FRAGMENT-{port}-{offset}", [*prefix, "table-read", str(offset), str(count)],
                           {"ok": True, "data": {"data": values, "generation": committed["generation"]}})
            self.config(port, f"TABLE-MASTER-CH{port}", {**cfg, "role": "master"})
            self.check(f"TABLE-WRONG-ROLE-{port}", [*prefix, "table-read", "0", "1"],
                       {"ok": False, "error": {"status": "wrong_role"}}, 1)
            self.config(port, f"TABLE-SLAVE-AGAIN-CH{port}", cfg)
            self.check(f"TABLE-PERSISTENCE-{port}", [*prefix, "table-read", "0", "256"],
                       {"ok": True, "data": {"data": model}})
            self.config(port, f"TABLE-RESTORE-CONFIG-{port}", self.original[port]["config"])
        print("CH0 role switching, on-device table/CAS/persistence passed (no external master)", flush=True)

        self.config(0, "TOTAL-DEADLINE-CONFIG", {**self.original[0]["config"], "speed_hz": 10_000,
                    "stretch_timeout_us": 1000, "transaction_timeout_us": 1000})
        self.check("TOTAL-DEADLINE-ABORT", ["--speed-hz", "10000", "write", "0x3c", *hexes([0] + [0xE3] * 255)],
                   {"ok": False, "error": {"session_invalidated": False}}, 1, "i2c_device_reply", "Timeout")
        self.config(0, "DEADLINE-RESTORE", self.original[0]["config"])
        self.check("RECOVERY-AFTER-ABORT", ["recover"], {"ok": True, "data": {
            "succeeded": True, "clocks_sent": 9, "final_lines": 3, "timing_verified": False}}, evidence="i2c_device_reply")
        self.write("RECOVERY-FOLLOWING-WRITE", [0, 0xE3])
        self.check("RECOVERY-IDLE", ["recover"], {"ok": True, "data": {
            "succeeded": True, "initial_lines": 3, "final_lines": 3}}, evidence="i2c_device_reply")
        self.write("RECOVERY-IDLE-FOLLOWING-WRITE", [0, 0xE3])
        print("Total deadline and recovery functional paths passed; pulse timing not measured", flush=True)

    def cleanup(self):
        if len(self.original) != 1:
            return
        for port, original in enumerate(self.original):
            try:
                if port in self.tables:
                    self.config(port, f"CLEANUP-SLAVE-{port}", {**original["config"], "role": "slave"})
                    self.check(f"CLEANUP-TABLE-{port}", ["--port", str(port), "table-write", "0", *hexes(self.tables[port])])
                    self.check(f"CLEANUP-TABLE-VERIFY-{port}", ["--port", str(port), "table-read", "0", "256"],
                               {"ok": True, "data": {"data": self.tables[port]}})
                self.config(port, f"CLEANUP-CONFIG-{port}", original["config"])
                self.report["cleanup"].append({"port": port, "status": "PASS"})
            except Exception as exc:
                self.report["cleanup"].append({"port": port, "status": "FAIL", "reason": str(exc)})
        if all(r["status"] == "PASS" for r in self.report["cleanup"]):
            done = subprocess.run([str(self.demo)], capture_output=True, text=True, timeout=20)
            (self.out / "restore-display.log").write_text(done.stdout + done.stderr)
            self.report["cleanup"].append({"display": "default text", "status": "PASS" if done.returncode == 0 else "FAIL"})
        self.save()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, default=ROOT / "host/target/release/usb-i2c")
    parser.add_argument("--demo", type=Path, default=ROOT / "host/target/release/examples/ssd1306_text")
    parser.add_argument("--out", type=Path, required=True, help="new evidence directory")
    parser.add_argument("--skip-io", action="store_true", help="continue control cases after a separately recorded speed/length run")
    args = parser.parse_args()
    bench = Bench(args.cli.resolve(), args.demo.resolve(), args.out.resolve())
    started = time.monotonic()
    try:
        bench.report["io_matrix_skipped"] = args.skip_io
        bench.run(args.skip_io)
        bench.report["status"] = "FUNCTIONAL_SUBSET_PASS"
    except Exception as exc:
        bench.report["status"] = "FAIL"
        bench.report["failure"] = str(exc)
        print("FAIL: " + str(exc), flush=True)
    finally:
        bench.cleanup()
        if any(c["status"] == "FAIL" for c in bench.report["cleanup"]):
            bench.report["status"] = "FAIL"
        bench.report["elapsed_seconds"] = time.monotonic() - started
        bench.save()
    print(f"{bench.report['status']}: {len(bench.report['results'])} recorded checks; {bench.out}")
    return 0 if bench.report["status"] == "FUNCTIONAL_SUBSET_PASS" else 1


if __name__ == "__main__":
    raise SystemExit(main())
