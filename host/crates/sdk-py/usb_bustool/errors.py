"""Structured error codes and exceptions mirroring C ABI ubt_error_info_t."""

from __future__ import annotations

from enum import IntEnum


class ErrorCode(IntEnum):
    OK = 0
    INVALID_ARG = -1
    NULL_HANDLE = -2
    BUFFER_TOO_SMALL = -3
    OPEN = -4
    PROTOCOL = -5
    SESSION_INVALIDATED = -6
    OPERATION = -7
    UNSUPPORTED = -8
    INTERNAL = -99


class BusToolError(RuntimeError):
    """Base exception for usb-bustool Python SDK."""


class DeviceError(BusToolError):
    """Error returned across the C SDK ABI, preserving session/write uncertainty."""

    def __init__(
        self,
        code: int,
        message: str,
        *,
        session_invalidated: bool = False,
        result_unknown: bool = False,
        status: int | None = None,
        hpm_stat: int | None = None,
    ) -> None:
        super().__init__(message)
        self.code = int(code)
        self.message = message
        self.session_invalidated = session_invalidated
        self.result_unknown = result_unknown
        self.status = status
        self.hpm_stat = hpm_stat

    def __repr__(self) -> str:
        return (
            f"DeviceError(code={self.code}, message={self.message!r}, "
            f"session_invalidated={self.session_invalidated}, result_unknown={self.result_unknown}, "
            f"status={self.status}, hpm_stat={self.hpm_stat})"
        )
