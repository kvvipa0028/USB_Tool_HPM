"""Explicit Python SDK adapter for HIL and contract scripts (no USB-to-offline fallback)."""

from __future__ import annotations

from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path
import sys
from typing import Iterator

ROOT = Path(__file__).resolve().parents[3]
SDK_PY_DIR = ROOT / "host" / "crates" / "sdk-py"
if str(SDK_PY_DIR) not in sys.path:
    sys.path.insert(0, str(SDK_PY_DIR))

from usb_bustool import BackendKind, Device, DeviceError, ErrorCode  # noqa: E402


@dataclass(frozen=True)
class SdkRunResult:
    name: str
    evidence: str
    ok: bool
    detail: str
    session_invalidated: bool = False
    result_unknown: bool = False
    status: int | None = None
    hpm_stat: int | None = None


class SdkAdapter:
    """Binds HIL scripts directly to usb_bustool.Device in explicit 'offline' or 'usb' mode."""

    def __init__(self, mode: str, serial: str | None = None) -> None:
        if mode not in ("offline", "usb"):
            raise ValueError(f"unsupported mode {mode!r}; expected 'offline' or 'usb'")
        self.mode = mode
        self.serial = serial
        self.evidence = "model" if mode == "offline" else "hardware"

    @contextmanager
    def open(self) -> Iterator[Device]:
        # Never fall back from real USB to the offline model.
        if self.mode == "offline":
            dev = Device.offline()
        else:
            dev = Device.open_usb(self.serial)
        try:
            expected = BackendKind.OFFLINE if self.mode == "offline" else BackendKind.USB
            if dev.backend_kind != expected:
                raise RuntimeError("backend mismatch in SdkAdapter")
            yield dev
        finally:
            dev.close()

    def run_step(self, name: str, fn) -> SdkRunResult:  # type: ignore[no-untyped-def]
        try:
            detail = fn()
            return SdkRunResult(name=name, evidence=self.evidence, ok=True, detail=str(detail))
        except DeviceError as exc:
            return SdkRunResult(
                name=name,
                evidence=self.evidence,
                ok=False,
                detail=exc.message,
                session_invalidated=exc.session_invalidated,
                result_unknown=exc.result_unknown,
                status=exc.status,
                hpm_stat=exc.hpm_stat,
            )


__all__ = ["ErrorCode", "SdkAdapter", "SdkRunResult"]
