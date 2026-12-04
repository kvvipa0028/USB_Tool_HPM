//! AD recording with the ADS101x / ADS111x. Results come only from USB.

use std::collections::VecDeque;
use std::time::Duration;

use eframe::egui;
use usb_i2c::ads1x1x::{Comparator, Config, Model, Operation, Registers, Request, Target};
use usb_i2c::device::DeviceError;

use crate::chart::{self, Chart};
use crate::local::{label, parse_num, Saved, LOG_MAX};
use crate::theme;
use crate::widgets::{self, Table, Tone};
use crate::worker::Job;

const ADDRS: [(u8, &str); 4] = [
    (0x48, "0x48 · ADDR=GND"),
    (0x49, "0x49 · ADDR=VDD"),
    (0x4a, "0x4A · ADDR=SDA"),
    (0x4b, "0x4B · ADDR=SCL"),
];
const MUXES: [(u8, &str); 8] = [
    (4, "AIN0 − GND"),
    (5, "AIN1 − GND"),
    (6, "AIN2 − GND"),
    (7, "AIN3 − GND"),
    (0, "AIN0 − AIN1"),
    (1, "AIN0 − AIN3"),
    (2, "AIN1 − AIN3"),
    (3, "AIN2 − AIN3"),
];
const PGAS: [(u8, &str); 6] = [
    (0, "±6.144 V"),
    (1, "±4.096 V"),
    (2, "±2.048 V"),
    (3, "±1.024 V"),
    (4, "±0.512 V"),
    (5, "±0.256 V"),
];
const RATES: [(u8, &str); 8] = [
    (0, "8 SPS"),
    (1, "16 SPS"),
    (2, "32 SPS"),
    (3, "64 SPS"),
    (4, "128 SPS"),
    (5, "250 SPS"),
    (6, "475 SPS"),
    (7, "860 SPS"),
];
const RATES_12: [(u8, &str); 7] = [
    (0, "128 SPS"),
    (1, "250 SPS"),
    (2, "490 SPS"),
    (3, "920 SPS"),
    (4, "1600 SPS"),
    (5, "2400 SPS"),
    (6, "3300 SPS"),
];
fn rates(model: Model) -> &'static [(u8, &'static str)] {
    if model.bits() == 12 {
        &RATES_12
    } else {
        &RATES
    }
}
fn input(model: Model, config: u16) -> &'static str {
    label(
        &MUXES,
        if model.has_mux() {
            ((config >> 12) & 7) as u8
        } else {
            0
        },
    )
}
const MODES: [(bool, &str); 2] = [(true, "单次转换"), (false, "连续转换")];
const COMPARATORS: [(Comparator, &str); 3] = [
    (Comparator::Disabled, "禁用"),
    (Comparator::Traditional, "传统比较器"),
    (Comparator::Window, "窗口比较器"),
];

#[derive(Clone, PartialEq, Debug)]
struct Draft {
    model: Model,
    address: u8,
    speed: String,
    chip: Config,
    interval: String,
    seconds: String,
    low: String,
    high: String,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            model: Model::default(),
            address: 0x48,
            speed: "100000".into(),
            chip: Config::default(),
            interval: "10".into(),
            seconds: "0".into(),
            low: "-32768".into(),
            high: "32767".into(),
        }
    }
}

impl Draft {
    fn select_model(&mut self, model: Model) {
        if self.model == model {
            return;
        }
        self.model = model;
        self.chip = model.default_config();
        self.low = self.chip.low_threshold.to_string();
        self.high = self.chip.high_threshold.to_string();
    }
    fn target(&self) -> Result<Target, String> {
        let target = Target {
            address: self.address,
            speed_hz: parse_num(&self.speed, 10_000, 400_000, "请求频率")?,
        };
        target.validate()?;
        Ok(target)
    }
    fn interval(&self) -> Result<Duration, String> {
        parse_num(&self.interval, 1, 10_000, "读取间隔").map(|ms| Duration::from_millis(ms.into()))
    }
    fn limit(&self) -> Result<Option<Duration>, String> {
        parse_num(&self.seconds, 0, 3600, "记录时长")
            .map(|seconds| (seconds != 0).then(|| Duration::from_secs(u64::from(seconds))))
    }
    fn config(&self) -> Result<Config, String> {
        let mut chip = self.chip;
        if chip.comparator != Comparator::Disabled {
            let (lo, hi) = self.model.code_limits();
            chip.low_threshold = self
                .low
                .trim()
                .parse()
                .map_err(|_| format!("比较器下限必须为 {lo}–{hi} 的整数"))?;
            chip.high_threshold = self
                .high
                .trim()
                .parse()
                .map_err(|_| format!("比较器上限必须为 {lo}–{hi} 的整数"))?;
        }
        chip.validate_for(self.model)?;
        Ok(chip)
    }
    fn request(&self, operation: Operation) -> Result<Request, String> {
        let request = Request {
            model: self.model,
            target: self.target()?,
            operation,
        };
        request.validate()?;
        Ok(request)
    }
    fn sample(&self) -> Result<Request, String> {
        self.request(Operation::Sample(self.config()?))
    }
}

struct Active {
    id: u64,
    request: Request,
    serial: String,
    epoch: u64,
}

#[derive(Clone)]
struct Sample {
    t: f64,
    target: Target,
    serial: String,
    registers: Registers,
    epoch: u64,
}

struct Observed {
    target: Target,
    serial: String,
    registers: Registers,
    at: Duration,
}

#[derive(Clone, Copy)]
pub struct Ctx {
    pub connected: bool,
    pub offline: bool,
    pub busy: bool,
    pub now: Duration,
}

impl Ctx {
    fn ready(self) -> bool {
        self.connected && !self.offline && !self.busy
    }
}

#[derive(Default)]
pub struct Ads1x1x {
    cfg: Draft,
    saved: Saved<Draft>,
    open: bool,
    looping: bool,
    next: Duration,
    record_started: Option<Duration>,
    record_deadline: Option<Duration>,
    limit_reached: bool,
    active: Option<Active>,
    next_id: u64,
    samples: VecDeque<Sample>,
    registers: Option<Observed>,
    current: bool,
    epoch: u64,
    table: bool,
    frozen: Option<Vec<Sample>>,
    copied: Option<usize>,
    t0: Option<Duration>,
    message: Option<String>,
    message_is_error: bool,
}

impl Ads1x1x {
    pub fn looping(&self) -> bool {
        self.looping
    }
    pub fn active(&self) -> bool {
        self.active.is_some()
    }
    pub fn stop_loop(&mut self) {
        self.looping = false;
    }
    fn start_sampling(&mut self, now: Duration) -> Result<Request, String> {
        let request = self.cfg.sample()?;
        let limit = if self.cfg.chip.single {
            None
        } else {
            self.cfg.interval()?;
            self.cfg.limit()?
        };
        self.looping = !self.cfg.chip.single;
        self.record_started = self.looping.then_some(now);
        self.record_deadline = limit.map(|duration| now + duration);
        self.limit_reached = false;
        Ok(request)
    }
    pub fn connection_changed(&mut self) {
        self.stop_loop();
        self.current = false;
        self.epoch = self.epoch.wrapping_add(1);
    }
    pub fn accepts(&self, id: u64) -> bool {
        self.active.as_ref().is_some_and(|a| a.id == id)
    }
    pub fn worker_failed(&mut self, message: &str) {
        self.active = None;
        self.connection_changed();
        self.message = Some(message.into());
        self.message_is_error = true;
    }
    pub fn begin(&mut self, request: Request, serial: String) -> Job {
        self.next_id += 1;
        let id = self.next_id;
        self.active = Some(Active {
            id,
            request,
            serial,
            epoch: self.epoch,
        });
        self.message = None;
        self.message_is_error = false;
        Job::Ads1x1x { id, request }
    }
    pub fn loop_due(&mut self, cx: Ctx) -> Option<Request> {
        if !cx.connected || cx.offline {
            self.stop_loop();
        }
        // Stop scheduling even when another request still owns the worker.
        // An already submitted conversion is allowed to finish and be recorded.
        if self.looping && self.record_deadline.is_some_and(|end| cx.now >= end) {
            self.stop_loop();
            self.limit_reached = true;
            self.message_is_error = false;
            self.message = Some("已到记录时长，停止提交新读取；在途请求完成后保留最后结果。芯片待机可停止连续转换。".into());
        }
        if !self.looping || !cx.ready() || self.active() || cx.now < self.next {
            return None;
        }
        match self.cfg.sample() {
            Ok(request) => Some(request),
            Err(e) => {
                self.stop_loop();
                self.message = Some(e);
                self.message_is_error = true;
                None
            }
        }
    }
    pub fn finished(&mut self, id: u64, result: Result<Registers, DeviceError>, now: Duration) {
        if !self.accepts(id) {
            return;
        }
        let active = self.active.take().expect("matched request");
        match result {
            Ok(registers) => {
                if matches!(active.request.operation, Operation::Sample(_)) {
                    let t0 = *self.t0.get_or_insert(now);
                    self.samples.push_back(Sample {
                        t: now.saturating_sub(t0).as_secs_f64(),
                        target: active.request.target,
                        serial: active.serial.clone(),
                        registers,
                        epoch: active.epoch,
                    });
                    while self.samples.len() > LOG_MAX {
                        self.samples.pop_front();
                    }
                    self.next = now + self.cfg.interval().unwrap_or(Duration::from_millis(10));
                }
                self.registers = Some(Observed {
                    target: active.request.target,
                    serial: active.serial,
                    registers,
                    at: now,
                });
                self.current = active.epoch == self.epoch;
            }
            Err(e) => {
                self.stop_loop();
                self.current = false;
                self.message_is_error = true;
                self.message = Some(format!(
                    "{e}{}",
                    if e.result_unknown {
                        "；操作结果未知，未自动重试。请读取寄存器确认后再操作。"
                    } else {
                        "；已停止读取。检查地址和接线后可重新读取寄存器。"
                    }
                ));
            }
        }
    }
    fn visible(&self) -> Vec<Sample> {
        self.frozen
            .clone()
            .unwrap_or_else(|| self.samples.iter().cloned().collect())
    }
    fn export(&self) -> String {
        let mut out = String::from("source,model,device_serial,port,address,speed_hz,time_s,mux,config,conversion,code,volts,saturated\n");
        for s in &self.samples {
            out.push_str(&format!(
                "usb,{},{},0,0x{:02X},{},{:.6},{},0x{:04X},0x{:04X},{},{:.7},{}\n",
                s.registers.model.name(),
                s.serial,
                s.target.address,
                s.target.speed_hz,
                s.t,
                if s.registers.model.has_mux() {
                    (s.registers.config >> 12) & 7
                } else {
                    0
                },
                s.registers.config,
                s.registers.conversion,
                s.registers.code(),
                s.registers.volts(),
                s.registers.saturated()
            ));
        }
        out
    }
}

pub fn page(ui: &mut egui::Ui, a: &mut Ads1x1x, cx: Ctx) -> Option<Request> {
    let mut request = None;
    let ready = cx.ready() && !a.active();
    widgets::page_head(
        ui,
        &format!("AD 记录 · {}", a.cfg.model.name()),
        Some(if a.looping {
            ("连续读取中", Tone::Green)
        } else if a.active() {
            ("设备请求中", Tone::Neutral)
        } else {
            ("真实 I2C", Tone::Neutral)
        }),
        "通过 ADS101x / ADS111x 读取寄存器、记录真实样本；支持单次、连续和定时停止。",
        |ui| {
            if widgets::action_button(ui, ready && !a.looping, "读取寄存器").clicked() {
                match a.cfg.request(Operation::ReadRegisters) {
                    Ok(r) => request = Some(r),
                    Err(e) => {
                        a.message = Some(e);
                        a.message_is_error = true;
                    }
                }
            }
            let text = if a.looping {
                "停止读取"
            } else if a.cfg.chip.single {
                "单次采集"
            } else {
                "开始连续读取"
            };
            if widgets::ink_button(ui, a.looping || ready, text).clicked() {
                if a.looping {
                    a.stop_loop();
                    a.message_is_error = false;
                    a.message =
                        Some("当前请求完成后停止读取；连续转换可用「芯片待机」停止。".into());
                } else {
                    match a.start_sampling(cx.now) {
                        Ok(r) => {
                            request = Some(r);
                        }
                        Err(e) => {
                            a.message = Some(e);
                            a.message_is_error = true;
                        }
                    }
                }
            }
        },
    );
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        if cx.offline {
            widgets::note(ui, "当前是离线模型。请断开并连接真实 USB 设备，ADC 页面不生成模拟样本。");
        } else if !cx.connected {
            widgets::note(ui, "连接 USB 设备后可读取。历史结果保留，连接后不会自动继续采集。");
        }
        if let Some(message) = &a.message {
            if a.message_is_error { widgets::error(ui, message); } else { widgets::note(ui, message); }
        }
        ui.add_space(8.0);
        ui.add_enabled_ui(!a.looping && !a.active() && request.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("IC 型号");
                let mut model = a.cfg.model;
                let options: Vec<_> = Model::ALL.into_iter().map(|m| (m, m.name())).collect();
                ui.allocate_ui_with_layout(egui::vec2(190.0, 32.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    if widgets::pick(ui, &mut model, &options) {
                        a.cfg.select_model(model);
                        a.current = false;
                        a.epoch = a.epoch.wrapping_add(1);
                    }
                });
                widgets::muted(ui, &format!("{}-bit · {}", a.cfg.model.bits(),
                    if a.cfg.model.has_mux() { "可选单端 / 差分输入" } else { "固定差分 AIN0 − AIN1" }));
            });
        });
        widgets::muted(ui, "请按实物选择型号；切换会重置芯片配置，历史样本保留原型号。芯片不提供型号识别寄存器。");
        ui.add_space(8.0);
        chart::config_strip(ui, &[("I2C 通道", "CH0".into()),
            ("器件地址", format!("0x{:02X}", a.cfg.address)),
            ("输入选择", label(&MUXES, a.cfg.chip.mux).into()),
            ("PGA 量程", label(&PGAS, a.cfg.chip.pga).into()),
            ("待写配置", format!("0x{:04X}", a.cfg.chip.register_for(a.cfg.model)))], &mut a.open);
        if a.open { ui.add_space(10.0); config(ui, a, cx.now); }
        ui.add_space(12.0);
        register_panel(ui, a);
        ui.add_space(12.0);
        plot(ui, a);
        ui.add_space(12.0);
        foot(ui, a, cx.now);
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if widgets::action_button(ui, ready && !a.looping, "芯片待机").clicked() {
                match a.cfg.request(Operation::Standby) {
                    Ok(r) => request = Some(r), Err(e) => { a.message = Some(e); a.message_is_error = true; },
                }
            }
            widgets::muted(ui, "停止读取只停止 Host 轮询；芯片待机会设置 MODE=1 并等待当前转换结束。");
        });
        widgets::note(ui, "悬空输入的读数不能用于电压精度判断。PGA 量程不等于允许输入电压。");
        widgets::note(ui, "读取间隔是 Host 调度间隔；USB 与转换等待会增加耗时，不保证按所选 SPS 采集每个结果。");
    });
    request
}

fn config(ui: &mut egui::Ui, a: &mut Ads1x1x, now: Duration) {
    let locked = a.looping || a.active();
    widgets::panel(
        ui,
        "详细配置",
        |ui| {
            widgets::badge(ui, "写后读回校验", Tone::Neutral);
        },
        |ui| {
            ui.add_enabled_ui(!locked, |ui| {
            let c = &mut a.cfg;
            ui.columns(2, |cols| {
                widgets::field_row(&mut cols[0], "器件地址", false, |ui| { widgets::pick(ui, &mut c.address, &ADDRS); });
                widgets::field_row(&mut cols[0], "请求频率", false, |ui| { widgets::unit_edit(ui, &mut c.speed, "100000", "Hz"); });
                cols[0].add_enabled_ui(c.model.has_mux(), |ui| {
                    widgets::field_row(ui, "输入选择", false, |ui| { widgets::pick(ui, &mut c.chip.mux, &MUXES); });
                });
                cols[0].add_enabled_ui(c.model.has_pga(), |ui| {
                    widgets::field_row(ui, "PGA 量程", false, |ui| { widgets::pick(ui, &mut c.chip.pga, &PGAS); });
                });
                widgets::field_row(&mut cols[0], "数据率", true, |ui| { widgets::pick(ui, &mut c.chip.rate, rates(c.model)); });
                widgets::field_row(&mut cols[1], "转换模式", false, |ui| { widgets::pick(ui, &mut c.chip.single, &MODES); });
                widgets::field_row(&mut cols[1], "读取间隔", false, |ui| { widgets::unit_edit(ui, &mut c.interval, "10", "ms"); });
                cols[1].add_enabled_ui(!c.chip.single, |ui| {
                    widgets::field_row(ui, "记录时长", false, |ui| { widgets::unit_edit(ui, &mut c.seconds, "0", "s"); });
                });
                cols[1].add_enabled_ui(c.model.has_comparator(), |ui| {
                    widgets::field_row(ui, "比较器", false, |ui| { widgets::pick(ui, &mut c.chip.comparator, &COMPARATORS); });
                });
                cols[1].add_enabled_ui(c.model.has_comparator() && c.chip.comparator != Comparator::Disabled, |ui| {
                    widgets::field_row(ui, "下限码值", false, |ui| { ui.text_edit_singleline(&mut c.low); });
                    widgets::field_row(ui, "上限码值", true, |ui| { ui.text_edit_singleline(&mut c.high); });
                });
            });
            if let Err(e) = c.target().and_then(|_| c.config()).and_then(|_| c.interval()) { widgets::error(ui, &e); }
            if !c.chip.single {
                if let Err(e) = c.limit() { widgets::error(ui, &e); }
            }
            widgets::note(ui, "记录时长仅用于连续读取，0 表示不限时；到时停止 Host 读取，已提交的请求仍会完成。");
            if c.chip.comparator != Comparator::Disabled {
                widgets::note(ui, "比较器：低有效、非锁存、1 次转换触发；阈值按当前 PGA 的 signed code 设置。");
                let (lo, hi) = c.model.code_limits();
                widgets::note(ui, &format!("阈值范围 {lo}–{hi}；下限必须小于上限。"));
            }
            if !c.model.has_mux() {
                widgets::note(ui, "此型号固定测量 AIN0 − AIN1；单端测量需将 AIN1 外部接地。");
            }
            if !c.model.has_pga() {
                widgets::note(ui, "此型号固定量程 ±2.048 V，不提供 PGA、比较器和阈值寄存器。");
            }
            widgets::note(ui, "ADDR 接 GND 时地址为 0x48；I2C0 为 PC13 / SCL、PC14 / SDA。");
            a.saved.button(ui, c, now);
            a.saved.foot(ui, c);
        });
            if locked {
                widgets::muted(ui, "停止读取并等待当前请求完成后可修改配置。");
            }
        },
    );
}

fn register_panel(ui: &mut egui::Ui, a: &Ads1x1x) {
    widgets::panel(
        ui,
        "芯片寄存器",
        |ui| {
            widgets::badge(
                ui,
                if a.current {
                    "最近设备回复"
                } else {
                    "未读取 / 历史结果"
                },
                Tone::Neutral,
            );
        },
        |ui| {
            let Some(observed) = &a.registers else {
                widgets::muted(ui, "点击「读取寄存器」获取 Conversion、Config 及型号支持的阈值寄存器；不会改写配置。");
                return;
            };
            let r = observed.registers;
            let table = Table {
                widths: &[95.0, 140.0, 100.0, 0.0],
            };
            table.header(ui, &["Pointer", "寄存器", "读回值", "解释"]);
            let config = format!(
                "{} · {} SPS · {} · OS={}",
                input(r.model, r.config),
                r.model.data_rates()[usize::from((r.config >> 5) & 7)],
                if r.config & 0x100 != 0 {
                    "单次"
                } else {
                    "连续"
                },
                (r.config >> 15) & 1
            );
            let t = theme::of(ui);
            for (pointer, name, value, explanation) in [
                (
                    0,
                    "Conversion",
                    Some(r.conversion),
                    format!("signed code {}（最近完成值）", r.code()),
                ),
                (1, "Config", Some(r.config), config),
                (
                    2,
                    "Lo_thresh",
                    r.low_threshold,
                    r.low_threshold.map_or("此型号不提供".into(), |raw| {
                        r.model.decode(raw).to_string()
                    }),
                ),
                (
                    3,
                    "Hi_thresh",
                    r.high_threshold,
                    r.high_threshold.map_or("此型号不提供".into(), |raw| {
                        r.model.decode(raw).to_string()
                    }),
                ),
            ] {
                table.row(
                    ui,
                    &[
                        (format!("0x{pointer:02X}"), t.muted, true),
                        (name.into(), t.fg, false),
                        (
                            value.map_or("—".into(), |v| format!("0x{v:04X}")),
                            t.fg,
                            true,
                        ),
                        (explanation, t.fg2, false),
                    ],
                    false,
                );
            }
            widgets::muted(
                ui,
                &format!(
                    "USB · {} · {} / {}-bit · CH0 / 0x{:02X} · 请求 {} Hz · {:.3} s{}",
                    observed.serial,
                    r.model.name(),
                    r.model.bits(),
                    observed.target.address,
                    observed.target.speed_hz,
                    observed.at.as_secs_f64(),
                    if a.current {
                        ""
                    } else {
                        " · 当前连接未确认"
                    }
                ),
            );
            widgets::note(ui, "Conversion 保存最近完成的结果，读取寄存器不触发采样；配置切换前的结果不按新 PGA 换算。");
        },
    );
}

fn plot(ui: &mut egui::Ui, a: &mut Ads1x1x) {
    let t = theme::of(ui);
    let vis = a.visible();
    let sample_current = a.current && vis.last().is_some_and(|s| s.epoch == a.epoch);
    widgets::panel(
        ui,
        "ADC 采样视图",
        |ui| {
            widgets::badge(
                ui,
                if sample_current {
                    "USB 实测数据"
                } else {
                    "无当前采样 / 历史结果"
                },
                Tone::Neutral,
            );
        },
        |ui| {
            ui.horizontal_wrapped(|ui| {
                widgets::muted(
                    ui,
                    &format!(
                        "{} 个真实样本 · 按采集型号换算{}",
                        a.samples.len(),
                        if a.frozen.is_some() {
                            " · 显示已暂停"
                        } else {
                            ""
                        }
                    ),
                );
                if widgets::quiet_button(ui, true, if a.table { "曲线" } else { "样本数据" })
                    .clicked()
                {
                    a.table = !a.table;
                }
                if widgets::quiet_button(ui, !a.active() && !a.samples.is_empty(), "清空").clicked()
                {
                    a.samples.clear();
                    a.frozen = None;
                    a.t0 = None;
                    a.copied = None;
                }
                if widgets::quiet_button(
                    ui,
                    true,
                    if a.frozen.is_some() {
                        "继续显示"
                    } else {
                        "暂停显示"
                    },
                )
                .clicked()
                {
                    a.frozen = if a.frozen.is_some() {
                        None
                    } else {
                        Some(a.samples.iter().cloned().collect())
                    };
                }
            });
            if a.table {
                let table = Table {
                    widths: &[65.0, 85.0, 110.0, 85.0, 80.0, 110.0, 0.0],
                };
                table.header(
                    ui,
                    &[
                        "时间 / s",
                        "IC 型号",
                        "输入",
                        "转换寄存器",
                        "有符号码值",
                        "电压 / V",
                        "地址",
                    ],
                );
                egui::ScrollArea::vertical()
                    .id_salt("ads1x1x_rows")
                    .max_height(300.0)
                    .show(ui, |ui| {
                        for s in &vis {
                            let r = s.registers;
                            table.row(
                                ui,
                                &[
                                    (format!("{:.3}", s.t), t.muted, true),
                                    (r.model.name().into(), t.fg, false),
                                    (input(r.model, r.config).into(), t.fg, false),
                                    (format!("0x{:04X}", r.conversion), t.fg, true),
                                    (r.code().to_string(), t.fg, true),
                                    (
                                        format!(
                                            "{:.7}{}",
                                            r.volts(),
                                            if r.saturated() { " 饱和" } else { "" }
                                        ),
                                        if r.saturated() { t.amber } else { t.fg },
                                        true,
                                    ),
                                    (format!("0x{:02X}", s.target.address), t.fg, true),
                                ],
                                false,
                            );
                        }
                    });
            } else {
                let pts: Vec<(f64, f64)> = vis
                    .iter()
                    .filter(|s| {
                        vis.last().is_some_and(|last| {
                            s.serial == last.serial
                                && s.target == last.target
                                && s.registers.model == last.registers.model
                                && s.registers.config & 0x7e00 == last.registers.config & 0x7e00
                        })
                    })
                    .map(|s| (s.t, s.registers.volts()))
                    .collect();
                let (pts, unit) = chart::scale_x(&pts);
                Chart {
                    points: &pts,
                    y_name: "电压 / V",
                    x_name: unit,
                    height: 260.0,
                    y_places: 4,
                }
                .show(ui);
            }
            widgets::hairline(ui);
            let (input, volts, code) =
                vis.last().map_or(("—", "—".into(), "—".into()), |s| {
                    (
                        input(s.registers.model, s.registers.config),
                        format!("{:.7} V", s.registers.volts()),
                        s.registers.code().to_string(),
                    )
                });
            let caption = vis.last().map_or("最近采集值".into(), |s| {
                format!("{} · 最近采集值", s.registers.model.name())
            });
            chart::legend(ui, input, &volts, &code, &caption);
            widgets::muted(
                ui,
                "曲线按最近器件、型号、输入和 PGA 显示；样本数据与 CSV 保留各次采集的参数。",
            );
        },
    );
}

fn foot(ui: &mut egui::Ui, a: &mut Ads1x1x, now: Duration) {
    let t = theme::of(ui);
    let pts: Vec<(f64, f64)> = a
        .samples
        .iter()
        .map(|s| (s.t, s.registers.volts()))
        .collect();
    let (lo, hi) = chart::stats(&pts).map_or(("—".into(), "—".into()), |(lo, hi, _)| {
        (format!("{lo:.7} V"), format!("{hi:.7} V"))
    });
    let status = if a.looping {
        let elapsed = now
            .saturating_sub(a.record_started.unwrap_or(now))
            .as_secs_f64();
        let limit = a.record_deadline.map_or("不限时".into(), |end| {
            format!(
                "{:.0} s",
                end.saturating_sub(a.record_started.unwrap_or(now))
                    .as_secs_f64()
            )
        });
        format!("{elapsed:.1} s / {limit}")
    } else if a.limit_reached {
        "已到记录时长".into()
    } else if a.record_started.is_some() {
        "记录已停止".into()
    } else {
        "空闲".into()
    };
    egui::Frame::new()
        .fill(t.card)
        .stroke(egui::Stroke::new(1.0, t.line))
        .corner_radius(egui::CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (k, v) in [
                    ("记录最小", lo),
                    ("记录最大", hi),
                    ("记录状态", status),
                    (
                        "当前设置 LSB",
                        format!(
                            "{:.4} µV",
                            a.cfg.model.full_scale(a.cfg.chip.pga)
                                / f64::from(1_u32 << (a.cfg.model.bits() - 1))
                                * 1e6
                        ),
                    ),
                ] {
                    ui.label(egui::RichText::new(k).size(11.5).color(t.muted));
                    ui.label(egui::RichText::new(v).monospace().color(t.fg));
                }
                if widgets::action_button(ui, !a.samples.is_empty(), "复制 CSV").clicked() {
                    ui.ctx().copy_text(a.export());
                    a.copied = Some(a.samples.len());
                }
                if let Some(n) = a.copied {
                    widgets::muted(ui, &format!("已复制 {n} 行"));
                }
            });
        });
}

#[cfg(test)]
mod tests;
