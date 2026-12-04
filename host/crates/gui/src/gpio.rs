//! GPIO page: real USB control of 8 J28 pins on HPM6360 when connected,
//! or local simulated levels when disconnected or using the offline model.

use std::collections::VecDeque;
use std::time::Duration;

use eframe::egui;
use usb_i2c::io::{GpioCaps, GpioConfig, GpioPull, GpioState};

use crate::i2c::parse::clock;
use crate::local::{self, label, parse_num, Saved, LOG_MAX};
use crate::theme;
use crate::widgets::{self, Table, Tone};

const PINS: usize = 8;
const GROUPS_DEMO: [(u8, &str); 1] = [(0, "PORT A")];
const GROUPS_HW: [(u8, &str); 1] = [(0, "HPM6360 J28")];
const PIN_NAMES: [(usize, &str); PINS] = [
    (0, "D0"),
    (1, "D1"),
    (2, "D2"),
    (3, "D3"),
    (4, "D4"),
    (5, "D5"),
    (6, "D6"),
    (7, "D7"),
];
const EVK_PINS: [&str; PINS] = [
    "D0 PA07", "D1 PA24", "D2 PC08", "D3 PC10", "D4 PC11", "D5 PC12", "D6 PC26", "D7 PC27",
];
/// Direction: true is output.
const DIRS: [(bool, &str); 2] = [(false, "输入"), (true, "输出")];
/// Output level: true is high.
const LEVELS: [(bool, &str); 2] = [(false, "低电平"), (true, "高电平")];
const PULLS_DEMO: [(Pull, &str); 3] = [
    (Pull::None, "无"),
    (Pull::Up, "上拉（需支持）"),
    (Pull::Down, "下拉（需支持）"),
];
const PULLS_HW: [(Pull, &str); 3] = [
    (Pull::None, "无"),
    (Pull::Up, "上拉"),
    (Pull::Down, "下拉"),
];
/// Event log: true logs every poll.
const EVENTS: [(bool, &str); 2] = [(false, "电平变化"), (true, "每次轮询")];
/// Pin view: true is the bitmap.
const VIEWS: [(bool, &str); 2] = [(false, "逐引脚"), (true, "二进制位图")];
/// Simulated input levels, bit n for Dn: D1 and D3 read high.
const INPUTS: u8 = 0b0000_1010;

pub enum GpioCmd {
    Config(GpioConfig),
    Reset,
}

#[derive(Clone, Copy)]
pub struct Ctx {
    pub busy: bool,
    pub now: Duration,
}

#[derive(Clone, PartialEq, Eq)]
enum Phase {
    Demo,
    Connected(GpioCaps),
    Unsupported,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pull {
    None,
    Up,
    Down,
}

impl From<GpioPull> for Pull {
    fn from(p: GpioPull) -> Self {
        match p {
            GpioPull::None => Self::None,
            GpioPull::Up => Self::Up,
            GpioPull::Down => Self::Down,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Pin {
    output: bool,
    high: bool,
    pull: Pull,
}

#[derive(Clone, PartialEq, Debug)]
struct Config {
    group: u8,
    pins: [Pin; PINS],
    poll: String,
    every_poll: bool,
    bitmap: bool,
}

impl Default for Config {
    fn default() -> Self {
        // the design's split: D0-D3 inputs, D4-D7 outputs at H L H L
        let pins = std::array::from_fn(|i| Pin {
            output: i >= 4,
            high: i >= 4 && i % 2 == 0,
            pull: Pull::None,
        });
        Self {
            group: 0,
            pins,
            poll: "20".into(),
            every_poll: false,
            bitmap: false,
        }
    }
}

impl Config {
    /// What pin `i` reads back in local demo mode.
    fn read(&self, i: usize) -> bool {
        let p = self.pins[i];
        if p.output {
            p.high
        } else {
            (INPUTS >> i) & 1 == 1
        }
    }

    /// Output levels as a bitmap, bit n for Dn; inputs count as 0.
    fn out_bits(&self) -> u8 {
        (0..PINS).fold(0, |acc, i| {
            let p = self.pins[i];
            acc | (u8::from(p.output && p.high) << i)
        })
    }
}

struct Entry {
    at: Duration,
    pin: usize,
    pin_cfg: Pin,
    event: String,
}

pub struct Gpio {
    phase: Phase,
    draft: Config,
    applied: Config,
    saved: Saved<Config>,
    current: usize,
    advanced: bool,
    hw_in_mask: u8,
    polling: bool,
    poll_next: Duration,
    last_error: Option<String>,
    /// Newest first.
    log: VecDeque<Entry>,
}

impl Default for Gpio {
    fn default() -> Self {
        Self {
            phase: Phase::Demo,
            draft: Config::default(),
            applied: Config::default(),
            saved: Saved::default(),
            current: 4,
            advanced: false,
            hw_in_mask: 0,
            polling: false,
            poll_next: Duration::ZERO,
            last_error: None,
            log: VecDeque::new(),
        }
    }
}

fn pins_from_state(state: &GpioState) -> [Pin; PINS] {
    std::array::from_fn(|i| {
        let bit = 1u32 << i;
        Pin {
            output: (state.dir_mask & bit) != 0,
            high: (state.out_mask & bit) != 0,
            pull: state.pull(i).into(),
        }
    })
}

fn diff_text(old: Pin, new: Pin, pulls: &[(Pull, &'static str)]) -> String {
    let mut what = Vec::new();
    if old.output != new.output {
        what.push(format!("方向 → {}", label(&DIRS, new.output)));
    }
    if new.output && (old.high != new.high || old.output != new.output) {
        what.push(format!("输出 → {}", label(&LEVELS, new.high)));
    }
    if old.pull != new.pull {
        what.push(format!("上下拉 → {}", label(pulls, new.pull)));
    }
    what.join("，")
}

impl Gpio {
    fn is_hw(&self) -> bool {
        matches!(self.phase, Phase::Connected(_))
    }

    fn read_level(&self, i: usize) -> bool {
        if self.is_hw() {
            (self.hw_in_mask >> i) & 1 == 1
        } else {
            self.applied.read(i)
        }
    }

    pub fn sync_connection(
        &mut self,
        connected: bool,
        offline: bool,
        caps: Option<GpioCaps>,
        initial_state: Option<GpioState>,
    ) {
        let next = if !connected || offline {
            Phase::Demo
        } else if let Some(c) = caps {
            Phase::Connected(c)
        } else {
            Phase::Unsupported
        };
        if next == self.phase {
            if let (Phase::Connected(_), Some(state)) = (&self.phase, initial_state) {
                self.hw_in_mask = state.in_mask as u8;
                let pins = pins_from_state(&state);
                self.applied.pins = pins;
                self.draft.pins = pins;
            }
            return;
        }
        self.phase = next;
        self.polling = false;
        self.poll_next = Duration::ZERO;
        self.last_error = None;
        self.log.clear();
        match &self.phase {
            Phase::Connected(_) => {
                if let Some(state) = initial_state {
                    self.hw_in_mask = state.in_mask as u8;
                    let pins = pins_from_state(&state);
                    self.applied.pins = pins;
                    self.draft.pins = pins;
                }
            }
            Phase::Demo => {
                self.hw_in_mask = 0;
                self.draft = Config::default();
                self.applied = Config::default();
            }
            Phase::Unsupported => {
                self.hw_in_mask = 0;
            }
        }
    }

    pub fn apply_hw_state(&mut self, state: &GpioState, now: Duration, from_poll: bool) {
        self.polling = false;
        self.last_error = None;
        let prev_in = self.hw_in_mask;
        self.hw_in_mask = state.in_mask as u8;
        let next_pins = pins_from_state(state);
        if from_poll {
            for (i, &pin_cfg) in next_pins.iter().enumerate() {
                let before = (prev_in >> i) & 1 == 1;
                let after = (self.hw_in_mask >> i) & 1 == 1;
                if before != after || self.applied.every_poll {
                    self.log.push_front(Entry {
                        at: now,
                        pin: i,
                        pin_cfg,
                        event: format!("读回 → {}", label(&LEVELS, after)),
                    });
                }
            }
            self.applied.pins = next_pins;
        } else {
            for (i, &new) in next_pins.iter().enumerate() {
                let old = self.applied.pins[i];
                if old != new {
                    let event = diff_text(old, new, &PULLS_HW);
                    if !event.is_empty() {
                        self.log.push_front(Entry {
                            at: now,
                            pin: i,
                            pin_cfg: new,
                            event,
                        });
                    }
                }
            }
            self.applied.pins = next_pins;
            self.draft.pins = next_pins;
            self.applied.poll = self.draft.poll.clone();
            self.applied.every_poll = self.draft.every_poll;
            self.applied.bitmap = self.draft.bitmap;
        }
        self.log.truncate(LOG_MAX);
    }

    pub fn note_error(&mut self, msg: String) {
        self.polling = false;
        self.last_error = Some(msg);
    }

    pub fn begin_poll(&mut self, now: Duration) -> bool {
        if !self.is_hw() || self.polling || self.last_error.is_some() || now < self.poll_next {
            return false;
        }
        let ms = parse_num(&self.draft.poll, 1, 10_000, "")
            .unwrap_or(100)
            .max(50);
        self.polling = true;
        self.poll_next = now + Duration::from_millis(u64::from(ms));
        true
    }

    pub fn end_poll(&mut self) {
        self.polling = false;
    }

    pub fn footer_note(&self) -> &'static str {
        match &self.phase {
            Phase::Connected(_) => "GPIO · 真实 USB 8 路引脚",
            Phase::Unsupported => "GPIO · 当前固件不支持 GPIO",
            Phase::Demo => "GPIO · 模拟电平，未经 USB",
        }
    }

    fn build_hw_config(&self, caps: &GpioCaps) -> GpioConfig {
        let changed = self.pending();
        let mut apply_mask = 0u32;
        if changed.is_empty() {
            apply_mask = caps.valid_mask;
        } else {
            for i in changed {
                apply_mask |= 1u32 << i;
            }
            apply_mask &= caps.valid_mask;
        }
        let mut dir_mask = 0u32;
        let mut out_mask = 0u32;
        let mut pull_up_mask = 0u32;
        let mut pull_down_mask = 0u32;
        for i in 0..PINS {
            let bit = 1u32 << i;
            if apply_mask & bit == 0 {
                continue;
            }
            let pin = self.draft.pins[i];
            if pin.output {
                dir_mask |= bit;
                if pin.high {
                    out_mask |= bit;
                }
            }
            match pin.pull {
                Pull::Up if caps.supports_pull_up => pull_up_mask |= bit,
                Pull::Down if caps.supports_pull_down => pull_down_mask |= bit,
                _ => {}
            }
        }
        GpioConfig {
            apply_mask,
            dir_mask,
            out_mask,
            pull_up_mask,
            pull_down_mask,
        }
    }

    fn pending(&self) -> Vec<usize> {
        (0..PINS)
            .filter(|&i| self.draft.pins[i] != self.applied.pins[i])
            .collect()
    }

    /// Take the drafts as applied in Demo mode and log one row per changed pin.
    fn apply(&mut self, at: Duration) -> usize {
        let changed = self.pending();
        for &i in &changed {
            let (old, new) = (self.applied.pins[i], self.draft.pins[i]);
            let event = diff_text(old, new, &PULLS_DEMO);
            self.log.push_front(Entry {
                at,
                pin: i,
                pin_cfg: new,
                event,
            });
        }
        self.log.truncate(LOG_MAX);
        self.applied = self.draft.clone();
        changed.len()
    }
}

pub fn page(ui: &mut egui::Ui, g: &mut Gpio, cx: Ctx) -> Option<GpioCmd> {
    let mut cmd = None;
    let hw_caps = match &g.phase {
        Phase::Connected(c) => Some(c.clone()),
        _ => None,
    };
    let (badge, subtitle) = match &g.phase {
        Phase::Connected(_) => (
            ("真实硬件", Tone::Green),
            "集中查看 HPM6360 J28 8 路 GPIO 状态与设定，经 USB 读写真实引脚电平。",
        ),
        Phase::Unsupported => (
            ("不支持", Tone::Red),
            "当前连接的设备固件未开启 GPIO 命令，升级固件后可使用真实引脚控制。",
        ),
        Phase::Demo => (
            local::badge(None),
            "集中查看输入状态与输出设定，按组应用引脚配置。以下为演示数据，不经 USB。",
        ),
    };
    widgets::page_head(ui, "GPIO 引脚控制", Some(badge), subtitle, |ui| {
        let n = g.pending().len();
        let text = if n > 0 {
            format!("应用引脚配置（{n}）")
        } else {
            "应用引脚配置".to_owned()
        };
        let can_apply = match &g.phase {
            Phase::Demo => n > 0,
            Phase::Connected(_) => !cx.busy,
            Phase::Unsupported => false,
        };
        if widgets::ink_button(ui, can_apply, &text).clicked() {
            if let Some(caps) = &hw_caps {
                cmd = Some(GpioCmd::Config(g.build_hw_config(caps)));
            } else {
                g.apply(cx.now);
            }
        }
        if hw_caps.is_some() && widgets::quiet_button(ui, !cx.busy, "恢复默认").clicked() {
            cmd = Some(GpioCmd::Reset);
        }
        g.saved.button(ui, &g.draft, cx.now);
    });
    ui.add_space(4.0);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            widgets::work_columns(ui, g, 264.0, 760.0, config, |ui, g| {
                summary(ui, g);
                ui.add_space(12.0);
                pins(ui, g, cx.busy);
                ui.add_space(14.0);
                log(ui, g);
            });
        });
    cmd
}

fn config(ui: &mut egui::Ui, g: &mut Gpio) {
    let t = theme::of(ui);
    let is_hw = g.is_hw();
    let pulls = if is_hw { &PULLS_HW } else { &PULLS_DEMO };
    let groups = if is_hw { &GROUPS_HW } else { &GROUPS_DEMO };
    widgets::panel(
        ui,
        "接口配置",
        |ui| {
            let (tag, tone) = if is_hw {
                ("USB GPIO", Tone::Green)
            } else {
                ("GPIO", Tone::Neutral)
            };
            widgets::badge(ui, tag, tone);
        },
        |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            let c = &mut g.draft;
            widgets::field_row(ui, "引脚组", false, |ui| {
                widgets::pick(ui, &mut c.group, groups);
            });
            widgets::field_row(ui, "当前引脚", false, |ui| {
                widgets::pick(ui, &mut g.current, &PIN_NAMES);
            });
            let pin = &mut c.pins[g.current];
            widgets::field_row(ui, "方向", false, |ui| {
                widgets::pick(ui, &mut pin.output, &DIRS);
            });
            widgets::field_row(ui, "输出设定", false, |ui| {
                if pin.output {
                    widgets::pick(ui, &mut pin.high, &LEVELS);
                } else {
                    ui.label(egui::RichText::new("— 输入引脚").size(12.0).color(t.muted));
                }
            });
            widgets::field_row(ui, "上下拉", false, |ui| {
                widgets::pick(ui, &mut pin.pull, pulls);
            });
            widgets::disclosure(ui, &mut g.advanced, "高级参数", 3);
            widgets::hairline(ui);
            if g.advanced {
                widgets::field_row(ui, "轮询周期", false, |ui| {
                    widgets::unit_edit(ui, &mut c.poll, "20", "ms");
                });
                widgets::field_row(ui, "事件记录", false, |ui| {
                    widgets::pick(ui, &mut c.every_poll, &EVENTS);
                });
                widgets::field_row(ui, "显示格式", true, |ui| {
                    widgets::pick(ui, &mut c.bitmap, &VIEWS);
                });
                if let Err(e) = parse_num(&c.poll, 1, 10_000, "轮询周期") {
                    widgets::error(ui, &e);
                }
            }
            if let Some(err) = &g.last_error {
                widgets::error(ui, err);
            }
            g.saved.foot(ui, &mut g.draft);
        },
    );
    ui.add_space(8.0);
    widgets::note(ui, "输出设定与读回电平分开显示，避免混淆。");
    if is_hw {
        widgets::note(
            ui,
            "真实 USB 模式下使用 J28 8 路引脚（D0-D7）；错误出现后轮询暂停，需重新应用或重连。",
        );
    } else {
        widgets::note(
            ui,
            "示例引脚数量不代表设备能力；未连真实 USB 设备时显示本地模拟电平。",
        );
    }
}

fn summary(ui: &mut egui::Ui, g: &Gpio) {
    let c = &g.applied;
    let outputs = c.pins.iter().filter(|p| p.output).count();
    let high = (0..PINS).filter(|&i| g.read_level(i)).count();
    let strip_tag = match &g.phase {
        Phase::Connected(_) => "真实读回",
        Phase::Unsupported => "设备不支持",
        Phase::Demo => "模拟电平",
    };
    widgets::summary_strip(
        ui,
        &[
            ("输入", format!("{} 路", PINS - outputs)),
            ("输出", format!("{outputs} 路")),
            ("读回高电平", format!("{high} 路")),
            ("输出位图", format!("0x{:02X}", c.out_bits())),
        ],
        strip_tag,
    );
}

fn pins(ui: &mut egui::Ui, g: &mut Gpio, busy: bool) {
    let pending = g.pending().len();
    let (badge, tone) = match &g.phase {
        Phase::Connected(_) => ("真实电平", Tone::Green),
        Phase::Unsupported => ("不支持", Tone::Red),
        Phase::Demo => ("模拟电平", Tone::Neutral),
    };
    widgets::panel(
        ui,
        "引脚状态",
        |ui| {
            widgets::badge(ui, badge, tone);
        },
        |ui| {
            if g.draft.bitmap {
                bitmap(ui, g, busy);
            } else {
                for output in [false, true] {
                    let idx: Vec<usize> = (0..PINS)
                        .filter(|&i| g.draft.pins[i].output == output)
                        .collect();
                    let name = if output { "输出" } else { "输入" };
                    widgets::group_title(ui, &format!("{name} · {} 路", idx.len()));
                    if idx.is_empty() {
                        widgets::muted(ui, "无");
                        continue;
                    }
                    for row in idx.chunks(4) {
                        ui.columns(4, |cols| {
                            for (col, &i) in cols.iter_mut().zip(row) {
                                card(col, g, i, busy);
                            }
                        });
                    }
                }
            }
            let right = if pending > 0 {
                format!("{pending} 个引脚待应用")
            } else {
                "设定已全部应用".to_owned()
            };
            widgets::table_foot(ui, "输出卡片点击切换设定 · 读回在应用后更新", &right);
        },
    );
}

/// One pin: name, the big level, what it is, and the read-back voltage.
fn card(ui: &mut egui::Ui, g: &mut Gpio, i: usize, busy: bool) {
    let t = theme::of(ui);
    let pin = g.draft.pins[i];
    let applied = g.applied.pins[i];
    let changed = pin != applied;
    let read = g.read_level(i);
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 96.0), egui::Sense::click());
    let selected = g.current == i;
    let level = if pin.output { pin.high } else { read };
    let radius = egui::CornerRadius::same(10);
    let fill = if level { t.sel } else { t.card2 };
    let p = ui.painter();
    p.rect_filled(rect, radius, if resp.hovered() { t.pill } else { fill });
    let edge = if selected {
        egui::Stroke::new(1.5, t.accent)
    } else {
        egui::Stroke::new(1.0, t.line)
    };
    p.rect_stroke(rect, radius, edge, egui::StrokeKind::Inside);
    let x = rect.left() + 12.0;
    let dim = if pin.output { t.fg } else { t.fg2 };
    let title = if g.is_hw() {
        EVK_PINS[i].to_owned()
    } else {
        format!("GPIO D{i}")
    };
    p.text(
        egui::pos2(x, rect.top() + 14.0),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(12.0),
        t.muted,
    );
    p.text(
        egui::pos2(x, rect.top() + 38.0),
        egui::Align2::LEFT_CENTER,
        if level { "HIGH" } else { "LOW" },
        egui::FontId::monospace(19.0),
        dim,
    );
    let what = if pin.output {
        "输出设定 · 点击切换"
    } else {
        "输入读回 · 仅查看"
    };
    p.text(
        egui::pos2(x, rect.top() + 62.0),
        egui::Align2::LEFT_CENTER,
        what,
        egui::FontId::proportional(11.0),
        t.muted,
    );
    let volts = format!("读回 {}", if read { "3.3 V" } else { "0.0 V" });
    p.text(
        egui::pos2(x, rect.top() + 81.0),
        egui::Align2::LEFT_CENTER,
        volts,
        egui::FontId::monospace(10.5),
        t.green,
    );
    if changed {
        p.text(
            egui::pos2(rect.right() - 10.0, rect.top() + 14.0),
            egui::Align2::RIGHT_CENTER,
            "待应用",
            egui::FontId::proportional(10.5),
            t.amber,
        );
    }
    if resp.clicked() && !busy {
        g.current = i;
        if pin.output {
            g.draft.pins[i].high = !pin.high;
        }
    }
}

/// D7-D0 as a strip of bits: draft output levels, then what reads back.
fn bitmap(ui: &mut egui::Ui, g: &mut Gpio, busy: bool) {
    let t = theme::of(ui);
    for (name, bits) in [
        ("输出设定", g.draft.out_bits()),
        (
            "读回电平",
            (0..PINS).fold(0u8, |a, i| a | (u8::from(g.read_level(i)) << i)),
        ),
    ] {
        ui.horizontal(|ui| {
            ui.add_sized(
                [64.0, 24.0],
                egui::Label::new(egui::RichText::new(name).size(12.0).color(t.muted)),
            );
            for i in (0..PINS).rev() {
                let on = (bits >> i) & 1 == 1;
                let output = g.draft.pins[i].output;
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::click());
                let (fg, bg) = if on {
                    (t.accent, t.accent_soft)
                } else {
                    (t.fg2, t.card2)
                };
                ui.painter()
                    .rect_filled(rect, egui::CornerRadius::same(6), bg);
                if g.current == i {
                    ui.painter().rect_stroke(
                        rect,
                        egui::CornerRadius::same(6),
                        egui::Stroke::new(1.0, t.accent),
                        egui::StrokeKind::Inside,
                    );
                }
                ui.painter().text(
                    rect.center() - egui::vec2(0.0, 7.0),
                    egui::Align2::CENTER_CENTER,
                    format!("D{i}"),
                    egui::FontId::proportional(10.0),
                    t.muted,
                );
                ui.painter().text(
                    rect.center() + egui::vec2(0.0, 7.0),
                    egui::Align2::CENTER_CENTER,
                    if output || name == "读回电平" {
                        u8::from(on).to_string()
                    } else {
                        "—".into()
                    },
                    egui::FontId::monospace(12.0),
                    fg,
                );
                if resp.clicked() && !busy {
                    g.current = i;
                    if name == "输出设定" && output {
                        g.draft.pins[i].high = !g.draft.pins[i].high;
                    }
                }
            }
            ui.label(
                egui::RichText::new(format!("0x{bits:02X}"))
                    .monospace()
                    .color(t.fg),
            );
        });
    }
}

fn log(ui: &mut egui::Ui, g: &mut Gpio) {
    let t = theme::of(ui);
    let count = g.log.len();
    let mut clear = false;
    let source = if g.is_hw() {
        format!("{count} 条 · 真实日志")
    } else {
        format!("{count} 条 · 本地日志")
    };
    widgets::panel(
        ui,
        "应用记录",
        |ui| {
            if widgets::quiet_button(ui, count > 0, "清空").clicked() {
                clear = true;
            }
            widgets::muted(ui, &source);
        },
        |ui| {
            if g.log.is_empty() {
                ui.label(
                    egui::RichText::new("还没有记录。改动引脚后点应用引脚配置，记录显示在这里。")
                        .color(t.muted),
                );
                return;
            }
            let table = Table {
                widths: &[84.0, 44.0, 52.0, 70.0, 0.0],
            };
            table.header(ui, &["时间", "引脚", "方向", "输出设定", "事件"]);
            egui::ScrollArea::vertical()
                .id_salt("gpio_log")
                .max_height(200.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for e in &g.log {
                        let out = if e.pin_cfg.output {
                            label(&LEVELS, e.pin_cfg.high)
                        } else {
                            "—"
                        };
                        let cells = [
                            (clock(e.at), t.muted, true),
                            (format!("D{}", e.pin), t.fg, true),
                            (label(&DIRS, e.pin_cfg.output).to_owned(), t.fg, false),
                            (out.to_owned(), t.fg2, false),
                            (e.event.clone(), t.fg2, false),
                        ];
                        table.row(ui, &cells, false);
                    }
                });
            widgets::table_foot(ui, "最新在上", &format!("最多 {LOG_MAX} 条"));
        },
    );
    if clear {
        g.log.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps() -> GpioCaps {
        GpioCaps {
            version: 1,
            pin_count: 8,
            supports_pull_up: true,
            supports_pull_down: true,
            valid_mask: 0xFF,
        }
    }

    fn state(dir_mask: u32, out_mask: u32, in_mask: u32) -> GpioState {
        GpioState {
            version: 1,
            pin_count: 8,
            dir_mask,
            out_mask,
            in_mask,
            pull_up_mask: 0,
            pull_down_mask: 0,
        }
    }

    #[test]
    fn default_matches_the_design() {
        let c = Config::default();
        assert_eq!(c.out_bits(), 0b0101_0000);
        let read: Vec<bool> = (0..PINS).map(|i| c.read(i)).collect();
        assert_eq!(read, [false, true, false, true, true, false, true, false]);
    }

    #[test]
    fn apply_logs_each_changed_pin() {
        let mut g = Gpio::default();
        assert!(g.pending().is_empty());
        g.draft.pins[5].high = true;
        g.draft.pins[0].output = true;
        assert_eq!(g.pending(), vec![0, 5]);
        // the read-back follows only once applied
        assert!(!g.applied.read(5));
        assert_eq!(g.apply(Duration::ZERO), 2);
        assert!(g.applied.read(5));
        assert!(g.pending().is_empty());
        assert_eq!(g.log[0].event, "输出 → 高电平");
        assert_eq!(g.log[1].event, "方向 → 输出，输出 → 低电平");
    }

    #[test]
    fn hw_connection_tracks_real_readback_and_stops_poll_on_error() {
        let mut g = Gpio::default();
        g.sync_connection(true, false, Some(caps()), Some(state(0, 0, 0b0000_0001)));
        assert!(g.read_level(0));
        assert!(!g.read_level(1));

        g.draft.pins[2].output = true;
        g.draft.pins[2].high = true;
        g.draft.pins[3].pull = Pull::Up;
        let hw = g.build_hw_config(&caps());
        assert_eq!(hw.apply_mask, 0b0000_1100);
        assert_eq!(hw.dir_mask, 0b0000_0100);
        assert_eq!(hw.out_mask, 0b0000_0100);
        assert_eq!(hw.pull_up_mask, 0b0000_1000);

        g.apply_hw_state(
            &GpioState {
                pull_up_mask: 0b0000_1000,
                ..state(0b0000_0100, 0b0000_0100, 0b0000_1100)
            },
            Duration::from_millis(10),
            false,
        );
        assert!(g.read_level(2));
        assert!(g.begin_poll(Duration::from_secs(1)));
        g.note_error("USB timeout".into());
        assert!(!g.begin_poll(Duration::from_secs(2)));
    }
}
