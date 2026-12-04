//! FR-MST-09: I2C batch command sequences (read / write / write_read / wait + loop).
//!
//! Shares wire validation and JSON serialization with `usb_i2c::sequence` while
//! executing step-by-step through the single USB worker via `Job::Transfer`.

use std::collections::VecDeque;
use std::time::Duration;

use eframe::egui;
use usb_i2c::control::PortRole;
use usb_i2c::proto::{Capabilities, MAX_XFER};
use usb_i2c::sequence::{
    self, format_hex, parse_addr_str, parse_hex_bytes, RepeatMode, Sequence, Step, StepKind,
};

use super::Ctx;
use crate::local::parse_num;
use crate::theme;
use crate::widgets::{self, Tone};
use crate::worker::{Op, Transfer};

const LOG_MAX: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
struct DraftStep {
    enabled: bool,
    label: String,
    kind: StepKind,
    addr: String,
    write_hex: String,
    read_len: String,
    delay_ms: String,
    speed_hz: String,
}

impl DraftStep {
    fn write_read(label: &str, addr: &str, write_hex: &str, read_len: &str) -> Self {
        Self {
            enabled: true,
            label: label.into(),
            kind: StepKind::WriteRead,
            addr: addr.into(),
            write_hex: write_hex.into(),
            read_len: read_len.into(),
            delay_ms: "20".into(),
            speed_hz: String::new(),
        }
    }

    fn write(label: &str, addr: &str, write_hex: &str) -> Self {
        Self {
            enabled: true,
            label: label.into(),
            kind: StepKind::Write,
            addr: addr.into(),
            write_hex: write_hex.into(),
            read_len: "2".into(),
            delay_ms: "10".into(),
            speed_hz: String::new(),
        }
    }

    fn delay(label: &str, delay_ms: &str) -> Self {
        Self {
            enabled: true,
            label: label.into(),
            kind: StepKind::Delay,
            addr: "0x50".into(),
            write_hex: String::new(),
            read_len: "0".into(),
            delay_ms: delay_ms.into(),
            speed_hz: String::new(),
        }
    }

    fn from_step(s: &Step) -> Self {
        Self {
            enabled: s.enabled,
            label: s.label.clone(),
            kind: s.kind,
            addr: format!("0x{:02x}", s.addr),
            write_hex: format_hex(&s.wdata),
            read_len: s.rlen.to_string(),
            delay_ms: s.delay_ms.to_string(),
            speed_hz: s.speed_hz.map_or_else(String::new, |hz| hz.to_string()),
        }
    }

    fn parse(&self, idx: usize) -> Result<Step, String> {
        let no = idx + 1;
        if !self.enabled {
            return Ok(Step {
                enabled: false,
                label: self.label.trim().to_owned(),
                kind: self.kind,
                addr: 0x50,
                wdata: Vec::new(),
                rlen: 0,
                delay_ms: 0,
                speed_hz: None,
            });
        }
        match self.kind {
            StepKind::Delay => {
                let delay_ms = parse_num(&self.delay_ms, 0, sequence::MAX_DELAY_MS, "等待时间")?;
                Ok(Step {
                    enabled: true,
                    label: self.label.trim().to_owned(),
                    kind: StepKind::Delay,
                    addr: 0x50,
                    wdata: Vec::new(),
                    rlen: 0,
                    delay_ms,
                    speed_hz: None,
                })
            }
            StepKind::Write | StepKind::Read | StepKind::WriteRead => {
                let addr = parse_addr_str(&self.addr).map_err(|e| format!("第 {no} 步：{e}"))?;
                let wdata = if matches!(self.kind, StepKind::Write | StepKind::WriteRead) {
                    let bytes =
                        parse_hex_bytes(&self.write_hex).map_err(|e| format!("第 {no} 步：{e}"))?;
                    if bytes.is_empty() {
                        return Err(format!("第 {no} 步：写入数据不能为空"));
                    }
                    bytes
                } else {
                    Vec::new()
                };
                let rlen = if matches!(self.kind, StepKind::Read | StepKind::WriteRead) {
                    parse_num(&self.read_len, 1, MAX_XFER as u32, "读取长度")
                        .map_err(|e| format!("第 {no} 步：{e}"))? as usize
                } else {
                    0
                };
                let speed_hz = if self.speed_hz.trim().is_empty() {
                    None
                } else {
                    Some(
                        parse_num(&self.speed_hz, 1, 10_000_000, "单步速率")
                            .map_err(|e| format!("第 {no} 步：{e}"))?,
                    )
                };
                Ok(Step {
                    enabled: true,
                    label: self.label.trim().to_owned(),
                    kind: self.kind,
                    addr,
                    wdata,
                    rlen,
                    delay_ms: 0,
                    speed_hz,
                })
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum UiRepeat {
    Once,
    Count,
    Infinite,
}

#[derive(Clone, Debug)]
struct RunRow {
    round: u32,
    step_no: usize,
    label: String,
    kind: StepKind,
    detail: String,
    ok: bool,
}

struct Runner {
    seq: Sequence,
    enabled_indices: Vec<usize>,
    round: u32,
    pos: usize,
    wait_until: Option<Duration>,
    inflight: bool,
    executed: usize,
    failed: usize,
}

pub struct SequencePanel {
    capabilities: Capabilities,
    offline: bool,
    role: Option<PortRole>,
    role_required: bool,
    name: String,
    default_speed_hz: String,
    repeat: UiRepeat,
    repeat_count: String,
    stop_on_error: bool,
    steps: Vec<DraftStep>,
    selected: Option<usize>,
    runner: Option<Runner>,
    status_note: Option<(String, Tone)>,
    log: VecDeque<RunRow>,
}

impl Default for SequencePanel {
    fn default() -> Self {
        Self {
            capabilities: Capabilities::legacy(),
            offline: false,
            role: None,
            role_required: false,
            name: "ADS1115 读配置".into(),
            default_speed_hz: "100000".into(),
            repeat: UiRepeat::Once,
            repeat_count: "3".into(),
            stop_on_error: true,
            steps: ads1115_preset(),
            selected: Some(0),
            runner: None,
            status_note: None,
            log: VecDeque::new(),
        }
    }
}

fn ads1115_preset() -> Vec<DraftStep> {
    vec![
        DraftStep::write_read("读配置寄存器", "0x48", "01", "2"),
        DraftStep::delay("等待转换", "20"),
        DraftStep::write_read("读转换值", "0x48", "00", "2"),
    ]
}

fn offline_eeprom_preset() -> Vec<DraftStep> {
    vec![
        DraftStep::write("写入测试字节", "0x50", "10 AA 55"),
        DraftStep::delay("写入等待", "10"),
        DraftStep::write_read("读回校验", "0x50", "10", "2"),
    ]
}

impl SequencePanel {
    pub fn set_connection(&mut self, capabilities: &Capabilities, offline: bool) {
        self.stop("连接操作，命令序列已停止");
        self.capabilities = capabilities.clone();
        self.offline = offline;
        self.role = None;
        self.role_required = false;
        self.default_speed_hz = capabilities.fixed_speed_hz.to_string();
        if offline && self.name == "ADS1115 读配置" {
            self.load_offline_eeprom_preset();
        }
    }

    pub fn set_role(&mut self, port: u8, role: Option<PortRole>, required: bool) {
        if port != 0 {
            return;
        }
        self.role = role;
        self.role_required = required;
        if !self.master_ready() {
            self.stop("端口主机角色未确认，命令序列已停止");
        }
    }

    fn master_ready(&self) -> bool {
        matches!(self.role, Some(PortRole::Master))
            || (self.role.is_none() && !self.role_required)
    }

    pub fn running(&self) -> bool {
        self.runner.is_some()
    }

    pub fn stop(&mut self, reason: &str) {
        if self.runner.take().is_some() {
            self.status_note = Some((reason.to_owned(), Tone::Amber));
        }
    }

    fn load_ads1115_preset(&mut self) {
        self.name = "ADS1115 读配置".into();
        self.steps = ads1115_preset();
        self.selected = Some(0);
        self.status_note = Some(("已载入 ADS1115 只读模板".into(), Tone::Neutral));
    }

    fn load_offline_eeprom_preset(&mut self) {
        self.name = "EEPROM 读写校验".into();
        self.steps = offline_eeprom_preset();
        self.selected = Some(0);
        self.status_note = Some(("已载入 EEPROM 读写模板".into(), Tone::Neutral));
    }

    pub fn build_sequence(&self) -> Result<Sequence, String> {
        let default_speed_hz = parse_num(
            &self.default_speed_hz,
            self.capabilities.min_speed_hz,
            self.capabilities.max_speed_hz,
            "默认速率",
        )?;
        let repeat = match self.repeat {
            UiRepeat::Once => RepeatMode::Once,
            UiRepeat::Count => {
                let n = parse_num(&self.repeat_count, 1, sequence::MAX_REPEAT, "循环次数")?;
                if n == 1 {
                    RepeatMode::Once
                } else {
                    RepeatMode::Count(n)
                }
            }
            UiRepeat::Infinite => RepeatMode::Infinite,
        };
        let mut parsed = Vec::with_capacity(self.steps.len());
        for (idx, step) in self.steps.iter().enumerate() {
            parsed.push(step.parse(idx)?);
        }
        let seq = Sequence {
            name: if self.name.trim().is_empty() {
                "I2C 命令序列".into()
            } else {
                self.name.trim().to_owned()
            },
            default_speed_hz,
            repeat,
            stop_on_error: self.stop_on_error,
            steps: parsed,
        };
        seq.validate(&self.capabilities)?;
        Ok(seq)
    }

    pub fn start_run(&mut self, _now: Duration) -> Result<(), String> {
        if !self.master_ready() {
            return Err("所选端口不是已确认的主机角色，请先读取或应用端口配置".into());
        }
        let seq = self.build_sequence()?;
        let enabled_indices: Vec<usize> = seq
            .steps
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.enabled.then_some(i))
            .collect();
        if enabled_indices.is_empty() {
            return Err("序列需启用不少于 1 个步骤".into());
        }
        self.runner = Some(Runner {
            seq,
            enabled_indices,
            round: 1,
            pos: 0,
            wait_until: None,
            inflight: false,
            executed: 0,
            failed: 0,
        });
        self.status_note = Some(("正在执行命令序列…".into(), Tone::Neutral));
        Ok(())
    }

    pub fn next_due(&mut self, now: Duration, connected: bool, busy: bool) -> Option<Transfer> {
        self.runner.as_ref()?;
        if !connected {
            self.stop("设备已断开，命令序列已停止");
            return None;
        }
        if !self.master_ready() {
            self.stop("端口主机角色未确认，命令序列已停止");
            return None;
        }
        let runner = self.runner.as_mut()?;
        if runner.inflight || busy {
            return None;
        }
        loop {
            let runner = self.runner.as_mut()?;
            if runner.pos >= runner.enabled_indices.len() {
                let done_all = match runner.seq.repeat {
                    RepeatMode::Once => true,
                    RepeatMode::Count(max_rounds) => runner.round >= max_rounds,
                    RepeatMode::Infinite => false,
                };
                if done_all {
                    let executed = runner.executed;
                    let failed = runner.failed;
                    let rounds = runner.round;
                    self.runner = None;
                    let tone = if failed == 0 { Tone::Green } else { Tone::Amber };
                    self.status_note = Some((
                        format!("序列已完成：共 {rounds} 轮，{executed} 步，失败 {failed} 步"),
                        tone,
                    ));
                    return None;
                }
                runner.round += 1;
                runner.pos = 0;
                runner.wait_until = None;
            }
            let step_idx = runner.enabled_indices[runner.pos];
            let step = &runner.seq.steps[step_idx];
            match step.kind {
                StepKind::Delay => {
                    let delay_ms = step.delay_ms;
                    if let Some(deadline) = runner.wait_until {
                        if now < deadline {
                            return None;
                        }
                        runner.wait_until = None;
                        runner.executed += 1;
                        let round = runner.round;
                        let label = step.label.clone();
                        runner.pos += 1;
                        self.push_log(RunRow {
                            round,
                            step_no: step_idx + 1,
                            label,
                            kind: StepKind::Delay,
                            detail: format!("等待 {delay_ms} ms 完成"),
                            ok: true,
                        });
                        continue;
                    } else if delay_ms == 0 {
                        runner.executed += 1;
                        let round = runner.round;
                        let label = step.label.clone();
                        runner.pos += 1;
                        self.push_log(RunRow {
                            round,
                            step_no: step_idx + 1,
                            label,
                            kind: StepKind::Delay,
                            detail: "等待 0 ms 完成".into(),
                            ok: true,
                        });
                        continue;
                    } else {
                        runner.wait_until = Some(now + Duration::from_millis(u64::from(delay_ms)));
                        return None;
                    }
                }
                StepKind::Write | StepKind::Read | StepKind::WriteRead => {
                    let req = step
                        .transfer_request(0, runner.seq.default_speed_hz)
                        .expect("transfer request");
                    let op = match step.kind {
                        StepKind::Write => Op::Write,
                        StepKind::Read => Op::Read,
                        StepKind::WriteRead => Op::WriteRead,
                        StepKind::Delay => unreachable!(),
                    };
                    runner.inflight = true;
                    return Some(Transfer {
                        port: 0,
                        speed_hz: req.speed_hz,
                        offline: self.offline,
                        op,
                        addr: req.addr,
                        wdata: req.wdata,
                        rlen: req.rlen,
                    });
                }
            }
        }
    }

    pub fn on_transfer_done(
        &mut self,
        _now: Duration,
        t: &Transfer,
        result: &Result<Vec<u8>, String>,
        connection_lost: bool,
    ) -> (String, Tone) {
        let Some(runner) = self.runner.as_mut() else {
            return ("命令序列已停止".into(), Tone::Amber);
        };
        runner.inflight = false;
        runner.executed += 1;
        let round = runner.round;
        let step_idx = runner.enabled_indices[runner.pos];
        let step = &runner.seq.steps[step_idx];
        let label = step.label.clone();
        let kind = step.kind;
        let stop_on_error = runner.seq.stop_on_error;

        match result {
            Ok(data) => {
                let detail = match kind {
                    StepKind::Write => format!("写入 0x{:02x} ({} B)", t.addr, t.wdata.len()),
                    StepKind::Read | StepKind::WriteRead => {
                        format!("0x{:02x} -> {}", t.addr, format_hex(data))
                    }
                    StepKind::Delay => unreachable!(),
                };
                runner.pos += 1;
                self.push_log(RunRow {
                    round,
                    step_no: step_idx + 1,
                    label: label.clone(),
                    kind,
                    detail: detail.clone(),
                    ok: true,
                });
                let msg = format!("第 {round} 轮第 {} 步：{detail}", step_idx + 1);
                self.status_note = Some((msg.clone(), Tone::Green));
                (msg, Tone::Green)
            }
            Err(err) => {
                runner.failed += 1;
                let fatal_unknown = connection_lost || err.contains("结果未知");
                self.push_log(RunRow {
                    round,
                    step_no: step_idx + 1,
                    label,
                    kind,
                    detail: err.clone(),
                    ok: false,
                });
                if fatal_unknown {
                    self.runner = None;
                    let msg = format!("序列第 {round} 轮第 {} 步中断，未自动重试：{err}", step_idx + 1);
                    self.status_note = Some((msg.clone(), Tone::Red));
                    (msg, Tone::Red)
                } else if stop_on_error {
                    self.runner = None;
                    let msg = format!("第 {round} 轮第 {} 步出错停止：{err}", step_idx + 1);
                    self.status_note = Some((msg.clone(), Tone::Red));
                    (msg, Tone::Red)
                } else {
                    if let Some(r) = self.runner.as_mut() {
                        r.pos += 1;
                    }
                    let msg = format!("第 {round} 轮第 {} 步失败（继续下一步）：{err}", step_idx + 1);
                    self.status_note = Some((msg.clone(), Tone::Amber));
                    (msg, Tone::Amber)
                }
            }
        }
    }

    fn push_log(&mut self, row: RunRow) {
        self.log.push_front(row);
        self.log.truncate(LOG_MAX);
    }

    fn import_file(&mut self, path: &std::path::Path) {
        match std::fs::read_to_string(path)
            .map_err(|e| format!("读取失败：{e}"))
            .and_then(|s| Sequence::from_json_str(&s))
        {
            Ok(seq) => {
                self.name = seq.name;
                self.default_speed_hz = seq.default_speed_hz.to_string();
                match seq.repeat {
                    RepeatMode::Once => {
                        self.repeat = UiRepeat::Once;
                        self.repeat_count = "1".into();
                    }
                    RepeatMode::Count(n) => {
                        self.repeat = UiRepeat::Count;
                        self.repeat_count = n.to_string();
                    }
                    RepeatMode::Infinite => self.repeat = UiRepeat::Infinite,
                }
                self.stop_on_error = seq.stop_on_error;
                self.steps = seq.steps.iter().map(DraftStep::from_step).collect();
                self.selected = (!self.steps.is_empty()).then_some(0);
                self.status_note = Some((format!("已导入 {} 个步骤", self.steps.len()), Tone::Green));
            }
            Err(e) => self.status_note = Some((e, Tone::Red)),
        }
    }

    fn export_file(&mut self, path: &std::path::Path) {
        match self.build_sequence().and_then(|seq| {
            std::fs::write(path, seq.to_json_pretty()).map_err(|e| format!("写入失败：{e}"))
        }) {
            Ok(()) => self.status_note = Some(("序列 JSON 已导出".into(), Tone::Green)),
            Err(e) => self.status_note = Some((e, Tone::Red)),
        }
    }
}

/// Draw the I2C sequence tab. Returns `true` when the user just started a run.
pub fn show(ui: &mut egui::Ui, st: &mut SequencePanel, cx: Ctx) -> bool {
    let mut started_now = false;
    let t = theme::of(ui);
    let running = st.running();
    let can_edit = !running && !cx.busy;
    let validation = st.build_sequence();

    let mut action_start = false;
    let mut action_stop = false;
    let mut action_import = false;
    let mut action_export = false;
    let mut preset_ads = false;
    let mut preset_eeprom = false;

    let master_ready = st.master_ready();
    widgets::panel(
        ui,
        "命令序列配置",
        |ui| {
            if running {
                action_stop = widgets::action_button(ui, true, "停止").clicked();
            } else {
                let can_start = cx.connected && !cx.busy && validation.is_ok() && master_ready;
                action_start = widgets::ink_button(ui, can_start, "开始执行").clicked();
            }
        },
        |ui| {
            ui.add_enabled_ui(can_edit, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("名称").size(12.0).color(t.muted));
                    ui.add(egui::TextEdit::singleline(&mut st.name).desired_width(130.0));
                    ui.label(egui::RichText::new("默认速率").size(12.0).color(t.muted));
                    ui.add(
                        egui::TextEdit::singleline(&mut st.default_speed_hz)
                            .font(egui::TextStyle::Monospace)
                            .desired_width(76.0),
                    );
                    ui.label(egui::RichText::new("Hz").size(11.5).color(t.muted));
                    ui.label(egui::RichText::new("循环").size(12.0).color(t.muted));
                    ui.scope(|ui| {
                        ui.set_width(88.0);
                        widgets::pick(
                            ui,
                            &mut st.repeat,
                            &[
                                (UiRepeat::Once, "单次"),
                                (UiRepeat::Count, "按次数"),
                                (UiRepeat::Infinite, "无限循环"),
                            ],
                        );
                    });
                    if st.repeat == UiRepeat::Count {
                        ui.add(
                            egui::TextEdit::singleline(&mut st.repeat_count)
                                .font(egui::TextStyle::Monospace)
                                .desired_width(48.0),
                        );
                        ui.label(egui::RichText::new("轮").size(11.5).color(t.muted));
                    }
                    widgets::check(ui, &mut st.stop_on_error, "出错停止");
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    preset_ads = widgets::quiet_button(ui, true, "ADS1115 模板").clicked();
                    preset_eeprom = widgets::quiet_button(ui, true, "EEPROM 模板").clicked();
                    action_import = widgets::action_button(ui, true, "导入 JSON").clicked();
                    action_export =
                        widgets::action_button(ui, validation.is_ok(), "导出 JSON").clicked();
                });
            });
            if let Err(err) = &validation {
                widgets::error(ui, err);
            } else if !master_ready {
                widgets::error(ui, "所选端口不是已确认的主机角色，请先读取或应用端口配置");
            }
            widgets::note(
                ui,
                "按列表顺序发送读写或等待；结果未知或断连会立即停止且不自动重试。",
            );
        },
    );

    if action_stop {
        st.stop("命令序列已停止");
    }
    if preset_ads {
        st.load_ads1115_preset();
    }
    if preset_eeprom {
        st.load_offline_eeprom_preset();
    }
    if action_import {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("JSON", &["json"])
            .pick_file()
        {
            st.import_file(&path);
        }
    }
    if action_export {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("JSON", &["json"])
            .set_file_name("i2c-sequence.json")
            .save_file()
        {
            st.export_file(&path);
        }
    }
    if action_start {
        match st.start_run(cx.now) {
            Ok(()) => started_now = true,
            Err(e) => st.status_note = Some((e, Tone::Red)),
        }
    }

    ui.add_space(10.0);

    let mut add_step = false;
    let mut del_idx: Option<usize> = None;
    let mut move_up: Option<usize> = None;
    let mut move_down: Option<usize> = None;
    let step_count = st.steps.len();

    widgets::panel(
        ui,
        "步骤列表",
        |ui| {
            add_step = widgets::action_button(
                ui,
                can_edit && step_count < sequence::MAX_STEPS,
                "新增步骤",
            )
            .clicked();
        },
        |ui| {
            ui.add_enabled_ui(can_edit, |ui| {
                for idx in 0..st.steps.len() {
                    let is_current = st
                        .runner
                        .as_ref()
                        .and_then(|r| r.enabled_indices.get(r.pos).copied())
                        == Some(idx);
                    let s = &mut st.steps[idx];
                    ui.horizontal_wrapped(|ui| {
                        let tag = if is_current {
                            format!("> #{:02}", idx + 1)
                        } else {
                            format!("#{:02}", idx + 1)
                        };
                        ui.label(
                            egui::RichText::new(tag)
                                .monospace()
                                .size(11.5)
                                .color(if is_current { t.accent } else { t.muted }),
                        );
                        widgets::check(ui, &mut s.enabled, "");
                        ui.scope(|ui| {
                            ui.set_width(84.0);
                            widgets::pick(
                                ui,
                                &mut s.kind,
                                &[
                                    (StepKind::WriteRead, "写后读"),
                                    (StepKind::Write, "写入"),
                                    (StepKind::Read, "读取"),
                                    (StepKind::Delay, "等待"),
                                ],
                            );
                        });
                        ui.add(
                            egui::TextEdit::singleline(&mut s.label)
                                .hint_text("备注")
                                .desired_width(82.0),
                        );
                        match s.kind {
                            StepKind::Delay => {
                                ui.add(
                                    egui::TextEdit::singleline(&mut s.delay_ms)
                                        .font(egui::TextStyle::Monospace)
                                        .desired_width(54.0),
                                );
                                ui.label(egui::RichText::new("ms").size(11.5).color(t.muted));
                            }
                            StepKind::Write | StepKind::Read | StepKind::WriteRead => {
                                ui.add(
                                    egui::TextEdit::singleline(&mut s.addr)
                                        .font(egui::TextStyle::Monospace)
                                        .hint_text("0x50")
                                        .desired_width(48.0),
                                );
                                if matches!(s.kind, StepKind::Write | StepKind::WriteRead) {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut s.write_hex)
                                            .font(egui::TextStyle::Monospace)
                                            .hint_text("HEX")
                                            .desired_width(84.0),
                                    );
                                }
                                if matches!(s.kind, StepKind::Read | StepKind::WriteRead) {
                                    ui.label(egui::RichText::new("读").size(11.5).color(t.muted));
                                    ui.add(
                                        egui::TextEdit::singleline(&mut s.read_len)
                                            .font(egui::TextStyle::Monospace)
                                            .desired_width(36.0),
                                    );
                                }
                            }
                        }
                        if widgets::quiet_button(ui, idx > 0, "上移").clicked() {
                            move_up = Some(idx);
                        }
                        if widgets::quiet_button(ui, idx + 1 < step_count, "下移").clicked() {
                            move_down = Some(idx);
                        }
                        if widgets::quiet_button(ui, step_count > 1, "删").clicked() {
                            del_idx = Some(idx);
                        }
                    });
                    if idx + 1 < step_count {
                        widgets::hairline(ui);
                    }
                }
            });
        },
    );

    if add_step {
        st.steps.push(DraftStep::write_read(
            "新步骤",
            "0x50",
            "00",
            "2",
        ));
    }
    if let Some(i) = move_up {
        if i > 0 && i < st.steps.len() {
            st.steps.swap(i - 1, i);
        }
    }
    if let Some(i) = move_down {
        if i + 1 < st.steps.len() {
            st.steps.swap(i, i + 1);
        }
    }
    if let Some(i) = del_idx {
        if st.steps.len() > 1 && i < st.steps.len() {
            st.steps.remove(i);
        }
    }

    ui.add_space(10.0);

    let has_log = !st.log.is_empty();
    let mut clear_log = false;
    let runner_summary = st.runner.as_ref().map(|r| {
        let total_str = match r.seq.repeat {
            RepeatMode::Once => "1".into(),
            RepeatMode::Count(n) => n.to_string(),
            RepeatMode::Infinite => "∞".into(),
        };
        format!(
            "第 {}/{} 轮 · 已执行 {} 步（失败 {}）",
            r.round, total_str, r.executed, r.failed
        )
    });
    widgets::panel(
        ui,
        "执行记录",
        |ui| {
            clear_log = widgets::quiet_button(ui, has_log && !running, "清空").clicked();
        },
        |ui| {
            if let Some(summary) = runner_summary {
                ui.horizontal_wrapped(|ui| {
                    widgets::badge(ui, "运行中", Tone::Amber);
                    ui.label(egui::RichText::new(summary).monospace().size(11.5).color(t.fg));
                });
            } else if let Some((msg, tone)) = &st.status_note {
                ui.horizontal_wrapped(|ui| {
                    widgets::badge(
                        ui,
                        match tone {
                            Tone::Green => "完成",
                            Tone::Red => "异常",
                            Tone::Amber => "已停止",
                            Tone::Neutral => "信息",
                        },
                        *tone,
                    );
                    ui.label(egui::RichText::new(msg).size(12.0).color(t.fg2));
                });
            }
            if st.log.is_empty() {
                widgets::muted(ui, "暂无执行记录。");
            } else {
                egui::ScrollArea::vertical()
                    .max_height(200.0)
                    .show(ui, |ui| {
                        for row in &st.log {
                            let color = if row.ok { t.fg2 } else { t.red };
                            let line = format!(
                                "R{} #{:02} [{}] {} -> {}",
                                row.round,
                                row.step_no,
                                row.kind.as_str(),
                                row.label,
                                row.detail
                            );
                            ui.label(egui::RichText::new(line).monospace().size(11.5).color(color));
                        }
                    });
            }
        },
    );
    if clear_log {
        st.log.clear();
    }

    started_now
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts;

    #[test]
    fn sequence_runner_executes_write_delay_read_and_aborts_on_unknown() {
        let mut panel = SequencePanel::default();
        panel.set_connection(usb_i2c::device::Device::offline().capabilities(), true);
        panel.load_offline_eeprom_preset();
        panel.repeat = UiRepeat::Count;
        panel.repeat_count = "2".into();
        panel.start_run(Duration::ZERO).unwrap();

        let t1 = panel.next_due(Duration::from_millis(0), true, false).unwrap();
        assert_eq!(t1.op, Op::Write);
        assert_eq!(t1.addr, 0x50);
        let (_, tone) = panel.on_transfer_done(Duration::from_millis(1), &t1, &Ok(vec![]), false);
        assert_eq!(tone, Tone::Green);

        // Step 2 is 10 ms Delay: first tick schedules deadline, returns None.
        assert!(panel.next_due(Duration::from_millis(1), true, false).is_none());
        assert!(panel.next_due(Duration::from_millis(5), true, false).is_none());

        // After 10 ms deadline, step 3 (WriteRead) is emitted immediately.
        let t3 = panel.next_due(Duration::from_millis(12), true, false).unwrap();
        assert_eq!(t3.op, Op::WriteRead);
        assert_eq!(t3.rlen, 2);
        let (_, tone) = panel.on_transfer_done(Duration::from_millis(13), &t3, &Ok(vec![0xAA, 0x55]), false);
        assert_eq!(tone, Tone::Green);

        // Round 2 write fails with result_unknown -> must abort even if stop_on_error=false.
        panel.runner.as_mut().unwrap().seq.stop_on_error = false;
        let r2_t1 = panel.next_due(Duration::from_millis(14), true, false).unwrap();
        let (_, err_tone) = panel.on_transfer_done(
            Duration::from_millis(15),
            &r2_t1,
            &Err("写入结果未知，请读回确认后再操作；未自动重试。USB lost".into()),
            true,
        );
        assert_eq!(err_tone, Tone::Red);
        assert!(!panel.running());
    }

    #[test]
    fn headless_sequence_tab_renders_within_narrow_width() {
        for dark in [false, true] {
            let ctx = egui::Context::default();
            fonts::install(&ctx);
            ctx.set_visuals(if dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            });
            let mut panel = SequencePanel::default();
            panel.set_connection(usb_i2c::device::Device::offline().capabilities(), true);
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(688.0, 700.0),
                )),
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(20, 16)))
                    .show(ui, |ui| {
                    let right = ui.max_rect().right();
                    assert!(!show(
                        ui,
                        &mut panel,
                        Ctx {
                            connected: true,
                            busy: false,
                            now: Duration::ZERO,
                        },
                    ));
                    assert!(
                        ui.min_rect().right() <= right + 0.5,
                        "sequence overflow: {:?} > {right}",
                        ui.min_rect()
                    );
                });
            });
            out.textures_delta.clear();
            let primitives = ctx.tessellate(out.shapes, out.pixels_per_point);
            assert!(!primitives.is_empty());
        }
    }
}
