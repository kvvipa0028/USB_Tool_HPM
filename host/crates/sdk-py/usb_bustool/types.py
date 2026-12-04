"""Typed dataclasses and enums mirroring the usb_bustool C ABI."""

from __future__ import annotations

from dataclasses import dataclass
from enum import IntEnum


class BackendKind(IntEnum):
    USB = 0
    OFFLINE = 1


class PortRole(IntEnum):
    MASTER = 0
    SLAVE = 1


class PortActivity(IntEnum):
    IDLE = 0
    BUSY = 1
    FAULT = 2


class CaptureStatus(IntEnum):
    STOPPED = 0
    WAITING = 1
    VALID = 2
    NO_SIGNAL = 3
    OUT_OF_RANGE = 4


class GpioPull(IntEnum):
    NONE = 0
    UP = 1
    DOWN = 2


class UartParity(IntEnum):
    NONE = 0
    ODD = 1
    EVEN = 2


@dataclass(frozen=True)
class DeviceInfo:
    serial: str
    speed: str


@dataclass(frozen=True)
class Capabilities:
    extension_version: int | None
    port_count: int
    supports_custom_speed: bool
    supports_port_transfer: bool
    max_transfer: int
    fixed_speed_hz: int
    min_speed_hz: int
    max_speed_hz: int


@dataclass
class PortConfig:
    role: PortRole = PortRole.MASTER
    slave_address: int = 0x50
    speed_hz: int = 100_000
    stretch_timeout_us: int = 25_000
    transaction_timeout_us: int = 500_000


@dataclass(frozen=True)
class PortState:
    port: int
    activity: PortActivity
    calculated_speed_hz: int
    config: PortConfig
    config_generation: int
    table_generation: int


@dataclass(frozen=True)
class RecoveryResult:
    port: int
    clocks_sent: int
    initial_lines: int
    final_lines: int
    reason: int


@dataclass(frozen=True)
class MultibusCaps:
    version: int
    max_spi: int
    pwm_min_hz: int
    pwm_max_hz: int
    spi_min_hz: int
    spi_max_hz: int
    lease_ms: int
    capture_max_hz: int


@dataclass(frozen=True)
class MultibusState:
    pwm_enabled: bool
    capture_enabled: bool
    capture_status: CaptureStatus
    input_high: bool
    requested_millihz: int
    period: int
    high: int
    clock_hz: int
    capture_period: int
    capture_high: int
    sequence: int
    age_ms: int
    lease_left_ms: int
    timeout_ms: int

    @property
    def capture_hz(self) -> float | None:
        if self.capture_status != CaptureStatus.VALID or self.capture_period == 0:
            return None
        return self.clock_hz / self.capture_period

    @property
    def capture_duty_percent(self) -> float | None:
        if self.capture_status != CaptureStatus.VALID or self.capture_period == 0:
            return None
        return 100.0 * self.capture_high / self.capture_period


@dataclass(frozen=True)
class GpioCaps:
    version: int
    pin_count: int
    supports_pull_up: bool
    supports_pull_down: bool
    valid_mask: int


@dataclass(frozen=True)
class GpioState:
    version: int
    pin_count: int
    dir_mask: int
    out_mask: int
    in_mask: int
    pull_up_mask: int
    pull_down_mask: int


@dataclass(frozen=True)
class UartCaps:
    version: int
    port_count: int
    supports_7bit: bool
    supports_8bit: bool
    supports_parity: bool
    supports_2stop: bool
    supports_rts_cts: bool
    max_tx_chunk: int
    max_rx_chunk: int
    min_baud: int
    max_baud: int
    rx_buf_size: int


@dataclass(frozen=True)
class UartOpened:
    channel: int
    open: bool
    actual_baud: int
    clock_hz: int


@dataclass(frozen=True)
class UartStatus:
    channel: int
    open: bool
    data_bits: int
    parity: UartParity
    stop_bits: int
    baud: int
    rx_available: int
    rx_dropped: int
    rx_errors: int
    tx_total: int


@dataclass(frozen=True)
class UartReadResult:
    data: bytes
    remaining: int
    rx_dropped: int
    rx_errors: int
