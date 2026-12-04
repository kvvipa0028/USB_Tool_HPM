"""Low-level ctypes bindings matching host/crates/sdk-c/include/usb_bustool.h."""

from __future__ import annotations

import ctypes
from ctypes import (
    POINTER,
    Structure,
    c_char,
    c_char_p,
    c_int32,
    c_uint8,
    c_uint16,
    c_uint32,
    c_uint64,
    c_void_p,
)
import os
from pathlib import Path
import sys

from .errors import BusToolError, DeviceError


class UbtErrorInfo(Structure):
    _fields_ = [
        ("code", c_int32),
        ("session_invalidated", c_uint8),
        ("result_unknown", c_uint8),
        ("has_status", c_uint8),
        ("status", c_uint8),
        ("has_hpm_stat", c_uint8),
        ("_reserved", c_uint8 * 3),
        ("hpm_stat", c_uint32),
        ("message", c_char * 256),
    ]


class UbtDeviceInfo(Structure):
    _fields_ = [
        ("serial", c_char * 64),
        ("speed", c_char * 32),
    ]


class UbtCapabilities(Structure):
    _fields_ = [
        ("has_extension_version", c_uint8),
        ("extension_version", c_uint8),
        ("port_count", c_uint8),
        ("supports_custom_speed", c_uint8),
        ("supports_port_transfer", c_uint8),
        ("_reserved", c_uint8 * 3),
        ("max_transfer", c_uint32),
        ("fixed_speed_hz", c_uint32),
        ("min_speed_hz", c_uint32),
        ("max_speed_hz", c_uint32),
    ]


class UbtPortConfig(Structure):
    _fields_ = [
        ("role", c_uint8),
        ("slave_address", c_uint8),
        ("_reserved", c_uint8 * 2),
        ("speed_hz", c_uint32),
        ("stretch_timeout_us", c_uint32),
        ("transaction_timeout_us", c_uint32),
    ]


class UbtPortState(Structure):
    _fields_ = [
        ("port", c_uint8),
        ("activity", c_uint8),
        ("_reserved", c_uint8 * 2),
        ("calculated_speed_hz", c_uint32),
        ("config", UbtPortConfig),
        ("config_generation", c_uint64),
        ("table_generation", c_uint64),
    ]


class UbtRecoveryResult(Structure):
    _fields_ = [
        ("port", c_uint8),
        ("clocks_sent", c_uint8),
        ("initial_lines", c_uint8),
        ("final_lines", c_uint8),
        ("reason", c_uint32),
    ]


class UbtMultibusCaps(Structure):
    _fields_ = [
        ("version", c_uint8),
        ("_reserved", c_uint8 * 3),
        ("max_spi", c_uint32),
        ("pwm_min_hz", c_uint32),
        ("pwm_max_hz", c_uint32),
        ("spi_min_hz", c_uint32),
        ("spi_max_hz", c_uint32),
        ("lease_ms", c_uint32),
        ("capture_max_hz", c_uint32),
    ]


class UbtMultibusState(Structure):
    _fields_ = [
        ("pwm_enabled", c_uint8),
        ("capture_enabled", c_uint8),
        ("capture_status", c_uint8),
        ("input_high", c_uint8),
        ("requested_millihz", c_uint32),
        ("period", c_uint32),
        ("high", c_uint32),
        ("clock_hz", c_uint32),
        ("capture_period", c_uint32),
        ("capture_high", c_uint32),
        ("sequence", c_uint32),
        ("age_ms", c_uint32),
        ("lease_left_ms", c_uint32),
        ("timeout_ms", c_uint32),
    ]


class UbtGpioCaps(Structure):
    _fields_ = [
        ("version", c_uint8),
        ("pin_count", c_uint8),
        ("supports_pull_up", c_uint8),
        ("supports_pull_down", c_uint8),
        ("valid_mask", c_uint32),
    ]


class UbtGpioState(Structure):
    _fields_ = [
        ("version", c_uint8),
        ("pin_count", c_uint8),
        ("_reserved", c_uint8 * 2),
        ("dir_mask", c_uint32),
        ("out_mask", c_uint32),
        ("in_mask", c_uint32),
        ("pull_up_mask", c_uint32),
        ("pull_down_mask", c_uint32),
    ]


class UbtGpioConfig(Structure):
    _fields_ = [
        ("apply_mask", c_uint32),
        ("dir_mask", c_uint32),
        ("out_mask", c_uint32),
        ("pull_up_mask", c_uint32),
        ("pull_down_mask", c_uint32),
    ]


class UbtUartCaps(Structure):
    _fields_ = [
        ("version", c_uint8),
        ("port_count", c_uint8),
        ("supports_7bit", c_uint8),
        ("supports_8bit", c_uint8),
        ("supports_parity", c_uint8),
        ("supports_2stop", c_uint8),
        ("supports_rts_cts", c_uint8),
        ("_reserved", c_uint8),
        ("max_tx_chunk", c_uint16),
        ("max_rx_chunk", c_uint16),
        ("min_baud", c_uint32),
        ("max_baud", c_uint32),
        ("rx_buf_size", c_uint32),
    ]


class UbtUartOpenReq(Structure):
    _fields_ = [
        ("channel", c_uint8),
        ("data_bits", c_uint8),
        ("parity", c_uint8),
        ("stop_bits", c_uint8),
        ("rts_cts", c_uint8),
        ("_reserved", c_uint8 * 3),
        ("baud", c_uint32),
    ]


class UbtUartOpened(Structure):
    _fields_ = [
        ("channel", c_uint8),
        ("open", c_uint8),
        ("_reserved", c_uint8 * 2),
        ("actual_baud", c_uint32),
        ("clock_hz", c_uint32),
    ]


class UbtUartStatus(Structure):
    _fields_ = [
        ("channel", c_uint8),
        ("open", c_uint8),
        ("data_bits", c_uint8),
        ("parity", c_uint8),
        ("stop_bits", c_uint8),
        ("_reserved", c_uint8 * 3),
        ("baud", c_uint32),
        ("rx_available", c_uint32),
        ("rx_dropped", c_uint32),
        ("rx_errors", c_uint32),
        ("tx_total", c_uint32),
    ]


class UbtUartWriteRes(Structure):
    _fields_ = [
        ("written", c_uint32),
        ("rx_available", c_uint32),
    ]


def _lib_filename() -> str:
    if sys.platform == "darwin":
        return "libusb_bustool.dylib"
    if sys.platform.startswith("win"):
        return "usb_bustool.dll"
    return "libusb_bustool.so"


def _candidate_libraries() -> list[Path]:
    override = os.environ.get("USB_BUSTOOL_LIB")
    if override:
        path = Path(override).expanduser()
        if path.is_file():
            return [path]
        raise BusToolError(f"USB_BUSTOOL_LIB does not exist: {path}")

    filename = _lib_filename()
    pkg_dir = Path(__file__).resolve().parent
    candidates = [pkg_dir / filename]
    for parent in Path(__file__).resolve().parents:
        candidates.append(parent / "target" / "release" / filename)
        candidates.append(parent / "target" / "debug" / filename)
        candidates.append(parent / "host" / "target" / "release" / filename)
        candidates.append(parent / "host" / "target" / "debug" / filename)

    seen: set[Path] = set()
    existing: list[Path] = []
    for candidate in candidates:
        resolved = candidate.resolve()
        if candidate.is_file() and resolved not in seen:
            seen.add(resolved)
            existing.append(candidate)
    if not existing:
        raise BusToolError(
            f"Cannot locate {filename}. Build host crate usb-bustool-c "
            "(e.g. `cargo build -p usb-bustool-c --release --locked`) or set USB_BUSTOOL_LIB."
        )
    return existing


def _configure(lib: ctypes.CDLL) -> ctypes.CDLL:
    u8_p = POINTER(c_uint8)
    u16_p = POINTER(c_uint16)
    u32_p = POINTER(c_uint32)
    u64_p = POINTER(c_uint64)

    lib.ubt_api_version.argtypes = []
    lib.ubt_api_version.restype = c_uint32

    lib.ubt_last_error.argtypes = [POINTER(UbtErrorInfo)]
    lib.ubt_last_error.restype = c_int32

    lib.ubt_last_error_message.argtypes = []
    lib.ubt_last_error_message.restype = c_char_p

    lib.ubt_list_devices.argtypes = [POINTER(UbtDeviceInfo), c_uint32, u32_p]
    lib.ubt_list_devices.restype = c_int32

    lib.ubt_open_usb.argtypes = [c_char_p, POINTER(c_void_p)]
    lib.ubt_open_usb.restype = c_int32

    lib.ubt_open_offline.argtypes = [POINTER(c_void_p)]
    lib.ubt_open_offline.restype = c_int32

    lib.ubt_close.argtypes = [c_void_p]
    lib.ubt_close.restype = None

    lib.ubt_is_usable.argtypes = [c_void_p, u8_p]
    lib.ubt_is_usable.restype = c_int32

    lib.ubt_backend_kind.argtypes = [c_void_p, u8_p]
    lib.ubt_backend_kind.restype = c_int32

    lib.ubt_ping.argtypes = [c_void_p, ctypes.c_char_p, c_uint32, u32_p]
    lib.ubt_ping.restype = c_int32

    lib.ubt_get_capabilities.argtypes = [c_void_p, POINTER(UbtCapabilities)]
    lib.ubt_get_capabilities.restype = c_int32

    lib.ubt_i2c_transfer.argtypes = [c_void_p, c_uint8, c_uint8, c_uint32, u8_p, c_uint32, u8_p, c_uint32]
    lib.ubt_i2c_transfer.restype = c_int32

    lib.ubt_i2c_port_state.argtypes = [c_void_p, c_uint8, POINTER(UbtPortState)]
    lib.ubt_i2c_port_state.restype = c_int32

    lib.ubt_i2c_configure_port.argtypes = [
        c_void_p,
        c_uint8,
        POINTER(UbtPortConfig),
        c_uint8,
        c_uint64,
        POINTER(UbtPortState),
    ]
    lib.ubt_i2c_configure_port.restype = c_int32

    lib.ubt_i2c_table_read.argtypes = [c_void_p, c_uint8, c_uint16, c_uint16, u8_p, u64_p]
    lib.ubt_i2c_table_read.restype = c_int32

    lib.ubt_i2c_table_write.argtypes = [
        c_void_p,
        c_uint8,
        c_uint16,
        u8_p,
        c_uint16,
        c_uint8,
        c_uint64,
        u64_p,
    ]
    lib.ubt_i2c_table_write.restype = c_int32

    lib.ubt_i2c_probe.argtypes = [c_void_p, c_uint8, c_uint8, u8_p]
    lib.ubt_i2c_probe.restype = c_int32

    lib.ubt_i2c_scan.argtypes = [c_void_p, c_uint8, u8_p, c_uint32, u32_p]
    lib.ubt_i2c_scan.restype = c_int32

    lib.ubt_i2c_recover.argtypes = [c_void_p, c_uint8, POINTER(UbtRecoveryResult)]
    lib.ubt_i2c_recover.restype = c_int32

    lib.ubt_i2c_frontend_get.argtypes = [c_void_p, c_uint8, u32_p, u8_p]
    lib.ubt_i2c_frontend_get.restype = c_int32

    lib.ubt_multibus_caps.argtypes = [c_void_p, POINTER(UbtMultibusCaps)]
    lib.ubt_multibus_caps.restype = c_int32

    lib.ubt_multibus_state.argtypes = [c_void_p, POINTER(UbtMultibusState)]
    lib.ubt_multibus_state.restype = c_int32

    lib.ubt_multibus_stop.argtypes = [c_void_p, POINTER(UbtMultibusState)]
    lib.ubt_multibus_stop.restype = c_int32

    lib.ubt_spi_transfer.argtypes = [c_void_p, c_uint32, c_uint8, c_uint8, u8_p, c_uint32, u8_p, u32_p]
    lib.ubt_spi_transfer.restype = c_int32

    lib.ubt_pwm_set.argtypes = [c_void_p, c_uint8, c_uint32, c_uint32, POINTER(UbtMultibusState)]
    lib.ubt_pwm_set.restype = c_int32

    lib.ubt_capture_set.argtypes = [c_void_p, c_uint8, c_uint32, POINTER(UbtMultibusState)]
    lib.ubt_capture_set.restype = c_int32

    lib.ubt_gpio_caps.argtypes = [c_void_p, POINTER(UbtGpioCaps)]
    lib.ubt_gpio_caps.restype = c_int32

    lib.ubt_gpio_state.argtypes = [c_void_p, POINTER(UbtGpioState)]
    lib.ubt_gpio_state.restype = c_int32

    lib.ubt_gpio_config.argtypes = [c_void_p, POINTER(UbtGpioConfig), POINTER(UbtGpioState)]
    lib.ubt_gpio_config.restype = c_int32

    lib.ubt_gpio_reset.argtypes = [c_void_p, POINTER(UbtGpioState)]
    lib.ubt_gpio_reset.restype = c_int32

    lib.ubt_uart_caps.argtypes = [c_void_p, POINTER(UbtUartCaps)]
    lib.ubt_uart_caps.restype = c_int32

    lib.ubt_uart_open.argtypes = [c_void_p, POINTER(UbtUartOpenReq), POINTER(UbtUartOpened)]
    lib.ubt_uart_open.restype = c_int32

    lib.ubt_uart_close.argtypes = [c_void_p, c_uint8]
    lib.ubt_uart_close.restype = c_int32

    lib.ubt_uart_status.argtypes = [c_void_p, c_uint8, POINTER(UbtUartStatus)]
    lib.ubt_uart_status.restype = c_int32

    lib.ubt_uart_write.argtypes = [c_void_p, c_uint8, u8_p, c_uint32, c_uint32, POINTER(UbtUartWriteRes)]
    lib.ubt_uart_write.restype = c_int32

    lib.ubt_uart_read.argtypes = [
        c_void_p,
        c_uint8,
        c_uint16,
        u8_p,
        c_uint32,
        u32_p,
        u16_p,
        u32_p,
        u32_p,
    ]
    lib.ubt_uart_read.restype = c_int32

    lib.ubt_uart_clear.argtypes = [c_void_p, c_uint8]
    lib.ubt_uart_clear.restype = c_int32

    return lib


_LIB: ctypes.CDLL | None = None


def get_lib() -> ctypes.CDLL:
    global _LIB
    if _LIB is None:
        errors: list[str] = []
        for path in _candidate_libraries():
            try:
                _LIB = _configure(ctypes.CDLL(str(path)))
                break
            except OSError as exc:
                errors.append(f"{path}: {exc}")
        if _LIB is None:
            raise BusToolError(
                "Failed to load usb_bustool shared library:\n" + "\n".join(errors)
            )
    return _LIB


def check(rc: int) -> None:
    if rc == 0:
        return
    lib = get_lib()
    info = UbtErrorInfo()
    lib.ubt_last_error(ctypes.byref(info))
    msg = info.message.decode("utf-8", errors="replace") or f"usb-bustool error {rc}"
    raise DeviceError(
        info.code or rc,
        msg,
        session_invalidated=bool(info.session_invalidated),
        result_unknown=bool(info.result_unknown),
        status=int(info.status) if info.has_status else None,
        hpm_stat=int(info.hpm_stat) if info.has_hpm_stat else None,
    )
