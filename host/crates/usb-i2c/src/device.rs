//! Explicit real-USB or offline model backend for GUI and CLI.
//!
//! Offline is opt-in, resets on construction and never opens USB. Its CH0
//! EEPROM models functional data only, not timing, electrical behavior or
//! firmware scheduling.

use std::fmt;
use std::time::{Duration, Instant};

use crate::control::*;

use crate::bridge::{Bridge, ControlReplyError};
use crate::proto::{
    Capabilities, Reply, Status, TransferRequest, EXTENSION_VERSION, MAX_PORTS, MAX_XFER,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    Usb,
    Offline,
}

impl BackendKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Usb => "usb",
            Self::Offline => "offline",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceError {
    pub message: String,
    pub session_invalidated: bool,
    /// A submitted USB write may have partially or fully executed. This is not
    /// cleared by reconnecting, and is never a request to retry automatically.
    pub result_unknown: bool,
    pub status: Option<ControlStatus>,
    pub hpm_stat: Option<u32>,
}

impl fmt::Display for DeviceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DeviceError {}

impl DeviceError {
    fn from_usb(error: anyhow::Error, session_invalidated: bool, has_write: bool) -> Self {
        let control = error.downcast_ref::<ControlReplyError>();
        Self {
            result_unknown: has_write
                && !control.is_some_and(|e| e.status.rejected_before_execution()),
            message: error.to_string(),
            session_invalidated,
            status: control.map(|e| e.status),
            hpm_stat: control.map(|e| e.hpm_stat),
        }
    }
}

enum Backend {
    Usb(Bridge),
    Offline(Box<Offline>),
}

pub struct Device {
    backend: Backend,
    capabilities: Capabilities,
    control_capabilities: Vec<ControlCapabilities>,
    output_lease: bool,
    output_heartbeat: Instant,
}

impl Device {
    /// An absent or broken USB device is an error, never an offline fallback.
    pub fn open_usb(serial: Option<&str>) -> anyhow::Result<Self> {
        let mut bridge = Bridge::open_serial(serial)?;
        let capabilities = bridge.capabilities()?;
        let control_capabilities = (0..capabilities.port_count)
            .map(|port| bridge.control_capabilities(port))
            .collect::<anyhow::Result<Vec<_>>>()?;
        Ok(Self {
            backend: Backend::Usb(bridge),
            capabilities,
            control_capabilities,
            output_lease: false,
            output_heartbeat: Instant::now(),
        })
    }

    /// One zero-filled 256-byte EEPROM at address 0x50 on CH0.
    /// Speed selection is range-checked only; no bus timing is simulated.
    pub fn offline() -> Self {
        Self {
            output_lease: false,
            output_heartbeat: Instant::now(),
            backend: Backend::Offline(Box::new(Offline {
                external_tables: [[0; 256]; MAX_PORTS as usize],
                external_offsets: [0; MAX_PORTS as usize],
                slave_tables: [[0; 256]; MAX_PORTS as usize],
                states: std::array::from_fn(|port| PortState {
                    port: port as u8,
                    config: PortConfig::default(),
                    activity: PortActivity::Idle,
                    calculated_speed_hz: 100_000,
                    config_generation: 0,
                    table_generation: 0,
                }),
                i2c_int: OfflineI2cInt::new(),
                boot: crate::boot::OfflineBootModel::new(),
            })),
            control_capabilities: (0..MAX_PORTS).map(offline_control_capabilities).collect(),
            capabilities: Capabilities {
                extension_version: Some(EXTENSION_VERSION),
                port_count: MAX_PORTS,
                max_transfer: MAX_XFER,
                fixed_speed_hz: 100_000,
                min_speed_hz: 10_000,
                max_speed_hz: 1_000_000,
                supports_custom_speed: true,
                supports_port_transfer: true,
            },
        }
    }

    pub fn backend(&self) -> BackendKind {
        match self.backend {
            Backend::Usb(_) => BackendKind::Usb,
            Backend::Offline(_) => BackendKind::Offline,
        }
    }

    pub fn multibus(
        &mut self,
        request: &crate::multibus::Request,
    ) -> Result<crate::multibus::Response, DeviceError> {
        self.ready()?;
        request.encode(0).map_err(Self::invalid_request)?;
        if matches!(
            request,
            crate::multibus::Request::Spi { .. } | crate::multibus::Request::State
        ) {
            self.maintain_outputs()?;
        }
        let result = match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .multibus(request)
                .map_err(|e| DeviceError::from_usb(e, !bridge.is_usable(), request.has_effect())),
            Backend::Offline(_) => Err(Self::invalid_request(
                "PWM / 捕获 / SPI / Flash 仅支持真实 USB 设备".into(),
            )),
        };
        if let Ok(crate::multibus::Response::State(state)) = &result {
            // A query on a fresh connection must not take over another
            // session's output. Only our explicit PWM start arms renewal.
            self.output_lease = state.pwm_enabled && (self.output_lease || request.starts_pwm());
        }
        if result.is_ok()
            && (matches!(request, crate::multibus::Request::Keepalive) || request.configures_pwm())
        {
            self.output_heartbeat = Instant::now();
        }
        result
    }

    /// Called between bounded operations by the sole session owner. Never
    /// restarts an output whose firmware lease has already expired.
    pub fn maintain_outputs(&mut self) -> Result<(), DeviceError> {
        if self.output_lease && self.output_heartbeat.elapsed() >= Duration::from_millis(400) {
            self.multibus(&crate::multibus::Request::Keepalive)?;
        }
        Ok(())
    }

    pub fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    pub fn is_usable(&self) -> bool {
        match &self.backend {
            Backend::Usb(bridge) => bridge.is_usable(),
            Backend::Offline(_) => true,
        }
    }

    pub fn ping_line(&mut self) -> anyhow::Result<String> {
        match &mut self.backend {
            Backend::Usb(bridge) => bridge.ping_line(),
            Backend::Offline(_) => {
                Ok("offline model: CH0 256-byte EEPROM at 0x50; no USB or hardware timing".into())
            }
        }
    }

    pub fn i2c(&mut self, request: &TransferRequest) -> Result<Vec<u8>, DeviceError> {
        self.ready()?;
        self.capabilities
            .validate_transfer(request)
            .map_err(Self::invalid_request)?;
        self.maintain_outputs()?;
        match &mut self.backend {
            Backend::Usb(bridge) => bridge.i2c_port(request).map_err(|error| {
                DeviceError::from_usb(error, !bridge.is_usable(), !request.wdata.is_empty())
            }),
            Backend::Offline(model) => {
                if model.i2c_int.armed {
                    return Err(DeviceError::control(
                        ControlStatus::Busy,
                        "CH0 正在执行 INT 触发检测，请先停止",
                    ));
                }
                let result = model.transfer(request);
                if result.status == Status::Ok {
                    Ok(result.data)
                } else {
                    Err(DeviceError {
                        message: format!(
                            "offline CH{} I2C 0x{:02x}: {:?} (hpm_stat {})",
                            request.port, request.addr, result.status, result.hpm_stat
                        ),
                        session_invalidated: false,
                        result_unknown: false,
                        status: None,
                        hpm_stat: Some(result.hpm_stat),
                    })
                }
            }
        }
    }

    fn ready(&self) -> Result<(), DeviceError> {
        if self.is_usable() {
            return Ok(());
        }
        Err(DeviceError {
            message: "bridge session is unusable; reconnect before another request".into(),
            session_invalidated: true,
            result_unknown: false, // This new request was not submitted.
            status: None,
            hpm_stat: None,
        })
    }

    fn invalid_request(message: String) -> DeviceError {
        DeviceError {
            message,
            session_invalidated: false,
            result_unknown: false,
            status: None,
            hpm_stat: None,
        }
    }

    pub fn gpio_caps(&mut self) -> Result<Option<crate::io::GpioCaps>, DeviceError> {
        self.io_call(false, |bridge| bridge.gpio_caps())
    }

    pub fn gpio_state(&mut self) -> Result<crate::io::GpioState, DeviceError> {
        self.io_call(false, |bridge| bridge.gpio_state())
    }

    pub fn gpio_config(
        &mut self,
        cfg: &crate::io::GpioConfig,
    ) -> Result<crate::io::GpioState, DeviceError> {
        crate::io::encode_gpio_config(0, 0xFF, cfg).map_err(Self::invalid_request)?;
        self.io_call(true, |bridge| bridge.gpio_config(cfg))
    }

    pub fn gpio_reset(&mut self) -> Result<crate::io::GpioState, DeviceError> {
        self.io_call(true, |bridge| bridge.gpio_reset())
    }

    pub fn uart_caps(&mut self) -> Result<Option<crate::io::UartCaps>, DeviceError> {
        self.io_call(false, |bridge| bridge.uart_caps())
    }

    pub fn uart_open(
        &mut self,
        req: &crate::io::UartOpenRequest,
    ) -> Result<crate::io::UartOpened, DeviceError> {
        crate::io::encode_uart_open(0, req).map_err(Self::invalid_request)?;
        self.io_call(true, |bridge| bridge.uart_open(req))
    }

    pub fn uart_close(&mut self, channel: u8) -> Result<(), DeviceError> {
        crate::io::encode_uart_close(0, channel).map_err(Self::invalid_request)?;
        self.io_call(true, |bridge| bridge.uart_close(channel))
    }

    pub fn uart_status(&mut self, channel: u8) -> Result<crate::io::UartStatus, DeviceError> {
        crate::io::encode_uart_status(0, channel).map_err(Self::invalid_request)?;
        self.io_call(false, |bridge| bridge.uart_status(channel))
    }

    pub fn uart_write(
        &mut self,
        channel: u8,
        data: &[u8],
        baud: u32,
    ) -> Result<crate::io::UartWriteResult, DeviceError> {
        crate::io::encode_uart_write(0, channel, data).map_err(Self::invalid_request)?;
        self.io_call(true, |bridge| bridge.uart_write(channel, data, baud))
    }

    pub fn uart_read(
        &mut self,
        channel: u8,
        max_len: u16,
    ) -> Result<crate::io::UartReadResult, DeviceError> {
        crate::io::encode_uart_read(0, channel, max_len).map_err(Self::invalid_request)?;
        self.io_call(false, |bridge| bridge.uart_read(channel, max_len))
    }

    pub fn uart_clear(&mut self, channel: u8) -> Result<(), DeviceError> {
        crate::io::encode_uart_clear(0, channel).map_err(Self::invalid_request)?;
        self.io_call(true, |bridge| bridge.uart_clear(channel))
    }

    fn io_call<T>(
        &mut self,
        submitted: bool,
        call: impl FnOnce(&mut Bridge) -> anyhow::Result<T>,
    ) -> Result<T, DeviceError> {
        self.ready()?;
        match &mut self.backend {
            Backend::Usb(bridge) => call(bridge)
                .map_err(|error| io_device_error(error, !bridge.is_usable(), submitted)),
            Backend::Offline(_) => {
                Err(Self::invalid_request("GPIO / UART 仅支持真实 USB 设备".into()))
            }
        }
    }
}

fn io_device_error(error: anyhow::Error, invalidated: bool, submitted: bool) -> DeviceError {
    if let Some(io) = error.downcast_ref::<crate::io::IoReplyError>() {
        return DeviceError {
            message: error.to_string(),
            session_invalidated: false,
            result_unknown: false,
            status: ControlStatus::try_from(io.status as u8).ok(),
            hpm_stat: Some(io.hpm_stat),
        };
    }
    DeviceError::from_usb(error, invalidated, submitted)
}

impl DeviceError {
    fn control(status: ControlStatus, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            session_invalidated: false,
            result_unknown: false,
            status: Some(status),
            hpm_stat: Some(0),
        }
    }

    fn from_control_usb(error: anyhow::Error, invalidated: bool, mutating: bool) -> Self {
        let diagnostic = error.downcast_ref::<ControlReplyError>();
        Self {
            message: error.to_string(),
            session_invalidated: invalidated,
            result_unknown: mutating && invalidated,
            status: diagnostic.map(|e| e.status),
            hpm_stat: diagnostic.map(|e| e.hpm_stat),
        }
    }
}

impl Device {
    pub fn control_capabilities(&self) -> &[ControlCapabilities] {
        &self.control_capabilities
    }

    fn control_ready(
        &self,
        port: u8,
        supports: impl FnOnce(&ControlCapabilities) -> bool,
    ) -> Result<&ControlCapabilities, DeviceError> {
        self.ready()?;
        let caps = self
            .control_capabilities
            .get(usize::from(port))
            .ok_or_else(|| Self::invalid_request(format!("port {port} is unavailable")))?;
        if !supports(caps) {
            return Err(DeviceError::control(
                ControlStatus::Unsupported,
                "control operation is unsupported",
            ));
        }
        Ok(caps)
    }

    pub fn port_state(&mut self, port: u8) -> Result<PortState, DeviceError> {
        self.control_ready(port, |c| c.supports_role_config)?;
        match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .port_state(port)
                .map_err(|e| DeviceError::from_control_usb(e, !bridge.is_usable(), false)),
            Backend::Offline(model) => Ok(model.states[usize::from(port)].clone()),
        }
    }

    pub fn configure_port(
        &mut self,
        port: u8,
        config: &PortConfig,
        expected_generation: Option<u64>,
    ) -> Result<PortState, DeviceError> {
        let caps = self
            .control_ready(port, |c| c.supports_role_config)?
            .clone();
        encode_config(0, port, config, expected_generation).map_err(Self::invalid_request)?;
        if config.speed_hz < self.capabilities.min_speed_hz
            || config.speed_hz > self.capabilities.max_speed_hz
        {
            return Err(Self::invalid_request(
                "speed is outside device capabilities".into(),
            ));
        }
        if caps.supports_timeouts {
            if !(caps.stretch_min_us..=caps.stretch_max_us).contains(&config.stretch_timeout_us)
                || !(caps.transaction_min_us..=caps.transaction_max_us)
                    .contains(&config.transaction_timeout_us)
            {
                return Err(Self::invalid_request(
                    "timeouts are outside device capabilities".into(),
                ));
            }
        } else {
            let current = self.port_state(port)?;
            if config.stretch_timeout_us != current.config.stretch_timeout_us
                || config.transaction_timeout_us != current.config.transaction_timeout_us
            {
                return Err(DeviceError::control(
                    ControlStatus::Unsupported,
                    "timeout configuration is unsupported",
                ));
            }
        }
        match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .configure_port(port, config, expected_generation)
                .map_err(|e| DeviceError::from_control_usb(e, !bridge.is_usable(), true)),
            Backend::Offline(model) => {
                if model.i2c_int.armed {
                    return Err(DeviceError::control(
                        ControlStatus::Busy,
                        "CH0 正在执行 INT 触发检测，无法修改端口配置",
                    ));
                }
                let state = &mut model.states[usize::from(port)];
                if expected_generation.is_some_and(|g| g != state.config_generation) {
                    return Err(DeviceError::control(
                        ControlStatus::Conflict,
                        "configuration generation conflict",
                    ));
                }
                state.config = config.clone();
                // Model value only: this backend does not emulate HPM timing registers.
                state.calculated_speed_hz = config.speed_hz;
                state.config_generation = state.config_generation.wrapping_add(1);
                Ok(state.clone())
            }
        }
    }

    pub fn table_read(
        &mut self,
        port: u8,
        offset: u16,
        len: u16,
    ) -> Result<TableSnapshot, DeviceError> {
        let caps = self.control_ready(port, |c| c.supports_table)?;
        encode_table_read(0, port, offset, len).map_err(Self::invalid_request)?;
        if len > caps.max_table_len
            || u32::from(offset) + u32::from(len) > u32::from(caps.table_size)
        {
            return Err(Self::invalid_request(
                "table range exceeds device capabilities".into(),
            ));
        }
        match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .table_read(port, offset, len)
                .map_err(|e| DeviceError::from_control_usb(e, !bridge.is_usable(), false)),
            Backend::Offline(model) => {
                model.require_role(port, PortRole::Slave)?;
                Ok(TableSnapshot {
                    offset,
                    data: model.slave_tables[usize::from(port)]
                        [usize::from(offset)..usize::from(offset + len)]
                        .to_vec(),
                    generation: model.states[usize::from(port)].table_generation,
                })
            }
        }
    }

    pub fn table_write(
        &mut self,
        port: u8,
        offset: u16,
        data: &[u8],
        expected_generation: Option<u64>,
    ) -> Result<TableCommit, DeviceError> {
        let caps = self.control_ready(port, |c| {
            c.supports_table && (expected_generation.is_none() || c.supports_table_cas)
        })?;
        encode_table_write(0, port, offset, data, expected_generation)
            .map_err(Self::invalid_request)?;
        if data.len() > usize::from(caps.max_table_len)
            || usize::from(offset) + data.len() > usize::from(caps.table_size)
        {
            return Err(Self::invalid_request(
                "table range exceeds device capabilities".into(),
            ));
        }
        match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .table_write(port, offset, data, expected_generation)
                .map_err(|e| DeviceError::from_control_usb(e, !bridge.is_usable(), true)),
            Backend::Offline(model) => {
                model.require_role(port, PortRole::Slave)?;
                let state = &mut model.states[usize::from(port)];
                if expected_generation.is_some_and(|g| g != state.table_generation) {
                    return Err(DeviceError::control(
                        ControlStatus::Conflict,
                        "table generation conflict",
                    ));
                }
                model.slave_tables[usize::from(port)]
                    [usize::from(offset)..usize::from(offset) + data.len()]
                    .copy_from_slice(data);
                state.table_generation = state.table_generation.wrapping_add(1);
                Ok(TableCommit {
                    offset,
                    len: data.len() as u16,
                    generation: state.table_generation,
                })
            }
        }
    }

    pub fn probe(&mut self, port: u8, address: u8) -> Result<bool, DeviceError> {
        self.control_ready(port, |c| c.supports_probe)?;
        encode_probe(0, port, address).map_err(Self::invalid_request)?;
        self.maintain_outputs()?;
        match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .probe(port, address)
                .map_err(|e| DeviceError::from_control_usb(e, !bridge.is_usable(), false)),
            Backend::Offline(model) => {
                if model.i2c_int.armed {
                    return Err(DeviceError::control(
                        ControlStatus::Busy,
                        "CH0 正在执行 INT 触发检测，无法扫描",
                    ));
                }
                model.require_role(port, PortRole::Master)?;
                Ok(address == 0x50)
            }
        }
    }

    pub fn scan(
        &mut self,
        port: u8,
        cancelled: impl FnMut() -> bool,
    ) -> Result<ScanResult, DeviceError> {
        let start = Instant::now();
        self.scan_with_clock(port, cancelled, || start.elapsed())
    }

    fn scan_with_clock(
        &mut self,
        port: u8,
        cancelled: impl FnMut() -> bool,
        elapsed: impl FnMut() -> Duration,
    ) -> Result<ScanResult, DeviceError> {
        self.control_ready(port, |c| c.supports_probe)?;
        Ok(scan_addresses(
            |address| self.probe(port, address),
            cancelled,
            elapsed,
        ))
    }

    pub fn recover(&mut self, port: u8) -> Result<RecoveryResult, DeviceError> {
        self.control_ready(port, |c| c.supports_recover)?;
        match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .recover(port)
                .map_err(|e| DeviceError::from_control_usb(e, !bridge.is_usable(), true)),
            Backend::Offline(model) => {
                if model.i2c_int.armed {
                    return Err(DeviceError::control(
                        ControlStatus::Busy,
                        "CH0 正在执行 INT 触发检测，无法恢复总线",
                    ));
                }
                model.require_role(port, PortRole::Master)?;
                // Explicit functional model; no GPIO, line sampling or timing occurs.
                Ok(RecoveryResult {
                    port,
                    clocks_sent: 9,
                    initial_lines: 3,
                    final_lines: 3,
                    reason: 0,
                })
            }
        }
    }

    pub fn frontend_get(&mut self, port: u8) -> Result<FrontendState, DeviceError> {
        self.control_ready(port, |c| c.supports_frontend_get)?;
        match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .frontend_get(port)
                .map_err(|e| DeviceError::from_control_usb(e, !bridge.is_usable(), false)),
            Backend::Offline(_) => Err(DeviceError::control(
                ControlStatus::Unsupported,
                "offline model has no frontend measurements",
            )),
        }
    }

    pub fn frontend_set(
        &mut self,
        port: u8,
        config: &FrontendConfig,
        expected_generation: u64,
    ) -> Result<FrontendState, DeviceError> {
        self.control_ready(port, |c| c.supports_frontend_set)?;
        match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .frontend_set(port, config, expected_generation)
                .map_err(|e| DeviceError::from_control_usb(e, !bridge.is_usable(), true)),
            Backend::Offline(_) => Err(DeviceError::control(
                ControlStatus::Unsupported,
                "offline model has no frontend",
            )),
        }
    }

    pub fn boot_info(&mut self) -> Result<crate::boot::BootInfo, DeviceError> {
        self.ready()?;
        match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .boot_info()
                .map_err(|e| DeviceError::from_usb(e, !bridge.is_usable(), false)),
            Backend::Offline(model) => Ok(model.boot.info()),
        }
    }

    pub fn boot_confirm(&mut self) -> Result<(), DeviceError> {
        self.ready()?;
        match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .boot_confirm()
                .map_err(|e| DeviceError::from_usb(e, !bridge.is_usable(), true)),
            Backend::Offline(model) => model
                .boot
                .confirm()
                .map_err(|e| Self::invalid_request(e.to_string())),
        }
    }

    pub fn boot_begin(
        &mut self,
        header: &[u8; crate::boot::UBT_FW_HDR_SIZE],
    ) -> Result<(), DeviceError> {
        self.ready()?;
        match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .boot_begin(header)
                .map_err(|e| DeviceError::from_usb(e, !bridge.is_usable(), true)),
            Backend::Offline(model) => model
                .boot
                .begin(header)
                .map_err(|e| Self::invalid_request(e.to_string())),
        }
    }

    pub fn boot_chunk(&mut self, offset: u32, payload: &[u8]) -> Result<(), DeviceError> {
        self.ready()?;
        match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .boot_chunk(offset, payload)
                .map_err(|e| DeviceError::from_usb(e, !bridge.is_usable(), true)),
            Backend::Offline(model) => model
                .boot
                .chunk(offset, payload)
                .map_err(|e| Self::invalid_request(e.to_string())),
        }
    }

    pub fn boot_finish(&mut self) -> Result<[u8; 32], DeviceError> {
        self.ready()?;
        match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .boot_finish()
                .map_err(|e| DeviceError::from_usb(e, !bridge.is_usable(), true)),
            Backend::Offline(model) => model
                .boot
                .finish()
                .map_err(|e| Self::invalid_request(e.to_string())),
        }
    }

    pub fn boot_commit(&mut self) -> Result<(), DeviceError> {
        self.ready()?;
        match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .boot_commit()
                .map_err(|e| DeviceError::from_usb(e, !bridge.is_usable(), true)),
            Backend::Offline(model) => model
                .boot
                .commit()
                .map_err(|e| Self::invalid_request(e.to_string())),
        }
    }

    pub fn boot_reboot(&mut self, to_bootloader: bool) -> Result<(), DeviceError> {
        self.ready()?;
        match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .boot_reboot(to_bootloader)
                .map_err(|e| DeviceError::from_usb(e, !bridge.is_usable(), true)),
            Backend::Offline(model) => model
                .boot
                .reboot(to_bootloader)
                .map_err(|e| Self::invalid_request(e.to_string())),
        }
    }

    pub fn i2c_int_caps(&mut self) -> Result<Option<crate::i2c_int::I2cIntCaps>, DeviceError> {
        self.ready()?;
        match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .i2c_int_caps()
                .map_err(|e| DeviceError::from_control_usb(e, !bridge.is_usable(), false)),
            Backend::Offline(_) => Ok(Some(crate::i2c_int::I2cIntCaps {
                version: 1,
                port_count: 1,
                edge_mask: 0x07,
                pull_mask: 0x07,
                flags: 0x03,
                max_write_len: crate::i2c_int::I2C_INT_MAX_WRITE as u8,
                max_post_write_len: crate::i2c_int::I2C_INT_MAX_POST_WRITE as u8,
                max_read_len: crate::i2c_int::I2C_INT_MAX_READ as u16,
                ring_bytes: 8192,
                min_speed_hz: 10_000,
                max_speed_hz: 1_000_000,
                pin_name: "PZ06".into(),
            })),
        }
    }

    pub fn i2c_int_config(
        &mut self,
        cfg: &crate::i2c_int::I2cIntConfig,
    ) -> Result<crate::i2c_int::I2cIntStatus, DeviceError> {
        self.ready()?;
        cfg.validate().map_err(Self::invalid_request)?;
        match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .i2c_int_config(cfg)
                .map_err(|e| DeviceError::from_control_usb(e, !bridge.is_usable(), true)),
            Backend::Offline(model) => model.configure_i2c_int(cfg),
        }
    }

    pub fn i2c_int_status(&mut self) -> Result<crate::i2c_int::I2cIntStatus, DeviceError> {
        self.ready()?;
        match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .i2c_int_status()
                .map_err(|e| DeviceError::from_control_usb(e, !bridge.is_usable(), false)),
            Backend::Offline(model) => Ok(model.i2c_int.status()),
        }
    }

    pub fn i2c_int_read(
        &mut self,
        max_bytes: u16,
    ) -> Result<crate::i2c_int::I2cIntReadResult, DeviceError> {
        self.ready()?;
        crate::i2c_int::encode_read(0, max_bytes).map_err(Self::invalid_request)?;
        match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .i2c_int_read(max_bytes)
                .map_err(|e| DeviceError::from_control_usb(e, !bridge.is_usable(), false)),
            Backend::Offline(model) => Ok(model.i2c_int.read(max_bytes)),
        }
    }

    pub fn i2c_int_clear(&mut self) -> Result<(), DeviceError> {
        self.ready()?;
        match &mut self.backend {
            Backend::Usb(bridge) => bridge
                .i2c_int_clear()
                .map_err(|e| DeviceError::from_control_usb(e, !bridge.is_usable(), true)),
            Backend::Offline(model) => {
                model.i2c_int.clear();
                Ok(())
            }
        }
    }
}

fn scan_addresses(
    mut probe: impl FnMut(u8) -> Result<bool, DeviceError>,
    mut cancelled: impl FnMut() -> bool,
    mut elapsed: impl FnMut() -> Duration,
) -> ScanResult {
    let mut result = ScanResult {
        addresses: vec![],
        complete: false,
        cancelled: false,
        error: None,
    };
    for address in 0x08..=0x77 {
        if cancelled() {
            result.cancelled = true;
            return result;
        }
        if elapsed() >= Duration::from_secs(5) {
            result.error = Some(DeviceError::control(
                ControlStatus::ServiceDeadline,
                "scan reached its 5 second deadline",
            ));
            return result;
        }
        match probe(address) {
            Ok(true) => result.addresses.push(address),
            Ok(false) => {}
            Err(error) => {
                result.error = Some(error);
                return result;
            }
        }
    }
    result.complete = true;
    result
}

fn offline_control_capabilities(port: u8) -> ControlCapabilities {
    ControlCapabilities {
        version: Some(1),
        port,
        supports_role_config: true,
        supports_table: true,
        supports_timeouts: true,
        supports_probe: true,
        supports_recover: true,
        supports_frontend_get: false,
        supports_frontend_set: false,
        supports_table_cas: true,
        table_size: 256,
        max_table_len: 256,
        table_service_us: 2000,
        stretch_min_us: 1000,
        stretch_max_us: 100_000,
        stretch_default_us: 25_000,
        transaction_min_us: 1000,
        transaction_max_us: 2_000_000,
        transaction_default_us: 500_000,
        control_deadline_us: 1_500_000,
        frontend_options: 0,
    }
}

struct Offline {
    external_tables: [[u8; 256]; MAX_PORTS as usize],
    external_offsets: [u8; MAX_PORTS as usize],
    slave_tables: [[u8; 256]; MAX_PORTS as usize],
    states: [PortState; MAX_PORTS as usize],
    i2c_int: OfflineI2cInt,
    boot: crate::boot::OfflineBootModel,
}

struct OfflineI2cInt {
    armed: bool,
    config: crate::i2c_int::I2cIntConfig,
    seq: u32,
    step: u32,
    irq_count: u32,
    completed_count: u32,
    queued: std::collections::VecDeque<crate::i2c_int::I2cIntRecord>,
}

impl OfflineI2cInt {
    fn new() -> Self {
        Self {
            armed: false,
            config: crate::i2c_int::I2cIntConfig::disarm(),
            seq: 0,
            step: 0,
            irq_count: 0,
            completed_count: 0,
            queued: std::collections::VecDeque::new(),
        }
    }

    fn guess_preset(&self) -> crate::touch::TouchPreset {
        match (self.config.slave_addr, self.config.read_len) {
            (0x5D | 0x14, _) | (_, 41) => crate::touch::TouchPreset::Gt911,
            (0x38, _) | (_, 31) => crate::touch::TouchPreset::Ft5x06,
            (0x15, _) | (_, 6) => crate::touch::TouchPreset::Cst816,
            _ => crate::touch::TouchPreset::Custom,
        }
    }

    fn synth_record(&mut self, initial: bool) -> crate::i2c_int::I2cIntRecord {
        self.seq = self.seq.wrapping_add(1);
        self.completed_count = self.completed_count.wrapping_add(1);
        let flags = if initial {
            crate::i2c_int::REC_FLAG_INITIAL
        } else {
            self.irq_count = self.irq_count.wrapping_add(1);
            if self.config.edge == crate::i2c_int::IntEdge::Rising {
                crate::i2c_int::REC_FLAG_RISING
            } else {
                0
            }
        };
        let preset = self.guess_preset();
        let (w, h) = preset.default_resolution();
        let mut data = crate::touch::encode_demo_frame(preset, self.step, w, h);
        self.step = self.step.wrapping_add(1);
        data.resize(usize::from(self.config.read_len), 0);
        crate::i2c_int::I2cIntRecord {
            seq: self.seq,
            timestamp_us: u64::from(self.seq) * 20_000,
            status: 0,
            trigger_flags: flags,
            hpm_stat: 0,
            data,
        }
    }

    fn status(&self) -> crate::i2c_int::I2cIntStatus {
        let queued_bytes: usize = self
            .queued
            .iter()
            .map(|r| crate::i2c_int::I2C_INT_REC_HDR + r.data.len())
            .sum();
        crate::i2c_int::I2cIntStatus {
            version: 1,
            port: 0,
            armed: self.armed,
            pin_level: true,
            edge: if self.armed {
                self.config.edge
            } else {
                crate::i2c_int::IntEdge::None
            },
            pull: if self.armed {
                self.config.pull
            } else {
                crate::i2c_int::IntPull::None
            },
            slave_addr: self.config.slave_addr,
            last_status: 0,
            irq_count: self.irq_count,
            completed_count: self.completed_count,
            error_count: 0,
            dropped_count: 0,
            queued_records: self.queued.len() as u16,
            queued_bytes: queued_bytes as u16,
            last_hpm_stat: 0,
        }
    }

    fn read(&mut self, max_bytes: u16) -> crate::i2c_int::I2cIntReadResult {
        if self.armed && self.queued.is_empty() {
            let rec = self.synth_record(false);
            self.queued.push_back(rec);
        }
        let mut records = Vec::new();
        let mut payload_bytes = 0usize;
        while let Some(front) = self.queued.front() {
            let size = crate::i2c_int::I2C_INT_REC_HDR + front.data.len();
            if payload_bytes + size > usize::from(max_bytes) {
                break;
            }
            payload_bytes += size;
            records.push(self.queued.pop_front().unwrap());
        }
        crate::i2c_int::I2cIntReadResult {
            records,
            remaining_records: self.queued.len() as u16,
            payload_bytes: payload_bytes as u16,
            armed: self.armed,
            pin_level: true,
            irq_count: self.irq_count,
            dropped_count: 0,
        }
    }

    fn clear(&mut self) {
        self.queued.clear();
        self.irq_count = 0;
        self.completed_count = 0;
    }
}

impl Offline {
    fn configure_i2c_int(
        &mut self,
        cfg: &crate::i2c_int::I2cIntConfig,
    ) -> Result<crate::i2c_int::I2cIntStatus, DeviceError> {
        if !cfg.enable {
            self.i2c_int.armed = false;
            return Ok(self.i2c_int.status());
        }
        self.require_role(0, PortRole::Master)?;
        if self.i2c_int.armed {
            return Err(DeviceError::control(
                ControlStatus::Busy,
                "INT 检测已启动，请先停止",
            ));
        }
        if cfg.clear_on_arm {
            self.i2c_int.clear();
        }
        self.i2c_int.config = cfg.clone();
        self.i2c_int.armed = true;
        if cfg.initial_read {
            let rec = self.i2c_int.synth_record(true);
            self.i2c_int.queued.push_back(rec);
        }
        Ok(self.i2c_int.status())
    }
    fn require_role(&self, port: u8, role: PortRole) -> Result<(), DeviceError> {
        if self.states[usize::from(port)].config.role == role {
            Ok(())
        } else {
            Err(DeviceError::control(
                ControlStatus::WrongRole,
                "operation is unavailable in the current port role",
            ))
        }
    }

    /// The public Device boundary validates port, address, lengths and speed.
    fn transfer(&mut self, request: &TransferRequest) -> Reply {
        if self.states[usize::from(request.port)].config.role != PortRole::Master {
            return Reply {
                status: Status::BadRequest,
                hpm_stat: 0,
                data: vec![],
            };
        }
        if request.addr != 0x50 {
            return Reply {
                status: Status::Nack,
                hpm_stat: 2003,
                data: vec![],
            };
        }
        let port = request.port as usize;
        let offset = &mut self.external_offsets[port];
        let table = &mut self.external_tables[port];
        if let Some((&start, values)) = request.wdata.split_first() {
            *offset = start;
            for &value in values {
                table[*offset as usize] = value;
                *offset = offset.wrapping_add(1);
            }
        }
        let mut data = Vec::with_capacity(request.rlen);
        for _ in 0..request.rlen {
            data.push(table[*offset as usize]);
            *offset = offset.wrapping_add(1);
        }
        Reply {
            status: Status::Ok,
            hpm_stat: 0,
            data,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usb_write_failure_preserves_unknown_outcome() {
        let timeout = DeviceError::from_usb(
            std::io::Error::from(std::io::ErrorKind::TimedOut).into(),
            true,
            true,
        );
        assert!(timeout.result_unknown);
        assert!(timeout.session_invalidated);

        // Preserve conservative handling of confirmed I2C write failures.
        let nack = DeviceError::from_usb(anyhow::anyhow!("I2C Nack"), false, true);
        assert!(nack.result_unknown);
        assert!(!nack.session_invalidated);
    }

    fn request(port: u8, wdata: &[u8], rlen: usize) -> TransferRequest {
        TransferRequest {
            port,
            addr: 0x50,
            wdata: wdata.to_vec(),
            rlen,
            speed_hz: 100_000,
        }
    }

    #[test]
    fn offline_is_explicit_zero_initialized_and_recreated_fresh() {
        let mut device = Device::offline();
        assert_eq!(device.backend(), BackendKind::Offline);
        assert!(device.ping_line().unwrap().contains("no USB"));
        assert_eq!(device.i2c(&request(0, &[], 256)).unwrap(), [0; 256]);
        device.i2c(&request(0, &[0, 0xab], 0)).unwrap();
        assert_eq!(device.i2c(&request(0, &[0], 1)).unwrap(), [0xab]);
        assert_eq!(Device::offline().i2c(&request(0, &[0], 1)).unwrap(), [0]);
    }

    #[test]
    fn register_table_wrap_random_and_current_reads_reject_removed_ports() {
        let mut device = Device::offline();
        device
            .i2c(&request(0, &[254, 0xa1, 0xb2, 0xc3, 0xd4], 0))
            .unwrap();
        assert_eq!(
            device.i2c(&request(0, &[254], 3)).unwrap(),
            [0xa1, 0xb2, 0xc3]
        );
        assert_eq!(device.i2c(&request(0, &[], 1)).unwrap(), [0xd4]);
        let error = device.i2c(&request(1, &[0, 0x77], 0)).unwrap_err();
        assert!(!error.result_unknown && !error.session_invalidated);
        assert_eq!(device.i2c(&request(0, &[0], 2)).unwrap(), [0xc3, 0xd4]);
    }

    #[test]
    fn absent_address_is_known_nack_and_does_not_move_offset() {
        let mut device = Device::offline();
        device.i2c(&request(0, &[5, 0x42], 0)).unwrap();
        device.i2c(&request(0, &[5], 0)).unwrap();
        let error = device
            .i2c(&TransferRequest {
                addr: 0x51,
                ..request(0, &[99, 1], 1)
            })
            .unwrap_err();
        assert!(error.message.contains("Nack"));
        assert!(!error.session_invalidated && !error.result_unknown);
        assert!(device.is_usable());
        assert_eq!(device.i2c(&request(0, &[], 1)).unwrap(), [0x42]);
    }

    #[test]
    fn offline_checks_speed_bounds_without_claiming_timing() {
        let mut device = Device::offline();
        for speed_hz in [10_000, 50_000, 100_000, 400_000, 800_000, 1_000_000] {
            assert!(device
                .i2c(&TransferRequest {
                    speed_hz,
                    ..request(0, &[0], 1)
                })
                .is_ok());
        }
        for speed_hz in [9_999, 1_000_001] {
            assert!(device
                .i2c(&TransferRequest {
                    speed_hz,
                    ..request(0, &[0], 1)
                })
                .is_err());
        }
    }
}

#[cfg(test)]
mod control_tests {
    use super::*;

    fn slave() -> PortConfig {
        PortConfig {
            role: PortRole::Slave,
            ..PortConfig::default()
        }
    }

    fn transfer(port: u8, data: &[u8], len: usize) -> TransferRequest {
        TransferRequest {
            port,
            addr: 0x50,
            wdata: data.to_vec(),
            rlen: len,
            speed_hz: 100_000,
        }
    }

    #[test]
    fn slave_table_is_distinct_from_external_eeprom_and_survives_role_changes() {
        let mut device = Device::offline();
        device.i2c(&transfer(0, &[0, 0xee], 0)).unwrap();
        assert_eq!(
            device.table_read(0, 0, 1).unwrap_err().status,
            Some(ControlStatus::WrongRole)
        );
        device.configure_port(0, &slave(), Some(0)).unwrap();
        assert_eq!(device.table_read(0, 0, 256).unwrap().data, [0; 256]);
        let commit = device.table_write(0, 0, &[0xaa], Some(0)).unwrap();
        assert_eq!(commit.generation, 1);
        assert!(device.i2c(&transfer(0, &[0], 1)).is_err());
        assert_eq!(
            device.probe(0, 0x50).unwrap_err().status,
            Some(ControlStatus::WrongRole)
        );
        assert_eq!(
            device.recover(0).unwrap_err().status,
            Some(ControlStatus::WrongRole)
        );
        assert!(device.configure_port(1, &slave(), None).is_err());
        assert!(device.table_read(1, 0, 1).is_err());
        device
            .configure_port(0, &PortConfig::default(), Some(1))
            .unwrap();
        assert_eq!(device.i2c(&transfer(0, &[0], 1)).unwrap(), [0xee]);
        device.configure_port(0, &slave(), Some(2)).unwrap();
        let snapshot = device.table_read(0, 0, 1).unwrap();
        assert_eq!((snapshot.data, snapshot.generation), (vec![0xaa], 1));
    }

    #[test]
    fn table_lengths_offsets_and_cas_are_atomic_and_port_scoped() {
        let mut device = Device::offline();
        device.configure_port(0, &slave(), None).unwrap();
        assert!(device.configure_port(1, &slave(), None).is_err());
        let original = vec![0x55; 256];
        assert_eq!(
            device
                .table_write(0, 0, &original, Some(0))
                .unwrap()
                .generation,
            1
        );
        for (offset, len) in [(0, 1), (255, 1), (1, 255), (0, 256)] {
            assert_eq!(
                device.table_read(0, offset, len).unwrap().data,
                vec![0x55; usize::from(len)]
            );
        }
        for (offset, len) in [(0, 0), (256, 1), (255, 2), (1, 256), (u16::MAX, 1)] {
            assert!(device.table_read(0, offset, len).is_err());
            assert!(device
                .table_write(0, offset, &vec![0x99; usize::from(len)], None)
                .is_err());
        }
        let rejected = device.table_write(0, 255, &[0x99], Some(0)).unwrap_err();
        assert_eq!(rejected.status, Some(ControlStatus::Conflict));
        assert!(!rejected.result_unknown && !rejected.session_invalidated);
        assert_eq!(device.table_read(0, 0, 256).unwrap().data, original);
        assert_eq!(
            device
                .table_write(0, 255, &[0x99], Some(1))
                .unwrap()
                .generation,
            2
        );
        assert_eq!(device.table_read(0, 254, 2).unwrap().data, [0x55, 0x99]);
        assert!(device.table_read(1, 0, 256).is_err());
        assert!(device.port_state(1).is_err());
    }

    #[test]
    fn configuration_conflict_and_invalid_fields_leave_ch0_unchanged() {
        let mut device = Device::offline();
        let initial0 = device.port_state(0).unwrap();
        assert_eq!(
            device
                .configure_port(0, &slave(), Some(1))
                .unwrap_err()
                .status,
            Some(ControlStatus::Conflict)
        );
        for config in [
            PortConfig {
                slave_address: 0x07,
                ..slave()
            },
            PortConfig {
                speed_hz: 200_000,
                ..slave()
            },
            PortConfig {
                speed_hz: 9_999,
                ..PortConfig::default()
            },
            PortConfig {
                stretch_timeout_us: 999,
                ..PortConfig::default()
            },
            PortConfig {
                transaction_timeout_us: 1_000,
                ..PortConfig::default()
            },
            PortConfig {
                transaction_timeout_us: 2_000_001,
                ..PortConfig::default()
            },
        ] {
            assert!(device.configure_port(0, &config, None).is_err());
        }
        assert_eq!(device.port_state(0).unwrap(), initial0);
        assert!(device.port_state(1).is_err());
        let state = device.configure_port(0, &slave(), Some(0)).unwrap();
        assert_eq!(state.config_generation, 1);
        assert!(device.port_state(1).is_err());
        assert!(device.port_state(2).is_err());
    }

    #[test]
    fn scan_does_not_move_eeprom_offset_and_preserves_partial_cancellation() {
        let mut device = Device::offline();
        device.i2c(&transfer(0, &[7, 0xab], 0)).unwrap();
        device.i2c(&transfer(0, &[7], 0)).unwrap();
        let full = device.scan(0, || false).unwrap();
        assert_eq!(full.addresses, [0x50]);
        assert!(full.complete && !full.cancelled && full.error.is_none());
        assert_eq!(device.i2c(&transfer(0, &[], 1)).unwrap(), [0xab]);
        let mut boundaries = 0;
        let partial = device
            .scan(0, || {
                boundaries += 1;
                boundaries > 80
            })
            .unwrap();
        assert_eq!(partial.addresses, [0x50]);
        assert!(!partial.complete && partial.cancelled && partial.error.is_none());
        let cancelled = device.scan(0, || true).unwrap();
        assert!(cancelled.cancelled && cancelled.addresses.is_empty());
        assert!(device.scan(2, || false).is_err());
    }

    #[test]
    fn scan_deadline_and_transport_error_preserve_partial_result_and_certainty() {
        let mut visited = Vec::new();
        let mut elapsed_calls = 0;
        let result = scan_addresses(
            |address| {
                visited.push(address);
                Ok(address == 0x50)
            },
            || false,
            || {
                elapsed_calls += 1;
                if elapsed_calls > 80 {
                    Duration::from_secs(5)
                } else {
                    Duration::ZERO
                }
            },
        );
        assert_eq!(result.addresses, [0x50]);
        assert!(!result.complete && !result.cancelled);
        assert_eq!(
            result.error.unwrap().status,
            Some(ControlStatus::ServiceDeadline)
        );
        assert_eq!(visited.len(), 80);
        let expected = DeviceError {
            message: "USB lost".into(),
            session_invalidated: true,
            result_unknown: false,
            status: None,
            hpm_stat: None,
        };
        let result = scan_addresses(
            |address| {
                if address == 0x52 {
                    Err(expected.clone())
                } else {
                    Ok(address == 0x50)
                }
            },
            || false,
            || Duration::ZERO,
        );
        assert_eq!(result.addresses, [0x50]);
        assert!(!result.complete && !result.cancelled);
        assert_eq!(result.error, Some(expected));
    }

    #[test]
    fn frontend_is_unsupported_and_control_errors_keep_machine_readable_certainty() {
        let mut device = Device::offline();
        assert!(device
            .control_capabilities()
            .iter()
            .all(|c| !c.supports_frontend_get && !c.supports_frontend_set));
        let error = device.frontend_get(0).unwrap_err();
        assert_eq!(error.status, Some(ControlStatus::Unsupported));
        assert!(!error.result_unknown && !error.session_invalidated);
        let config = FrontendConfig {
            source: FrontendSource::Internal3V3,
            pullup: PullupSetting::Ohm4K7,
        };
        assert_eq!(
            device.frontend_set(0, &config, 0).unwrap_err().status,
            Some(ControlStatus::Unsupported)
        );
        assert!(device.recover(0).unwrap().succeeded());
        for status in [
            ControlStatus::Busy,
            ControlStatus::Conflict,
            ControlStatus::WrongRole,
            ControlStatus::Unsupported,
        ] {
            let error = DeviceError::from_control_usb(
                ControlReplyError {
                    status,
                    hpm_stat: 0,
                }
                .into(),
                false,
                true,
            );
            assert_eq!(error.status, Some(status));
            assert!(!error.result_unknown && !error.session_invalidated);
        }
        for mutating in [false, true] {
            let error =
                DeviceError::from_control_usb(anyhow::anyhow!("USB timeout"), true, mutating);
            assert_eq!(error.result_unknown, mutating);
            assert!(error.session_invalidated);
        }
    }

    #[test]
    fn offline_boot_flash_and_confirm_lifecycle() {
        use crate::boot::{
            pack_image, verify_image, BootMode, BootState, DEV_SIGN_PUBKEY, DEV_SIGN_SEED,
            UBT_FW_HDR_SIZE, UBT_HPM_DFU_SIG, UBT_MAX_CHUNK,
        };

        let mut payload = vec![0x33u8; 5000];
        payload[..4].copy_from_slice(&UBT_HPM_DFU_SIG.to_le_bytes());
        let img = pack_image(&payload, 0, 7, 1, 9, &DEV_SIGN_SEED).unwrap();
        let hdr = verify_image(&img, &DEV_SIGN_PUBKEY).unwrap();
        let header: [u8; UBT_FW_HDR_SIZE] = img[..UBT_FW_HDR_SIZE].try_into().unwrap();

        let mut dev = Device::offline();
        assert_eq!(dev.boot_info().unwrap().mode, BootMode::Bootloader);
        dev.boot_begin(&header).unwrap();
        for (idx, chunk) in img[UBT_FW_HDR_SIZE..].chunks(UBT_MAX_CHUNK).enumerate() {
            let off = (UBT_FW_HDR_SIZE + idx * UBT_MAX_CHUNK) as u32;
            dev.boot_chunk(off, chunk).unwrap();
        }
        let sha = dev.boot_finish().unwrap();
        let sha_hex: String = sha.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(sha_hex, hdr.payload_sha256_hex);
        dev.boot_commit().unwrap();
        dev.boot_reboot(false).unwrap();
        let trial = dev.boot_info().unwrap();
        assert_eq!(trial.mode, BootMode::SlotApp);
        assert_eq!(trial.state, BootState::Trial);
        assert_eq!(trial.running_version, "0.7.1");
        dev.boot_confirm().unwrap();
        let confirmed = dev.boot_info().unwrap();
        assert_eq!(confirmed.mode, BootMode::SlotApp);
        assert_eq!(confirmed.state, BootState::Confirmed);
        assert_eq!(confirmed.running_version, "0.7.1");
    }

    #[test]
    fn offline_i2c_int_lifecycle_and_mutual_exclusion() {
        let mut dev = Device::offline();
        let caps = dev.i2c_int_caps().unwrap().unwrap();
        assert_eq!(caps.pin_name, "PZ06");
        let cfg = crate::touch::TouchPreset::Gt911.default_config();
        let st = dev.i2c_int_config(&cfg).unwrap();
        assert!(st.armed && st.queued_records == 1);

        // Armed INT engine blocks manual I2C / config / probe / recover.
        let req = TransferRequest {
            port: 0,
            addr: 0x50,
            wdata: vec![0],
            rlen: 1,
            speed_hz: 100_000,
        };
        assert_eq!(
            dev.i2c(&req).unwrap_err().status,
            Some(ControlStatus::Busy)
        );
        assert_eq!(
            dev.configure_port(0, &PortConfig::default(), None)
                .unwrap_err()
                .status,
            Some(ControlStatus::Busy)
        );

        let r1 = dev.i2c_int_read(1024).unwrap();
        assert_eq!(r1.records.len(), 1);
        assert!(r1.records[0].is_initial());
        let r2 = dev.i2c_int_read(1024).unwrap();
        assert_eq!(r2.records.len(), 1);
        let decoded =
            crate::touch::decode_touch_frame(crate::touch::TouchPreset::Gt911, None, &r2.records[0].data)
                .unwrap()
                .unwrap();
        assert_eq!(decoded.points.len(), 1);

        let st_off = dev
            .i2c_int_config(&crate::i2c_int::I2cIntConfig::disarm())
            .unwrap();
        assert!(!st_off.armed);
        assert_eq!(dev.i2c(&req).unwrap(), [0]);
    }
}
