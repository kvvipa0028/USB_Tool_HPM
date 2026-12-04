#!/usr/bin/env python3
"""Python SDK multi-bus long-duration soak test (ADS1115 + 24C256 + W25Q128 + UART1 + PWM).

Strictly preserves non-destructive defaults:
- ADS1115 (0x48): read-only config & conversion registers
- W25Q128 (SPI3): read-only JEDEC ID (9F)
- 24C256 (0x50): read-only baseline comparison unless `--eeprom-mode rw` is passed explicitly
- UART1 (PC24<->PC25): loopback pattern check
- PWM (PC09) -> Capture (PC06): multi-frequency frequency/duty loopback check

Never automatically reconnects or hides `session_invalidated` / `result_unknown` errors.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
from pathlib import Path
import resource
import signal
import sys
import time
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[2]
SDK_PY_ROOT = REPO_ROOT / "host" / "crates" / "sdk-py"
if str(SDK_PY_ROOT) not in sys.path:
    sys.path.insert(0, str(SDK_PY_ROOT))

from usb_bustool import (  # noqa: E402
    CaptureStatus,
    Device,
    DeviceError,
    list_devices,
)


ALL_USB_BUSES = ("ads1115", "eeprom24c256", "spi_flash", "uart1", "pwm")
DEFAULT_PWM_POINTS: tuple[tuple[float, float], ...] = (
    (1_000.0, 50.0),
    (10_000.0, 25.0),
    (100_000.0, 75.0),
)


class SoakAbortError(RuntimeError):
    def __init__(
        self,
        bus: str,
        message: str,
        *,
        result_unknown: bool = False,
        session_invalidated: bool = False,
    ) -> None:
        super().__init__(message)
        self.bus = bus
        self.result_unknown = result_unknown
        self.session_invalidated = session_invalidated


def _rss_mb() -> float:
    usage = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
    if sys.platform == "darwin":
        return usage / (1024.0 * 1024.0)
    return usage / 1024.0


def _percentile(sorted_vals: list[float], p: float) -> float:
    if not sorted_vals:
        return 0.0
    idx = min(len(sorted_vals) - 1, max(0, int(math.ceil(p * len(sorted_vals))) - 1))
    return sorted_vals[idx]


def _make_bus_stat() -> dict[str, Any]:
    return {
        "status": "absent",
        "ok": 0,
        "fail": 0,
        "last_error": None,
        "last_sample": None,
    }


def _save_reports(
    report_dir: Path | None,
    summary: dict[str, Any],
) -> None:
    if report_dir is None:
        return
    report_dir.mkdir(parents=True, exist_ok=True)
    json_path = report_dir / "soak_result.json"
    md_path = report_dir / "验证报告.md"
    json_path.write_text(
        json.dumps(summary, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )

    lines = [
        "# Python SDK 多总线长稳压测报告",
        "",
        f"- 运行模式：`{summary['mode']}`",
        f"- 开始时间：`{summary['started_at_utc']}`",
        f"- 累计耗时：`{summary['elapsed_sec']:.2f} s`（目标 `{summary['target_duration_sec']:.1f} s`）",
        f"- 完成轮次：`{summary['rounds']}`",
        f"- 整体结论：`{summary['verdict']}`",
        f"- 中止原因：`{summary['abort_reason'] or '无'}`",
        f"- 轮次耗时（ms）：min={summary['round_ms']['min']:.2f}, avg={summary['round_ms']['avg']:.2f}, p95={summary['round_ms']['p95']:.2f}, max={summary['round_ms']['max']:.2f}",
        f"- 进程 RSS：初始 `{summary['rss_start_mb']:.2f} MiB`，峰值 `{summary['rss_peak_mb']:.2f} MiB`",
        "",
        "## 各总线统计",
        "",
        "| 总线 | 状态 | 成功次数 | 失败次数 | 最近结果 / 错误 |",
        "| --- | --- | ---: | ---: | --- |",
    ]
    for name, st in summary["buses"].items():
        detail = st["last_error"] or st["last_sample"] or "-"
        lines.append(
            f"| `{name}` | `{st['status']}` | {st['ok']} | {st['fail']} | {detail} |"
        )
    lines.append("")
    md_path.write_text("\n".join(lines), encoding="utf-8")


def run_soak(args: argparse.Namespace) -> int:
    stop_flag = False

    def _handle_sig(_signum: int, _frame: Any) -> None:
        nonlocal stop_flag
        stop_flag = True

    old_sigint = signal.signal(signal.SIGINT, _handle_sig)
    old_sigterm = signal.signal(signal.SIGTERM, _handle_sig)

    report_dir = Path(args.report_dir) if args.report_dir else None
    uart_bauds = [int(x.strip()) for x in args.uart_bauds.split(",") if x.strip()]
    if not uart_bauds:
        uart_bauds = [115_200]

    buses_stat: dict[str, dict[str, Any]] = {}
    round_ms_list: list[float] = []
    rss_start = _rss_mb()
    rss_peak = rss_start
    started_at_utc = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    start_mono = time.monotonic()
    last_progress = start_mono
    rounds = 0
    abort_reason: str | None = None
    verdict = "RUNNING"

    def build_summary() -> dict[str, Any]:
        s_ms = sorted(round_ms_list)
        return {
            "mode": args.mode,
            "eeprom_mode": args.eeprom_mode,
            "uart_bauds": uart_bauds,
            "started_at_utc": started_at_utc,
            "target_duration_sec": args.duration_sec,
            "elapsed_sec": time.monotonic() - start_mono,
            "rounds": rounds,
            "verdict": verdict,
            "abort_reason": abort_reason,
            "rss_start_mb": rss_start,
            "rss_peak_mb": rss_peak,
            "round_ms": {
                "min": min(s_ms) if s_ms else 0.0,
                "avg": (sum(s_ms) / len(s_ms)) if s_ms else 0.0,
                "p95": _percentile(s_ms, 0.95),
                "max": max(s_ms) if s_ms else 0.0,
            },
            "buses": buses_stat,
        }

    try:
        if args.mode == "offline":
            buses_stat["offline_i2c_eeprom"] = _make_bus_stat()
            buses_stat["offline_i2c_eeprom"]["status"] = "active"
            with Device.offline() as dev:
                while not stop_flag and (time.monotonic() - start_mono) < args.duration_sec:
                    t0 = time.monotonic()
                    rounds += 1
                    try:
                        pattern = bytes([(rounds + i) & 0xFF for i in range(8)])
                        dev.i2c_write(0x50, bytes([0x20]) + pattern)
                        got = dev.i2c_write_read(0x50, b"\x20", 8)
                        if got != pattern:
                            raise SoakAbortError(
                                "offline_i2c_eeprom",
                                f"round {rounds}: mismatch {got.hex()} != {pattern.hex()}",
                            )
                        buses_stat["offline_i2c_eeprom"]["ok"] += 1
                        buses_stat["offline_i2c_eeprom"]["last_sample"] = f"ok ({len(got)}B)"
                    except DeviceError as exc:
                        buses_stat["offline_i2c_eeprom"]["fail"] += 1
                        buses_stat["offline_i2c_eeprom"]["last_error"] = exc.message
                        raise SoakAbortError(
                            "offline_i2c_eeprom",
                            exc.message,
                            result_unknown=exc.result_unknown,
                            session_invalidated=exc.session_invalidated,
                        ) from exc
                    round_ms_list.append((time.monotonic() - t0) * 1000.0)
                    rss_peak = max(rss_peak, _rss_mb())
                    if args.interval_ms > 0:
                        time.sleep(args.interval_ms / 1000.0)
                    if (time.monotonic() - last_progress) >= args.progress_sec:
                        last_progress = time.monotonic()
                        _save_reports(report_dir, build_summary())
            verdict = "INTERRUPTED" if stop_flag else "PASS"
            _save_reports(report_dir, build_summary())
            print(
                f"SOAK_DONE mode=offline verdict={verdict} rounds={rounds} "
                f"ok={buses_stat['offline_i2c_eeprom']['ok']} fail={buses_stat['offline_i2c_eeprom']['fail']}"
            )
            return 0 if verdict == "PASS" else 130

        # Real USB mode
        devs = list_devices()
        if not devs:
            abort_reason = "No usb_i2c device detected"
            verdict = "UNAVAILABLE"
            _save_reports(report_dir, build_summary())
            print(f"SOAK_ABORT reason={abort_reason}", file=sys.stderr)
            return 1

        if args.buses.strip().lower() == "auto":
            requested = set(ALL_USB_BUSES)
        else:
            requested = {b.strip() for b in args.buses.split(",") if b.strip()}
            unknown = requested - set(ALL_USB_BUSES)
            if unknown:
                raise ValueError(f"Unknown bus names: {sorted(unknown)}")

        for b in ALL_USB_BUSES:
            buses_stat[b] = _make_bus_stat()

        eeprom_baseline: bytes | None = None
        eeprom_saved_block: bytes | None = None
        uart_opened = False
        uart_current_baud: int | None = None
        pwm_started = False

        with Device.open_usb() as dev:
            i2c_found = set(dev.scan())
            if "ads1115" in requested and 0x48 in i2c_found:
                buses_stat["ads1115"]["status"] = "active"
            if "eeprom24c256" in requested and 0x50 in i2c_found:
                buses_stat["eeprom24c256"]["status"] = f"active ({args.eeprom_mode})"
                eeprom_baseline = dev.i2c_write_read(0x50, b"\x00\x00", 32, speed_hz=400_000)
                if args.eeprom_mode == "rw":
                    off_bytes = args.eeprom_offset.to_bytes(2, "big")
                    eeprom_saved_block = dev.i2c_write_read(0x50, off_bytes, 16, speed_hz=400_000)
            if "spi_flash" in requested:
                rx, hz = dev.spi_transfer(b"\x9F\x00\x00\x00", hz=1_000_000)
                if rx[1:] == b"\xEF\x40\x18":
                    buses_stat["spi_flash"]["status"] = f"active (JEDEC=EF4018 @{hz}Hz)"
            if "uart1" in requested:
                try:
                    _ = dev.uart_caps()
                    buses_stat["uart1"]["status"] = "active"
                except DeviceError:
                    pass
            if "pwm" in requested:
                try:
                    _ = dev.multibus_caps()
                    buses_stat["pwm"]["status"] = "active"
                except DeviceError:
                    pass

            try:
                while not stop_flag and (time.monotonic() - start_mono) < args.duration_sec:
                    t0 = time.monotonic()
                    rounds += 1

                    # 1) ADS1115 read-only registers
                    if buses_stat["ads1115"]["status"].startswith("active"):
                        try:
                            cfg = dev.i2c_write_read(0x48, b"\x01", 2, speed_hz=400_000)
                            conv = dev.i2c_write_read(0x48, b"\x00", 2, speed_hz=400_000)
                            if len(cfg) != 2 or len(conv) != 2:
                                raise SoakAbortError("ads1115", "short register read")
                            buses_stat["ads1115"]["ok"] += 1
                            buses_stat["ads1115"]["last_sample"] = (
                                f"cfg={cfg.hex()} conv={conv.hex()}"
                            )
                        except DeviceError as exc:
                            buses_stat["ads1115"]["fail"] += 1
                            buses_stat["ads1115"]["last_error"] = exc.message
                            raise SoakAbortError(
                                "ads1115",
                                exc.message,
                                result_unknown=exc.result_unknown,
                                session_invalidated=exc.session_invalidated,
                            ) from exc

                    # 2) 24C256 EEPROM (readonly baseline check or explicit safe-offset rw)
                    if buses_stat["eeprom24c256"]["status"].startswith("active"):
                        try:
                            if args.eeprom_mode == "readonly":
                                cur = dev.i2c_write_read(0x50, b"\x00\x00", 32, speed_hz=400_000)
                                if cur != eeprom_baseline:
                                    raise SoakAbortError(
                                        "eeprom24c256",
                                        "read-only baseline drift detected",
                                    )
                                buses_stat["eeprom24c256"]["last_sample"] = "ro 32B match"
                            else:
                                off_bytes = args.eeprom_offset.to_bytes(2, "big")
                                pat = hashlib.sha256(f"r{rounds}".encode()).digest()[:16]
                                dev.i2c_write(0x50, off_bytes + pat, speed_hz=400_000)
                                time.sleep(0.008)
                                got = dev.i2c_write_read(0x50, off_bytes, 16, speed_hz=400_000)
                                if got != pat:
                                    raise SoakAbortError(
                                        "eeprom24c256",
                                        f"rw mismatch {got.hex()} != {pat.hex()}",
                                    )
                                buses_stat["eeprom24c256"]["last_sample"] = f"rw 16B @{args.eeprom_offset:#x}"
                            buses_stat["eeprom24c256"]["ok"] += 1
                        except DeviceError as exc:
                            buses_stat["eeprom24c256"]["fail"] += 1
                            buses_stat["eeprom24c256"]["last_error"] = exc.message
                            raise SoakAbortError(
                                "eeprom24c256",
                                exc.message,
                                result_unknown=exc.result_unknown,
                                session_invalidated=exc.session_invalidated,
                            ) from exc

                    # 3) W25Q128 strict read-only JEDEC ID
                    if buses_stat["spi_flash"]["status"].startswith("active"):
                        try:
                            rx, _ = dev.spi_transfer(b"\x9F\x00\x00\x00", hz=2_000_000)
                            if rx[1:] != b"\xEF\x40\x18":
                                raise SoakAbortError(
                                    "spi_flash",
                                    f"unexpected JEDEC ID {rx[1:].hex()}",
                                )
                            buses_stat["spi_flash"]["ok"] += 1
                            buses_stat["spi_flash"]["last_sample"] = "JEDEC=ef4018"
                        except DeviceError as exc:
                            buses_stat["spi_flash"]["fail"] += 1
                            buses_stat["spi_flash"]["last_error"] = exc.message
                            raise SoakAbortError(
                                "spi_flash",
                                exc.message,
                                result_unknown=exc.result_unknown,
                                session_invalidated=exc.session_invalidated,
                            ) from exc

                    # 4) UART1 loopback (rotating configured baud rates)
                    if buses_stat["uart1"]["status"].startswith("active"):
                        try:
                            baud = uart_bauds[(rounds - 1) % len(uart_bauds)]
                            if not uart_opened or baud != uart_current_baud:
                                if uart_opened:
                                    dev.uart_close()
                                    uart_opened = False
                                opened = dev.uart_open(baud=baud)
                                uart_opened = opened.open
                                uart_current_baud = opened.actual_baud
                                dev.uart_clear()
                            payload = (
                                f"SOAK-{rounds:08d}-".encode("ascii")
                                + hashlib.sha256(str(rounds).encode()).digest()[:32]
                            )
                            written, _ = dev.uart_write(payload, baud=baud)
                            if written != len(payload):
                                raise SoakAbortError(
                                    "uart1",
                                    f"short uart write {written}/{len(payload)}",
                                )
                            deadline = time.monotonic() + 0.5
                            rx_buf = bytearray()
                            while len(rx_buf) < len(payload) and time.monotonic() < deadline:
                                chunk = dev.uart_read(512)
                                if chunk.rx_dropped or chunk.rx_errors:
                                    raise SoakAbortError(
                                        "uart1",
                                        f"uart errors={chunk.rx_errors} dropped={chunk.rx_dropped}",
                                    )
                                if chunk.data:
                                    rx_buf.extend(chunk.data)
                                else:
                                    time.sleep(0.003)
                            if bytes(rx_buf) != payload:
                                raise SoakAbortError(
                                    "uart1",
                                    f"loopback mismatch @baud={baud}: got {len(rx_buf)}/{len(payload)}B",
                                )
                            buses_stat["uart1"]["ok"] += 1
                            buses_stat["uart1"]["last_sample"] = f"baud={baud} {len(payload)}B ok"
                        except DeviceError as exc:
                            buses_stat["uart1"]["fail"] += 1
                            buses_stat["uart1"]["last_error"] = exc.message
                            raise SoakAbortError(
                                "uart1",
                                exc.message,
                                result_unknown=exc.result_unknown,
                                session_invalidated=exc.session_invalidated,
                            ) from exc

                    # 5) PWM -> Capture loopback across rotating frequency points
                    if buses_stat["pwm"]["status"].startswith("active"):
                        try:
                            target_hz, target_duty = DEFAULT_PWM_POINTS[
                                (rounds - 1) % len(DEFAULT_PWM_POINTS)
                            ]
                            dev.pwm_set(True, hz=target_hz, duty_percent=target_duty)
                            pwm_started = True
                            dev.capture_set(True, timeout_ms=2000)
                            time.sleep(0.025)
                            mb = dev.multibus_state()
                            if mb.capture_status != CaptureStatus.VALID:
                                raise SoakAbortError(
                                    "pwm",
                                    f"capture status {mb.capture_status!r} @{target_hz}Hz",
                                )
                            hz = mb.capture_hz or 0.0
                            duty = mb.capture_duty_percent or 0.0
                            hz_err = abs(hz - target_hz) / target_hz
                            duty_err = abs(duty - target_duty)
                            if hz_err > 0.015 or duty_err > 1.5:
                                raise SoakAbortError(
                                    "pwm",
                                    f"@{target_hz}Hz/{target_duty}% got {hz:.2f}Hz/{duty:.2f}%",
                                )
                            buses_stat["pwm"]["ok"] += 1
                            buses_stat["pwm"]["last_sample"] = f"{hz:.1f}Hz {duty:.1f}%"
                        except DeviceError as exc:
                            buses_stat["pwm"]["fail"] += 1
                            buses_stat["pwm"]["last_error"] = exc.message
                            raise SoakAbortError(
                                "pwm",
                                exc.message,
                                result_unknown=exc.result_unknown,
                                session_invalidated=exc.session_invalidated,
                            ) from exc

                    round_ms_list.append((time.monotonic() - t0) * 1000.0)
                    rss_peak = max(rss_peak, _rss_mb())

                    if args.interval_ms > 0:
                        time.sleep(args.interval_ms / 1000.0)
                    now = time.monotonic()
                    if (now - last_progress) >= args.progress_sec:
                        last_progress = now
                        summary = build_summary()
                        _save_reports(report_dir, summary)
                        active_str = ", ".join(
                            f"{k}:{v['ok']}"
                            for k, v in buses_stat.items()
                            if v["status"].startswith("active")
                        )
                        print(
                            f"[soak t={summary['elapsed_sec']:.1f}s rounds={rounds} "
                            f"rss={rss_peak:.1f}MiB] {active_str}"
                        )
            finally:
                if args.eeprom_mode == "rw" and eeprom_saved_block is not None:
                    try:
                        off_bytes = args.eeprom_offset.to_bytes(2, "big")
                        dev.i2c_write(0x50, off_bytes + eeprom_saved_block, speed_hz=400_000)
                        time.sleep(0.008)
                    except Exception:
                        pass
                if uart_opened:
                    try:
                        dev.uart_close()
                    except Exception:
                        pass
                if pwm_started:
                    try:
                        dev.multibus_stop()
                    except Exception:
                        pass

        verdict = "INTERRUPTED" if stop_flag else "PASS"
        _save_reports(report_dir, build_summary())
        print(
            f"SOAK_DONE mode=usb verdict={verdict} rounds={rounds} elapsed={time.monotonic() - start_mono:.2f}s"
        )
        return 0 if verdict == "PASS" else 130
    except SoakAbortError as exc:
        abort_reason = (
            f"[{exc.bus}] {exc} "
            f"(result_unknown={exc.result_unknown}, session_invalidated={exc.session_invalidated})"
        )
        verdict = "FAIL"
        _save_reports(report_dir, build_summary())
        print(f"SOAK_ABORT {abort_reason}", file=sys.stderr)
        return 1
    finally:
        signal.signal(signal.SIGINT, old_sigint)
        signal.signal(signal.SIGTERM, old_sigterm)


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    p = argparse.ArgumentParser(description="Multi-bus Python SDK soak test")
    p.add_argument("--mode", choices=("usb", "offline"), default="usb")
    p.add_argument("--duration-sec", type=float, default=3600.0)
    p.add_argument("--interval-ms", type=int, default=50)
    p.add_argument("--progress-sec", type=float, default=60.0)
    p.add_argument(
        "--buses",
        default="auto",
        help="Comma-separated buses or 'auto' (ads1115,eeprom24c256,spi_flash,uart1,pwm)",
    )
    p.add_argument("--eeprom-mode", choices=("readonly", "rw"), default="readonly")
    p.add_argument("--eeprom-offset", type=lambda x: int(x, 0), default=0x7F00)
    p.add_argument("--uart-bauds", default="115200,1000000,2000000")
    p.add_argument("--report-dir", default=None)
    return p.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    return run_soak(parse_args(argv))


if __name__ == "__main__":
    raise SystemExit(main())
