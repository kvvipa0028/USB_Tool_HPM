"""High-level Python API wrapping usb_bustool C ABI."""

from __future__ import annotations

import ctypes
from ctypes import byref, c_char, c_uint8, c_uint16, c_uint32, c_uint64, c_void_p

from . import _ffi
from ._ffi import (
    UbtCapabilities,
    UbtDeviceInfo,
    UbtGpioCaps,
    UbtGpioConfig,
    UbtGpioState,
    UbtMultibusCaps,
    UbtMultibusState,
    UbtPortConfig,
    UbtPortState,
    UbtRecoveryResult,
    UbtUartCaps,
    UbtUartOpened,
    UbtUartOpenReq,
    UbtUartStatus,
    UbtUartWriteRes,
    check,
    get_lib,
)
from .errors import DeviceError, ErrorCode
from .types import (
    BackendKind,
    Capabilities,
    CaptureStatus,
    DeviceInfo,
    GpioCaps,
    GpioPull,
    GpioState,
    MultibusCaps,
    MultibusState,
    PortActivity,
    PortConfig,
    PortRole,
    PortState,
    RecoveryResult,
    UartCaps,
    UartOpened,
    UartParity,
    UartReadResult,
    UartStatus,
)


def api_version() -> int:
    return int(get_lib().ubt_api_version())


def list_devices() -> list[DeviceInfo]:
    lib = get_lib()
    count = c_uint32(0)
    check(lib.ubt_list_devices(None, 0, byref(count)))
    n = count.value
    if n == 0:
        return []
    buf = (UbtDeviceInfo * n)()
    check(lib.ubt_list_devices(buf, n, byref(count)))
    actual = min(n, count.value)
    return [
        DeviceInfo(
            serial=buf[i].serial.decode("utf-8", errors="replace"),
            speed=buf[i].speed.decode("utf-8", errors="replace"),
        )
        for i in range(actual)
    ]


def _u8_ptr(data: bytes | bytearray | memoryview) -> tuple[ctypes.Array[c_uint8], int]:
    raw = bytes(data)
    n = len(raw)
    if n == 0:
        return (c_uint8 * 1)(), 0
    arr = (c_uint8 * n).from_buffer_copy(raw)
    return arr, n


def _to_port_state(raw: UbtPortState) -> PortState:
    return PortState(
        port=raw.port,
        activity=PortActivity(raw.activity),
        calculated_speed_hz=raw.calculated_speed_hz,
        config=PortConfig(
            role=PortRole(raw.config.role),
            slave_address=raw.config.slave_address,
            speed_hz=raw.config.speed_hz,
            stretch_timeout_us=raw.config.stretch_timeout_us,
            transaction_timeout_us=raw.config.transaction_timeout_us,
        ),
        config_generation=raw.config_generation,
        table_generation=raw.table_generation,
    )


def _to_mb_state(raw: UbtMultibusState) -> MultibusState:
    return MultibusState(
        pwm_enabled=bool(raw.pwm_enabled),
        capture_enabled=bool(raw.capture_enabled),
        capture_status=CaptureStatus(raw.capture_status),
        input_high=bool(raw.input_high),
        requested_millihz=raw.requested_millihz,
        period=raw.period,
        high=raw.high,
        clock_hz=raw.clock_hz,
        capture_period=raw.capture_period,
        capture_high=raw.capture_high,
        sequence=raw.sequence,
        age_ms=raw.age_ms,
        lease_left_ms=raw.lease_left_ms,
        timeout_ms=raw.timeout_ms,
    )


def _to_gpio_state(raw: UbtGpioState) -> GpioState:
    return GpioState(
        version=raw.version,
        pin_count=raw.pin_count,
        dir_mask=raw.dir_mask,
        out_mask=raw.out_mask,
        in_mask=raw.in_mask,
        pull_up_mask=raw.pull_up_mask,
        pull_down_mask=raw.pull_down_mask,
    )


class Device:
    """Single-bridge session handle. Thread-safe at the underlying C mutex layer."""

    def __init__(self, handle: c_void_p) -> None:
        self._lib = get_lib()
        self._handle: c_void_p | None = handle

    @classmethod
    def open_usb(cls, serial: str | None = None) -> Device:
        lib = get_lib()
        handle = c_void_p()
        c_serial = serial.encode("utf-8") if serial is not None else None
        check(lib.ubt_open_usb(c_serial, byref(handle)))
        return cls(handle)

    @classmethod
    def offline(cls) -> Device:
        lib = get_lib()
        handle = c_void_p()
        check(lib.ubt_open_offline(byref(handle)))
        return cls(handle)

    def _raw(self) -> c_void_p:
        if not self._handle:
            raise DeviceError(ErrorCode.NULL_HANDLE, "device handle is closed")
        return self._handle

    def close(self) -> None:
        if self._handle:
            self._lib.ubt_close(self._handle)
            self._handle = None

    def __del__(self) -> None:
        try:
            self.close()
        except Exception:
            pass

    def __enter__(self) -> Device:
        return self

    def __exit__(self, _exc_type: object, _exc: object, _tb: object) -> None:
        self.close()

    @property
    def is_usable(self) -> bool:
        if not self._handle:
            return False
        out = c_uint8(0)
        check(self._lib.ubt_is_usable(self._handle, byref(out)))
        return bool(out.value)

    @property
    def backend_kind(self) -> BackendKind:
        out = c_uint8(0)
        check(self._lib.ubt_backend_kind(self._raw(), byref(out)))
        return BackendKind(out.value)

    def ping(self) -> str:
        buf = (c_char * 128)()
        out_len = c_uint32(0)
        check(self._lib.ubt_ping(self._raw(), buf, len(buf), byref(out_len)))
        return buf.value.decode("utf-8", errors="replace")

    def capabilities(self) -> Capabilities:
        raw = UbtCapabilities()
        check(self._lib.ubt_get_capabilities(self._raw(), byref(raw)))
        return Capabilities(
            extension_version=raw.extension_version if raw.has_extension_version else None,
            port_count=raw.port_count,
            supports_custom_speed=bool(raw.supports_custom_speed),
            supports_port_transfer=bool(raw.supports_port_transfer),
            max_transfer=raw.max_transfer,
            fixed_speed_hz=raw.fixed_speed_hz,
            min_speed_hz=raw.min_speed_hz,
            max_speed_hz=raw.max_speed_hz,
        )

    # --- I2C & Control ---
    def i2c_transfer(
        self,
        addr: int,
        wdata: bytes = b"",
        rlen: int = 0,
        *,
        port: int = 0,
        speed_hz: int = 100_000,
    ) -> bytes:
        w_arr, wlen = _u8_ptr(wdata)
        r_arr = (c_uint8 * max(1, rlen))()
        w_ptr = w_arr if wlen > 0 else None
        r_ptr = r_arr if rlen > 0 else None
        check(
            self._lib.ubt_i2c_transfer(
                self._raw(), port, addr, speed_hz, w_ptr, wlen, r_ptr, rlen
            )
        )
        return bytes(r_arr[:rlen])

    def i2c_write(
        self, addr: int, data: bytes, *, port: int = 0, speed_hz: int = 100_000
    ) -> None:
        self.i2c_transfer(addr, data, 0, port=port, speed_hz=speed_hz)

    def i2c_read(
        self, addr: int, rlen: int, *, port: int = 0, speed_hz: int = 100_000
    ) -> bytes:
        return self.i2c_transfer(addr, b"", rlen, port=port, speed_hz=speed_hz)

    def i2c_write_read(
        self, addr: int, wdata: bytes, rlen: int, *, port: int = 0, speed_hz: int = 100_000
    ) -> bytes:
        return self.i2c_transfer(addr, wdata, rlen, port=port, speed_hz=speed_hz)

    def port_state(self, port: int = 0) -> PortState:
        raw = UbtPortState()
        check(self._lib.ubt_i2c_port_state(self._raw(), port, byref(raw)))
        return _to_port_state(raw)

    def configure_port(
        self,
        config: PortConfig,
        *,
        port: int = 0,
        expected_generation: int | None = None,
    ) -> PortState:
        raw_cfg = UbtPortConfig(
            role=int(config.role),
            slave_address=config.slave_address,
            speed_hz=config.speed_hz,
            stretch_timeout_us=config.stretch_timeout_us,
            transaction_timeout_us=config.transaction_timeout_us,
        )
        out = UbtPortState()
        use_cas = 1 if expected_generation is not None else 0
        check(
            self._lib.ubt_i2c_configure_port(
                self._raw(), port, byref(raw_cfg), use_cas, expected_generation or 0, byref(out)
            )
        )
        return _to_port_state(out)

    def table_read(self, offset: int, length: int, *, port: int = 0) -> tuple[bytes, int]:
        out = (c_uint8 * max(1, length))()
        gen = c_uint64(0)
        ptr = out if length > 0 else None
        check(self._lib.ubt_i2c_table_read(self._raw(), port, offset, length, ptr, byref(gen)))
        return bytes(out[:length]), int(gen.value)

    def table_write(
        self,
        offset: int,
        data: bytes,
        *,
        port: int = 0,
        expected_generation: int | None = None,
    ) -> int:
        arr, n = _u8_ptr(data)
        gen = c_uint64(0)
        use_cas = 1 if expected_generation is not None else 0
        check(
            self._lib.ubt_i2c_table_write(
                self._raw(), port, offset, arr if n > 0 else None, n, use_cas, expected_generation or 0, byref(gen)
            )
        )
        return int(gen.value)

    def probe(self, addr: int, *, port: int = 0) -> bool:
        found = c_uint8(0)
        check(self._lib.ubt_i2c_probe(self._raw(), port, addr, byref(found)))
        return bool(found.value)

    def scan(self, *, port: int = 0) -> list[int]:
        buf = (c_uint8 * 128)()
        count = c_uint32(0)
        check(self._lib.ubt_i2c_scan(self._raw(), port, buf, len(buf), byref(count)))
        return [int(buf[i]) for i in range(count.value)]

    def recover(self, *, port: int = 0) -> RecoveryResult:
        raw = UbtRecoveryResult()
        check(self._lib.ubt_i2c_recover(self._raw(), port, byref(raw)))
        return RecoveryResult(
            port=raw.port,
            clocks_sent=raw.clocks_sent,
            initial_lines=raw.initial_lines,
            final_lines=raw.final_lines,
            reason=raw.reason,
        )

    def frontend_get(self, *, port: int = 0) -> int | None:
        vref = c_uint32(0)
        valid = c_uint8(0)
        check(self._lib.ubt_i2c_frontend_get(self._raw(), port, byref(vref), byref(valid)))
        return int(vref.value) if valid.value else None

    # --- Multibus ---
    def multibus_caps(self) -> MultibusCaps:
        raw = UbtMultibusCaps()
        check(self._lib.ubt_multibus_caps(self._raw(), byref(raw)))
        return MultibusCaps(
            version=raw.version,
            max_spi=raw.max_spi,
            pwm_min_hz=raw.pwm_min_hz,
            pwm_max_hz=raw.pwm_max_hz,
            spi_min_hz=raw.spi_min_hz,
            spi_max_hz=raw.spi_max_hz,
            lease_ms=raw.lease_ms,
            capture_max_hz=raw.capture_max_hz,
        )

    def multibus_state(self) -> MultibusState:
        raw = UbtMultibusState()
        check(self._lib.ubt_multibus_state(self._raw(), byref(raw)))
        return _to_mb_state(raw)

    def multibus_stop(self) -> MultibusState:
        raw = UbtMultibusState()
        check(self._lib.ubt_multibus_stop(self._raw(), byref(raw)))
        return _to_mb_state(raw)

    def spi_transfer(
        self, tx: bytes, *, hz: int = 1_000_000, mode: int = 0, lsb_first: bool = False
    ) -> tuple[bytes, int]:
        tx_arr, n = _u8_ptr(tx)
        rx_arr = (c_uint8 * max(1, n))()
        actual_hz = c_uint32(0)
        check(
            self._lib.ubt_spi_transfer(
                self._raw(), hz, mode, int(lsb_first), tx_arr, n, rx_arr, byref(actual_hz)
            )
        )
        return bytes(rx_arr[:n]), int(actual_hz.value)

    def pwm_set(
        self, enabled: bool, *, hz: float = 1000.0, duty_percent: float = 50.0
    ) -> MultibusState:
        millihz = int(round(hz * 1000.0)) if enabled else 0
        duty_ppm = int(round(duty_percent * 10_000.0)) if enabled else 0
        raw = UbtMultibusState()
        check(self._lib.ubt_pwm_set(self._raw(), int(enabled), millihz, duty_ppm, byref(raw)))
        return _to_mb_state(raw)

    def capture_set(self, enabled: bool, *, timeout_ms: int = 3000) -> MultibusState:
        raw = UbtMultibusState()
        check(self._lib.ubt_capture_set(self._raw(), int(enabled), timeout_ms, byref(raw)))
        return _to_mb_state(raw)

    # --- GPIO ---
    def gpio_caps(self) -> GpioCaps:
        raw = UbtGpioCaps()
        check(self._lib.ubt_gpio_caps(self._raw(), byref(raw)))
        return GpioCaps(
            version=raw.version,
            pin_count=raw.pin_count,
            supports_pull_up=bool(raw.supports_pull_up),
            supports_pull_down=bool(raw.supports_pull_down),
            valid_mask=raw.valid_mask,
        )

    def gpio_state(self) -> GpioState:
        raw = UbtGpioState()
        check(self._lib.ubt_gpio_state(self._raw(), byref(raw)))
        return _to_gpio_state(raw)

    def gpio_config(
        self,
        *,
        apply_mask: int,
        dir_mask: int = 0,
        out_mask: int = 0,
        pull_up_mask: int = 0,
        pull_down_mask: int = 0,
    ) -> GpioState:
        cfg = UbtGpioConfig(
            apply_mask=apply_mask,
            dir_mask=dir_mask,
            out_mask=out_mask,
            pull_up_mask=pull_up_mask,
            pull_down_mask=pull_down_mask,
        )
        out = UbtGpioState()
        check(self._lib.ubt_gpio_config(self._raw(), byref(cfg), byref(out)))
        return _to_gpio_state(out)

    def gpio_set_pin(
        self, pin: int, *, output: bool, high: bool = False, pull: GpioPull = GpioPull.NONE
    ) -> GpioState:
        bit = 1 << pin
        return self.gpio_config(
            apply_mask=bit,
            dir_mask=bit if output else 0,
            out_mask=bit if high else 0,
            pull_up_mask=bit if pull == GpioPull.UP else 0,
            pull_down_mask=bit if pull == GpioPull.DOWN else 0,
        )

    def gpio_reset(self) -> GpioState:
        out = UbtGpioState()
        check(self._lib.ubt_gpio_reset(self._raw(), byref(out)))
        return _to_gpio_state(out)

    # --- UART ---
    def uart_caps(self) -> UartCaps:
        raw = UbtUartCaps()
        check(self._lib.ubt_uart_caps(self._raw(), byref(raw)))
        return UartCaps(
            version=raw.version,
            port_count=raw.port_count,
            supports_7bit=bool(raw.supports_7bit),
            supports_8bit=bool(raw.supports_8bit),
            supports_parity=bool(raw.supports_parity),
            supports_2stop=bool(raw.supports_2stop),
            supports_rts_cts=bool(raw.supports_rts_cts),
            max_tx_chunk=raw.max_tx_chunk,
            max_rx_chunk=raw.max_rx_chunk,
            min_baud=raw.min_baud,
            max_baud=raw.max_baud,
            rx_buf_size=raw.rx_buf_size,
        )

    def uart_open(
        self,
        *,
        channel: int = 0,
        baud: int = 115_200,
        data_bits: int = 8,
        parity: UartParity = UartParity.NONE,
        stop_bits: int = 1,
        rts_cts: bool = False,
    ) -> UartOpened:
        req = UbtUartOpenReq(
            channel=channel,
            data_bits=data_bits,
            parity=int(parity),
            stop_bits=stop_bits,
            rts_cts=int(rts_cts),
            baud=baud,
        )
        out = UbtUartOpened()
        check(self._lib.ubt_uart_open(self._raw(), byref(req), byref(out)))
        return UartOpened(
            channel=out.channel,
            open=bool(out.open),
            actual_baud=out.actual_baud,
            clock_hz=out.clock_hz,
        )

    def uart_close(self, channel: int = 0) -> None:
        check(self._lib.ubt_uart_close(self._raw(), channel))

    def uart_status(self, channel: int = 0) -> UartStatus:
        raw = UbtUartStatus()
        check(self._lib.ubt_uart_status(self._raw(), channel, byref(raw)))
        return UartStatus(
            channel=raw.channel,
            open=bool(raw.open),
            data_bits=raw.data_bits,
            parity=UartParity(raw.parity),
            stop_bits=raw.stop_bits,
            baud=raw.baud,
            rx_available=raw.rx_available,
            rx_dropped=raw.rx_dropped,
            rx_errors=raw.rx_errors,
            tx_total=raw.tx_total,
        )

    def uart_write(
        self, data: bytes, *, channel: int = 0, baud: int = 115_200
    ) -> tuple[int, int]:
        arr, n = _u8_ptr(data)
        res = UbtUartWriteRes()
        check(
            self._lib.ubt_uart_write(
                self._raw(), channel, arr if n > 0 else None, n, baud, byref(res)
            )
        )
        return int(res.written), int(res.rx_available)

    def uart_read(self, max_len: int = 1024, *, channel: int = 0) -> UartReadResult:
        cap = max(1, max_len)
        buf = (c_uint8 * cap)()
        out_len = c_uint32(0)
        rem = c_uint16(0)
        dropped = c_uint32(0)
        errors = c_uint32(0)
        check(
            self._lib.ubt_uart_read(
                self._raw(),
                channel,
                max_len,
                buf,
                cap,
                byref(out_len),
                byref(rem),
                byref(dropped),
                byref(errors),
            )
        )
        return UartReadResult(
            data=bytes(buf[: out_len.value]),
            remaining=int(rem.value),
            rx_dropped=int(dropped.value),
            rx_errors=int(errors.value),
        )

    def uart_clear(self, channel: int = 0) -> None:
        check(self._lib.ubt_uart_clear(self._raw(), channel))


__all__ = ["Device", "api_version", "list_devices", "_ffi"]
