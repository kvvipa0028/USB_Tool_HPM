//! USB runs on one worker thread so the window never blocks: the window
//! sends a `Job`, the worker answers with an `Event` and asks for a repaint.
//! The same jobs use either an explicitly selected offline model or USB.
//! Device capabilities gate port and speed selection; requests are never replayed.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use eframe::egui;
use std::time::{Duration, Instant};
use usb_i2c::boot::{self, BootInfo, BootMode};
use usb_i2c::bridge::{list_devices, Bridge, DeviceInfo};
use usb_i2c::control::{
    ControlCapabilities, FrontendConfig, FrontendState, PortConfig, PortState, RecoveryResult,
    ScanResult, TableCommit, TableSnapshot,
};
use usb_i2c::device::{BackendKind, Device, DeviceError};
use usb_i2c::i2c_int::{
    I2cIntCaps, I2cIntConfig, I2cIntReadResult, I2cIntStatus, I2C_INT_READ_MAX_BYTES,
};
use usb_i2c::io::{
    GpioCaps, GpioConfig, GpioState, UartCaps, UartOpenRequest, UartOpened, UartReadResult,
    UartStatus, UartWriteResult, UART_MAX_CHUNK,
};
use usb_i2c::proto::{Capabilities, TransferRequest};
use usb_i2c::{ads1x1x, eeprom, flash, multibus};

pub const DISCONNECT_FIRST: &str = "已连接设备，先点断开";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Write,
    Read,
    WriteRead,
}

impl Op {
    pub fn label(self) -> &'static str {
        match self {
            Op::Write => "写入",
            Op::Read => "读取",
            Op::WriteRead => "写后读",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Transfer {
    pub port: u8,
    pub speed_hz: u32,
    pub offline: bool,
    pub op: Op,
    pub addr: u8,
    pub wdata: Vec<u8>,
    pub rlen: usize,
}

#[derive(Debug, Clone)]
pub struct Connection {
    pub firmware: String,
    pub capabilities: Capabilities,
    pub offline: bool,
    pub control_capabilities: Vec<ControlCapabilities>,
    pub port_states: Vec<PortState>,
    pub multibus: Option<multibus::Capabilities>,
    pub multibus_state: Option<multibus::State>,
    pub gpio: Option<GpioCaps>,
    pub gpio_state: Option<GpioState>,
    pub uart: Option<UartCaps>,
    pub i2c_int: Option<I2cIntCaps>,
}

/// A single operation submitted by the window. Scan cancellation is shared
/// independently of the job queue so it can interrupt a running scan.
#[derive(Debug, Clone)]
pub enum ControlRequest {
    State(u8),
    Configure {
        port: u8,
        config: PortConfig,
        expected: Option<u64>,
    },
    TableRead {
        port: u8,
        offset: u16,
        len: u16,
    },
    TableWrite {
        port: u8,
        offset: u16,
        data: Vec<u8>,
        expected: Option<u64>,
    },
    Scan {
        port: u8,
        cancel: Arc<AtomicBool>,
    },
    Recover(u8),
    FrontendGet(u8),
    FrontendSet {
        port: u8,
        config: FrontendConfig,
        expected: u64,
    },
}

impl ControlRequest {
    pub fn port(&self) -> u8 {
        match self {
            Self::State(p) | Self::Recover(p) | Self::FrontendGet(p) => *p,
            Self::Configure { port, .. }
            | Self::TableRead { port, .. }
            | Self::TableWrite { port, .. }
            | Self::Scan { port, .. }
            | Self::FrontendSet { port, .. } => *port,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::State(_) => "读取端口配置",
            Self::Configure { .. } => "应用端口配置",
            Self::TableRead { .. } => "读取从机表",
            Self::TableWrite { .. } => "下发从机表",
            Self::Scan { .. } => "扫描地址",
            Self::Recover(_) => "恢复总线",
            Self::FrontendGet(_) => "读取前端状态",
            Self::FrontendSet { .. } => "应用前端配置",
        }
    }
}

#[derive(Debug, Clone)]
pub enum ControlReply {
    State(PortState),
    Table(TableSnapshot),
    Committed(TableCommit),
    Scan(ScanResult),
    Recovered(RecoveryResult),
    Frontend(FrontendState),
}

pub enum GpioJob {
    Config(GpioConfig),
    Reset,
    Poll,
}

pub enum GpioDone {
    State(GpioState),
}

pub enum UartJob {
    Open(UartOpenRequest),
    Close,
    Write { data: Vec<u8>, baud: u32 },
    Poll,
    Clear,
}

pub enum UartDone {
    Opened(UartOpened),
    Closed,
    Written(UartWriteResult),
    Poll {
        status: UartStatus,
        read: Option<UartReadResult>,
    },
    Cleared,
}

pub enum I2cIntJob {
    Config(I2cIntConfig),
    Poll,
    Clear,
}

pub enum I2cIntDone {
    Configured(I2cIntStatus),
    Poll {
        status: I2cIntStatus,
        read: I2cIntReadResult,
    },
    Cleared,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootOp {
    Info,
    Confirm,
    RebootToBootloader,
    RebootToApp,
    Flash,
}

#[derive(Debug, Clone)]
pub enum BootJob {
    Info,
    Confirm,
    Reboot {
        to_bootloader: bool,
    },
    Flash {
        image: Vec<u8>,
        confirm: bool,
        no_reboot: bool,
    },
}

impl BootJob {
    pub fn op(&self) -> BootOp {
        match self {
            Self::Info => BootOp::Info,
            Self::Confirm => BootOp::Confirm,
            Self::Reboot {
                to_bootloader: true,
            } => BootOp::RebootToBootloader,
            Self::Reboot {
                to_bootloader: false,
            } => BootOp::RebootToApp,
            Self::Flash { .. } => BootOp::Flash,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Info => "读取 Bootloader 状态",
            Self::Confirm => "确认当前应用固件",
            Self::Reboot {
                to_bootloader: true,
            } => "重启到 Bootloader",
            Self::Reboot {
                to_bootloader: false,
            } => "重启到应用",
            Self::Flash { .. } => "刷写本机固件",
        }
    }
}

#[derive(Debug, Clone)]
pub struct BootProgress {
    pub stage: String,
    pub done_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct BootOutcome {
    pub op: BootOp,
    pub info: Option<BootInfo>,
    pub verified_version: Option<String>,
    pub device_sha256_hex: Option<String>,
    pub log: Vec<String>,
    pub offline: bool,
}

#[derive(Debug, Clone)]
pub struct BootFailure {
    pub op: BootOp,
    pub message: String,
    pub result_unknown: bool,
    pub log: Vec<String>,
}

pub enum Job {
    Ads1x1x {
        id: u64,
        request: ads1x1x::Request,
    },
    Multibus(multibus::Request),
    Flash {
        request: flash::Request,
        cancel: Arc<AtomicBool>,
    },
    Refresh,
    Connect(String),
    ConnectOffline,
    /// Stop supported outputs before releasing the interface.
    Disconnect,
    Transfer(Transfer),
    Control(ControlRequest),
    Eeprom {
        id: u64,
        request: eeprom::Request,
        cancel: Arc<AtomicBool>,
    },
    Gpio(GpioJob),
    Uart(UartJob),
    I2cInt(I2cIntJob),
    Boot(BootJob),
}

pub enum Event {
    Ads1x1x {
        id: u64,
        result: Result<ads1x1x::Registers, DeviceError>,
        connection_lost: bool,
    },
    Multibus {
        result: Result<multibus::Response, String>,
        background: bool,
        connection_lost: bool,
    },
    FlashProgress(flash::Progress),
    FlashFinished {
        report: flash::Report,
        connection_lost: bool,
    },
    Devices(Result<Vec<DeviceInfo>, String>),
    Connected(Result<Connection, String>),
    Disconnected,
    DisconnectFailed(String),
    EepromProgress {
        id: u64,
        progress: eeprom::Progress,
    },
    EepromFinished {
        id: u64,
        report: eeprom::Report,
        connection_lost: bool,
    },
    Control {
        request: ControlRequest,
        result: Result<ControlReply, DeviceError>,
        connection_lost: bool,
    },
    Transfer {
        transfer: Transfer,
        result: Result<Vec<u8>, String>,
        /// No usable USB connection remains. Reconnecting is an explicit user
        /// action; the failed transfer must never be replayed automatically.
        connection_lost: bool,
    },
    Gpio {
        job: GpioJob,
        result: Result<GpioDone, DeviceError>,
        connection_lost: bool,
    },
    Uart {
        job: UartJob,
        result: Result<UartDone, DeviceError>,
        connection_lost: bool,
    },
    I2cInt {
        job: I2cIntJob,
        result: Result<I2cIntDone, DeviceError>,
        connection_lost: bool,
    },
    BootProgress(BootProgress),
    BootFinished {
        result: Result<BootOutcome, BootFailure>,
        connection_lost: bool,
    },
}

/// Start the worker; the receiver gets one `Event` per `Job`.
pub fn spawn(ctx: egui::Context) -> (Sender<Job>, Receiver<Event>) {
    let (job_tx, job_rx) = mpsc::channel();
    let (ev_tx, ev_rx) = mpsc::channel();
    std::thread::spawn(move || run(job_rx, ev_tx, ctx));
    (job_tx, ev_rx)
}

fn run(jobs: Receiver<Job>, events: Sender<Event>, ctx: egui::Context) {
    let mut bridge: Option<Device> = None;
    let mut mb_available = false;
    let mut mb_polling = false;
    let mut uart_open = false;
    let mut i2c_int_armed = false;
    let mut sampled = Instant::now();
    loop {
        if mb_available
            && sampled.elapsed() >= Duration::from_millis(if mb_polling { 250 } else { 1000 })
        {
            if let Some(device) = bridge.as_mut() {
                let result = device
                    .multibus(&multibus::Request::State)
                    .map_err(|e| e.to_string());
                if let Ok(multibus::Response::State(s)) = &result {
                    mb_polling = s.pwm_enabled || s.capture_enabled;
                }
                let connection_lost = !device.is_usable();
                if result.is_err() {
                    mb_polling = false;
                }
                if events
                    .send(Event::Multibus {
                        result,
                        background: true,
                        connection_lost,
                    })
                    .is_err()
                {
                    break;
                }
                if connection_lost {
                    bridge = None;
                    mb_available = false;
                    mb_polling = false;
                    uart_open = false;
                    i2c_int_armed = false;
                }
                ctx.request_repaint();
            }
            sampled = Instant::now();
        }
        let job = match jobs.recv_timeout(Duration::from_millis(100)) {
            Ok(job) => job,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let event = match job {
            Job::Ads1x1x { id, request } => {
                let result = match bridge.as_mut() {
                    Some(device) => ads1x1x::execute(device, request),
                    None => Err(DeviceError {
                        message: "未连接，先连接真实 USB 设备".into(),
                        session_invalidated: false,
                        result_unknown: false,
                        status: None,
                        hpm_stat: None,
                    }),
                };
                let connection_lost = bridge.as_ref().is_none_or(|b| !b.is_usable());
                if connection_lost {
                    bridge = None;
                    mb_available = false;
                    mb_polling = false;
                }
                Event::Ads1x1x {
                    id,
                    result,
                    connection_lost,
                }
            }
            Job::Multibus(request) => {
                let result = bridge
                    .as_mut()
                    .ok_or_else(|| "未连接 USB".to_owned())
                    .and_then(|d| {
                        d.multibus(&request).map_err(|e| {
                            format!(
                                "{}{}",
                                e,
                                if e.result_unknown {
                                    "；操作结果未知，未自动重试"
                                } else {
                                    ""
                                }
                            )
                        })
                    });
                if let Ok(multibus::Response::State(s)) = &result {
                    mb_polling = s.pwm_enabled || s.capture_enabled;
                }
                let connection_lost = bridge.as_ref().is_none_or(|b| !b.is_usable());
                if connection_lost {
                    bridge = None;
                    mb_available = false;
                    mb_polling = false;
                }
                Event::Multibus {
                    result,
                    background: false,
                    connection_lost,
                }
            }
            Job::Flash { request, cancel } => {
                let report = match bridge.as_mut() {
                    Some(device) => flash::execute(device, request, &cancel, |progress| {
                        if events.send(Event::FlashProgress(progress)).is_err() {
                            cancel.store(true, Ordering::Relaxed);
                        }
                        ctx.request_repaint();
                    }),
                    None => flash::Report::rejected(&request, "未连接，先连接真实 USB 设备"),
                };
                let connection_lost = bridge.as_ref().is_none_or(|b| !b.is_usable());
                if connection_lost {
                    bridge = None;
                    mb_available = false;
                    mb_polling = false;
                }
                Event::FlashFinished {
                    report,
                    connection_lost,
                }
            }
            Job::Refresh => Event::Devices(list_devices().map_err(|e| e.to_string())),
            Job::Connect(serial) => connect_bridge(&mut bridge, &serial, |serial| {
                Device::open_usb(Some(serial))
                    .map_err(|e| e.to_string())
                    .and_then(connection_info)
            }),
            Job::ConnectOffline => connect_bridge(&mut bridge, "offline", |_| {
                connection_info(Device::offline()).map_err(|e| e.to_string())
            }),
            Job::Disconnect => {
                if i2c_int_armed {
                    if let Some(device) = bridge.as_mut() {
                        let _ = device.i2c_int_config(&I2cIntConfig::disarm());
                    }
                    i2c_int_armed = false;
                }
                if uart_open {
                    if let Some(device) = bridge.as_mut() {
                        let _ = device.uart_close(0);
                    }
                    uart_open = false;
                }
                let stop_error = if mb_available {
                    bridge
                        .as_mut()
                        .and_then(|device| device.multibus(&multibus::Request::Stop).err())
                        .map(|e| e.to_string())
                } else {
                    None
                };
                mb_available = false;
                mb_polling = false;
                bridge = None;
                match stop_error {
                    Some(e) => Event::DisconnectFailed(format!(
                        "已释放 USB，但未确认输出停止；固件租约为 2 秒。{e}"
                    )),
                    None => Event::Disconnected,
                }
            }
            Job::Eeprom {
                id,
                request,
                cancel,
            } => {
                let report = match bridge.as_mut() {
                    Some(device) => eeprom::execute(device, request, &cancel, |progress| {
                        if events.send(Event::EepromProgress { id, progress }).is_err() {
                            cancel.store(true, Ordering::Relaxed);
                        }
                        ctx.request_repaint();
                    }),
                    None => eeprom::Report::rejected(request, "未连接，先连接真实 USB 设备"),
                };
                let connection_lost = bridge.as_ref().is_none_or(|b| !b.is_usable());
                if connection_lost {
                    bridge = None;
                }
                Event::EepromFinished {
                    id,
                    report,
                    connection_lost,
                }
            }
            Job::Control(request) => {
                let result = match bridge.as_mut() {
                    Some(device) => run_control(device, &request),
                    None => Err(DeviceError {
                        message: "未连接，先点连接".into(),
                        session_invalidated: false,
                        result_unknown: false,
                        status: None,
                        hpm_stat: None,
                    }),
                };
                let connection_lost = bridge.as_ref().is_none_or(|b| !b.is_usable());
                if connection_lost {
                    bridge = None;
                }
                Event::Control {
                    request,
                    result,
                    connection_lost,
                }
            }
            Job::Transfer(t) => transfer_bridge(&mut bridge, t, |b, t| {
                let result = b
                    .i2c(&TransferRequest {
                        port: t.port,
                        addr: t.addr,
                        wdata: t.wdata.clone(),
                        rlen: t.rlen,
                        speed_hz: t.speed_hz,
                    })
                    .map_err(transfer_error_text);
                (result, b.is_usable())
            }),
            Job::Gpio(op) => {
                let result = match bridge.as_mut() {
                    Some(device) => run_gpio(device, &op),
                    None => Err(DeviceError {
                        message: "未连接，先连接真实 USB 设备".into(),
                        session_invalidated: false,
                        result_unknown: false,
                        status: None,
                        hpm_stat: None,
                    }),
                };
                let connection_lost = bridge.as_ref().is_none_or(|device| !device.is_usable());
                if connection_lost {
                    bridge = None;
                    mb_available = false;
                    mb_polling = false;
                    uart_open = false;
                    i2c_int_armed = false;
                }
                Event::Gpio {
                    job: op,
                    result,
                    connection_lost,
                }
            }
            Job::Uart(op) => {
                let result = match bridge.as_mut() {
                    Some(device) => run_uart(device, &op),
                    None => Err(DeviceError {
                        message: "未连接，先连接真实 USB 设备".into(),
                        session_invalidated: false,
                        result_unknown: false,
                        status: None,
                        hpm_stat: None,
                    }),
                };
                match &result {
                    Ok(UartDone::Opened(_)) => uart_open = true,
                    Ok(UartDone::Closed) => uart_open = false,
                    Ok(UartDone::Poll { status, .. }) => uart_open = status.open,
                    _ => {}
                }
                let connection_lost = bridge.as_ref().is_none_or(|device| !device.is_usable());
                if connection_lost {
                    bridge = None;
                    mb_available = false;
                    mb_polling = false;
                    uart_open = false;
                    i2c_int_armed = false;
                }
                Event::Uart {
                    job: op,
                    result,
                    connection_lost,
                }
            }
            Job::I2cInt(op) => {
                let result = match bridge.as_mut() {
                    Some(device) => run_i2c_int(device, &op),
                    None => Err(DeviceError {
                        message: "未连接，先点连接".into(),
                        session_invalidated: false,
                        result_unknown: false,
                        status: None,
                        hpm_stat: None,
                    }),
                };
                match &result {
                    Ok(I2cIntDone::Configured(st)) => i2c_int_armed = st.armed,
                    Ok(I2cIntDone::Poll { status, .. }) => i2c_int_armed = status.armed,
                    _ => {}
                }
                let connection_lost = bridge.as_ref().is_none_or(|device| !device.is_usable());
                if connection_lost {
                    bridge = None;
                    mb_available = false;
                    mb_polling = false;
                    uart_open = false;
                    i2c_int_armed = false;
                }
                Event::I2cInt {
                    job: op,
                    result,
                    connection_lost,
                }
            }
            Job::Boot(op) => {
                let (result, connection_lost) = run_boot(
                    &mut bridge,
                    &op,
                    &mut uart_open,
                    &mut mb_available,
                    &mut mb_polling,
                    |progress| {
                        let _ = events.send(Event::BootProgress(progress));
                        ctx.request_repaint();
                    },
                );
                Event::BootFinished {
                    result,
                    connection_lost,
                }
            }
        };
        if let Event::Connected(Ok(info)) = &event {
            mb_available = info.multibus.is_some();
            mb_polling = info
                .multibus_state
                .as_ref()
                .is_some_and(|s| s.pwm_enabled || s.capture_enabled);
            uart_open = false;
            i2c_int_armed = false;
            sampled = Instant::now();
        }
        if events.send(event).is_err() {
            break;
        }
        ctx.request_repaint();
    }
    if i2c_int_armed {
        if let Some(device) = bridge.as_mut() {
            let _ = device.i2c_int_config(&I2cIntConfig::disarm());
        }
    }
    if uart_open {
        if let Some(device) = bridge.as_mut() {
            let _ = device.uart_close(0);
        }
    }
    if mb_available {
        if let Some(device) = bridge.as_mut() {
            let _ = device.multibus(&multibus::Request::Stop);
        }
    }
}

fn sha256_hex(bytes: &[u8; 32]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn boot_err(op: BootOp, message: String, result_unknown: bool, log: Vec<String>) -> BootFailure {
    BootFailure {
        op,
        message,
        result_unknown,
        log,
    }
}

fn run_boot(
    bridge: &mut Option<Device>,
    job: &BootJob,
    uart_open: &mut bool,
    mb_available: &mut bool,
    mb_polling: &mut bool,
    mut on_progress: impl FnMut(BootProgress),
) -> (Result<BootOutcome, BootFailure>, bool) {
    let out = match bridge.as_mut() {
        Some(dev) if dev.backend() == BackendKind::Offline => {
            (run_offline_boot(dev, job, &mut on_progress), false)
        }
        Some(dev) => match job {
            BootJob::Info => {
                let mut log = Vec::new();
                match dev.boot_info() {
                    Ok(info) => {
                        log.push(format!(
                            "已读取设备 Boot 状态：{} / {} ({})",
                            info.mode.as_str(),
                            info.state.as_str(),
                            info.running_version
                        ));
                        (
                            Ok(BootOutcome {
                                op: BootOp::Info,
                                info: Some(info),
                                verified_version: None,
                                device_sha256_hex: None,
                                log,
                                offline: false,
                            }),
                            false,
                        )
                    }
                    Err(e) => {
                        let lost = e.session_invalidated || !dev.is_usable();
                        if lost {
                            *bridge = None;
                            *mb_available = false;
                            *mb_polling = false;
                            *uart_open = false;
                        }
                        log.push(format!("读取 Bootloader 状态失败：{e}"));
                        (
                            Err(boot_err(BootOp::Info, e.to_string(), e.result_unknown, log)),
                            lost,
                        )
                    }
                }
            }
            BootJob::Confirm => {
                let mut log = Vec::new();
                match dev.boot_confirm().and_then(|()| dev.boot_info()) {
                    Ok(info) => {
                        log.push(format!("已确认当前应用固件：{} ({})", info.running_version, info.state.as_str()));
                        (
                            Ok(BootOutcome {
                                op: BootOp::Confirm,
                                info: Some(info),
                                verified_version: None,
                                device_sha256_hex: None,
                                log,
                                offline: false,
                            }),
                            false,
                        )
                    }
                    Err(e) => {
                        let lost = e.session_invalidated || !dev.is_usable();
                        if lost {
                            *bridge = None;
                            *mb_available = false;
                            *mb_polling = false;
                            *uart_open = false;
                        }
                        log.push(format!("确认固件失败：{e}"));
                        (
                            Err(boot_err(
                                BootOp::Confirm,
                                e.to_string(),
                                e.result_unknown,
                                log,
                            )),
                            lost,
                        )
                    }
                }
            }
            BootJob::Reboot { .. } | BootJob::Flash { .. } => {
                // Release the normal App Device session before issuing a USB reboot
                // or flash sequence so only one USB handle exists at a time.
                if *uart_open {
                    let _ = dev.uart_close(0);
                    *uart_open = false;
                }
                if *mb_available {
                    let _ = dev.multibus(&multibus::Request::Stop);
                }
                *mb_available = false;
                *mb_polling = false;
                *bridge = None;
                (run_usb_boot_job(job, &mut on_progress), true)
            }
        },
        None => (run_usb_boot_job(job, &mut on_progress), false),
    };
    out
}

fn run_offline_boot(
    dev: &mut Device,
    job: &BootJob,
    on_progress: &mut impl FnMut(BootProgress),
) -> Result<BootOutcome, BootFailure> {
    let op = job.op();
    let mut log = Vec::new();
    match job {
        BootJob::Info => {
            let info = dev
                .boot_info()
                .map_err(|e| boot_err(op, e.to_string(), e.result_unknown, log.clone()))?;
            log.push(format!(
                "离线模型：读取 Boot 状态 {} / {}",
                info.mode.as_str(),
                info.state.as_str()
            ));
            Ok(BootOutcome {
                op,
                info: Some(info),
                verified_version: None,
                device_sha256_hex: None,
                log,
                offline: true,
            })
        }
        BootJob::Confirm => {
            dev.boot_confirm()
                .map_err(|e| boot_err(op, e.to_string(), false, log.clone()))?;
            let info = dev
                .boot_info()
                .map_err(|e| boot_err(op, e.to_string(), false, log.clone()))?;
            log.push(format!("离线模型：已确认版本 {}", info.running_version));
            Ok(BootOutcome {
                op,
                info: Some(info),
                verified_version: None,
                device_sha256_hex: None,
                log,
                offline: true,
            })
        }
        BootJob::Reboot { to_bootloader } => {
            dev.boot_reboot(*to_bootloader)
                .map_err(|e| boot_err(op, e.to_string(), false, log.clone()))?;
            let info = dev
                .boot_info()
                .map_err(|e| boot_err(op, e.to_string(), false, log.clone()))?;
            log.push(format!(
                "离线模型：重启到 {} -> {}",
                if *to_bootloader { "Bootloader" } else { "应用" },
                info.mode.as_str()
            ));
            Ok(BootOutcome {
                op,
                info: Some(info),
                verified_version: None,
                device_sha256_hex: None,
                log,
                offline: true,
            })
        }
        BootJob::Flash {
            image,
            confirm,
            no_reboot,
        } => {
            let hdr = boot::verify_image(image, &boot::DEV_SIGN_PUBKEY)
                .map_err(|e| boot_err(op, format!("镜像校验失败：{e}"), false, log.clone()))?;
            log.push(format!(
                "本地校验通过：v{} (seq {}, {} 字节)",
                hdr.version, hdr.build_seq, hdr.payload_size
            ));
            let initial = dev
                .boot_info()
                .map_err(|e| boot_err(op, e.to_string(), false, log.clone()))?;
            if initial.mode != BootMode::Bootloader {
                dev.boot_reboot(true)
                    .map_err(|e| boot_err(op, e.to_string(), false, log.clone()))?;
                log.push("离线模型：已切换到 Bootloader 模式".into());
            }
            let header_arr: [u8; boot::UBT_FW_HDR_SIZE] = image[..boot::UBT_FW_HDR_SIZE]
                .try_into()
                .map_err(|_| boot_err(op, "固件头长度无效".into(), false, log.clone()))?;
            let payload = &image[boot::UBT_FW_HDR_SIZE..];
            let total = payload.len() as u64;
            on_progress(BootProgress {
                stage: "发送固件头".into(),
                done_bytes: 0,
                total_bytes: total,
            });
            dev.boot_begin(&header_arr)
                .map_err(|e| boot_err(op, e.to_string(), false, log.clone()))?;
            log.push("离线模型：BOOT_BEGIN 通过".into());

            for (idx, chunk) in payload.chunks(boot::UBT_MAX_CHUNK).enumerate() {
                let off = (boot::UBT_FW_HDR_SIZE + idx * boot::UBT_MAX_CHUNK) as u32;
                dev.boot_chunk(off, chunk)
                    .map_err(|e| boot_err(op, e.to_string(), false, log.clone()))?;
                let done = ((idx * boot::UBT_MAX_CHUNK + chunk.len()) as u64).min(total);
                on_progress(BootProgress {
                    stage: "写入固件分块".into(),
                    done_bytes: done,
                    total_bytes: total,
                });
            }
            log.push(format!("离线模型：已写入 {total} 字节"));

            on_progress(BootProgress {
                stage: "校验设备端哈希".into(),
                done_bytes: total,
                total_bytes: total,
            });
            let sha = dev
                .boot_finish()
                .map_err(|e| boot_err(op, e.to_string(), false, log.clone()))?;
            let sha_hex = sha256_hex(&sha);
            if sha_hex != hdr.payload_sha256_hex {
                return Err(boot_err(
                    op,
                    format!("设备返回 SHA-256 不一致：{sha_hex}"),
                    false,
                    log,
                ));
            }
            on_progress(BootProgress {
                stage: "提交槽位切换".into(),
                done_bytes: total,
                total_bytes: total,
            });
            dev.boot_commit()
                .map_err(|e| boot_err(op, e.to_string(), false, log.clone()))?;
            log.push("离线模型：BOOT_COMMIT 完成，已设置试用状态".into());

            if !*no_reboot {
                dev.boot_reboot(false)
                    .map_err(|e| boot_err(op, e.to_string(), false, log.clone()))?;
                log.push("离线模型：已重启进入应用槽位".into());
                if *confirm {
                    dev.boot_confirm()
                        .map_err(|e| boot_err(op, e.to_string(), false, log.clone()))?;
                    log.push("离线模型：已确认新固件".into());
                }
            }
            let info = dev
                .boot_info()
                .map_err(|e| boot_err(op, e.to_string(), false, log.clone()))?;
            Ok(BootOutcome {
                op,
                info: Some(info),
                verified_version: Some(hdr.version),
                device_sha256_hex: Some(sha_hex),
                log,
                offline: true,
            })
        }
    }
}

fn reconnect_wait_boot(
    expected_mode: Option<BootMode>,
    timeout: Duration,
) -> Result<(Bridge, BootInfo), String> {
    let deadline = Instant::now() + timeout;
    std::thread::sleep(Duration::from_millis(250));
    let mut last_err = "等待 USB 重新连接超时".to_string();
    while Instant::now() < deadline {
        match Bridge::open() {
            Ok(mut bridge) => match bridge.boot_info() {
                Ok(info) => {
                    if expected_mode.is_none_or(|m| info.mode == m) {
                        return Ok((bridge, info));
                    }
                    last_err = format!("重连后模式为 {:?}，预期 {:?}", info.mode, expected_mode);
                }
                Err(e) => last_err = e.to_string(),
            },
            Err(e) => last_err = e.to_string(),
        }
        std::thread::sleep(Duration::from_millis(120));
    }
    Err(last_err)
}

fn run_usb_boot_job(
    job: &BootJob,
    on_progress: &mut impl FnMut(BootProgress),
) -> Result<BootOutcome, BootFailure> {
    let op = job.op();
    let mut log = Vec::new();
    match job {
        BootJob::Info => {
            let mut b = Bridge::open()
                .map_err(|e| boot_err(op, format!("打开 USB 设备失败：{e}"), false, log.clone()))?;
            let info = b
                .boot_info()
                .map_err(|e| boot_err(op, format!("读取 Bootloader 状态失败：{e}"), false, log.clone()))?;
            log.push(format!(
                "已读取 Boot 状态：{} / {} ({})",
                info.mode.as_str(),
                info.state.as_str(),
                info.running_version
            ));
            Ok(BootOutcome {
                op,
                info: Some(info),
                verified_version: None,
                device_sha256_hex: None,
                log,
                offline: false,
            })
        }
        BootJob::Confirm => {
            let mut b = Bridge::open()
                .map_err(|e| boot_err(op, format!("打开 USB 设备失败：{e}"), false, log.clone()))?;
            b.boot_confirm()
                .map_err(|e| boot_err(op, format!("确认固件失败：{e}"), true, log.clone()))?;
            log.push("已发送 BOOT_CONFIRM".into());
            let info = b
                .boot_info()
                .map_err(|e| boot_err(op, format!("回读状态失败：{e}"), true, log.clone()))?;
            Ok(BootOutcome {
                op,
                info: Some(info),
                verified_version: None,
                device_sha256_hex: None,
                log,
                offline: false,
            })
        }
        BootJob::Reboot { to_bootloader } => {
            let mut b = Bridge::open()
                .map_err(|e| boot_err(op, format!("打开 USB 设备失败：{e}"), false, log.clone()))?;
            on_progress(BootProgress {
                stage: "发送重启指令".into(),
                done_bytes: 0,
                total_bytes: 1,
            });
            b.boot_reboot(*to_bootloader)
                .map_err(|e| boot_err(op, format!("发送重启失败：{e}"), true, log.clone()))?;
            drop(b);
            log.push(format!(
                "已发送重启指令（目标：{}）",
                if *to_bootloader { "Bootloader" } else { "应用" }
            ));
            on_progress(BootProgress {
                stage: "等待设备重新连接".into(),
                done_bytes: 1,
                total_bytes: 2,
            });
            let expected = to_bootloader.then_some(BootMode::Bootloader);
            let (_b, info) = reconnect_wait_boot(expected, Duration::from_secs(6))
                .map_err(|e| boot_err(op, format!("重启后重连失败：{e}"), true, log.clone()))?;
            log.push(format!(
                "设备已重连：{} / {} ({})",
                info.mode.as_str(),
                info.state.as_str(),
                info.running_version
            ));
            Ok(BootOutcome {
                op,
                info: Some(info),
                verified_version: None,
                device_sha256_hex: None,
                log,
                offline: false,
            })
        }
        BootJob::Flash {
            image,
            confirm,
            no_reboot,
        } => {
            let hdr = boot::verify_image(image, &boot::DEV_SIGN_PUBKEY)
                .map_err(|e| boot_err(op, format!("镜像校验失败：{e}"), false, log.clone()))?;
            log.push(format!(
                "本地校验通过：v{} (seq {}, {} 字节)",
                hdr.version, hdr.build_seq, hdr.payload_size
            ));
            let header_arr: [u8; boot::UBT_FW_HDR_SIZE] = image[..boot::UBT_FW_HDR_SIZE]
                .try_into()
                .map_err(|_| boot_err(op, "固件头长度无效".into(), false, log.clone()))?;
            let payload = &image[boot::UBT_FW_HDR_SIZE..];
            let total = payload.len() as u64;

            let mut b = Bridge::open()
                .map_err(|e| boot_err(op, format!("打开 USB 设备失败：{e}"), false, log.clone()))?;
            let initial = b
                .boot_info()
                .map_err(|e| boot_err(op, format!("读取当前状态失败：{e}"), false, log.clone()))?;
            log.push(format!(
                "当前设备：{} / {} ({})",
                initial.mode.as_str(),
                initial.state.as_str(),
                initial.running_version
            ));
            if initial.mode != BootMode::Bootloader {
                on_progress(BootProgress {
                    stage: "重启进入 Bootloader".into(),
                    done_bytes: 0,
                    total_bytes: total,
                });
                b.boot_reboot(true)
                    .map_err(|e| boot_err(op, format!("重启进入 Bootloader 失败：{e}"), true, log.clone()))?;
                drop(b);
                log.push("已请求重启进入 Bootloader，等待 USB 重新连接…".into());
                let (reopened, bl_info) =
                    reconnect_wait_boot(Some(BootMode::Bootloader), Duration::from_secs(6))
                        .map_err(|e| {
                            boot_err(op, format!("等待 Bootloader 重连失败：{e}"), true, log.clone())
                        })?;
                log.push(format!("已连接 Bootloader ({})", bl_info.running_version));
                b = reopened;
            }

            on_progress(BootProgress {
                stage: "发送固件头".into(),
                done_bytes: 0,
                total_bytes: total,
            });
            b.boot_begin(&header_arr)
                .map_err(|e| boot_err(op, format!("BOOT_BEGIN 失败：{e}"), true, log.clone()))?;
            log.push("BOOT_BEGIN 已擦除并校验头".into());

            for (idx, chunk) in payload.chunks(boot::UBT_MAX_CHUNK).enumerate() {
                let off = (boot::UBT_FW_HDR_SIZE + idx * boot::UBT_MAX_CHUNK) as u32;
                b.boot_chunk(off, chunk).map_err(|e| {
                    boot_err(
                        op,
                        format!("写入偏移 0x{off:x} 失败（未自动重试）：{e}"),
                        true,
                        log.clone(),
                    )
                })?;
                let done = ((idx * boot::UBT_MAX_CHUNK + chunk.len()) as u64).min(total);
                on_progress(BootProgress {
                    stage: "写入固件分块".into(),
                    done_bytes: done,
                    total_bytes: total,
                });
            }
            log.push(format!("已传输固件数据 {total} 字节"));

            on_progress(BootProgress {
                stage: "校验设备端哈希".into(),
                done_bytes: total,
                total_bytes: total,
            });
            let sha = b
                .boot_finish()
                .map_err(|e| boot_err(op, format!("BOOT_FINISH 校验失败：{e}"), true, log.clone()))?;
            let sha_hex = sha256_hex(&sha);
            if sha_hex != hdr.payload_sha256_hex {
                return Err(boot_err(
                    op,
                    format!("设备端 SHA-256 与镜像不匹配：{sha_hex}"),
                    true,
                    log,
                ));
            }
            log.push("设备端 Ed25519 与 SHA-256 校验通过".into());

            on_progress(BootProgress {
                stage: "提交槽位切换".into(),
                done_bytes: total,
                total_bytes: total,
            });
            b.boot_commit()
                .map_err(|e| boot_err(op, format!("BOOT_COMMIT 失败：{e}"), true, log.clone()))?;
            log.push("BOOT_COMMIT 已完成，待重启验证".into());

            let final_info = if *no_reboot {
                b.boot_info()
                    .map_err(|e| boot_err(op, format!("读取提交后状态失败：{e}"), true, log.clone()))?
            } else {
                on_progress(BootProgress {
                    stage: "重启进入新固件".into(),
                    done_bytes: total,
                    total_bytes: total,
                });
                b.boot_reboot(false).map_err(|e| {
                    boot_err(op, format!("提交后重启失败：{e}"), true, log.clone())
                })?;
                drop(b);
                log.push("已请求重启进入新固件，等待 USB 重新连接…".into());
                let (mut reopened, mut info) = reconnect_wait_boot(None, Duration::from_secs(8))
                    .map_err(|e| {
                        boot_err(op, format!("重启后重连失败：{e}"), true, log.clone())
                    })?;
                log.push(format!(
                    "重启后设备就绪：{} / {} ({})",
                    info.mode.as_str(),
                    info.state.as_str(),
                    info.running_version
                ));
                if *confirm && info.mode == BootMode::SlotApp {
                    on_progress(BootProgress {
                        stage: "确认新固件".into(),
                        done_bytes: total,
                        total_bytes: total,
                    });
                    reopened.boot_confirm().map_err(|e| {
                        boot_err(op, format!("新固件确认失败：{e}"), true, log.clone())
                    })?;
                    info = reopened.boot_info().map_err(|e| {
                        boot_err(op, format!("确认后读取状态失败：{e}"), true, log.clone())
                    })?;
                    log.push("BOOT_CONFIRM 已确认当前运行版本".into());
                }
                info
            };

            Ok(BootOutcome {
                op,
                info: Some(final_info),
                verified_version: Some(hdr.version),
                device_sha256_hex: Some(sha_hex),
                log,
                offline: false,
            })
        }
    }
}

fn run_gpio(device: &mut Device, job: &GpioJob) -> Result<GpioDone, DeviceError> {
    match job {
        GpioJob::Config(cfg) => device.gpio_config(cfg).map(GpioDone::State),
        GpioJob::Reset => device.gpio_reset().map(GpioDone::State),
        GpioJob::Poll => device.gpio_state().map(GpioDone::State),
    }
}

fn run_uart(device: &mut Device, job: &UartJob) -> Result<UartDone, DeviceError> {
    match job {
        UartJob::Open(req) => device.uart_open(req).map(UartDone::Opened),
        UartJob::Close => {
            device.uart_close(0)?;
            Ok(UartDone::Closed)
        }
        UartJob::Write { data, baud } => device.uart_write(0, data, *baud).map(UartDone::Written),
        UartJob::Poll => {
            let status = device.uart_status(0)?;
            let read = if status.open && status.rx_available > 0 {
                Some(device.uart_read(0, UART_MAX_CHUNK as u16)?)
            } else {
                None
            };
            Ok(UartDone::Poll { status, read })
        }
        UartJob::Clear => {
            device.uart_clear(0)?;
            Ok(UartDone::Cleared)
        }
    }
}

fn run_i2c_int(device: &mut Device, job: &I2cIntJob) -> Result<I2cIntDone, DeviceError> {
    match job {
        I2cIntJob::Config(cfg) => device.i2c_int_config(cfg).map(I2cIntDone::Configured),
        I2cIntJob::Poll => {
            let read = device.i2c_int_read(I2C_INT_READ_MAX_BYTES)?;
            let status = device.i2c_int_status()?;
            Ok(I2cIntDone::Poll { status, read })
        }
        I2cIntJob::Clear => {
            device.i2c_int_clear()?;
            Ok(I2cIntDone::Cleared)
        }
    }
}

fn transfer_error_text(error: DeviceError) -> String {
    // A matched I2C error can preserve USB while a write has already changed
    // the target. Keep that diagnostic before converting the legacy event to
    // text; transport loss gets its reconnect warning in transfer_bridge.
    if error.result_unknown && !error.session_invalidated {
        format!("写入结果未知，请读回确认后再操作；未自动重试。{}", error)
    } else {
        error.to_string()
    }
}

fn connection_info(mut device: Device) -> Result<(Device, Connection), String> {
    let control_capabilities = device.control_capabilities().to_vec();
    let mut port_states = Vec::new();
    for cap in &control_capabilities {
        if cap.supports_role_config {
            port_states.push(device.port_state(cap.port).map_err(|e| e.to_string())?);
        }
    }
    let multibus = if device.backend() == BackendKind::Usb {
        match device
            .multibus(&multibus::Request::Capabilities)
            .map_err(|e| e.to_string())?
        {
            multibus::Response::Capabilities(caps) => caps,
            _ => return Err("invalid multibus capabilities".into()),
        }
    } else {
        None
    };
    let multibus_state = if multibus.is_some() {
        match device
            .multibus(&multibus::Request::State)
            .map_err(|e| e.to_string())?
        {
            multibus::Response::State(state) => Some(state),
            _ => return Err("invalid multibus state".into()),
        }
    } else {
        None
    };
    let (gpio, gpio_state, uart) = if device.backend() == BackendKind::Usb {
        let gpio = device.gpio_caps().map_err(|e| e.to_string())?;
        let gpio_state = if gpio.is_some() {
            Some(device.gpio_state().map_err(|e| e.to_string())?)
        } else {
            None
        };
        let uart = device.uart_caps().map_err(|e| e.to_string())?;
        (gpio, gpio_state, uart)
    } else {
        (None, None, None)
    };
    let i2c_int = device.i2c_int_caps().map_err(|e| e.to_string())?;
    let info = Connection {
        multibus,
        multibus_state,
        gpio,
        gpio_state,
        uart,
        i2c_int,
        firmware: device.ping_line().map_err(|e| e.to_string())?,
        capabilities: device.capabilities().clone(),
        offline: device.backend() == BackendKind::Offline,
        control_capabilities,
        port_states,
    };
    Ok((device, info))
}

fn run_control(device: &mut Device, request: &ControlRequest) -> Result<ControlReply, DeviceError> {
    match request {
        ControlRequest::State(port) => device.port_state(*port).map(ControlReply::State),
        ControlRequest::Configure {
            port,
            config,
            expected,
        } => device
            .configure_port(*port, config, *expected)
            .map(ControlReply::State),
        ControlRequest::TableRead { port, offset, len } => device
            .table_read(*port, *offset, *len)
            .map(ControlReply::Table),
        ControlRequest::TableWrite {
            port,
            offset,
            data,
            expected,
        } => device
            .table_write(*port, *offset, data, *expected)
            .map(ControlReply::Committed),
        ControlRequest::Scan { port, cancel } => device
            .scan(*port, || cancel.load(Ordering::Relaxed))
            .map(ControlReply::Scan),
        ControlRequest::Recover(port) => device.recover(*port).map(ControlReply::Recovered),
        ControlRequest::FrontendGet(port) => device.frontend_get(*port).map(ControlReply::Frontend),
        ControlRequest::FrontendSet {
            port,
            config,
            expected,
        } => device
            .frontend_set(*port, config, *expected)
            .map(ControlReply::Frontend),
    }
}

/// Keep the lifecycle guard outside the opener so a rejected Connect cannot
/// claim another interface or send even a PING. The callback allows headless
/// tests of the same path the USB worker uses.
fn connect_bridge<B>(
    bridge: &mut Option<B>,
    serial: &str,
    open: impl FnOnce(&str) -> Result<(B, Connection), String>,
) -> Event {
    if bridge.is_some() {
        return Event::Connected(Err(DISCONNECT_FIRST.into()));
    }
    match open(serial) {
        Ok((b, line)) => {
            *bridge = Some(b);
            Event::Connected(Ok(line))
        }
        Err(e) => Event::Connected(Err(e)),
    }
}

/// Run at most once and discard a poisoned connection before another queued
/// job can use it. A firmware I2C error can still leave the USB bridge usable.
fn transfer_bridge<B>(
    bridge: &mut Option<B>,
    transfer: Transfer,
    run: impl FnOnce(&mut B, &Transfer) -> (Result<Vec<u8>, String>, bool),
) -> Event {
    let (result, usable) = match bridge.as_mut() {
        Some(b) => {
            let (result, usable) = run(b, &transfer);
            let result = if usable {
                result
            } else {
                result.map_err(|e| {
                    let warning = if transfer.wdata.is_empty() {
                        "USB 连接已断开，请重新连接；未自动重试。"
                    } else {
                        "USB 连接已断开，请重新连接。写入结果未知，请确认设备状态后再操作；未自动重试。"
                    };
                    format!("{warning}\n{e}")
                })
            };
            (result, usable)
        }
        None => (Err("未连接，先点连接".into()), false),
    };
    if !usable {
        *bridge = None;
    }
    Event::Transfer {
        transfer,
        result,
        connection_lost: !usable,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn info(firmware: &str) -> Connection {
        Connection {
            firmware: firmware.into(),
            capabilities: Capabilities::legacy(),
            offline: false,
            control_capabilities: Vec::new(),
            port_states: Vec::new(),
            multibus: None,
            multibus_state: None,
            gpio: None,
            gpio_state: None,
            uart: None,
            i2c_int: None,
        }
    }

    fn write() -> Transfer {
        Transfer {
            port: 0,
            speed_hz: 100_000,
            offline: false,
            op: Op::Write,
            addr: 0x50,
            wdata: vec![0, 0xaa],
            rlen: 0,
        }
    }

    #[test]
    fn connect_cannot_replace_an_open_bridge_even_with_the_same_serial() {
        for serial in ["B", "A"] {
            let mut bridge = Some("A".to_owned());
            let opened = Cell::new(0);
            let event = connect_bridge(&mut bridge, serial, |serial| {
                opened.set(opened.get() + 1);
                Ok((serial.to_owned(), info("new firmware")))
            });
            assert!(matches!(event, Event::Connected(Err(e)) if e == DISCONNECT_FIRST));
            assert_eq!(bridge.as_deref(), Some("A"));
            assert_eq!(opened.get(), 0, "replacement must not open or PING");
        }
    }

    #[test]
    fn connect_after_release_opens_once_and_keeps_ping_result() {
        let mut bridge: Option<String> = None;
        let opened = Cell::new(0);
        let event = connect_bridge(&mut bridge, "A", |serial| {
            opened.set(opened.get() + 1);
            Ok((serial.to_owned(), info("firmware A")))
        });
        assert!(matches!(event, Event::Connected(Ok(line)) if line.firmware == "firmware A"));
        assert_eq!(bridge.as_deref(), Some("A"));
        assert_eq!(opened.get(), 1);
    }

    #[test]
    fn failed_connect_does_not_create_a_session_or_retry() {
        let mut bridge: Option<String> = None;
        let opened = Cell::new(0);
        let event = connect_bridge(&mut bridge, "A", |_| {
            opened.set(opened.get() + 1);
            Err("PING failed".into())
        });
        assert!(matches!(event, Event::Connected(Err(e)) if e == "PING failed"));
        assert!(bridge.is_none());
        assert_eq!(opened.get(), 1);
    }

    #[test]
    fn transport_failure_drops_bridge_and_blocks_the_next_request_without_retry() {
        struct FakeBridge<'a>(&'a Cell<usize>);
        impl Drop for FakeBridge<'_> {
            fn drop(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }

        let dropped = Cell::new(0);
        let calls = Cell::new(0);
        let mut bridge = Some(FakeBridge(&dropped));
        let event = transfer_bridge(&mut bridge, write(), |_, _| {
            calls.set(calls.get() + 1);
            (Err("USB reply timeout".into()), false)
        });
        let Event::Transfer {
            result: Err(error),
            connection_lost,
            ..
        } = event
        else {
            panic!("expected failed transfer");
        };
        assert!(connection_lost);
        assert!(error.contains("重新连接"));
        assert!(error.contains("写入结果未知"));
        assert!(error.contains("未自动重试"));
        assert!(bridge.is_none());
        assert_eq!(
            dropped.get(),
            1,
            "release the bridge before publishing the event"
        );
        assert_eq!(calls.get(), 1, "never replay an uncertain write");

        let event = transfer_bridge(&mut bridge, write(), |_, _| {
            calls.set(calls.get() + 1);
            (Ok(Vec::new()), true)
        });
        assert!(matches!(
            event,
            Event::Transfer {
                result: Err(_),
                connection_lost: true,
                ..
            }
        ));
        assert_eq!(
            calls.get(),
            1,
            "a queued request must not reach invalid USB"
        );
    }

    #[test]
    fn firmware_i2c_errors_keep_the_bridge_and_are_not_retried() {
        for reason in ["I2C Nack", "I2C Timeout"] {
            let mut bridge = Some(0);
            let event = transfer_bridge(&mut bridge, write(), |calls, _| {
                *calls += 1;
                (Err(reason.into()), true)
            });
            assert!(matches!(event, Event::Transfer {
                result: Err(e), connection_lost: false, ..
            } if e == reason));
            assert_eq!(bridge, Some(1), "keep valid USB without retrying I2C");

            let event = transfer_bridge(&mut bridge, write(), |calls, _| {
                *calls += 1;
                (Ok(Vec::new()), true)
            });
            assert!(matches!(
                event,
                Event::Transfer {
                    result: Ok(_),
                    connection_lost: false,
                    ..
                }
            ));
            assert_eq!(bridge, Some(2), "an explicit later request may proceed");
        }
    }
    #[test]
    fn offline_worker_keeps_ch0_data_and_rejects_removed_port_without_usb() {
        let (jobs, events) = spawn(egui::Context::default());
        let receive = || {
            events
                .recv_timeout(std::time::Duration::from_secs(2))
                .unwrap()
        };
        jobs.send(Job::ConnectOffline).unwrap();
        assert!(
            matches!(receive(), Event::Connected(Ok(info)) if info.offline && info.capabilities.port_count == 1)
        );
        let mut t = write();
        t.offline = true;
        jobs.send(Job::Transfer(t.clone())).unwrap();
        assert!(matches!(
            receive(),
            Event::Transfer {
                result: Ok(_),
                connection_lost: false,
                ..
            }
        ));
        t.op = Op::WriteRead;
        t.wdata = vec![0];
        t.rlen = 1;
        t.port = 1;
        jobs.send(Job::Transfer(t.clone())).unwrap();
        assert!(matches!(
            receive(),
            Event::Transfer {
                result: Err(_),
                connection_lost: false,
                ..
            }
        ));
        t.port = 0;
        jobs.send(Job::Transfer(t.clone())).unwrap();
        assert!(matches!(receive(), Event::Transfer { result: Ok(d), .. } if d == vec![0xaa]));
        jobs.send(Job::Disconnect).unwrap();
        assert!(matches!(receive(), Event::Disconnected));
    }

    #[test]
    fn control_worker_keeps_typed_conflict_and_does_not_retry_or_replace_table() {
        use usb_i2c::control::{ControlStatus, PortRole};
        let (jobs, events) = spawn(egui::Context::default());
        let receive = || {
            events
                .recv_timeout(std::time::Duration::from_secs(2))
                .unwrap()
        };
        jobs.send(Job::ConnectOffline).unwrap();
        let Event::Connected(Ok(info)) = receive() else {
            panic!("connect")
        };
        assert_eq!(info.port_states.len(), 1);
        let mut config = info.port_states[0].config.clone();
        config.role = PortRole::Slave;
        jobs.send(Job::Control(ControlRequest::Configure {
            port: 0,
            config,
            expected: Some(0),
        }))
        .unwrap();
        assert!(
            matches!(receive(), Event::Control { result: Ok(ControlReply::State(s)), .. }
            if s.config_generation == 1 && s.config.role == PortRole::Slave)
        );
        let write = ControlRequest::TableWrite {
            port: 0,
            offset: 12,
            data: vec![0x12, 0x34],
            expected: Some(0),
        };
        jobs.send(Job::Control(write)).unwrap();
        assert!(
            matches!(receive(), Event::Control { result: Ok(ControlReply::Committed(c)), .. }
            if c.generation == 1)
        );
        jobs.send(Job::Control(ControlRequest::TableWrite {
            port: 0,
            offset: 12,
            data: vec![0xff, 0xff],
            expected: Some(0),
        }))
        .unwrap();
        assert!(
            matches!(receive(), Event::Control { result: Err(e), connection_lost: false, .. }
            if e.status == Some(ControlStatus::Conflict) && !e.result_unknown && !e.session_invalidated)
        );
        jobs.send(Job::Control(ControlRequest::TableRead {
            port: 0,
            offset: 12,
            len: 2,
        }))
        .unwrap();
        assert!(
            matches!(receive(), Event::Control { result: Ok(ControlReply::Table(t)), .. }
            if t.generation == 1 && t.data == [0x12, 0x34])
        );
        jobs.send(Job::Control(ControlRequest::FrontendGet(0)))
            .unwrap();
        assert!(
            matches!(receive(), Event::Control { result: Err(e), connection_lost: false, .. }
            if e.status == Some(ControlStatus::Unsupported) && !e.result_unknown)
        );
        jobs.send(Job::Disconnect).unwrap();
        assert!(matches!(receive(), Event::Disconnected));
    }

    #[test]
    fn scan_cancel_flag_is_observed_without_a_queued_cancel_job() {
        let mut device = Device::offline();
        let cancel = Arc::new(AtomicBool::new(false));
        let request = ControlRequest::Scan {
            port: 0,
            cancel: cancel.clone(),
        };
        // The UI owns the same flag while the worker owns the request. It need
        // not enqueue another job behind the scan it wants to cancel.
        cancel.store(true, Ordering::Relaxed);
        let ControlReply::Scan(result) = run_control(&mut device, &request).unwrap() else {
            panic!("scan result")
        };
        assert!(result.cancelled && !result.complete && result.addresses.is_empty());
        assert!(result.error.is_none() && device.is_usable());
    }

    #[test]
    fn matched_write_error_keeps_unknown_outcome_warning_on_usable_session() {
        let mut bridge = Some(());
        let event = transfer_bridge(&mut bridge, write(), |_, _| {
            (
                Err(transfer_error_text(DeviceError {
                    message: "I2C 0x50: Nack (hpm_stat 2004)".into(),
                    session_invalidated: false,
                    result_unknown: true,
                    status: None,
                    hpm_stat: Some(2004),
                })),
                true,
            )
        });
        let Event::Transfer {
            result: Err(message),
            connection_lost: false,
            ..
        } = event
        else {
            panic!("matched write NACK must keep the session")
        };
        assert!(message.contains("写入结果未知"));
        assert!(message.contains("读回确认"));
        assert!(message.contains("未自动重试"));
        assert!(message.contains("Nack"));
        assert!(bridge.is_some());
    }
    #[test]
    fn flash_without_connection_is_rejected_without_a_model_or_files() {
        let (jobs, events) = spawn(egui::Context::default());
        jobs.send(Job::Flash {
            request: flash::Request {
                offset: 0,
                hz: 1_000_000,
                operation: flash::Operation::Read(16),
                output_dir: std::env::temp_dir().join("unused-flash-output"),
            },
            cancel: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
        let Event::FlashFinished {
            report,
            connection_lost,
        } = events.recv_timeout(Duration::from_secs(2)).unwrap()
        else {
            panic!("expected rejection");
        };
        assert!(
            connection_lost
                && !report.complete
                && report.directory.is_none()
                && report.data.is_empty()
        );
    }

    #[test]
    fn boot_worker_runs_offline_flash_and_rejects_tampered_image() {
        let (jobs, events) = spawn(egui::Context::default());
        let recv = || events.recv_timeout(Duration::from_secs(2)).unwrap();
        jobs.send(Job::ConnectOffline).unwrap();
        assert!(matches!(recv(), Event::Connected(Ok(_))));

        let mut payload = vec![0x44u8; 4500];
        payload[..4].copy_from_slice(&boot::UBT_HPM_DFU_SIG.to_le_bytes());
        let img = boot::pack_image(&payload, 0, 7, 2, 10, &boot::DEV_SIGN_SEED).unwrap();

        let mut tampered = img.clone();
        tampered[boot::UBT_FW_HDR_SIZE + 12] ^= 0xAA;
        jobs.send(Job::Boot(BootJob::Flash {
            image: tampered,
            confirm: true,
            no_reboot: false,
        }))
        .unwrap();
        match recv() {
            Event::BootFinished {
                result: Err(fail),
                connection_lost: false,
            } => {
                assert!(!fail.result_unknown);
                assert!(fail.message.contains("镜像校验失败"));
            }
            other => panic!("unexpected tampered result: {:?}", matches!(other, Event::BootProgress(_))),
        }

        jobs.send(Job::Boot(BootJob::Flash {
            image: img,
            confirm: true,
            no_reboot: false,
        }))
        .unwrap();
        let mut saw_progress = false;
        loop {
            match recv() {
                Event::BootProgress(p) => {
                    saw_progress = true;
                    assert!(p.total_bytes >= p.done_bytes);
                }
                Event::BootFinished {
                    result: Ok(out),
                    connection_lost: false,
                } => {
                    assert!(saw_progress);
                    assert!(out.offline);
                    assert_eq!(out.verified_version.as_deref(), Some("0.7.2"));
                    let info = out.info.unwrap();
                    assert_eq!(info.running_version, "0.7.2");
                    assert_eq!(info.state, boot::BootState::Confirmed);
                    break;
                }
                _ => panic!("unexpected event during offline boot flash"),
            }
        }
    }
}
