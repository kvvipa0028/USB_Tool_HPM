//! The window: top device bar, sidebar, page, and a status footer.
//! Device, I2C, ADS101x / ADS111x, EEPROM and multibus pages submit jobs to one USB owner.
//! Other bus demos keep their own state and never reach the worker.

use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui;

use crate::ads1x1x::{self, Ads1x1x};
use crate::boot::{self, Boot};
use crate::device::{self, Action, Conn, Devices, Link};
use crate::eeprom::{self, Eeprom};
use crate::gpio::{self, Gpio};
use crate::i2c::{self, I2c};
use crate::lin::{self, Lin};
use crate::local;
use crate::nav::{self, Page};
use crate::theme;
use crate::uart::{self, Uart};
use crate::widgets::{self, Footer, Tone};
use crate::worker::{self, Event, Job, Op};

pub const SIZE: [f32; 2] = [1200.0, 800.0];
pub const MIN_SIZE: [f32; 2] = [900.0, 600.0];

pub struct App {
    jobs: Sender<Job>,
    events: Receiver<Event>,
    dev: Devices,
    i2c: I2c,
    i2c_seq_inflight: bool,
    eeprom: Eeprom,
    ads1x1x: Ads1x1x,
    boot: Boot,
    multibus: crate::multibus::Live,
    io_gpio: Option<usb_i2c::io::GpioCaps>,
    io_uart: Option<usb_i2c::io::UartCaps>,
    local: Local,
    page: Page,
    busy: bool,
    /// Serial being connected to.
    connecting: Option<String>,
    connect_failed: bool,
    status: String,
    tone: Tone,
    opened: Instant,
    fitted: bool,
    close_after_eeprom: bool,
}

impl App {
    pub fn new(ctx: egui::Context) -> Self {
        theme::install(&ctx);
        crate::fonts::install(&ctx);
        let (jobs, events) = worker::spawn(ctx);
        let app = Self {
            jobs,
            events,
            dev: Devices::default(),
            i2c: I2c::default(),
            i2c_seq_inflight: false,
            eeprom: Eeprom::default(),
            ads1x1x: Ads1x1x::default(),
            boot: Boot::default(),
            multibus: crate::multibus::Live::default(),
            io_gpio: None,
            io_uart: None,
            local: Local::default(),
            page: Page::Device,
            busy: true,
            connecting: None,
            connect_failed: false,
            status: "正在查找设备…".into(),
            tone: Tone::Neutral,
            opened: Instant::now(),
            fitted: false,
            close_after_eeprom: false,
        };
        let _ = app.jobs.send(Job::Refresh);
        app
    }

    fn link(&self) -> Link {
        self.dev
            .link(self.connecting.is_some(), self.connect_failed)
    }

    fn fail(&mut self, msg: String) {
        self.i2c.master.stop_loop("操作失败，循环已停止");
        self.i2c.sequence.stop("操作失败，命令序列已停止");
        self.i2c_seq_inflight = false;
        self.multibus.spi.stop_loop();
        self.ads1x1x.stop_loop();
        self.tone = Tone::Red;
        self.status = msg;
    }

    fn start(&mut self, job: Job) {
        if self.busy {
            return;
        }
        if matches!(
            job,
            Job::Connect(_)
                | Job::ConnectOffline
                | Job::Disconnect
                | Job::Control(_)
                | Job::Eeprom { .. }
                | Job::Multibus(_)
                | Job::Flash { .. }
                | Job::Ads1x1x { .. }
                | Job::Boot(_)
        ) {
            self.i2c.master.stop_loop("控制操作，循环已停止");
            self.i2c.sequence.stop("控制操作，命令序列已停止");
            self.i2c_seq_inflight = false;
        }
        if !matches!(job, Job::Ads1x1x { .. }) {
            self.ads1x1x.stop_loop();
        }
        // Enforce the same single-session rule as the controls and worker.
        // A repeated Connect must not replace even the same physical bridge.
        if matches!(job, Job::Connect(_) | Job::ConnectOffline) && self.dev.conn.is_some() {
            self.fail(worker::DISCONNECT_FIRST.into());
            return;
        }
        self.busy = true;
        // a refresh while connected leaves the last result in the footer
        if !(matches!(job, Job::Refresh) && self.dev.can_send()) {
            self.tone = Tone::Neutral;
            self.status = match &job {
                Job::Refresh => "正在刷新设备列表…".into(),
                Job::Connect(serial) => format!("正在连接 {serial}…"),
                Job::ConnectOffline => "正在连接离线模型…".into(),
                Job::Disconnect => "正在断开…".into(),
                Job::Control(request) => format!("CH{} 正在{}…", request.port(), request.label()),
                Job::Transfer(t) => format!("CH{} 正在{} 0x{:02x}…", t.port, t.op.label(), t.addr),
                Job::Multibus(_) => "正在执行 PWM / 捕获 / SPI 命令…".into(),
                Job::Flash { .. } => "正在执行 Flash 作业…".into(),
                Job::Eeprom { .. } => "正在执行 EEPROM 设备作业…".into(),
                Job::Ads1x1x { request, .. } => format!("正在读取 {}…", request.model.name()),
                Job::Gpio(_) => "正在执行 GPIO 命令…".into(),
                Job::Uart(_) => "正在执行 UART 命令…".into(),
                Job::I2cInt(_) => "正在执行 I2C INT 命令…".into(),
                Job::Boot(b) => format!("{}…", b.label()),
            };
        }
        match &job {
            Job::Connect(serial) => {
                self.connect_failed = false;
                self.connecting = Some(serial.clone());
            }
            Job::ConnectOffline => {
                self.connect_failed = false;
                self.connecting = Some("OFFLINE-MODEL".into());
            }
            Job::Boot(b) => self.boot.start(b),
            _ => {}
        }
        self.multibus.submitted(&job);
        if self.jobs.send(job).is_err() {
            self.i2c_seq_inflight = false;
            self.i2c.sequence.stop("USB worker 已关闭，命令序列已停止");
            self.multibus.failed("USB worker 已关闭，任务未提交");
            self.busy = false;
            self.connecting = None;
            self.dev.conn = None;
            self.i2c.disconnected();
            self.connect_failed = true;
            self.fail("USB worker 已关闭，需重开窗口".into());
            self.eeprom.worker_failed(
                "USB worker 已关闭，任务未提交",
                self.opened.elapsed(),
                false,
            );
            self.ads1x1x.worker_failed("USB worker 已关闭，任务未提交");
            self.boot.worker_failed("USB worker 已关闭，任务未提交");
        }
    }

    fn act(&mut self, action: Action) {
        if self.busy {
            return;
        }
        match action {
            Action::Refresh => self.start(Job::Refresh),
            Action::Connect(serial) => self.start(Job::Connect(serial)),
            Action::ConnectOffline => self.start(Job::ConnectOffline),
            Action::Disconnect => self.start(Job::Disconnect),
        }
    }

    fn start_transfer(&mut self, op: Op) {
        if self.busy || !self.dev.can_send() {
            return;
        }
        self.i2c.sequence.stop("执行单步传输，命令序列已停止");
        self.i2c_seq_inflight = false;
        match self.i2c.master.transfer(op) {
            Ok(t) => self.start(Job::Transfer(t)),
            Err(e) => self.fail(e),
        }
    }

    fn start_eeprom(&mut self, request: usb_i2c::eeprom::Request) {
        if self.busy || !self.dev.can_send() {
            return;
        }
        let Some(conn) = &self.dev.conn else {
            return;
        };
        if conn.offline {
            self.fail("EEPROM 仅支持真实 USB 设备".into());
            return;
        }
        let job = self
            .eeprom
            .begin(request, conn.serial.clone(), self.opened.elapsed());
        self.start(job);
    }

    fn on_event(&mut self, ev: Event) {
        if let Event::Ads1x1x { id, .. } = &ev {
            if !self.ads1x1x.accepts(*id) {
                return;
            }
        }
        if let Event::FlashProgress(progress) = ev {
            self.multibus.flash.progress = Some(progress);
            return;
        }
        if let Event::Multibus {
            result,
            background: true,
            connection_lost,
        } = ev
        {
            self.multibus.response(result, true);
            if connection_lost {
                self.multibus.disconnected();
                self.connect_failed = true;
                self.i2c.master.stop_loop("设备断连，循环已停止");
                self.eeprom.connection_changed();
                self.ads1x1x.connection_changed();
                self.fail("USB 连接失效，请重新连接设备".into());
                self.dev.conn = None;
                self.i2c.disconnected();
            }
            return;
        }
        if let Event::EepromProgress { id, progress } = &ev {
            self.eeprom.update_progress(*id, *progress);
            return; // A progress event must not release ownership of the USB worker.
        }
        if let Event::BootProgress(progress) = ev {
            self.boot.on_progress(progress);
            return;
        }
        if let Event::EepromFinished { id, .. } = &ev {
            if !self.eeprom.accepts(*id) {
                return;
            }
        }
        let disconnect_error = if let Event::DisconnectFailed(e) = &ev {
            Some(e.clone())
        } else {
            None
        };
        if let Event::Gpio {
            job: worker::GpioJob::Poll,
            result,
            connection_lost,
        } = ev
        {
            self.finish_gpio(worker::GpioJob::Poll, result, connection_lost);
            return;
        }
        if let Event::Uart {
            job: worker::UartJob::Poll,
            result,
            connection_lost,
        } = ev
        {
            self.finish_uart(worker::UartJob::Poll, result, connection_lost);
            return;
        }
        if let Event::I2cInt {
            job: worker::I2cIntJob::Poll,
            result,
            connection_lost,
        } = ev
        {
            self.finish_i2c_int(worker::I2cIntJob::Poll, result, connection_lost);
            return;
        }
        self.busy = false;
        match ev {
            Event::Ads1x1x {
                id,
                result,
                connection_lost,
            } => {
                self.tone = if result.is_ok() {
                    Tone::Green
                } else {
                    Tone::Red
                };
                self.status = result
                    .as_ref()
                    .map(|r| format!("{} 设备请求完成", r.model.name()))
                    .unwrap_or_else(|e| format!("ADC：{e}；读取已停止"));
                self.ads1x1x.finished(id, result, self.opened.elapsed());
                if connection_lost {
                    self.dev.conn = None;
                    self.i2c.disconnected();
                    self.eeprom.connection_changed();
                    self.connect_failed = true;
                }
            }
            Event::Multibus {
                result,
                connection_lost,
                ..
            } => {
                self.tone = if result.is_ok() {
                    Tone::Green
                } else {
                    Tone::Red
                };
                self.status = result
                    .as_ref()
                    .map(|_| "设备命令完成".to_owned())
                    .unwrap_or_else(|e| e.clone());
                self.multibus.response(result, false);
                if connection_lost {
                    self.dev.conn = None;
                    self.i2c.disconnected();
                }
            }
            Event::FlashFinished {
                report,
                connection_lost,
            } => {
                self.tone = if report.complete {
                    Tone::Green
                } else {
                    Tone::Red
                };
                self.status = report
                    .error
                    .clone()
                    .unwrap_or_else(|| "Flash 作业完成".into());
                self.multibus.finish(report);
                if connection_lost {
                    self.dev.conn = None;
                    self.i2c.disconnected();
                }
            }
            Event::FlashProgress(_) => unreachable!(),
            Event::Devices(Ok(devs)) => {
                // `start` left the footer alone only if it was listed before
                let was_listed = self.dev.can_send();
                self.dev.set_list(devs);
                self.connect_failed = false;
                if self.dev.can_send() {
                    if !was_listed {
                        self.tone = Tone::Neutral;
                        self.status = "已连接".into();
                    }
                } else if self.dev.can_disconnect() {
                    self.eeprom.connection_changed();
                    self.ads1x1x.connection_changed();
                    self.i2c.master.stop_loop("设备已断开，循环已停止");
                    self.fail("设备不在列表，先点断开".into());
                } else {
                    self.tone = Tone::Neutral;
                    self.status = if self.dev.list.is_empty() {
                        "未找到设备".into()
                    } else {
                        "选择设备后点连接".into()
                    };
                }
            }
            Event::Devices(Err(e)) => self.fail(e),
            Event::Connected(result) => {
                self.i2c.master.stop_loop("连接操作，循环已停止");
                let Some(serial) = self.connecting.take() else {
                    return;
                };
                match result {
                    Ok(info) => {
                        self.multibus
                            .connected(&serial, info.multibus, info.multibus_state);
                        self.io_gpio = info.gpio.clone();
                        self.io_uart = info.uart.clone();
                        self.local.gpio.sync_connection(
                            true,
                            info.offline,
                            info.gpio,
                            info.gpio_state,
                        );
                        self.local.uart.sync_connection(true, info.offline, info.uart);
                        self.eeprom.connection_changed();
                        self.ads1x1x.connection_changed();
                        self.boot.on_connection_changed(info.offline);
                        self.i2c.set_connection(&info.capabilities, info.offline);
                        self.i2c.set_i2c_int_caps(info.i2c_int);
                        self.i2c
                            .set_controls(&info.control_capabilities, &info.port_states);
                        self.dev.conn = Some(Conn {
                            serial,
                            firmware: info.firmware,
                            capabilities: info.capabilities,
                            offline: info.offline,
                            control_capabilities: info.control_capabilities,
                        });
                        self.tone = Tone::Green;
                        self.status = "已连接".into();
                    }
                    Err(e) => {
                        self.connect_failed = self.dev.conn.is_none();
                        self.fail(e);
                    }
                }
            }
            Event::Disconnected | Event::DisconnectFailed(_) => {
                self.eeprom.connection_changed();
                self.boot.on_connection_changed(false);
                self.i2c.master.stop_loop("设备已断开，循环已停止");
                self.i2c.disconnected();
                self.dev.conn = None;
                self.connecting = None;
                self.connect_failed = false;
                self.tone = Tone::Neutral;
                self.status = disconnect_error.unwrap_or_else(|| "已断开".into());
            }
            Event::Control {
                request,
                result,
                connection_lost,
            } => {
                self.i2c.master.stop_loop("控制操作已返回，循环保持停止");
                (self.status, self.tone) = self.i2c.on_control(&request, &result);
                if connection_lost {
                    self.eeprom.connection_changed();
                    self.i2c.disconnected();
                    self.dev.conn = None;
                    self.connecting = None;
                    self.connect_failed = true;
                }
            }
            Event::Transfer {
                transfer,
                result,
                connection_lost,
            } => {
                if self.i2c_seq_inflight {
                    self.i2c_seq_inflight = false;
                    (self.status, self.tone) = self.i2c.sequence.on_transfer_done(
                        self.opened.elapsed(),
                        &transfer,
                        &result,
                        connection_lost,
                    );
                } else {
                    let rec = self
                        .i2c
                        .master
                        .record(self.opened.elapsed(), transfer, result);
                    self.tone = if rec.ok() { Tone::Green } else { Tone::Red };
                    self.status = rec.summary();
                }
                if connection_lost {
                    self.eeprom.connection_changed();
                    self.i2c.disconnected();
                    self.i2c.master.stop_loop("设备已断开，循环已停止");
                    self.dev.conn = None;
                    self.connecting = None;
                    self.connect_failed = true;
                }
            }
            Event::EepromFinished {
                id,
                report,
                connection_lost,
            } => {
                if let Some((status, tone)) = self.eeprom.finish(id, report, self.opened.elapsed())
                {
                    self.status = status;
                    self.tone = tone;
                }
                if connection_lost {
                    self.eeprom.connection_changed();
                    self.i2c.disconnected();
                    self.dev.conn = None;
                    self.connecting = None;
                    self.connect_failed = true;
                }
            }
            Event::EepromProgress { .. } | Event::BootProgress(_) => {
                unreachable!()
            }
            Event::BootFinished {
                result,
                connection_lost,
            } => {
                let ok = result.is_ok();
                let (status, tone) = self.boot.finish(result);
                self.status = status;
                self.tone = tone;
                if connection_lost {
                    self.eeprom.connection_changed();
                    self.i2c.master.stop_loop("设备重启或已断开，循环已停止");
                    self.i2c.disconnected();
                    self.dev.conn = None;
                    self.connecting = None;
                    if !ok {
                        self.connect_failed = true;
                    }
                }
            }
            Event::Gpio {
                job,
                result,
                connection_lost,
            } => self.finish_gpio(job, result, connection_lost),
            Event::Uart {
                job,
                result,
                connection_lost,
            } => self.finish_uart(job, result, connection_lost),
            Event::I2cInt {
                job,
                result,
                connection_lost,
            } => self.finish_i2c_int(job, result, connection_lost),
        }
        if self.dev.conn.is_none() {
            self.multibus.disconnected();
            self.ads1x1x.connection_changed();
            self.io_gpio = None;
            self.io_uart = None;
            self.local.gpio.sync_connection(false, false, None, None);
            self.local.uart.sync_connection(false, false, None);
        }
    }

    fn start_ads1x1x(&mut self, request: usb_i2c::ads1x1x::Request) {
        if self.busy || !self.dev.can_send() {
            return;
        }
        let Some(conn) = &self.dev.conn else {
            return;
        };
        if conn.offline {
            self.fail("ADS101x / ADS111x 需要真实 USB 设备".into());
            return;
        }
        if let Err(e) = request.validate() {
            self.fail(e);
            return;
        }
        let job = self.ads1x1x.begin(request, conn.serial.clone());
        self.start(job);
    }

    fn start_gpio(&mut self, cmd: gpio::GpioCmd) {
        if self.busy || !self.dev.can_send() {
            return;
        }
        if self.dev.conn.as_ref().is_some_and(|c| c.offline) {
            self.fail("GPIO 仅支持真实 USB 设备".into());
            return;
        }
        let job = match cmd {
            gpio::GpioCmd::Config(cfg) => Job::Gpio(worker::GpioJob::Config(cfg)),
            gpio::GpioCmd::Reset => Job::Gpio(worker::GpioJob::Reset),
        };
        self.start(job);
    }

    fn finish_gpio(
        &mut self,
        job: worker::GpioJob,
        result: Result<worker::GpioDone, usb_i2c::device::DeviceError>,
        connection_lost: bool,
    ) {
        let now = self.opened.elapsed();
        let from_poll = matches!(job, worker::GpioJob::Poll);
        self.local.gpio.end_poll();
        match result {
            Ok(worker::GpioDone::State(state)) => {
                self.local.gpio.apply_hw_state(&state, now, from_poll);
                if !from_poll {
                    self.tone = Tone::Green;
                    self.status = "GPIO 配置已应用".into();
                }
            }
            Err(error) => {
                self.local.gpio.note_error(error.message.clone());
                if !from_poll || connection_lost {
                    self.tone = Tone::Red;
                    self.status = error.message;
                }
            }
        }
        if connection_lost {
            self.io_gpio = None;
            self.io_uart = None;
            self.local.gpio.sync_connection(false, false, None, None);
            self.local.uart.sync_connection(false, false, None);
            self.eeprom.connection_changed();
            self.i2c.disconnected();
            self.i2c.master.stop_loop("设备已断开，循环已停止");
            self.dev.conn = None;
            self.connecting = None;
            self.connect_failed = true;
            self.ads1x1x.connection_changed();
            self.multibus.disconnected();
            self.fail("USB 连接失效，请重新连接设备".into());
        }
    }

    fn start_uart(&mut self, cmd: uart::UartCmd) {
        if self.busy || !self.dev.can_send() {
            return;
        }
        if self.dev.conn.as_ref().is_some_and(|c| c.offline) {
            self.fail("UART 仅支持真实 USB 设备".into());
            return;
        }
        let job = match cmd {
            uart::UartCmd::Open(req) => Job::Uart(worker::UartJob::Open(req)),
            uart::UartCmd::Close => Job::Uart(worker::UartJob::Close),
            uart::UartCmd::Write { data, baud } => Job::Uart(worker::UartJob::Write { data, baud }),
            uart::UartCmd::Clear => Job::Uart(worker::UartJob::Clear),
        };
        self.start(job);
    }

    fn finish_uart(
        &mut self,
        job: worker::UartJob,
        result: Result<worker::UartDone, usb_i2c::device::DeviceError>,
        connection_lost: bool,
    ) {
        let now = self.opened.elapsed();
        let from_poll = matches!(job, worker::UartJob::Poll);
        self.local.uart.end_poll();
        match result {
            Ok(done) => match done {
                worker::UartDone::Opened(opened) => {
                    self.local.uart.note_opened(opened, now);
                    self.tone = Tone::Green;
                    self.status = "串口已打开".into();
                }
                worker::UartDone::Closed => {
                    self.local.uart.note_closed();
                    self.tone = Tone::Neutral;
                    self.status = "串口已关闭".into();
                }
                worker::UartDone::Written(res) => {
                    if let worker::UartJob::Write { data, .. } = job {
                        self.local.uart.note_written(data, res, now);
                    }
                    self.tone = Tone::Green;
                    self.status = "串口发送完成".into();
                }
                worker::UartDone::Poll { status, read } => {
                    self.local.uart.note_poll(status, read, now);
                }
                worker::UartDone::Cleared => {
                    self.local.uart.note_cleared();
                    self.tone = Tone::Neutral;
                    self.status = "串口接收已清空".into();
                }
            },
            Err(error) => {
                let msg = if error.result_unknown {
                    format!("UART 操作结果未知，未自动重试；{}", error.message)
                } else {
                    error.message
                };
                self.local.uart.note_error(msg.clone());
                if !from_poll || connection_lost {
                    self.tone = Tone::Red;
                    self.status = msg;
                }
            }
        }
        if connection_lost {
            self.io_gpio = None;
            self.io_uart = None;
            self.local.gpio.sync_connection(false, false, None, None);
            self.local.uart.sync_connection(false, false, None);
            self.eeprom.connection_changed();
            self.i2c.disconnected();
            self.i2c.master.stop_loop("设备已断开，循环已停止");
            self.dev.conn = None;
            self.connecting = None;
            self.connect_failed = true;
            self.ads1x1x.connection_changed();
            self.multibus.disconnected();
            self.fail("USB 连接失效，请重新连接设备".into());
        }
    }

    fn start_i2c_int(&mut self, cmd: i2c::IntTouchCmd) {
        if self.busy || !self.dev.can_send() {
            return;
        }
        let job = match cmd {
            i2c::IntTouchCmd::Start(cfg) => Job::I2cInt(worker::I2cIntJob::Config(cfg)),
            i2c::IntTouchCmd::Stop => Job::I2cInt(worker::I2cIntJob::Config(
                usb_i2c::i2c_int::I2cIntConfig::disarm(),
            )),
            i2c::IntTouchCmd::Clear => Job::I2cInt(worker::I2cIntJob::Clear),
            i2c::IntTouchCmd::OpenTouchPanel => return,
        };
        self.start(job);
    }

    fn finish_i2c_int(
        &mut self,
        job: worker::I2cIntJob,
        result: Result<worker::I2cIntDone, usb_i2c::device::DeviceError>,
        connection_lost: bool,
    ) {
        let from_poll = matches!(job, worker::I2cIntJob::Poll);
        self.i2c.int_touch.end_poll();
        match result {
            Ok(done) => match done {
                worker::I2cIntDone::Configured(status) => {
                    let armed = status.armed;
                    self.i2c.int_touch.note_configured(status);
                    if armed {
                        self.tone = Tone::Green;
                        self.status = "I2C INT 检测已启用".into();
                    } else {
                        self.tone = Tone::Neutral;
                        self.status = "I2C INT 检测已停止".into();
                    }
                }
                worker::I2cIntDone::Poll { status, read } => {
                    self.i2c.int_touch.note_poll(status, read);
                }
                worker::I2cIntDone::Cleared => {
                    self.i2c.int_touch.note_cleared();
                    self.tone = Tone::Neutral;
                    self.status = "I2C INT 记录已清空".into();
                }
            },
            Err(error) => {
                let msg = error.message;
                self.i2c.int_touch.note_error(msg.clone());
                if !from_poll || connection_lost {
                    self.tone = Tone::Red;
                    self.status = msg;
                }
            }
        }
        if connection_lost {
            self.io_gpio = None;
            self.io_uart = None;
            self.local.gpio.sync_connection(false, false, None, None);
            self.local.uart.sync_connection(false, false, None);
            self.eeprom.connection_changed();
            self.i2c.disconnected();
            self.i2c.master.stop_loop("设备已断开，循环已停止");
            self.dev.conn = None;
            self.connecting = None;
            self.connect_failed = true;
            self.ads1x1x.connection_changed();
            self.multibus.disconnected();
            self.fail("USB 连接失效，请重新连接设备".into());
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, _ctx: &egui::Context, _frame: &mut eframe::Frame) {
        loop {
            match self.events.try_recv() {
                Ok(ev) => self.on_event(ev),
                Err(std::sync::mpsc::TryRecvError::Disconnected)
                    if self.busy || self.dev.conn.is_some() =>
                {
                    self.multibus
                        .failed("USB worker 异常退出；Flash 结果需读回确认");
                    self.eeprom.worker_failed(
                        "USB worker 异常退出；当前作业结果需重新读取确认",
                        self.opened.elapsed(),
                        true,
                    );
                    self.eeprom.connection_changed();
                    self.ads1x1x
                        .worker_failed("USB worker 已退出，请重新打开窗口");
                    self.busy = false;
                    self.dev.conn = None;
                    self.i2c.disconnected();
                    self.fail("USB worker 已退出，需重新打开窗口".into());
                    break;
                }
                Err(_) => break,
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if ui.ctx().input(|i| i.viewport().close_requested())
            && (self.eeprom.running() || self.multibus.running())
        {
            self.eeprom.cancel();
            self.multibus.cancel();
            self.close_after_eeprom = true;
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        if self.close_after_eeprom && !self.eeprom.running() && !self.multibus.running() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        fit_window(ui.ctx(), &mut self.fitted);
        let t = theme::of(ui);
        let link = self.link();
        let bar = |x: i8, y: i8| {
            egui::Frame::new()
                .fill(t.bg)
                .inner_margin(egui::Margin::symmetric(x, y))
        };

        let action = egui::Panel::top("device_bar")
            .exact_size(48.0)
            .resizable(false)
            .frame(bar(14, 0))
            .show(ui, |ui| device::top_bar(ui, &mut self.dev, self.busy, link))
            .inner;
        if let Some(a) = action {
            self.act(a);
        }

        let now = self.opened.elapsed();
        let is_offline = self.dev.conn.as_ref().is_some_and(|c| c.offline);
        if self.dev.conn.is_none() || is_offline {
            self.local.gpio.sync_connection(false, is_offline, None, None);
            self.local.uart.sync_connection(false, is_offline, None);
        }
        if let Some(cmd) = self
            .local
            .uart
            .loop_due(now, self.dev.can_send(), self.busy)
        {
            self.start_uart(cmd);
        }
        let ads_cx = ads1x1x::Ctx {
            connected: self.dev.can_send(),
            offline: self.dev.conn.as_ref().is_some_and(|c| c.offline),
            busy: self.busy,
            now,
        };
        if let Some(request) = self.ads1x1x.loop_due(ads_cx) {
            self.start_ads1x1x(request);
        }
        if let Some(op) = self
            .i2c
            .master
            .loop_due(now, self.dev.can_send(), self.busy)
        {
            self.start_transfer(op);
        }
        if let Some(transfer) = self
            .i2c
            .sequence
            .next_due(now, self.dev.can_send(), self.busy)
        {
            self.i2c_seq_inflight = true;
            self.start(Job::Transfer(transfer));
        }
        let mut live = self.local.tick(now);
        if self.i2c.sequence.running() || self.i2c.int_touch.armed() {
            live.push(Page::I2c);
        }
        if self.i2c.int_touch.armed() {
            live.push(Page::TouchPanel);
        }
        if self.ads1x1x.looping() || self.ads1x1x.active() {
            live.push(Page::Ads1x1x);
        }
        if self.eeprom.running() {
            live.push(Page::Eeprom);
        }
        if let Some(job) = self.multibus.loop_due(self.dev.can_send(), self.busy) {
            self.start(job);
        }
        if self.multibus.spi.looping() {
            live.push(Page::Spi);
        }
        if self.multibus.fresh()
            && self
                .multibus
                .state
                .as_ref()
                .is_some_and(|s| s.pwm_enabled || s.capture_enabled)
        {
            live.push(Page::Pwm);
        }
        if self.multibus.running() {
            live.push(Page::Flash);
        }
        if self.boot.running() {
            live.push(Page::Boot);
        }
        // EEPROM progress arrives from the worker; also repaint its elapsed time.
        let timed = live.iter().any(|p| {
            !matches!(
                p,
                Page::I2c
                    | Page::TouchPanel
                    | Page::Eeprom
                    | Page::Flash
                    | Page::Pwm
                    | Page::Boot
            )
        });
        if timed
            || self.multibus.spi.looping()
            || self.i2c.master.looping()
            || self.i2c.sequence.running()
            || self.i2c.int_touch.armed()
            || self.eeprom.running()
            || self.boot.running()
        {
            ui.ctx().request_repaint_after(local::TICK);
        }

        let link_text = match (&self.dev.conn, link) {
            (Some(c), Link::On | Link::Missing) => format!("{} {}", link.text(), c.serial),
            _ => link.text().to_owned(),
        };
        let mut right = footer_note(self.page).to_owned();
        if self.multibus.state.is_some() || self.multibus.running() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(250));
        }
        if self.page == Page::Uart {
            right = self.local.uart.footer_note().to_owned();
        }
        if self.page == Page::Gpio {
            right = self.local.gpio.footer_note().to_owned();
        }
        if self.page == Page::Boot && is_offline {
            right = "本机升级 · 离线模型 · 未发 USB".into();
        }
        if (self.page == Page::Gpio && self.dev.can_send() && self.io_gpio.is_some())
            || (self.page == Page::Uart && self.local.uart.is_open() && self.io_uart.is_some())
        {
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
        if matches!(
            self.page,
            Page::Device | Page::I2c | Page::Eeprom | Page::Ads1x1x
        ) {
            if let Some(c) = &self.dev.conn {
                right = if c.offline {
                    "离线模型 · 未发 USB · 时序未验证".into()
                } else {
                    format!("USB · {} 路 · 能力按设备报告", c.capabilities.port_count)
                };
            }
        }
        if self.page == Page::TouchPanel {
            if let Some(c) = &self.dev.conn {
                right = if c.offline {
                    "离线模型 · 未发 USB · 仅工具内显示，非 USB HID".into()
                } else {
                    format!(
                        "USB · {} 路 · 仅工具内显示，非 USB HID",
                        c.capabilities.port_count
                    )
                };
            }
        }
        if !live.is_empty() {
            let names: Vec<&str> = live
                .iter()
                .filter(|p| {
                    let hw_uart = **p == Page::Uart
                        && self.dev.can_send()
                        && !is_offline
                        && self.io_uart.is_some();
                    !hw_uart
                        && !matches!(
                            p,
                            Page::I2c
                                | Page::TouchPanel
                                | Page::Eeprom
                                | Page::Spi
                                | Page::Pwm
                                | Page::Flash
                                | Page::Ads1x1x
                                | Page::Boot
                        )
                })
                .map(|p| p.label())
                .collect();
            if !names.is_empty() {
                right = format!("{right} · 演示运行中：{}", names.join("、"));
            }
            if self.i2c.sequence.running() {
                right.push_str(" · I2C 命令序列运行中");
            }
            if self.eeprom.running() {
                right.push_str(" · EEPROM 设备作业中");
            }
            if self.boot.running() {
                right.push_str(" · 本机固件升级中");
            }
        }
        egui::Panel::bottom("status_bar")
            .exact_size(28.0)
            .resizable(false)
            .frame(bar(16, 0))
            .show(ui, |ui| {
                widgets::footer(
                    ui,
                    &Footer {
                        link: link.tone(),
                        link_text: &link_text,
                        busy: self.busy,
                        result: Some((&self.status, self.tone)),
                        right: &right,
                    },
                )
            });

        egui::Panel::left("functions")
            .exact_size(nav::WIDTH)
            .resizable(false)
            .frame(bar(10, 14))
            .show(ui, |ui| {
                nav::sidebar(ui, &mut self.page, link.tone().dot(&t), &live)
            });

        let cx = i2c::Ctx {
            connected: self.dev.can_send(),
            busy: self.busy,
            now,
        };
        let eeprom_cx = eeprom::Ctx {
            connected: self.dev.can_send(),
            offline: self.dev.conn.as_ref().is_some_and(|c| c.offline),
            busy: self.busy,
            max_transfer: self
                .dev
                .conn
                .as_ref()
                .map_or(256, |c| c.capabilities.max_transfer),
            now,
        };
        let l = &mut self.local;
        let request = egui::CentralPanel::default()
            .frame(bar(20, 16))
            .show(ui, |ui| {
                widgets::page_width(ui, |ui| match self.page {
                    Page::Device => device::page(
                        ui,
                        &mut self.dev,
                        self.busy,
                        link,
                        (&self.status, self.tone),
                    )
                    .map(Request::Device),
                    Page::I2c => i2c::page(ui, &mut self.i2c, cx).map(Request::I2c),
                    Page::Spi | Page::Pwm | Page::Flash => crate::multibus::page(
                        ui,
                        &mut self.multibus,
                        self.page,
                        self.dev.can_send(),
                        self.busy,
                        self.dev.conn.as_ref().is_some_and(|c| c.offline),
                    )
                    .map(Request::Multibus),
                    Page::Lin => {
                        lin::page(ui, &mut l.lin, now);
                        None
                    }
                    Page::Uart => uart::page(
                        ui,
                        &mut l.uart,
                        uart::Ctx {
                            busy: self.busy,
                            now,
                        },
                    )
                    .map(Request::Uart),
                    Page::Gpio => gpio::page(
                        ui,
                        &mut l.gpio,
                        gpio::Ctx {
                            busy: self.busy,
                            now,
                        },
                    )
                    .map(Request::Gpio),
                    Page::Ads1x1x => ads1x1x::page(
                        ui,
                        &mut self.ads1x1x,
                        ads1x1x::Ctx {
                            busy: self.busy,
                            ..ads_cx
                        },
                    )
                    .map(Request::Ads1x1x),
                    Page::TouchPanel => i2c::touch_panel_page(ui, &mut self.i2c.int_touch, cx)
                        .map(Request::TouchPanel),
                    Page::Eeprom => {
                        eeprom::page(ui, &mut self.eeprom, eeprom_cx).map(Request::Eeprom)
                    }
                    Page::Boot => boot::page(
                        ui,
                        &mut self.boot,
                        boot::Ctx {
                            connected: self.dev.can_send(),
                            offline: self.dev.conn.as_ref().is_some_and(|c| c.offline),
                            busy: self.busy,
                        },
                    )
                    .map(Request::Boot),
                })
            })
            .inner;
        match request {
            Some(Request::Ads1x1x(request)) => self.start_ads1x1x(request),
            Some(Request::Multibus(job)) => self.start(job),
            Some(Request::Device(a)) => self.act(a),
            Some(Request::Eeprom(request)) => self.start_eeprom(request),
            Some(Request::I2c(i2c::Action::Transfer(op))) => self.start_transfer(op),
            Some(Request::I2c(i2c::Action::Control(request)))
                if !self.busy && self.dev.can_send() =>
            {
                self.start(Job::Control(request));
            }
            Some(Request::I2c(i2c::Action::IntTouch(cmd))) => self.start_i2c_int(cmd),
            Some(Request::I2c(i2c::Action::OpenTouchPanel)) => self.page = Page::TouchPanel,
            Some(Request::TouchPanel(i2c::TouchPageAction::Cmd(cmd))) => {
                if matches!(cmd, i2c::IntTouchCmd::Start(_)) {
                    self.i2c.master.stop_loop("已启动 INT 触发，循环已停止");
                    self.i2c.sequence.stop("已启动 INT 触发，命令序列已停止");
                }
                self.start_i2c_int(cmd);
            }
            Some(Request::TouchPanel(i2c::TouchPageAction::OpenI2cDetail)) => {
                self.page = Page::I2c;
                self.i2c.select_tab(i2c::Tab::IntTouch);
            }
            Some(Request::Gpio(cmd)) => self.start_gpio(cmd),
            Some(Request::Uart(cmd)) => self.start_uart(cmd),
            Some(Request::Boot(job)) => self.start(Job::Boot(job)),
            None | Some(Request::I2c(i2c::Action::Control(_))) => {}
        }
        if self.page == Page::Gpio
            && !self.busy
            && self.dev.can_send()
            && !is_offline
            && self.local.gpio.begin_poll(now)
            && self.jobs.send(Job::Gpio(worker::GpioJob::Poll)).is_err()
        {
            self.local.gpio.end_poll();
        }
        if self.page == Page::Uart
            && !self.busy
            && self.dev.can_send()
            && !is_offline
            && self.local.uart.begin_poll(now)
            && self.jobs.send(Job::Uart(worker::UartJob::Poll)).is_err()
        {
            self.local.uart.end_poll();
        }
        if !self.busy
            && self.dev.can_send()
            && self.i2c.int_touch.begin_poll(now)
            && self
                .jobs
                .send(Job::I2cInt(worker::I2cIntJob::Poll))
                .is_err()
        {
            self.i2c.int_touch.end_poll();
        }
    }
}

enum Request {
    Ads1x1x(usb_i2c::ads1x1x::Request),
    Multibus(Job),
    Device(Action),
    I2c(i2c::Action),
    TouchPanel(i2c::TouchPageAction),
    Eeprom(usb_i2c::eeprom::Request),
    Gpio(gpio::GpioCmd),
    Uart(uart::UartCmd),
    Boot(worker::BootJob),
}

/// The pages that run in the window only and never reach the worker.
#[derive(Default)]
struct Local {
    lin: Lin,
    uart: Uart,
    gpio: Gpio,
}

impl Local {
    /// Advance every demo generator to `now`; returns the pages still running.
    fn tick(&mut self, now: std::time::Duration) -> Vec<Page> {
        let mut live = Vec::new();
        for (running, page) in [
            (self.lin.tick(now), Page::Lin),
            (self.uart.tick(now), Page::Uart),
        ] {
            if running {
                live.push(page);
            }
        }
        live
    }
}

/// Right end of the footer: what the open page is wired to.
fn footer_note(page: Page) -> &'static str {
    match page {
        Page::Device | Page::I2c => "连接后按设备能力开放控制",
        Page::Spi => "SPI · 真实 USB 收发",
        Page::Pwm => "PWM / 捕获 · 真实设备",
        Page::Lin => "LIN · 本地演示，未接线",
        Page::Uart => "UART · 本地回显，未接线",
        Page::Gpio => "GPIO · 模拟电平",
        Page::Ads1x1x => "ADS101x / ADS111x · 真实 USB 寄存器与转换读取",
        Page::TouchPanel => "触控面板 · I2C 实时点位显示（仅工具内，非 HID）",
        Page::Eeprom => "EEPROM · 真实 USB 读写与校验",
        Page::Flash => "Flash · 真实读写与校验",
        Page::Boot => "本机升级 · USB Bootloader 真实升级 / 离线模型",
    }
}

/// Some window managers ignore the initial size; widen the first frame if so.
fn fit_window(ctx: &egui::Context, fitted: &mut bool) {
    if *fitted {
        return;
    }
    let Some(rect) = ctx.input(|i| i.viewport().inner_rect) else {
        return;
    };
    if rect.width() <= 0.0 {
        return;
    }
    *fitted = true;
    if rect.width() < SIZE[0] - 100.0 {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
            SIZE[0],
            rect.height().max(MIN_SIZE[1] + 120.0),
        )));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use usb_i2c::bridge::DeviceInfo;

    use super::*;

    fn connection(firmware: &str) -> worker::Connection {
        worker::Connection {
            firmware: firmware.into(),
            capabilities: usb_i2c::proto::Capabilities::legacy(),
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

    fn device(serial: &str) -> DeviceInfo {
        DeviceInfo {
            serial: serial.into(),
            speed: "High".into(),
        }
    }

    /// No worker thread or USB access: inspect exactly what the App queues.
    fn connected_app() -> (App, Receiver<Job>) {
        let (jobs, requests) = mpsc::channel();
        let (_, events) = mpsc::channel();
        let mut dev = Devices::default();
        dev.set_list(vec![device("A"), device("B")]);
        dev.conn = Some(Conn {
            serial: "A".into(),
            firmware: "firmware A".into(),
            capabilities: usb_i2c::proto::Capabilities::legacy(),
            offline: false,
            control_capabilities: Vec::new(),
        });
        let mut app = App {
            jobs,
            events,
            dev,
            i2c: I2c::default(),
            i2c_seq_inflight: false,
            eeprom: Eeprom::default(),
            ads1x1x: Ads1x1x::default(),
            boot: Boot::default(),
            multibus: crate::multibus::Live::default(),
            io_gpio: None,
            io_uart: None,
            local: Local::default(),
            page: Page::Device,
            busy: false,
            connecting: None,
            connect_failed: false,
            status: String::new(),
            tone: Tone::Neutral,
            opened: Instant::now(),
            fitted: true,
            close_after_eeprom: false,
        };
        app.i2c.master.arm_test_write_loop();
        (app, requests)
    }

    fn poll_loop(app: &mut App) {
        if let Some(op) =
            app.i2c
                .master
                .loop_due(Duration::from_secs(60), app.dev.can_send(), app.busy)
        {
            app.start_transfer(op);
        }
    }

    fn reconnect_a(app: &mut App, requests: &Receiver<Job>) {
        app.act(Action::Connect("A".into()));
        assert!(matches!(requests.try_recv(), Ok(Job::Connect(s)) if s == "A"));
        app.on_event(Event::Connected(Ok(connection("firmware A again"))));
        assert!(app.dev.can_send());
        assert_eq!(app.dev.conn.as_ref().unwrap().serial, "A");
        assert!(!app.i2c.master.looping());
        poll_loop(app);
        assert!(
            requests.try_recv().is_err(),
            "reconnect must not replay old writes"
        );
    }

    fn eeprom_request() -> usb_i2c::eeprom::Request {
        use usb_i2c::eeprom::*;
        Request {
            chip: Chip::C16,
            base_address: 0x50,
            page_size: 16,
            speed_hz: 100000,
            offset: 0,
            operation: Operation::Write(vec![0xA5; 32]),
            wait: WriteWait::Fixed(10),
        }
    }

    #[test]
    fn ads1x1x_owns_worker_and_ignores_stale_completion_before_handling_disconnect() {
        let (mut app, requests) = connected_app();
        app.start_ads1x1x(usb_i2c::ads1x1x::Request {
            model: usb_i2c::ads1x1x::Model::Ads1115,
            target: usb_i2c::ads1x1x::Target::default(),
            operation: usb_i2c::ads1x1x::Operation::ReadRegisters,
        });
        let id = match requests.try_recv().unwrap() {
            Job::Ads1x1x { id, .. } => id,
            _ => panic!("ADC request expected"),
        };
        assert!(app.busy && !app.i2c.master.looping());
        let failure = || usb_i2c::device::DeviceError {
            message: "USB disconnected".into(),
            session_invalidated: true,
            result_unknown: true,
            status: None,
            hpm_stat: None,
        };
        app.on_event(Event::Ads1x1x {
            id: id + 1,
            result: Err(failure()),
            connection_lost: true,
        });
        assert!(app.busy && app.dev.conn.is_some());
        app.act(Action::Disconnect);
        assert!(requests.try_recv().is_err());
        app.on_event(Event::Ads1x1x {
            id,
            result: Err(failure()),
            connection_lost: true,
        });
        assert!(!app.busy && app.dev.conn.is_none() && !app.ads1x1x.looping());
        reconnect_a(&mut app, &requests);
        assert!(!app.ads1x1x.looping());
    }

    #[test]
    fn ads1x1x_offline_request_does_not_reach_worker() {
        let (mut app, requests) = connected_app();
        app.dev.conn.as_mut().unwrap().offline = true;
        app.start_ads1x1x(usb_i2c::ads1x1x::Request {
            model: usb_i2c::ads1x1x::Model::Ads1115,
            target: usb_i2c::ads1x1x::Target::default(),
            operation: usb_i2c::ads1x1x::Operation::ReadRegisters,
        });
        assert!(requests.try_recv().is_err());
        assert!(!app.busy && app.status.contains("真实 USB"));
    }

    #[test]
    fn eeprom_progress_keeps_usb_exclusive_and_stale_finish_is_ignored() {
        use usb_i2c::eeprom::{Progress, Report, Stage};
        let (mut app, requests) = connected_app();
        app.start_eeprom(eeprom_request());
        let id = match requests.try_recv().unwrap() {
            Job::Eeprom { id, .. } => id,
            _ => panic!("EEPROM job expected"),
        };
        assert!(app.busy);
        assert!(!app.i2c.master.looping());
        app.on_event(Event::EepromProgress {
            id,
            progress: Progress {
                stage: Stage::Waiting,
                completed: 0,
                total: 32,
            },
        });
        app.act(Action::Refresh);
        app.act(Action::Disconnect);
        app.start_transfer(Op::Write);
        app.start(Job::Control(worker::ControlRequest::State(0)));
        poll_loop(&mut app);
        assert!(requests.try_recv().is_err());
        assert!(app.busy);
        app.on_event(Event::EepromFinished {
            id: id + 1,
            report: Report::rejected(eeprom_request(), "stale"),
            connection_lost: true,
        });
        assert!(app.busy);
        assert!(app.dev.conn.is_some());
        assert!(app.eeprom.running());
        app.eeprom.cancel();
        app.on_event(Event::EepromFinished {
            id,
            report: Report::rejected(eeprom_request(), "USB lost"),
            connection_lost: true,
        });
        assert!(!app.busy);
        assert!(!app.eeprom.running());
        assert!(app.dev.conn.is_none());
        reconnect_a(&mut app, &requests);
    }

    #[test]
    fn eeprom_rejects_offline_or_disconnected_without_queuing() {
        let (mut app, requests) = connected_app();
        app.dev.conn.as_mut().unwrap().offline = true;
        app.start_eeprom(eeprom_request());
        assert!(requests.try_recv().is_err());
        assert!(!app.eeprom.running());
        app.dev.conn = None;
        app.start_eeprom(eeprom_request());
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn eeprom_queue_failure_releases_busy_without_replaying() {
        let (mut app, requests) = connected_app();
        drop(requests);
        app.start_eeprom(eeprom_request());
        assert!(!app.busy);
        assert!(!app.eeprom.running());
        assert!(app.dev.conn.is_none());
        assert!(app.status.contains("USB worker"));
    }

    #[test]
    fn connect_action_refuses_replacement_and_same_serial_reopen() {
        for serial in ["B", "A"] {
            let (mut app, requests) = connected_app();
            app.act(Action::Connect(serial.into()));
            assert!(requests.try_recv().is_err());
            let conn = app.dev.conn.as_ref().unwrap();
            assert_eq!(conn.serial, "A");
            assert_eq!(conn.firmware, "firmware A");
            assert!(!app.busy);
            assert!(app.connecting.is_none());
            assert_eq!(app.status, worker::DISCONNECT_FIRST);
            assert!(!app.i2c.master.looping());
            poll_loop(&mut app);
            assert!(requests.try_recv().is_err());
        }
    }

    #[test]
    fn disconnect_action_stops_loop_immediately_and_reconnect_stays_disarmed() {
        let (mut app, requests) = connected_app();
        app.act(Action::Disconnect);
        assert!(matches!(requests.try_recv(), Ok(Job::Disconnect)));
        assert!(
            !app.i2c.master.looping(),
            "do not wait for an event or UI frame"
        );
        app.on_event(Event::Disconnected);
        assert!(!app.dev.can_send());
        // Reconnect immediately, with no disconnected UI frame in between.
        reconnect_a(&mut app, &requests);
    }

    #[test]
    fn disconnect_event_stops_loop_without_waiting_for_a_frame() {
        let (mut app, requests) = connected_app();
        app.on_event(Event::Disconnected);
        assert!(!app.i2c.master.looping());
        assert!(app.dev.conn.is_none());
        reconnect_a(&mut app, &requests);
    }

    #[test]
    fn connected_event_disarms_any_loop_enabled_during_connection() {
        let (mut app, requests) = connected_app();
        app.dev.conn = None;
        app.act(Action::Connect("A".into()));
        assert!(matches!(requests.try_recv(), Ok(Job::Connect(_))));
        app.i2c.master.arm_test_write_loop();
        app.on_event(Event::Connected(Ok(connection("firmware A"))));
        assert!(!app.i2c.master.looping());
        poll_loop(&mut app);
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn unsolicited_connected_event_does_not_replace_active_bridge() {
        let (mut app, _) = connected_app();
        app.on_event(Event::Connected(Ok(connection("other firmware"))));
        let conn = app.dev.conn.as_ref().unwrap();
        assert_eq!(conn.serial, "A");
        assert_eq!(conn.firmware, "firmware A");
        assert!(!app.i2c.master.looping());
    }

    #[test]
    fn transport_failure_clears_connection_blocks_requests_and_never_retries() {
        let (mut app, requests) = connected_app();
        let transfer = app.i2c.master.transfer(Op::Write).unwrap();
        app.on_event(Event::Transfer {
            transfer,
            result: Err("USB reply timeout; reconnect required; write outcome unknown".into()),
            connection_lost: true,
        });
        assert!(app.dev.conn.is_none());
        assert!(!app.dev.can_send());
        assert!(!app.i2c.master.looping());
        assert_eq!(app.link(), Link::Failed);
        assert!(app.status.contains("write outcome unknown"));
        app.start_transfer(Op::Write);
        poll_loop(&mut app);
        assert!(requests.try_recv().is_err());
        reconnect_a(&mut app, &requests);
    }

    #[test]
    fn firmware_i2c_errors_stop_loop_but_allow_explicit_next_transfer() {
        for reason in ["I2C 0x50: Nack", "I2C 0x50: Timeout"] {
            let (mut app, requests) = connected_app();
            let transfer = app.i2c.master.transfer(Op::Write).unwrap();
            app.on_event(Event::Transfer {
                transfer,
                result: Err(reason.into()),
                connection_lost: false,
            });
            assert!(app.dev.can_send());
            assert_eq!(app.dev.conn.as_ref().unwrap().serial, "A");
            assert!(!app.i2c.master.looping());
            assert_eq!(app.link(), Link::On);
            poll_loop(&mut app);
            assert!(
                requests.try_recv().is_err(),
                "do not automatically retry an I2C error"
            );
            app.start_transfer(Op::Write);
            assert!(matches!(requests.try_recv(), Ok(Job::Transfer(_))));
            assert!(requests.try_recv().is_err());
        }
    }

    #[test]
    fn successful_transfer_preserves_the_requested_loop() {
        let (mut app, requests) = connected_app();
        let transfer = app.i2c.master.transfer(Op::Write).unwrap();
        app.on_event(Event::Transfer {
            transfer,
            result: Ok(Vec::new()),
            connection_lost: false,
        });
        assert!(app.dev.can_send());
        assert!(app.i2c.master.looping());
        poll_loop(&mut app);
        let Ok(Job::Transfer(transfer)) = requests.try_recv() else {
            panic!("the next requested loop transfer should be queued");
        };
        assert_eq!(transfer.op, Op::Write);
        assert_eq!(transfer.wdata, [0, 0xaa]);
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn missing_then_returning_device_does_not_resume_loop_between_frames() {
        let (mut app, requests) = connected_app();
        app.on_event(Event::Devices(Ok(vec![device("B")])));
        assert!(!app.i2c.master.looping());
        assert!(!app.dev.can_send());
        assert_eq!(app.dev.connect_target(), None);
        app.on_event(Event::Devices(Ok(vec![device("A"), device("B")])));
        assert!(app.dev.can_send());
        poll_loop(&mut app);
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn failed_connect_or_refresh_disarms_loop_without_retry() {
        let (mut app, requests) = connected_app();
        app.dev.conn = None;
        app.act(Action::Connect("A".into()));
        assert!(matches!(requests.try_recv(), Ok(Job::Connect(_))));
        app.i2c.master.arm_test_write_loop();
        app.on_event(Event::Connected(Err("PING failed".into())));
        assert!(!app.i2c.master.looping());
        assert!(app.dev.conn.is_none());
        assert_eq!(app.link(), Link::Failed);
        assert!(requests.try_recv().is_err());

        let (mut app, requests) = connected_app();
        app.on_event(Event::Devices(Err("USB enumeration failed".into())));
        assert!(!app.i2c.master.looping());
        assert!(
            app.dev.can_send(),
            "enumeration failure alone does not poison USB"
        );
        poll_loop(&mut app);
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn closed_worker_clears_connection_and_loop() {
        let (mut app, requests) = connected_app();
        drop(requests);
        app.start_transfer(Op::Write);
        assert!(!app.busy);
        assert!(app.dev.conn.is_none());
        assert!(!app.i2c.master.looping());
        assert_eq!(app.link(), Link::Failed);
    }
    #[test]
    fn offline_connect_requires_release_and_receives_capabilities_without_enumeration() {
        let (mut app, requests) = connected_app();
        app.act(Action::ConnectOffline);
        assert!(requests.try_recv().is_err());
        assert_eq!(app.dev.conn.as_ref().unwrap().serial, "A");
        app.on_event(Event::Disconnected);
        app.dev.set_list(Vec::new());
        app.act(Action::ConnectOffline);
        assert!(matches!(requests.try_recv(), Ok(Job::ConnectOffline)));
        let mut device = usb_i2c::device::Device::offline();
        app.on_event(Event::Connected(Ok(worker::Connection {
            firmware: "offline model".into(),
            capabilities: device.capabilities().clone(),
            offline: true,
            control_capabilities: device.control_capabilities().to_vec(),
            port_states: (0..1).map(|p| device.port_state(p).unwrap()).collect(),
            multibus: None,
            multibus_state: None,
            gpio: None,
            gpio_state: None,
            uart: None,
            i2c_int: None,
        })));
        assert!(app.dev.can_send());
        app.start_transfer(Op::Read);
        assert!(matches!(requests.try_recv(), Ok(Job::Transfer(t)) if t.offline));
    }

    #[test]
    fn control_action_stops_loop_and_connection_loss_never_replays_mutation() {
        use usb_i2c::device::DeviceError;
        let (mut app, requests) = connected_app();
        let request = worker::ControlRequest::TableWrite {
            port: 0,
            offset: 10,
            data: vec![0xa5],
            expected: Some(7),
        };
        app.start(Job::Control(request.clone()));
        assert!(!app.i2c.master.looping());
        assert!(matches!(requests.try_recv(), Ok(Job::Control(_))));
        app.on_event(Event::Control {
            request,
            result: Err(DeviceError {
                message: "USB timeout; write outcome unknown".into(),
                session_invalidated: true,
                result_unknown: true,
                status: None,
                hpm_stat: None,
            }),
            connection_lost: true,
        });
        assert!(app.dev.conn.is_none());
        assert_eq!(app.link(), Link::Failed);
        assert!(app.tone == Tone::Red);
        assert!(app.status.contains("unknown"));
        poll_loop(&mut app);
        assert!(requests.try_recv().is_err());
        reconnect_a(&mut app, &requests);
    }

    #[test]
    fn rejected_control_retains_session_but_does_not_resume_loop() {
        use usb_i2c::{control::ControlStatus, device::DeviceError};
        let (mut app, requests) = connected_app();
        app.on_event(Event::Control {
            request: worker::ControlRequest::FrontendGet(0),
            result: Err(DeviceError {
                message: "frontend Unsupported".into(),
                session_invalidated: false,
                result_unknown: false,
                status: Some(ControlStatus::Unsupported),
                hpm_stat: Some(0),
            }),
            connection_lost: false,
        });
        assert!(app.dev.can_send());
        assert!(!app.i2c.master.looping());
        assert!(app.tone == Tone::Red);
        assert!(app.status.contains("Unsupported"));
        poll_loop(&mut app);
        assert!(requests.try_recv().is_err());
    }
    #[test]
    fn background_multibus_and_flash_progress_keep_worker_ownership() {
        let (mut app, requests) = connected_app();
        app.busy = true;
        app.on_event(Event::Multibus {
            result: Ok(usb_i2c::multibus::Response::Alive),
            background: true,
            connection_lost: false,
        });
        assert!(app.busy);
        app.on_event(Event::FlashProgress(usb_i2c::flash::Progress {
            done: 4096,
            total: 8192,
            phase: "backup",
        }));
        assert!(app.busy);
        assert!(requests.try_recv().is_err());
    }
    #[test]
    fn multibus_transport_loss_clears_capabilities_without_replay() {
        let (mut app, requests) = connected_app();
        app.start(Job::Multibus(usb_i2c::multibus::Request::Stop));
        assert!(matches!(requests.try_recv(), Ok(Job::Multibus(_))));
        app.on_event(Event::Multibus {
            result: Err("result unknown".into()),
            background: false,
            connection_lost: true,
        });
        assert!(!app.busy && app.dev.conn.is_none() && app.multibus.caps.is_none());
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn boot_finished_connection_lost_clears_session_and_keeps_boot_info() {
        let (mut app, requests) = connected_app();
        app.start(Job::Boot(worker::BootJob::Reboot {
            to_bootloader: true,
        }));
        assert!(matches!(requests.try_recv(), Ok(Job::Boot(_))));
        assert!(app.busy && app.boot.running());
        app.on_event(Event::BootProgress(worker::BootProgress {
            stage: "等待设备重新连接".into(),
            done_bytes: 1,
            total_bytes: 2,
        }));
        assert!(app.busy && app.boot.running());
        let info = usb_i2c::boot::OfflineBootModel::new().info();
        app.on_event(Event::BootFinished {
            result: Ok(worker::BootOutcome {
                op: worker::BootOp::RebootToBootloader,
                info: Some(info.clone()),
                verified_version: None,
                device_sha256_hex: None,
                log: vec!["ok".into()],
                offline: false,
            }),
            connection_lost: true,
        });
        assert!(!app.busy && !app.boot.running());
        assert!(app.dev.conn.is_none() && !app.connect_failed);
        assert_eq!(app.boot.info, Some(info));
        assert!(app.tone == Tone::Green);
    }

    #[test]
    fn i2c_sequence_transfer_stops_on_connection_loss_without_replay() {
        let (mut app, requests) = connected_app();
        app.i2c.master.stop_loop("clear fixture loop");
        app.i2c
            .sequence
            .set_connection(usb_i2c::device::Device::offline().capabilities(), true);
        app.i2c.sequence.start_run(Duration::ZERO).unwrap();

        let transfer = app
            .i2c
            .sequence
            .next_due(Duration::from_millis(1), true, false)
            .unwrap();
        app.i2c_seq_inflight = true;
        app.start(Job::Transfer(transfer.clone()));
        assert!(matches!(requests.try_recv(), Ok(Job::Transfer(_))));
        assert!(app.busy);

        app.on_event(Event::Transfer {
            transfer,
            result: Err("写入结果未知，请读回确认后再操作；未自动重试。USB lost".into()),
            connection_lost: true,
        });
        assert!(!app.busy);
        assert!(!app.i2c_seq_inflight);
        assert!(!app.i2c.sequence.running());
        assert!(app.dev.conn.is_none());
        assert!(app.tone == Tone::Red);
        assert!(requests.try_recv().is_err());
    }
}
