//! Real EEPROM jobs. Drafts and reports are local UI state; every displayed
//! memory byte comes from a USB reply. No implicit offline EEPROM model.

use std::io::Read;
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;

use eframe::egui;
use usb_i2c::eeprom::{Chip, Operation, Outcome, Progress, Report, Request, Stage, WriteWait};

use crate::i2c::parse::parse_addr;
use crate::job::{self, Step};
use crate::local::{label, parse_hex, parse_num, Saved};
use crate::theme;
use crate::widgets::{self, Tone};
use crate::worker::Job;

const VIEW: usize = 128;
const PAGES: [(u16, &str); 8] = [
    (1, "1 B"),
    (2, "2 B"),
    (4, "4 B"),
    (8, "8 B"),
    (16, "16 B"),
    (32, "32 B"),
    (64, "64 B"),
    (128, "128 B"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Read,
    Write,
}

#[derive(Clone, PartialEq, Debug)]
struct Config {
    chip: Chip,
    address: String,
    start: String,
    len: String,
    speed: String,
    page: u16,
    ack_poll: bool,
    wait_ms: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            chip: Chip::C16,
            address: "0x50".into(),
            start: "0x0000".into(),
            len: "128".into(),
            speed: "100000".into(),
            page: 16,
            ack_poll: false,
            wait_ms: "10".into(),
        }
    }
}

struct Active {
    id: u64,
    request: Request,
    cancel: Arc<AtomicBool>,
    serial: String,
    started: Duration,
}

struct Recorded {
    report: Report,
    serial: String,
    ended: Duration,
}

#[derive(Clone, Copy)]
pub struct Ctx {
    pub connected: bool,
    pub offline: bool,
    pub busy: bool,
    pub max_transfer: usize,
    pub now: Duration,
}

impl Ctx {
    #[cfg(test)]
    pub fn disconnected(now: Duration) -> Self {
        Self {
            connected: false,
            offline: false,
            busy: false,
            max_transfer: 256,
            now,
        }
    }
    fn can_start(self) -> bool {
        self.connected && !self.offline && !self.busy
    }
}

pub struct Eeprom {
    cfg: Config,
    saved: Saved<Config>,
    mode: Mode,
    data: String,
    imported: Option<String>,
    advanced: bool,
    step: Step,
    pending: Option<Request>,
    active: Option<Active>,
    progress: Option<Progress>,
    report: Option<Recorded>,
    /// False after a connection change; old reports retain their identity.
    current_snapshot: bool,
    next_id: u64,
    view: usize,
    message: Option<String>,
}

impl Default for Eeprom {
    fn default() -> Self {
        Self {
            cfg: Config::default(),
            saved: Saved::default(),
            mode: Mode::Read,
            data: String::new(),
            imported: None,
            advanced: false,
            step: Step::Check,
            pending: None,
            active: None,
            progress: None,
            report: None,
            current_snapshot: false,
            next_id: 0,
            view: 0,
            message: None,
        }
    }
}

impl Drop for Eeprom {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Eeprom {
    pub fn running(&self) -> bool {
        self.active.is_some()
    }
    pub fn accepts(&self, id: u64) -> bool {
        self.active.as_ref().is_some_and(|a| a.id == id)
    }
    pub fn cancel(&self) {
        if let Some(a) = &self.active {
            a.cancel.store(true, Ordering::Relaxed);
        }
    }
    pub fn connection_changed(&mut self) {
        self.current_snapshot = false;
        self.pending = None;
    }
    fn check(&self) -> Result<Request, String> {
        let cfg = &self.cfg;
        let request = Request {
            chip: cfg.chip,
            base_address: parse_addr(&cfg.address)?,
            offset: parse_hex(&cfg.start, cfg.chip.capacity() - 1, "起始地址")?,
            page_size: cfg.page,
            speed_hz: parse_num(&cfg.speed, 10_000, 400_000, "请求频率")?,
            operation: match self.mode {
                Mode::Read => {
                    Operation::Read(parse_num(&cfg.len, 1, cfg.chip.capacity(), "读取长度")?)
                }
                Mode::Write => {
                    // Bound parsing/allocation even for pasted input.
                    Operation::Write(parse_data(&self.data)?)
                }
            },
            wait: {
                let ms = parse_num(&cfg.wait_ms, 1, 100, "写入等待限时")? as u16;
                if cfg.ack_poll {
                    WriteWait::AckPoll(ms)
                } else {
                    WriteWait::Fixed(ms)
                }
            },
        };
        request.validate()?;
        Ok(request)
    }
    fn preview(&mut self, cx: Ctx) {
        if !cx.can_start() {
            return;
        }
        match self
            .check()
            .and_then(|r| r.segments(cx.max_transfer).map(|_| r))
        {
            Ok(r) => {
                self.pending = Some(r);
                self.message = None;
                self.step = Step::Run;
            }
            Err(e) => self.message = Some(e),
        }
    }
    pub fn begin(&mut self, request: Request, serial: String, now: Duration) -> Job {
        self.next_id += 1;
        let id = self.next_id;
        let cancel = Arc::new(AtomicBool::new(false));
        self.progress = Some(Progress {
            stage: Stage::Checking,
            completed: 0,
            total: request.len(),
        });
        self.active = Some(Active {
            id,
            request: request.clone(),
            cancel: cancel.clone(),
            serial,
            started: now,
        });
        self.pending = None;
        self.report = None;
        self.current_snapshot = false;
        self.view = 0;
        self.message = None;
        self.step = Step::Run;
        Job::Eeprom {
            id,
            request,
            cancel,
        }
    }
    pub fn update_progress(&mut self, id: u64, progress: Progress) {
        if self.accepts(id) {
            self.progress = Some(progress);
        }
    }
    pub fn finish(&mut self, id: u64, report: Report, now: Duration) -> Option<(String, Tone)> {
        if !self.accepts(id) {
            return None;
        }
        let active = self.active.take().unwrap();
        let text = summary(&report);
        let tone = match report.outcome {
            Outcome::Complete => Tone::Green,
            Outcome::Cancelled => Tone::Amber,
            Outcome::Failed => Tone::Red,
        };
        self.current_snapshot = !report.readback.is_empty();
        self.report = Some(Recorded {
            report,
            serial: active.serial,
            ended: now,
        });
        self.step = Step::Report;
        Some((text, tone))
    }
    pub fn worker_failed(&mut self, message: &str, now: Duration, may_have_started: bool) {
        if let Some(a) = &self.active {
            let id = a.id;
            let mut report = Report::rejected(a.request.clone(), message);
            if may_have_started && a.request.is_write() {
                report.uncertain_range = Some((a.request.offset, a.request.len()));
                if let Some(error) = &mut report.error {
                    error.result_unknown = true;
                }
            }
            self.cancel();
            self.finish(id, report, now);
        }
    }
    fn import_bin(&mut self, path: &Path) -> Result<(), String> {
        let file = std::fs::File::open(path).map_err(|e| format!("打开文件失败：{e}"))?;
        if !file.metadata().map_err(|e| e.to_string())?.is_file() {
            return Err("请选择普通 BIN 文件".into());
        }
        let mut bytes = Vec::new();
        file.take(32769)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("读取文件失败：{e}"))?;
        if bytes.is_empty() || bytes.len() > 32768 {
            return Err("BIN 文件须为 1–32768 B".into());
        }
        self.data = crate::local::hex_upper(&bytes);
        self.mode = Mode::Write;
        self.imported = Some(path.display().to_string());
        self.pending = None;
        self.message = None;
        self.step = Step::Check;
        Ok(())
    }
}

fn stage_label(stage: Stage) -> &'static str {
    match stage {
        Stage::Checking => "检查设备与分区",
        Stage::Reading => "读取设备",
        Stage::Writing => "分页写入",
        Stage::Waiting => "等待 EEPROM 写入完成",
        Stage::Verifying => "读回校验",
    }
}

fn parse_data(text: &str) -> Result<Vec<u8>, String> {
    if text.len() > 8 * 32768 {
        return Err("HEX 文本过长，最多写入 32 KiB 数据".into());
    }
    let mut bytes = Vec::new();
    for token in text.split_whitespace() {
        if bytes.len() == 32768 {
            return Err("最多写入 32 KiB 数据".into());
        }
        let hex = token
            .strip_prefix("0x")
            .or_else(|| token.strip_prefix("0X"))
            .unwrap_or(token);
        bytes.push(u8::from_str_radix(hex, 16).map_err(|_| format!("无法解析字节 {token}"))?);
    }
    Ok(bytes)
}

fn summary(r: &Report) -> String {
    match r.outcome {
        Outcome::Complete if r.request.is_write() => {
            format!("写入并校验完成：{} B，零失配", r.verified)
        }
        Outcome::Complete => format!("读取完成：{} B", r.readback.len()),
        Outcome::Cancelled => format!(
            "已停止：实读 {} B，已校验 {} B；已写内容不会撤销",
            r.readback.len(),
            r.verified
        ),
        Outcome::Failed => r
            .error
            .as_ref()
            .map_or_else(|| "EEPROM 作业失败".into(), |e| e.message.clone()),
    }
}

pub fn page(ui: &mut egui::Ui, e: &mut Eeprom, cx: Ctx) -> Option<Request> {
    let mut action = None;
    let badge = if e.running() {
        ("设备作业中", Tone::Green)
    } else if cx.connected && !cx.offline {
        ("真实 USB", Tone::Green)
    } else {
        ("未连接真实设备", Tone::Amber)
    };
    widgets::page_head(
        ui,
        "EEPROM 读写",
        Some(badge),
        "读取真实器件内容；写入按页拆分，并逐页读回校验。",
        |ui| {
            if e.running() {
                if widgets::ink_button(ui, true, "停止任务").clicked() {
                    e.cancel();
                }
            } else {
                if widgets::ink_button(ui, !cx.busy, "新建作业").clicked() {
                    e.pending = None;
                    e.step = Step::Check;
                    e.message = None;
                }
                e.saved.button(ui, &e.cfg, cx.now);
            }
        },
    );
    if !cx.connected {
        widgets::note(
            ui,
            "先在设备页连接 USB-I2C 设备，再执行读写。配置和已有报告仍可查看。",
        );
    } else if cx.offline {
        widgets::note(
            ui,
            "当前连接的是离线模型。EEPROM 页面仅操作真实设备，请断开后连接 USB 设备。",
        );
    }
    ui.add_space(4.0);
    let reach = if e.report.is_some() {
        2
    } else if e.pending.is_some() || e.running() {
        1
    } else {
        0
    };
    if let Some(i) = widgets::steps(ui, &job::STEPS, e.step as usize, reach) {
        e.step = [Step::Check, Step::Run, Step::Report][i];
    }
    ui.add_space(10.0);
    if !e.running() && !cx.busy && e.step == Step::Check {
        let dropped = ui.ctx().input(|i| i.raw.dropped_files.clone());
        if let Some(path) = dropped.first().map(|f| f.path()) {
            if let Err(message) = e.import_bin(path) {
                e.message = Some(message);
            }
        }
    }
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| match e.step {
            Step::Check => widgets::work_columns(
                ui,
                e,
                282.0,
                760.0,
                |ui, e| {
                    ui.add_enabled_ui(!e.running() && !cx.busy, |ui| config(ui, e));
                },
                |ui, e| {
                    ui.add_enabled_ui(!e.running() && !cx.busy, |ui| plan_card(ui, e, cx));
                    ui.add_space(12.0);
                    memory(ui, e);
                },
            ),
            Step::Run => action = run(ui, e, cx),
            Step::Report => report(ui, e),
        });
    if let Some(message) = &e.message {
        widgets::error(ui, message);
    }
    action
}

fn config(ui: &mut egui::Ui, e: &mut Eeprom) {
    let before = e.cfg.clone();
    let before_mode = e.mode;
    widgets::panel(
        ui,
        "器件与接口",
        |ui| {
            widgets::badge(ui, "CH0", Tone::Neutral);
        },
        |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            widgets::field_row(ui, "器件型号", false, |ui| {
                widgets::pick(ui, &mut e.cfg.chip, &Chip::ALL);
            });
            if before.chip != e.cfg.chip {
                e.cfg.page = e.cfg.chip.page_size();
            }
            widgets::field_row(ui, "I2C 基地址", false, |ui| {
                widgets::unit_edit(ui, &mut e.cfg.address, "0x50", "");
            });
            widgets::field_row(ui, "请求频率", false, |ui| {
                widgets::unit_edit(ui, &mut e.cfg.speed, "100000", "Hz");
            });
            widgets::field_row(ui, "起始地址", false, |ui| {
                widgets::unit_edit(ui, &mut e.cfg.start, "0x0000", "");
            });
            widgets::field_row(ui, "读取长度", false, |ui| {
                ui.add_enabled_ui(e.mode == Mode::Read, |ui| {
                    widgets::unit_edit(ui, &mut e.cfg.len, "128", "B");
                });
            });
            ui.horizontal(|ui| {
                if widgets::quiet_button(ui, true, "读取整片").clicked() {
                    e.mode = Mode::Read;
                    e.cfg.start = "0x0000".into();
                    e.cfg.len = e.cfg.chip.capacity().to_string();
                }
            });
            widgets::disclosure(ui, &mut e.advanced, "高级参数", 3);
            if e.advanced {
                widgets::field_row(ui, "写入页大小", false, |ui| {
                    widgets::pick(ui, &mut e.cfg.page, &PAGES);
                });
                widgets::field_row(ui, "完成检测", false, |ui| {
                    widgets::pick(
                        ui,
                        &mut e.cfg.ack_poll,
                        &[(false, "固定等待"), (true, "ACK 轮询")],
                    );
                });
                widgets::field_row(
                    ui,
                    if e.cfg.ack_poll {
                        "轮询限时"
                    } else {
                        "每页等待"
                    },
                    false,
                    |ui| {
                        widgets::unit_edit(ui, &mut e.cfg.wait_ms, "10", "ms");
                    },
                );
                widgets::note(
                    ui,
                    if e.cfg.chip.bank_mask() != 0 {
                        "分区地址自动映射到 I2C 地址低位，word address 为 1 字节。"
                    } else if e.cfg.chip.address_bytes() == 2 {
                        "word address 为 2 字节，高字节先发送。"
                    } else {
                        "word address 为 1 字节。"
                    },
                );
            }
            e.saved.foot(ui, &mut e.cfg);
        },
    );
    if e.cfg != before || e.mode != before_mode {
        e.pending = None;
        e.message = None;
        e.view = 0;
    }
    widgets::note(
        ui,
        "按具体器件手册确认页大小与写入时间；型号预设不会自动识别芯片。频率为请求值。",
    );
}

fn plan_card(ui: &mut egui::Ui, e: &mut Eeprom, cx: Ctx) {
    let before = e.mode;
    let mut mode = e.mode;
    widgets::panel(
        ui,
        "作业计划",
        |ui| {
            widgets::seg(
                ui,
                &mut mode,
                &[(Mode::Read, "读取"), (Mode::Write, "写入")],
            );
        },
        |ui| {
            if e.mode == Mode::Write {
                ui.horizontal(|ui| {
                    if widgets::action_button(ui, true, "导入 BIN").clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .set_title("导入 EEPROM 写入文件")
                            .add_filter("BIN", &["bin"])
                            .pick_file()
                        {
                            if let Err(message) = e.import_bin(&path) {
                                e.message = Some(message);
                            }
                        }
                    }
                    widgets::muted(ui, "也可拖入 BIN，或直接输入 HEX 字节");
                });
                if let Some(path) = &e.imported {
                    widgets::note(ui, path);
                }
                if egui::ScrollArea::vertical()
                    .id_salt("eeprom_write_data")
                    .max_height(96.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut e.data)
                                .font(egui::TextStyle::Monospace)
                                .desired_width(f32::INFINITY)
                                .desired_rows(3),
                        )
                    })
                    .inner
                    .changed()
                {
                    e.imported = None;
                    e.pending = None;
                    e.message = None;
                }
            }
            match e
                .check()
                .and_then(|r| r.segments(cx.max_transfer).map(|s| (r, s)))
            {
                Ok((r, segments)) => {
                    job::line(
                        ui,
                        "目标",
                        &format!(
                            "{} · CH0 · 基地址 0x{:02X}",
                            label(&Chip::ALL, r.chip),
                            r.base_address
                        ),
                        false,
                        false,
                    );
                    job::line(
                        ui,
                        if r.is_write() {
                            "覆盖范围"
                        } else {
                            "读取范围"
                        },
                        &job::range_text(r.offset, r.len() as u32, 4),
                        true,
                        false,
                    );
                    job::line(
                        ui,
                        "执行方式",
                        &format!(
                            "{} 段 · {} Hz · {}",
                            segments.len(),
                            r.speed_hz,
                            if r.is_write() {
                                "每页写入后等待并读回校验"
                            } else {
                                "随机地址读取，自动跨分区"
                            }
                        ),
                        false,
                        true,
                    );
                    if r.is_write() {
                        widgets::note(
                            ui,
                            "写入会覆盖上述范围。进入执行页核对后，再开始写入；不会自动重试。",
                        );
                    }
                    if widgets::ink_button(ui, cx.can_start(), "检查并进入执行").clicked() {
                        e.preview(cx);
                    }
                }
                Err(message) => widgets::error(ui, &message),
            }
        },
    );
    if mode != before {
        e.mode = mode;
        e.pending = None;
        e.message = None;
    }
}

fn run(ui: &mut egui::Ui, e: &mut Eeprom, cx: Ctx) -> Option<Request> {
    let mut action = None;
    widgets::panel(
        ui,
        "执行任务",
        |_| {},
        |ui| {
            if let Some(a) = &e.active {
                let p = e.progress.unwrap();
                job::line(ui, "设备", &a.serial, true, false);
                job::line(
                    ui,
                    "范围",
                    &job::range_text(a.request.offset, a.request.len() as u32, 4),
                    true,
                    false,
                );
                ui.label(stage_label(p.stage));
                ui.add(
                    egui::ProgressBar::new(p.completed as f32 / p.total.max(1) as f32)
                        .text(format!("{} / {} B", p.completed, p.total)),
                );
                widgets::muted(
                    ui,
                    &format!(
                        "已用 {:.1} s",
                        cx.now.saturating_sub(a.started).as_secs_f32()
                    ),
                );
                if a.cancel.load(Ordering::Relaxed) {
                    widgets::note(
                        ui,
                        "正在停止：当前读事务或页写校验结束后停止，已写内容不会撤销。",
                    );
                } else if widgets::action_button(ui, true, "在当前页结束后停止").clicked()
                {
                    e.cancel();
                }
            } else if let Some(p) = &e.pending {
                job::line(ui, "器件", label(&Chip::ALL, p.chip), false, false);
                job::line(
                    ui,
                    "目标",
                    &format!("CH0 · 基地址 0x{:02X} · {} Hz", p.base_address, p.speed_hz),
                    true,
                    false,
                );
                job::line(
                    ui,
                    if p.is_write() {
                        "即将覆盖"
                    } else {
                        "即将读取"
                    },
                    &job::range_text(p.offset, p.len() as u32, 4),
                    true,
                    false,
                );
                if p.is_write() {
                    widgets::note(ui, "按下开始后会实际写入器件。每页读回一致才继续下一页；失败或停止不会撤销已写内容。");
                }
                ui.horizontal(|ui| {
                    if widgets::ink_button(
                        ui,
                        cx.can_start(),
                        if p.is_write() {
                            "开始写入并校验"
                        } else {
                            "开始读取"
                        },
                    )
                    .clicked()
                    {
                        action = Some(p.clone());
                    }
                    if widgets::quiet_button(ui, !cx.busy, "返回修改").clicked() {
                        e.step = Step::Check;
                    }
                });
            } else if e.report.is_some() {
                if widgets::ink_button(ui, true, "查看作业报告").clicked() {
                    e.step = Step::Report;
                }
            } else {
                widgets::note(ui, "请先在配置页检查作业。连接变化后需要重新检查。");
            }
        },
    );
    action
}

fn memory(ui: &mut egui::Ui, e: &mut Eeprom) {
    widgets::panel(
        ui,
        "设备读回内容",
        |ui| {
            widgets::badge(
                ui,
                if e.current_snapshot {
                    "实读快照"
                } else {
                    "未读取"
                },
                Tone::Neutral,
            );
        },
        |ui| {
            if !e.current_snapshot {
                widgets::note(
                    ui,
                    "当前连接尚无实读数据。读取前不填充虚构内容；历史报告保留原设备信息。",
                );
                return;
            }
            let Some(recorded) = &e.report else {
                return;
            };
            widgets::note(
                ui,
                &format!(
                    "上次作业：{} · {} · 基地址 0x{:02X}",
                    recorded.serial,
                    label(&Chip::ALL, recorded.report.request.chip),
                    recorded.report.request.base_address
                ),
            );
            buffer(ui, &recorded.report, &mut e.view);
        },
    );
}

fn buffer(ui: &mut egui::Ui, r: &Report, view: &mut usize) {
    if r.readback.is_empty() {
        widgets::note(ui, "没有收到有效读回数据。");
        return;
    }
    let pages = r.readback.len().div_ceil(VIEW);
    *view = (*view).min(pages - 1);
    ui.horizontal(|ui| {
        widgets::muted(
            ui,
            &format!(
                "实读 {} B · 第 {} / {pages} 页",
                r.readback.len(),
                *view + 1
            ),
        );
        widgets::trailing(ui, 27.0, |ui| {
            if widgets::quiet_button(ui, *view + 1 < pages, "下一页 ›").clicked() {
                *view += 1;
            }
            if widgets::quiet_button(ui, *view > 0, "‹ 上一页").clicked() {
                *view -= 1;
            }
        });
    });
    let begin = *view * VIEW;
    let end = (begin + VIEW).min(r.readback.len());
    job::hex_rows(
        ui,
        r.request.offset + begin as u32,
        &r.readback[begin..end],
        |address| {
            if let Operation::Write(expected) = &r.request.operation {
                let index = (address - r.request.offset) as usize;
                r.readback.get(index) != expected.get(index)
            } else {
                false
            }
        },
    );
    widgets::table_foot(
        ui,
        "只显示实际返回的字节 · 标记处为校验差异",
        "未读区域不填充",
    );
}

fn report_json(record: &Recorded) -> serde_json::Value {
    let r = &record.report;
    let q = &r.request;
    serde_json::json!({
        "schema":"usb-i2c.eeprom-gui-report","schema_version":1,"backend":"usb",
        "device_serial":record.serial,"chip":label(&Chip::ALL,q.chip),"base_address":q.base_address,
        "offset":q.offset,"length":q.len(),"page_size":q.page_size,"requested_speed_hz":q.speed_hz,
        "measured_speed_hz":null,"operation":if q.is_write(){"write_verify"}else{"read"},
        "write_wait":format!("{:?}",q.wait),"outcome":format!("{:?}",r.outcome),
        "acknowledged_bytes":r.acknowledged,"verified_bytes":r.verified,"readback":r.readback,
        "expected_write_data":match &q.operation { Operation::Write(bytes)=>Some(bytes), Operation::Read(_)=>None },
        "mismatches":r.mismatches,"first_mismatch":r.first_mismatch,"uncertain_range":r.uncertain_range,
        "error":r.error.as_ref().map(|e|serde_json::json!({"message":e.message,"session_invalidated":e.session_invalidated,
            "result_unknown":e.result_unknown,"status":format!("{:?}",e.status),"hpm_stat":e.hpm_stat})),
        "elapsed_ms":r.elapsed.as_millis(),"ended_ms_since_window_open":record.ended.as_millis(),
        "automatic_write_retries":0
    })
}

fn report(ui: &mut egui::Ui, e: &mut Eeprom) {
    let Some(record) = &e.report else {
        widgets::note(ui, "任务结束后在这里查看实际结果。");
        return;
    };
    let r = &record.report;
    widgets::panel(
        ui,
        "作业报告",
        |ui| {
            let (name, tone) = match r.outcome {
                Outcome::Complete => ("完成", Tone::Green),
                Outcome::Cancelled => ("已停止 · 部分完成", Tone::Amber),
                Outcome::Failed => ("失败", Tone::Red),
            };
            widgets::badge(ui, name, tone);
        },
        |ui| {
            job::line(
                ui,
                "设备 / 器件",
                &format!("{} · {}", record.serial, label(&Chip::ALL, r.request.chip)),
                true,
                false,
            );
            job::line(
                ui,
                "请求范围",
                &job::range_text(r.request.offset, r.request.len() as u32, 4),
                true,
                false,
            );
            job::line(ui, "执行结果", &summary(r), false, false);
            job::line(
                ui,
                "字节统计",
                &format!(
                    "实读 {} · 写入 ACK {} · 校验一致 {} · 差异 {}",
                    r.readback.len(),
                    r.acknowledged,
                    r.verified,
                    r.mismatches
                ),
                false,
                false,
            );
            if let Some((address, n)) = r.uncertain_range {
                widgets::error(
                    ui,
                    &format!(
                        "写入结果尚未确认：{}。请重新读取确认，未自动重试。",
                        job::range_text(address, n as u32, 4)
                    ),
                );
            }
            if let Some((address, expected, actual)) = r.first_mismatch {
                widgets::error(
                    ui,
                    &format!("首个差异 0x{address:04X}：期望 {expected:02X}，实读 {actual:02X}"),
                );
            }
            if r.error.as_ref().is_some_and(|err| err.session_invalidated) {
                widgets::error(
                    ui,
                    "USB 会话已失效，需要手动重新连接；不会续写或重放旧作业。",
                );
            }
            job::line(
                ui,
                "耗时",
                &format!("{:.3} s（含 USB 与写入等待）", r.elapsed.as_secs_f64()),
                false,
                true,
            );
            ui.horizontal(|ui| {
                if widgets::action_button(ui, !r.readback.is_empty(), "导出实读 BIN").clicked()
                {
                    let name = format!(
                        "eeprom_{:04X}_{}B{}.bin",
                        r.request.offset,
                        r.readback.len(),
                        if r.outcome == Outcome::Complete {
                            ""
                        } else {
                            "_partial"
                        }
                    );
                    if let Some(path) = rfd::FileDialog::new()
                        .set_title("导出实际读回的数据")
                        .set_file_name(name)
                        .add_filter("BIN", &["bin"])
                        .save_file()
                    {
                        if let Err(err) = std::fs::write(&path, &r.readback) {
                            e.message = Some(format!("导出失败：{err}"));
                        }
                    }
                }
                if widgets::action_button(ui, !r.readback.is_empty(), "复制 HEX").clicked() {
                    ui.ctx().copy_text(crate::local::hex_upper(&r.readback));
                }
                if widgets::action_button(ui, true, "导出报告 JSON").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_title("导出 EEPROM 作业报告")
                        .set_file_name("eeprom-report.json")
                        .add_filter("JSON", &["json"])
                        .save_file()
                    {
                        let result = serde_json::to_vec_pretty(&report_json(record))
                            .map_err(|err| err.to_string())
                            .and_then(|bytes| {
                                std::fs::write(path, bytes).map_err(|err| err.to_string())
                            });
                        if let Err(err) = result {
                            e.message = Some(format!("导出失败：{err}"));
                        }
                    }
                }
            });
            widgets::note(ui,"报告保留执行时的器件与范围。停止或失败时，BIN 只包含已经实际读回的连续数据，不补齐未读部分。");
            buffer(ui, r, &mut e.view);
        },
    );
    let t = theme::of(ui);
    ui.label(
        egui::RichText::new(
            "数据来自真实 USB 回复；频率为请求值，不代表仪器测量。ACK 不等于写入校验通过。",
        )
        .size(11.5)
        .color(t.muted),
    );
}

#[cfg(test)]
mod tests;
