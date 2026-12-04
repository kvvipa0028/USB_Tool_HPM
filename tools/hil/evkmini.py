#!/usr/bin/env python3
"""CH0 real-USB master checks against the HPM6750EVKMini CDC test peer.

Requires pyserial and an already flashed tools/siggen peer. Each command is
sent once. CDC stays open throughout the run because closing DTR stops the
peer. A fail-fast run preserves its first failure and attempts explicit cleanup.
Software observations do not certify SCL frequency, pulse shape or STOP timing.
"""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import random
import re
import time

import serial

from adapters.cli import CliAdapter

ROOT = Path(__file__).resolve().parents[2]
SPEEDS = (10_000, 50_000, 100_000, 123_456, 200_000, 400_000)
LENGTHS = (1, 2, 3, 7, 8, 15, 16, 17, 31, 32, 33, 63, 64, 65,
           127, 128, 129, 239, 240, 241, 255, 256)


def hx(data):
    return [f"{v:02x}" for v in data]


def read_model(table, offset, length):
    return [table[(offset + i) & 255] for i in range(length)]


def update_model(table, offset, data):
    for i, value in enumerate(data):
        table[(offset + i) & 255] = value


class Bench:
    def __init__(self, args):
        self.args = args
        self.out = args.report_dir
        self.out.mkdir(parents=True, exist_ok=False)
        self.trace = (self.out / "commands.jsonl").open("w")
        self.adapter = CliAdapter(args.cli, "usb", 5)
        self.peer = None
        self.original = None
        self.speed = 100_000
        self.model = [0] * 256
        self.report = {
            "schema": "usb-i2c.evkmini-bench", "schema_version": 1,
            "started_at": datetime.now(timezone.utc).isoformat(),
            "status": "RUNNING", "mode": args.mode, "port": 0,
            "peer_address": args.address, "peer_serial_port": args.peer,
            "cli_sha256": hashlib.sha256(args.cli.read_bytes()).hexdigest(),
            "retry_count": 0, "cases": [], "cleanup": [],
            "limitations": [
                "No logic analyzer or oscilloscope available in this run",
                "Requested/calculated speed is not measured frequency",
                "Combined read correctness does not independently prove repeated START waveform",
                "Peer stretch timers and edge counters are software observations",
                "Only first master-write data byte has programmable stretching",
                "One CLI process per transfer; not a saturated USB/FIFO stress run",
            ],
        }

    def save(self):
        (self.out / "results.json").write_text(
            json.dumps(self.report, ensure_ascii=False, indent=2) + "\n")

    def log(self, row):
        row["monotonic"] = time.monotonic()
        self.trace.write(json.dumps(row, ensure_ascii=False) + "\n")
        self.trace.flush()

    def command(self, cmd):
        start = time.monotonic()
        self.peer.write((cmd + "\n").encode("ascii"))
        self.peer.flush()
        raw = self.peer.read_until(b"\n", 2048)
        text = raw.decode("ascii", errors="replace").strip()
        self.log({"backend": "peer-cdc", "command": cmd, "reply": text,
                  "elapsed_seconds": time.monotonic() - start})
        assert raw.endswith(b"\n"), f"peer reply missing/partial: {cmd!r}: {raw!r}"
        assert all(0x20 <= v <= 0x7e or v in (10, 13) for v in raw), (cmd, "non-ASCII/control byte", raw)
        assert text == "OK" or text.startswith("OK "), (cmd, text)
        if cmd in ("release", "stop"):
            assert text == f"OK {cmd}", (cmd, text)
        return text

    def status(self):
        text = self.command("status")
        assert text.startswith("OK running=") and " usb_tx_rejected=" in text, text
        result = dict(re.findall(r"([a-zA-Z0-9_]+)=([^ ]+)", text))
        for key in ("ack_deadline_us", "last_stretch_us", "max_stretch_us", "poll_gap_max_us",
                    "address_hits", "rx_transactions", "tx_transactions", "rx_bytes", "ack", "nack",
                    "stretch_count", "hold_count", "cancelled_ack", "clock_observed",
                    "clock_restore_error", "usb_rx_overflows", "usb_tx_rejected"):
            assert key in result and result[key].isdigit(), (key, result)
        assert result["mode"] in ("idle", "master", "slave"), result
        assert result["clock_result"] in ("none", "armed", "completed", "timeout", "cancelled", "error"), result
        return result

    def cli(self, args, error=None, unknown=False):
        call = self.adapter.invoke(["--port", "0", "--speed-hz", str(self.speed), *args])
        self.log({"backend": "bridge-cli", **call.as_dict()})
        assert call.error is None, call.error
        response = call.response
        if error is None:
            assert response["ok"], response
        else:
            assert not response["ok"], response
            detail = response["error"]
            assert error.lower() in detail["message"].lower(), detail
            assert not detail["session_invalidated"], detail
            assert detail["result_unknown"] is unknown, detail
        return response

    def case(self, name, action, evidence="real_bus_data"):
        row = {"id": name, "status": "FAIL", "evidence": evidence}
        self.report["cases"].append(row)
        try:
            detail = action()
            row["detail"] = detail
            row["status"] = "PASS"
        except Exception as exc:
            row["error"] = repr(exc)
            raise
        finally:
            self.save()
            print(f"{row['status']} {name}", flush=True)

    def configure(self, speed, stretch=25_000, total=500_000):
        self.speed = speed
        state = self.cli(["port-state"])["data"]
        result = self.cli(["port-config", "--role", "master", "--slave-address", "0x50",
                           "--stretch-timeout-us", str(stretch),
                           "--transaction-timeout-us", str(total),
                           "--expected-gen", str(state["config_generation"])])["data"]
        self.command(f"slave {self.args.address} {100_000 if speed <= 100_000 else 400_000}")
        self.command("release")
        assert self.status()["lines"] == "3", "bus is not idle high/high"
        return result

    def fill(self, table):
        for offset in range(0, 256, 32):
            self.command(f"table write {offset} {bytes(table[offset:offset+32]).hex()}")
        self.model = list(table)
        self.compare_peer_table()

    def peer_table(self):
        result = []
        for offset in range(0, 256, 32):
            reply = self.command(f"table read {offset} 32")
            match = re.fullmatch(rf"OK table offset={offset} length=32 hex=([0-9a-f]{{64}})", reply)
            assert match, reply
            result.extend(bytes.fromhex(match.group(1)))
        return result

    def compare_peer_table(self):
        actual = self.peer_table()
        assert actual == self.model, {"expected": self.model, "actual": actual}

    def transfer(self, write, length=0, error=None):
        if length and write:
            args = ["wr", hex(self.args.address), str(length), *hx(write)]
        elif length:
            args = ["read", hex(self.args.address), str(length)]
        else:
            args = ["write", hex(self.args.address), *hx(write)]
        # Legacy transfer replies cannot prove which write bytes executed.
        # A matched firmware error keeps USB usable but preserves unknown writes.
        return self.cli(args, error, unknown=bool(write))

    def check_read(self, offset, length, combined=True):
        if combined:
            result = self.transfer([offset], length)
        else:
            self.transfer([offset])
            result = self.transfer([], length)
        expected = read_model(self.model, offset, length)
        actual = result["data"]["data"]
        assert actual == expected, {"offset": offset, "length": length,
                                    "expected": expected, "actual": actual}
        return {"offset": offset, "length": length, "combined": combined}

    def smoke(self):
        self.configure(100_000)
        self.fill([(i * 73 + 19) & 255 for i in range(256)])
        self.case("SCAN-PEER", lambda: self.scan())
        for combined in (False, True):
            self.case(f"SMOKE-{'WR' if combined else 'READ'}",
                      lambda c=combined: self.check_read(32, 8, c))
        self.transfer([250, 0x55, 0xAA, 0, 0xFF, 0x12, 0x34, 0x56, 0x78])
        update_model(self.model, 250, [0x55, 0xAA, 0, 0xFF, 0x12, 0x34, 0x56, 0x78])
        self.case("SMOKE-WRITE-WRAP-PEER-TABLE", self.compare_peer_table)
        self.case("SMOKE-WRITE-WRAP-READBACK", lambda: self.check_read(250, 8))

    def scan(self):
        data = self.cli(["scan"])["data"]
        assert self.args.address in data["addresses"], data
        return data

    def boundaries(self):
        for speed in SPEEDS:
            self.case(f"CONFIG-{speed}", lambda s=speed: self.configure(s), "device_control")
            self.fill([(i * 73 + speed // 1000) & 255 for i in range(256)])
            for combined in (False, True):
                for length in LENGTHS:
                    for offset in (0, 255):
                        self.case(f"{'WR' if combined else 'READ'}-{speed}-{offset}-{length}",
                                  lambda o=offset, n=length, c=combined: self.check_read(o, n, c))
            for length in (1, 2, 15, 16, 17, 127, 128, 255, 256):
                def current_address(n=length):
                    self.check_read(33, n)
                    actual = self.transfer([], 17)["data"]["data"]
                    expected = read_model(self.model, 33 + n, 17)
                    assert actual == expected, {"expected": expected, "actual": actual}
                    return {"first_read_length": n, "following_read_length": 17}

                self.case(f"CURRENT-ADDRESS-{speed}-{length}", current_address)
            for length in (1, 2, 15, 16, 17, 31, 32, 33, 127, 128, 129, 255, 256):
                offset = (length * 19) & 255
                values = [(i * 37 + length) & 255 for i in range(length - 1)]

                def write_check(o=offset, v=values):
                    self.transfer([o, *v])
                    update_model(self.model, o, v)
                    self.compare_peer_table()
                    self.check_read(o, max(1, len(v)))
                    return {"wire_write_length": 1 + len(v), "peer_table_compared": True}

                self.case(f"WRITE-{speed}-{length}", write_check)

    def random_rounds(self):
        rng = random.Random(0x67506360)
        for speed in (100_000, 400_000):
            self.configure(speed)
            self.fill([rng.randrange(256) for _ in range(256)])
            started = time.monotonic()
            for index in range(self.args.rounds):
                offset = rng.randrange(256)
                values = [rng.randrange(256) for _ in range(rng.randrange(1, 256))]

                def round_check(o=offset, v=values):
                    self.transfer([o, *v])
                    update_model(self.model, o, v)
                    self.check_read(o, len(v), index % 2 == 0)
                    self.compare_peer_table()
                    return {"offset": o, "length": len(v)}

                self.case(f"RANDOM-{speed}-{index:04d}", round_check)
            self.report.setdefault("random_runs", []).append({
                "speed_hz_requested": speed, "rounds": self.args.rounds,
                "elapsed_seconds": time.monotonic() - started})

    def recovery_read(self):
        self.command("release")
        result = self.cli(["recover"])["data"]
        self.check_read(0, 16)
        return result

    def faults(self):
        for speed in (100_000, 400_000):
            self.configure(speed)
            self.fill([(i * 73 + 19) & 255 for i in range(256)])

            def write_then_read():
                for offset in (0, 250, 255):
                    values = [0x55, 0xAA, 0, 0xFF, 0x12, 0x34, 0x56, 0x78]
                    result = self.transfer([offset, *values], 17)
                    update_model(self.model, offset, values)
                    expected = read_model(self.model, offset + len(values), 17)
                    assert result["data"]["data"] == expected, result
                    self.compare_peer_table()
                return {"offsets": [0, 250, 255], "write_data_length": 8, "read_length": 17}

            self.case(f"COMBINED-WRITE-DATA-READ-{speed}", write_then_read)

            def address_nack():
                self.command("nack address 1")
                result = self.transfer([0, 0x5A], error="Nack")
                scan = self.cli(["scan"])["data"]
                assert self.args.address not in scan["addresses"], scan
                self.command("nack address 0")
                self.check_read(0, 16)
                self.compare_peer_table()
                return {"transfer": result, "scan_without_peer": scan}

            self.case(f"ADDRESS-NACK-{speed}", address_nack)

            def data_nack():
                self.command("nack data 3")
                result = self.transfer([40, 0x5A, 0xC3, 0xE7], error="Nack")
                # Byte 1 is the offset, byte 2 commits, byte 3 is rejected.
                update_model(self.model, 40, [0x5A])
                self.command("nack data 0")
                self.compare_peer_table()
                self.check_read(40, 4)
                return {"transfer": result, "only_first_data_byte_committed": True}

            self.case(f"DATA-NACK-PARTIAL-WRITE-{speed}", data_nack)

            def stretch_success():
                before = self.status()
                self.command("stretch 10000")
                for index in range(20):
                    self.transfer([index, 0xA5])
                    update_model(self.model, index, [0xA5])
                after = self.status()
                self.command("stretch 0")
                self.compare_peer_table()
                self.check_read(0, 32)
                assert int(after["stretch_count"]) - int(before["stretch_count"]) == 20, after
                assert int(after["last_stretch_us"]) >= 10_000, after
                return {"before": before, "after": after, "waveform_verified": False}

            self.case(f"STRETCH-10MS-{speed}", stretch_success, "real_bus_function_and_peer_timer")

            def stretch_timeout():
                before = list(self.model)
                self.command("stretch 80000")
                response = self.transfer([30, 0x5A], error="Timeout")
                self.command("release")
                self.recovery_read()
                self.compare_peer_table()
                assert self.model == before
                return response

            self.case(f"STRETCH-80MS-TIMEOUT-{speed}", stretch_timeout, "bounded_fault_reply")

            def lower_limit():
                self.configure(speed, stretch=5_000)
                self.command("stretch 10000")
                result = self.transfer([30, 0x5A], error="Timeout")
                self.command("release")
                self.cli(["recover"])
                self.configure(speed)
                self.check_read(0, 16)
                return result

            self.case(f"STRETCH-CONFIGURED-5MS-{speed}", lower_limit, "bounded_fault_reply")

            for line, mask, reason in (("scl", 1, "scl"), ("sda", 2, "sda")):
                def held(l=line, m=mask, why=reason):
                    self.command(f"hold {l} 1000")
                    before = self.status()
                    assert int(before["hold"]) == m and (int(before["lines"]) & m) == 0, before
                    result = self.transfer([0, 0x5A], error="Timeout")
                    recovery = self.cli(["recover"], error=why)
                    after = self.status()
                    assert int(after["hold"]) == m, "hold expired before failed recovery observation"
                    success = self.recovery_read()
                    self.compare_peer_table()
                    return {"before": before, "transfer": result, "recover_while_held": recovery,
                            "after": after, "recover_after_release": success}

                self.case(f"HOLD-{line.upper()}-{speed}", held, "bounded_fault_reply")

            def nine_clocks():
                self.command("hold_sda_clocks 9 5000000")
                before = self.status()
                assert before["clock_result"] == "armed" and before["lines"] == "1", before
                result = self.cli(["recover"])["data"]
                after = self.status()
                assert result["clocks_sent"] == 9, result
                assert after["clock_observed"] == "9" and after["clock_result"] == "completed", after
                assert after["clock_restore_error"] == "0" and after["lines"] == "3", after
                self.check_read(0, 16)
                return {"before": before, "recovery": result, "after": after,
                        "waveform_verified": False}

            self.case(f"NINTH-EDGE-RECOVERY-{speed}", nine_clocks, "real_bus_function_and_peer_irq_count")

    def run(self):
        devices = self.cli(["list"])["data"]["devices"]
        assert len(devices) == 1, "exactly one physical USB bridge required"
        self.report["devices"] = devices
        self.report["info"] = self.cli(["info"])["data"]
        state = self.cli(["port-state"])["data"]
        assert state["activity"] == "idle" and state["config"]["role"] == "master", state
        self.original = state["config"]
        self.report["original_config"] = self.original
        self.peer = serial.Serial(self.args.peer, 115200, timeout=2, write_timeout=2)
        time.sleep(0.1)
        self.peer.reset_input_buffer()
        help_text = self.command("help")
        assert "hold_sda_clocks" in help_text, "wrong/old peer firmware"
        self.command("stop")
        self.report["peer_initial"] = self.status()
        self.smoke()
        if self.args.mode == "full":
            self.boundaries()
            self.random_rounds()
        if self.args.mode in ("full", "faults"):
            self.faults()
        self.report["peer_final"] = self.status()

    def cleanup(self):
        if self.peer is not None:
            try:
                self.command("release")
                self.command("stop")
                self.report["cleanup"].append({"peer_stop": self.status()})
            except Exception as exc:
                self.report["cleanup"].append({"peer_error": repr(exc)})
            finally:
                self.peer.close()
        if self.original is not None:
            try:
                self.cli(["recover"])
                cfg = self.original
                self.speed = cfg["speed_hz"]
                state = self.cli(["port-state"])["data"]
                result = self.cli(["port-config", "--role", cfg["role"],
                                   "--slave-address", str(cfg["slave_address"]),
                                   "--stretch-timeout-us", str(cfg["stretch_timeout_us"]),
                                   "--transaction-timeout-us", str(cfg["transaction_timeout_us"]),
                                   "--expected-gen", str(state["config_generation"])])
                self.report["cleanup"].append({"bridge_restored": result["data"]})
            except Exception as exc:
                self.report["cleanup"].append({"bridge_error": repr(exc)})
        if any(any(k.endswith("error") for k in row) for row in self.report["cleanup"]):
            self.report["status"] = "FAIL"
        self.report["finished_at"] = datetime.now(timezone.utc).isoformat()
        self.save()
        self.trace.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--peer", required=True, help="sig5301 CDC serial device")
    parser.add_argument("--address", type=lambda x: int(x, 0), default=0x60)
    parser.add_argument("--cli", type=Path, default=ROOT / "host/target/release/usb-i2c")
    parser.add_argument("--report-dir", type=Path, required=True)
    parser.add_argument("--mode", choices=("smoke", "faults", "full"), default="smoke")
    parser.add_argument("--rounds", type=int, default=200)
    args = parser.parse_args()
    if not 0x08 <= args.address <= 0x77 or not 1 <= args.rounds <= 10_000:
        parser.error("address must be 0x08..0x77; rounds must be 1..10000")
    bench = Bench(args)
    try:
        bench.run()
        bench.report["status"] = "PASS"
    except Exception as exc:
        bench.report["status"] = "FAIL"
        bench.report["error"] = repr(exc)
        print(f"FAIL: {exc!r}", flush=True)
    finally:
        bench.cleanup()
    print(f"{bench.report['status']}: {len(bench.report['cases'])} cases; {args.report_dir}", flush=True)
    return 0 if bench.report["status"] == "PASS" else 1


if __name__ == "__main__":
    raise SystemExit(main())
