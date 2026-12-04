//! Dedicated PZ06 INT-triggered I2C auto-read and in-app touch panel visualizer
//! (display and interaction stay inside the GUI window; never acts as USB HID).

use std::collections::VecDeque;
use std::time::Duration;

use eframe::egui;
use usb_i2c::control::PortRole;
use usb_i2c::i2c_int::{
    I2cIntCaps, I2cIntConfig, I2cIntReadResult, I2cIntRecord, I2cIntStatus, IntEdge, IntPull,
    I2C_INT_MAX_POST_WRITE, I2C_INT_MAX_READ, I2C_INT_MAX_WRITE,
};
use usb_i2c::proto::Capabilities;
use usb_i2c::sequence::{format_hex, parse_addr_str, parse_hex_bytes};
use usb_i2c::touch::{
    decode_touch_frame, format_csv_rows, CustomTouchLayout, TouchEventKind, TouchFrame, TouchPoint,
    TouchPreset,
};

use super::Ctx;
use crate::local::parse_num;
use crate::theme;
use crate::widgets::{self, Tone};

const LOG_MAX: usize = 200;
const POLL_INTERVAL: Duration = Duration::from_millis(50);
const MAX_ACTIVE_STROKES_FINISHED: usize = 12;
const MAX_PERSIST_STROKES_FINISHED: usize = 256;
const MAX_POINTS_PER_STROKE: usize = 512;
const MAX_TOTAL_STROKE_POINTS: usize = 4096;
const RATE_WINDOW_LEN: usize = 64;
const RATE_WINDOW_SPAN_US: u64 = 1_500_000;

const PANEL_SIZE_PRESETS: [(u16, u16, &str); 8] = [
    (240, 240, "240×240"),
    (320, 240, "320×240"),
    (480, 320, "480×320"),
    (800, 480, "800×480"),
    (1024, 600, "1024×600"),
    (1280, 720, "1280×720"),
    (1920, 720, "1920×720"),
    (480, 800, "480×800"),
];

pub enum IntTouchCmd {
    Start(I2cIntConfig),
    Stop,
    Clear,
    OpenTouchPanel,
}

pub enum TouchPageAction {
    Cmd(IntTouchCmd),
    OpenI2cDetail,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MappedPoint {
    pub mapped_x: f32,
    pub mapped_y: f32,
    pub clamped_x: f32,
    pub clamped_y: f32,
    pub out_of_bounds: bool,
}

pub fn map_point(
    raw_x: u16,
    raw_y: u16,
    panel_w: u16,
    panel_h: u16,
    swap_xy: bool,
    invert_x: bool,
    invert_y: bool,
) -> MappedPoint {
    let w = f32::from(panel_w.max(1));
    let h = f32::from(panel_h.max(1));
    let (sx, sy) = if swap_xy {
        (f32::from(raw_y), f32::from(raw_x))
    } else {
        (f32::from(raw_x), f32::from(raw_y))
    };
    let out_of_bounds = sx > w || sy > h;
    let cx = sx.clamp(0.0, w);
    let cy = sy.clamp(0.0, h);
    let mx = if invert_x { w - cx } else { cx };
    let my = if invert_y { h - cy } else { cy };
    MappedPoint {
        mapped_x: if invert_x { w - sx } else { sx },
        mapped_y: if invert_y { h - sy } else { sy },
        clamped_x: mx,
        clamped_y: my,
        out_of_bounds,
    }
}

pub fn fit_panel_rect(outer: egui::Rect, panel_w: u16, panel_h: u16) -> egui::Rect {
    let ow = outer.width().max(1.0);
    let oh = outer.height().max(1.0);
    let aspect = (f32::from(panel_w.max(1)) / f32::from(panel_h.max(1))).clamp(0.05, 20.0);
    let (rw, rh) = if ow / oh > aspect {
        (oh * aspect, oh)
    } else {
        (ow, ow / aspect)
    };
    egui::Rect::from_center_size(outer.center(), egui::vec2(rw.max(1.0), rh.max(1.0)))
}

#[derive(Clone, Debug)]
struct TouchLogRow {
    seq: u32,
    timestamp_us: u64,
    status: u8,
    trigger_flags: u8,
    raw: Vec<u8>,
    frame: Option<TouchFrame>,
    points_text: String,
    raw_hex: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TouchStroke {
    id: u8,
    points: Vec<(u16, u16)>,
}

pub struct IntTouchPanel {
    capabilities: Capabilities,
    offline: bool,
    caps: Option<I2cIntCaps>,
    role: Option<PortRole>,
    role_required: bool,

    preset: TouchPreset,
    edge: IntEdge,
    pull: IntPull,
    slave_addr: String,
    speed_hz: String,
    write_hex: String,
    read_len: String,
    post_write_hex: String,
    min_interval_us: String,
    initial_read: bool,
    canvas_w: String,
    canvas_h: String,

    swap_xy: bool,
    invert_x: bool,
    invert_y: bool,
    show_crosshair: bool,
    show_grid: bool,
    persist_strokes: bool,

    custom_enabled: bool,
    custom_x_off: String,
    custom_y_off: String,
    custom_big_endian: bool,
    custom_x_mask: String,
    custom_y_mask: String,
    custom_touch_off: String,
    custom_touch_mask: String,

    armed: bool,
    status: Option<I2cIntStatus>,
    poll_inflight: bool,
    poll_next: Duration,
    note: Option<(String, Tone)>,

    latest_points: Vec<TouchPoint>,
    latest_gesture: Option<u8>,
    active_strokes: Vec<TouchStroke>,
    finished_strokes: VecDeque<TouchStroke>,
    sample_timestamps_us: VecDeque<u64>,
    oob_count: u32,
    last_oob_text: Option<String>,
    log: VecDeque<TouchLogRow>,
}

impl Default for IntTouchPanel {
    fn default() -> Self {
        let mut p = Self {
            capabilities: Capabilities::legacy(),
            offline: false,
            caps: None,
            role: None,
            role_required: false,
            preset: TouchPreset::Gt911,
            edge: IntEdge::Falling,
            pull: IntPull::Up,
            slave_addr: "0x5d".into(),
            speed_hz: "400000".into(),
            write_hex: "81 4E".into(),
            read_len: "41".into(),
            post_write_hex: "81 4E 00".into(),
            min_interval_us: "1000".into(),
            initial_read: true,
            canvas_w: "800".into(),
            canvas_h: "480".into(),
            swap_xy: false,
            invert_x: false,
            invert_y: false,
            show_crosshair: true,
            show_grid: true,
            persist_strokes: false,
            custom_enabled: true,
            custom_x_off: "1".into(),
            custom_y_off: "3".into(),
            custom_big_endian: false,
            custom_x_mask: "0x0FFF".into(),
            custom_y_mask: "0x0FFF".into(),
            custom_touch_off: "0".into(),
            custom_touch_mask: "0x0F".into(),
            armed: false,
            status: None,
            poll_inflight: false,
            poll_next: Duration::ZERO,
            note: None,
            latest_points: Vec::new(),
            latest_gesture: None,
            active_strokes: Vec::new(),
            finished_strokes: VecDeque::new(),
            sample_timestamps_us: VecDeque::new(),
            oob_count: 0,
            last_oob_text: None,
            log: VecDeque::new(),
        };
        p.apply_preset(TouchPreset::Gt911);
        p
    }
}

impl IntTouchPanel {
    pub fn armed(&self) -> bool {
        self.armed
    }

    pub fn set_connection(&mut self, caps: &Capabilities, offline: bool) {
        self.capabilities = caps.clone();
        self.offline = offline;
        self.armed = false;
        self.status = None;
        self.poll_inflight = false;
        self.poll_next = Duration::ZERO;
    }

    pub fn set_i2c_int_caps(&mut self, caps: Option<I2cIntCaps>) {
        self.caps = caps;
    }

    pub fn set_role(&mut self, port: u8, role: Option<PortRole>, required: bool) {
        if port == 0 {
            self.role = role;
            self.role_required = required;
        }
    }

    pub fn disconnected(&mut self) {
        self.caps = None;
        self.armed = false;
        self.status = None;
        self.poll_inflight = false;
        self.role = None;
        self.role_required = false;
        self.active_strokes.clear();
        self.sample_timestamps_us.clear();
    }

    pub fn begin_poll(&mut self, now: Duration) -> bool {
        if !self.armed || self.poll_inflight || now < self.poll_next {
            return false;
        }
        self.poll_inflight = true;
        self.poll_next = now + POLL_INTERVAL;
        true
    }

    pub fn end_poll(&mut self) {
        self.poll_inflight = false;
    }

    pub fn note_configured(&mut self, st: I2cIntStatus) {
        self.armed = st.armed;
        self.status = Some(st);
        self.poll_next = Duration::ZERO;
        if self.armed {
            self.active_strokes.clear();
            self.sample_timestamps_us.clear();
            self.note = Some(("INT 自动读取已启用".into(), Tone::Green));
        } else {
            self.finalize_all_active_strokes();
            self.note = Some(("INT 自动读取已停止".into(), Tone::Neutral));
        }
    }

    pub fn note_poll(&mut self, st: I2cIntStatus, read: I2cIntReadResult) {
        self.armed = st.armed;
        self.status = Some(st);
        let custom = self.parse_custom_layout().ok();
        for rec in read.records {
            self.ingest_record(rec, custom.as_ref());
        }
    }

    pub fn clear_strokes(&mut self) {
        self.latest_points.clear();
        self.latest_gesture = None;
        self.active_strokes.clear();
        self.finished_strokes.clear();
        self.oob_count = 0;
        self.last_oob_text = None;
    }

    pub fn note_cleared(&mut self) {
        self.log.clear();
        self.clear_strokes();
        self.sample_timestamps_us.clear();
        if let Some(st) = &mut self.status {
            st.irq_count = 0;
            st.completed_count = 0;
            st.error_count = 0;
            st.dropped_count = 0;
            st.queued_records = 0;
            st.queued_bytes = 0;
        }
        self.note = Some(("INT 记录已清空".into(), Tone::Neutral));
    }

    pub fn note_error(&mut self, msg: String) {
        self.note = Some((msg, Tone::Red));
    }

    pub fn report_rate_hz(&self) -> Option<f32> {
        if self.sample_timestamps_us.len() < 2 {
            return None;
        }
        let first = *self.sample_timestamps_us.front()?;
        let last = *self.sample_timestamps_us.back()?;
        let span = last.saturating_sub(first);
        if span == 0 {
            return None;
        }
        let samples = (self.sample_timestamps_us.len() - 1) as f64;
        Some((samples * 1_000_000.0 / (span as f64)) as f32)
    }

    fn apply_preset(&mut self, preset: TouchPreset) {
        self.preset = preset;
        let cfg = preset.default_config();
        let (w, h) = preset.default_resolution();
        self.edge = cfg.edge;
        self.pull = cfg.pull;
        self.slave_addr = format!("0x{:02x}", cfg.slave_addr);
        self.speed_hz = cfg.speed_hz.to_string();
        self.write_hex = format_hex(&cfg.write_data);
        self.read_len = cfg.read_len.to_string();
        self.post_write_hex = format_hex(&cfg.post_write_data);
        self.min_interval_us = cfg.min_interval_us.to_string();
        self.initial_read = cfg.initial_read;
        self.canvas_w = w.to_string();
        self.canvas_h = h.to_string();
    }

    fn finish_stroke(&mut self, stroke: TouchStroke) {
        if stroke.points.is_empty() {
            return;
        }
        self.finished_strokes.push_back(stroke);
        self.trim_finished_strokes();
    }

    fn trim_finished_strokes(&mut self) {
        let cap = if self.persist_strokes {
            MAX_PERSIST_STROKES_FINISHED
        } else {
            MAX_ACTIVE_STROKES_FINISHED
        };
        while self.finished_strokes.len() > cap {
            self.finished_strokes.pop_front();
        }
        let mut total_pts: usize = self
            .active_strokes
            .iter()
            .map(|s| s.points.len())
            .sum::<usize>()
            + self
                .finished_strokes
                .iter()
                .map(|s| s.points.len())
                .sum::<usize>();
        while total_pts > MAX_TOTAL_STROKE_POINTS && !self.finished_strokes.is_empty() {
            if let Some(removed) = self.finished_strokes.pop_front() {
                total_pts = total_pts.saturating_sub(removed.points.len());
            }
        }
    }

    fn finalize_all_active_strokes(&mut self) {
        let remaining = std::mem::take(&mut self.active_strokes);
        for s in remaining {
            self.finish_stroke(s);
        }
    }

    fn push_sample_timestamp(&mut self, ts_us: u64) {
        if self
            .sample_timestamps_us
            .back()
            .is_some_and(|&prev| ts_us < prev)
        {
            self.sample_timestamps_us.clear();
        }
        if self.sample_timestamps_us.len() >= RATE_WINDOW_LEN {
            self.sample_timestamps_us.pop_front();
        }
        self.sample_timestamps_us.push_back(ts_us);
        while let Some(&front) = self.sample_timestamps_us.front() {
            if ts_us.saturating_sub(front) > RATE_WINDOW_SPAN_US
                && self.sample_timestamps_us.len() > 2
            {
                self.sample_timestamps_us.pop_front();
            } else {
                break;
            }
        }
    }

    fn ingest_record(&mut self, rec: I2cIntRecord, custom: Option<&CustomTouchLayout>) {
        let frame = if rec.is_ok() || rec.post_write_failed() {
            decode_touch_frame(self.preset, custom, &rec.data)
                .ok()
                .flatten()
        } else {
            None
        };
        if let Some(f) = &frame {
            self.push_sample_timestamp(rec.timestamp_us);
            self.latest_gesture = f.gesture;
            if f.ready != Some(false) {
                self.latest_points = f.points.clone();
                let mut touched_ids = Vec::with_capacity(f.points.len());
                let (res_w, res_h) = self.canvas_resolution();
                for pt in &f.points {
                    let mapped = map_point(
                        pt.x,
                        pt.y,
                        res_w,
                        res_h,
                        self.swap_xy,
                        self.invert_x,
                        self.invert_y,
                    );
                    if mapped.out_of_bounds {
                        self.oob_count = self.oob_count.saturating_add(1);
                        self.last_oob_text =
                            Some(format!("#{} ({},{}) > ({res_w},{res_h})", pt.id, pt.x, pt.y));
                    }
                    if pt.event == TouchEventKind::LiftUp {
                        if let Some(idx) = self.active_strokes.iter().position(|s| s.id == pt.id) {
                            let stroke = self.active_strokes.remove(idx);
                            self.finish_stroke(stroke);
                        }
                        continue;
                    }
                    touched_ids.push(pt.id);
                    if let Some(stroke) = self.active_strokes.iter_mut().find(|s| s.id == pt.id) {
                        if stroke.points.last().copied() != Some((pt.x, pt.y)) {
                            if stroke.points.len() >= MAX_POINTS_PER_STROKE {
                                let split = TouchStroke {
                                    id: stroke.id,
                                    points: std::mem::take(&mut stroke.points),
                                };
                                stroke.points.push((pt.x, pt.y));
                                self.finish_stroke(split);
                            } else {
                                stroke.points.push((pt.x, pt.y));
                            }
                        }
                    } else {
                        self.active_strokes.push(TouchStroke {
                            id: pt.id,
                            points: vec![(pt.x, pt.y)],
                        });
                    }
                }
                let mut i = 0;
                while i < self.active_strokes.len() {
                    if touched_ids.contains(&self.active_strokes[i].id) {
                        i += 1;
                    } else {
                        let lifted = self.active_strokes.remove(i);
                        self.finish_stroke(lifted);
                    }
                }
                self.trim_finished_strokes();
            }
        }
        let points_text = match &frame {
            Some(f) if !f.points.is_empty() => f
                .points
                .iter()
                .map(|p| format!("#{}({},{})", p.id, p.x, p.y))
                .collect::<Vec<_>>()
                .join(" "),
            Some(f) if f.ready == Some(false) => "未就绪".into(),
            Some(_) => "无点位".into(),
            None => "-".into(),
        };
        let raw_hex = format_hex(&rec.data);
        if self.log.len() >= LOG_MAX {
            self.log.pop_front();
        }
        self.log.push_back(TouchLogRow {
            seq: rec.seq,
            timestamp_us: rec.timestamp_us,
            status: rec.status,
            trigger_flags: rec.trigger_flags,
            raw: rec.data,
            frame,
            points_text,
            raw_hex,
        });
    }

    fn parse_u16_hex_or_dec(s: &str, name: &str) -> Result<u16, String> {
        let trimmed = s.trim();
        let val = if let Some(h) = trimmed
            .strip_prefix("0x")
            .or_else(|| trimmed.strip_prefix("0X"))
        {
            u16::from_str_radix(h, 16).map_err(|_| format!("{name} 格式错误"))?
        } else {
            trimmed
                .parse::<u16>()
                .map_err(|_| format!("{name} 格式错误"))?
        };
        Ok(val)
    }

    fn parse_custom_layout(&self) -> Result<CustomTouchLayout, String> {
        let x_offset = parse_num(&self.custom_x_off, 0, 254, "X 偏移")? as u8;
        let y_offset = parse_num(&self.custom_y_off, 0, 254, "Y 偏移")? as u8;
        let x_mask = Self::parse_u16_hex_or_dec(&self.custom_x_mask, "X 掩码")?;
        let y_mask = Self::parse_u16_hex_or_dec(&self.custom_y_mask, "Y 掩码")?;
        let touch_offset = if self.custom_touch_off.trim().is_empty() {
            None
        } else {
            Some(parse_num(&self.custom_touch_off, 0, 255, "点数偏移")? as u8)
        };
        let touch_mask = Self::parse_u16_hex_or_dec(&self.custom_touch_mask, "点数掩码")? as u8;
        Ok(CustomTouchLayout {
            enabled: self.custom_enabled,
            x_offset,
            y_offset,
            big_endian: self.custom_big_endian,
            x_mask,
            y_mask,
            touch_offset,
            touch_mask,
        })
    }

    fn build_config(&self) -> Result<I2cIntConfig, String> {
        let addr = parse_addr_str(&self.slave_addr)?;
        let speed_hz = parse_num(
            &self.speed_hz,
            self.capabilities.min_speed_hz.max(10_000),
            self.capabilities.max_speed_hz.min(1_000_000),
            "速率",
        )?;
        let write_data = if self.write_hex.trim().is_empty() {
            Vec::new()
        } else {
            parse_hex_bytes(&self.write_hex)?
        };
        if write_data.len() > I2C_INT_MAX_WRITE {
            return Err(format!("写寄存器最多 {I2C_INT_MAX_WRITE} 字节"));
        }
        let read_len = parse_num(&self.read_len, 1, I2C_INT_MAX_READ as u32, "读长度")? as u16;
        let post_write_data = if self.post_write_hex.trim().is_empty() {
            Vec::new()
        } else {
            parse_hex_bytes(&self.post_write_hex)?
        };
        if post_write_data.len() > I2C_INT_MAX_POST_WRITE {
            return Err(format!("读后清标志最多 {I2C_INT_MAX_POST_WRITE} 字节"));
        }
        let min_interval_us = parse_num(&self.min_interval_us, 0, 10_000_000, "最小间隔")?;
        let cfg = I2cIntConfig {
            enable: true,
            edge: self.edge,
            pull: self.pull,
            slave_addr: addr,
            write_data,
            post_write_data,
            read_len,
            initial_read: self.initial_read,
            clear_on_arm: true,
            speed_hz,
            min_interval_us,
        };
        cfg.validate()?;
        Ok(cfg)
    }

    fn panel_size_error(&self) -> Option<String> {
        parse_num(&self.canvas_w, 32, 8192, "面板宽")
            .and_then(|_| parse_num(&self.canvas_h, 32, 8192, "面板高"))
            .err()
    }

    fn canvas_resolution(&self) -> (u16, u16) {
        let w = parse_num(&self.canvas_w, 32, 8192, "面板宽").unwrap_or(800) as u16;
        let h = parse_num(&self.canvas_h, 32, 8192, "面板高").unwrap_or(480) as u16;
        (w, h)
    }

    fn export_csv(&mut self) {
        let rows: Vec<_> = self
            .log
            .iter()
            .map(|r| {
                (
                    r.seq,
                    r.timestamp_us,
                    r.status,
                    r.trigger_flags,
                    r.raw.clone(),
                    r.frame.clone(),
                )
            })
            .collect();
        let text = format_csv_rows(&rows);
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name("i2c-int-touch.csv")
            .save_file()
        {
            match std::fs::write(&path, text) {
                Ok(_) => self.note = Some(("CSV 已导出".into(), Tone::Green)),
                Err(e) => self.note = Some((format!("导出失败：{e}"), Tone::Red)),
            }
        }
    }
}

fn event_label(ev: TouchEventKind) -> &'static str {
    match ev {
        TouchEventKind::PressDown => "按下",
        TouchEventKind::LiftUp => "释放",
        TouchEventKind::Contact => "接触",
        TouchEventKind::Unknown => "-",
    }
}

fn show_display_toggles(ui: &mut egui::Ui, st: &mut IntTouchPanel) {
    ui.checkbox(&mut st.swap_xy, "交换 X/Y");
    ui.checkbox(&mut st.invert_x, "X 镜像");
    ui.checkbox(&mut st.invert_y, "Y 镜像");
    ui.checkbox(&mut st.show_crosshair, "十字线");
    ui.checkbox(&mut st.show_grid, "参考格线");
    if ui.checkbox(&mut st.persist_strokes, "持续保留").changed() {
        st.trim_finished_strokes();
    }
}

fn show_live_badges(ui: &mut egui::Ui, st: &IntTouchPanel) {
    let (arm_txt, arm_tone) = if st.armed {
        ("已启用", Tone::Green)
    } else {
        ("待机", Tone::Neutral)
    };
    widgets::badge(ui, arm_txt, arm_tone);
    widgets::badge(
        ui,
        &format!("活动点数 {}", st.latest_points.len()),
        if st.latest_points.is_empty() {
            Tone::Neutral
        } else {
            Tone::Green
        },
    );
    if let Some(hz) = st.report_rate_hz() {
        widgets::badge(ui, &format!("报点率 {hz:.1} Hz"), Tone::Neutral);
    }
    if let Some(s) = &st.status {
        let level_txt = if s.pin_level { "高" } else { "低" };
        widgets::badge(ui, &format!("引脚电平 {level_txt}"), Tone::Neutral);
        widgets::badge(ui, &format!("中断 {}", s.irq_count), Tone::Neutral);
        widgets::badge(ui, &format!("成功 {}", s.completed_count), Tone::Green);
        widgets::badge(
            ui,
            &format!("错误 {}", s.error_count),
            if s.error_count > 0 {
                Tone::Red
            } else {
                Tone::Neutral
            },
        );
        widgets::badge(
            ui,
            &format!("丢帧 {}", s.dropped_count),
            if s.dropped_count > 0 {
                Tone::Amber
            } else {
                Tone::Neutral
            },
        );
        widgets::badge(ui, &format!("待读 {}", s.queued_records), Tone::Neutral);
    }
    if st.oob_count > 0 {
        widgets::badge(ui, &format!("越界 {}", st.oob_count), Tone::Red);
    }
    if let Some(g) = st.latest_gesture {
        widgets::badge(ui, &format!("0x{g:02X}"), Tone::Neutral);
    }
}

pub fn show(ui: &mut egui::Ui, st: &mut IntTouchPanel, cx: Ctx) -> Option<IntTouchCmd> {
    let mut cmd = None;
    let supported = st.caps.is_some();
    let master_ok = !st.role_required || st.role == Some(PortRole::Master);
    let can_arm = cx.connected && !cx.busy && supported && master_ok;

    widgets::section(ui, "预设器件", |ui| {
        ui.horizontal_wrapped(|ui| {
            let mut next_preset = st.preset;
            for p in TouchPreset::ALL {
                if ui
                    .add_enabled(!st.armed, egui::Button::selectable(next_preset == p, p.label()))
                    .clicked()
                {
                    next_preset = p;
                }
            }
            if next_preset != st.preset {
                st.apply_preset(next_preset);
            }
            if st.preset == TouchPreset::Gt911 {
                ui.separator();
                if widgets::quiet_button(ui, !st.armed, "0x5D").clicked() {
                    st.slave_addr = "0x5d".into();
                }
                if widgets::quiet_button(ui, !st.armed, "0x14").clicked() {
                    st.slave_addr = "0x14".into();
                }
            }
            if let Some(c) = &st.caps {
                ui.add_space(6.0);
                widgets::badge(ui, &format!("INT {}", c.pin_name), Tone::Neutral);
            }
            if st.offline {
                widgets::badge(ui, "离线模型", Tone::Amber);
            }
        });
    });

    ui.add_space(10.0);

    widgets::section(ui, "触发与 I2C 参数", |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label("触发方式");
            for (edge, label) in [
                (IntEdge::Falling, "高→低"),
                (IntEdge::Rising, "低→高"),
                (IntEdge::Both, "双边"),
            ] {
                if ui
                    .add_enabled(!st.armed, egui::Button::selectable(st.edge == edge, label))
                    .clicked()
                {
                    st.edge = edge;
                }
            }
            ui.add_space(8.0);
            ui.label("引脚上拉");
            for (pull, label) in [
                (IntPull::None, "无"),
                (IntPull::Up, "上拉"),
                (IntPull::Down, "下拉"),
            ] {
                if ui
                    .add_enabled(!st.armed, egui::Button::selectable(st.pull == pull, label))
                    .clicked()
                {
                    st.pull = pull;
                }
            }
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label("地址");
            ui.add_enabled(
                !st.armed,
                egui::TextEdit::singleline(&mut st.slave_addr).desired_width(54.0),
            );
            ui.label("速率 (Hz)");
            ui.add_enabled(
                !st.armed,
                egui::TextEdit::singleline(&mut st.speed_hz).desired_width(72.0),
            );
            ui.label("写寄存器 (HEX)");
            ui.add_enabled(
                !st.armed,
                egui::TextEdit::singleline(&mut st.write_hex).desired_width(88.0),
            );
            ui.label("读长度");
            ui.add_enabled(
                !st.armed,
                egui::TextEdit::singleline(&mut st.read_len).desired_width(48.0),
            );
            ui.label("读后清标志 (HEX)");
            ui.add_enabled(
                !st.armed,
                egui::TextEdit::singleline(&mut st.post_write_hex).desired_width(92.0),
            );
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label("最小间隔 (us)");
            ui.add_enabled(
                !st.armed,
                egui::TextEdit::singleline(&mut st.min_interval_us).desired_width(68.0),
            );
            ui.add_enabled(
                !st.armed,
                egui::Checkbox::new(&mut st.initial_read, "启动时先读一次"),
            );
            ui.label("面板宽");
            ui.add(egui::TextEdit::singleline(&mut st.canvas_w).desired_width(48.0));
            ui.label("× 面板高");
            ui.add(egui::TextEdit::singleline(&mut st.canvas_h).desired_width(48.0));
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            show_display_toggles(ui, st);
        });

        if st.preset == TouchPreset::Custom {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut st.custom_enabled, "启用解析");
                ui.label("X 偏移");
                ui.add(egui::TextEdit::singleline(&mut st.custom_x_off).desired_width(36.0));
                ui.label("Y 偏移");
                ui.add(egui::TextEdit::singleline(&mut st.custom_y_off).desired_width(36.0));
                ui.checkbox(&mut st.custom_big_endian, "大端");
                ui.label("X 掩码");
                ui.add(egui::TextEdit::singleline(&mut st.custom_x_mask).desired_width(60.0));
                ui.label("Y 掩码");
                ui.add(egui::TextEdit::singleline(&mut st.custom_y_mask).desired_width(60.0));
                ui.label("点数偏移");
                ui.add(egui::TextEdit::singleline(&mut st.custom_touch_off).desired_width(36.0));
                ui.label("点数掩码");
                ui.add(egui::TextEdit::singleline(&mut st.custom_touch_mask).desired_width(48.0));
            });
        }

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if !st.armed {
                if widgets::ink_button(ui, can_arm, "启动检测").clicked() {
                    match st.build_config() {
                        Ok(cfg) => cmd = Some(IntTouchCmd::Start(cfg)),
                        Err(e) => st.note = Some((e, Tone::Red)),
                    }
                }
            } else if widgets::ink_button(ui, cx.connected && !cx.busy, "停止").clicked() {
                cmd = Some(IntTouchCmd::Stop);
            }
            if widgets::action_button(ui, true, "清空连线").clicked() {
                st.clear_strokes();
            }
            if widgets::action_button(ui, cx.connected && !cx.busy && supported, "清空").clicked() {
                cmd = Some(IntTouchCmd::Clear);
            }
            if widgets::quiet_button(ui, !st.log.is_empty(), "导出 CSV").clicked() {
                st.export_csv();
            }

            if !cx.connected {
                widgets::badge(ui, "请先连接设备", Tone::Neutral);
            } else if !supported {
                widgets::badge(ui, "设备不支持", Tone::Red);
            } else if !master_ok {
                widgets::badge(ui, "需先设为 CH0 主机", Tone::Amber);
            }
            if let Some(err) = st.panel_size_error() {
                widgets::badge(ui, &err, Tone::Amber);
            }
            if let Some((msg, tone)) = &st.note {
                widgets::badge(ui, msg, *tone);
            }
        });
    });

    ui.add_space(10.0);

    widgets::section(ui, "实时状态", |ui| {
        ui.horizontal_wrapped(|ui| {
            show_live_badges(ui, st);
        });
    });

    ui.add_space(10.0);

    let (res_w, res_h) = st.canvas_resolution();
    widgets::panel(
        ui,
        "实时点位图",
        |ui| {
            if widgets::quiet_button(ui, true, "独立面板").clicked() {
                cmd = Some(IntTouchCmd::OpenTouchPanel);
            }
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(format!("{res_w}×{res_h} · 等比例"))
                    .size(11.5)
                    .color(ui.visuals().weak_text_color()),
            );
        },
        |ui| {
            paint_touch_canvas(ui, st, res_w, res_h, 260.0);
        },
    );

    ui.add_space(10.0);

    widgets::panel(
        ui,
        "事件记录",
        |ui| {
            ui.label(
                egui::RichText::new(format!("{} 条", st.log.len()))
                    .size(11.5)
                    .color(ui.visuals().weak_text_color()),
            );
        },
        |ui| {
            if st.log.is_empty() {
                ui.label(
                    egui::RichText::new("暂无事件记录")
                        .size(12.0)
                        .color(ui.visuals().weak_text_color()),
                );
                return;
            }
            egui::ScrollArea::vertical()
                .max_height(200.0)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for row in &st.log {
                        ui.horizontal(|ui| {
                            ui.monospace(format!("#{:04}", row.seq));
                            ui.monospace(format!("{:>9} us", row.timestamp_us));
                            let st_tone = if row.status == 0 {
                                Tone::Green
                            } else {
                                Tone::Red
                            };
                            let st_text = if row.status == 0 {
                                "OK".to_owned()
                            } else {
                                format!("ERR {}", row.status)
                            };
                            widgets::badge(ui, &st_text, st_tone);
                            ui.label(&row.points_text);
                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new(&row.raw_hex)
                                    .monospace()
                                    .size(11.0)
                                    .color(ui.visuals().weak_text_color()),
                            );
                        });
                    }
                });
        },
    );

    cmd
}

/// Dedicated standalone Touch Panel page (`Page::TouchPanel`) sharing state with I2C INT.
pub fn touch_panel_page(
    ui: &mut egui::Ui,
    st: &mut IntTouchPanel,
    cx: Ctx,
) -> Option<TouchPageAction> {
    let mut action = None;
    let supported = st.caps.is_some();
    let master_ok = !st.role_required || st.role == Some(PortRole::Master);
    let can_arm = cx.connected && !cx.busy && supported && master_ok;

    let head_badge = if st.armed {
        ("已启用", Tone::Green)
    } else if cx.connected {
        ("已连接", Tone::Green)
    } else {
        ("未连接", Tone::Neutral)
    };
    widgets::page_head(
        ui,
        "触控面板",
        Some(head_badge),
        "自定义面板宽高与方向，通过 I2C 读取点位并在工具内实时显示（非 HID）。",
        |ui| {
            if !st.armed {
                if widgets::ink_button(ui, can_arm, "启动检测").clicked() {
                    match st.build_config() {
                        Ok(cfg) => action = Some(TouchPageAction::Cmd(IntTouchCmd::Start(cfg))),
                        Err(e) => st.note = Some((e, Tone::Red)),
                    }
                }
            } else if widgets::ink_button(ui, cx.connected && !cx.busy, "停止").clicked() {
                action = Some(TouchPageAction::Cmd(IntTouchCmd::Stop));
            }
            ui.add_space(6.0);
            if widgets::action_button(ui, true, "I2C 详细配置").clicked() {
                action = Some(TouchPageAction::OpenI2cDetail);
            }
        },
    );
    ui.add_space(4.0);

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            widgets::section(ui, "面板大小与方向", |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("预设器件");
                    let mut next_preset = st.preset;
                    for p in TouchPreset::ALL {
                        if ui
                            .add_enabled(!st.armed, egui::Button::selectable(next_preset == p, p.label()))
                            .clicked()
                        {
                            next_preset = p;
                        }
                    }
                    if next_preset != st.preset {
                        st.apply_preset(next_preset);
                    }
                    if st.preset == TouchPreset::Gt911 {
                        ui.separator();
                        if widgets::quiet_button(ui, !st.armed, "0x5D").clicked() {
                            st.slave_addr = "0x5d".into();
                        }
                        if widgets::quiet_button(ui, !st.armed, "0x14").clicked() {
                            st.slave_addr = "0x14".into();
                        }
                    }
                    if st.offline {
                        widgets::badge(ui, "离线模型", Tone::Amber);
                    }
                    widgets::badge(ui, "仅工具内显示，非 USB HID", Tone::Neutral);
                });

                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label("面板宽");
                    ui.add(egui::TextEdit::singleline(&mut st.canvas_w).desired_width(54.0));
                    ui.label("× 面板高");
                    ui.add(egui::TextEdit::singleline(&mut st.canvas_h).desired_width(54.0));
                    ui.add_space(6.0);
                    ui.label("常用规格");
                    for (pw, ph, label) in PANEL_SIZE_PRESETS {
                        let active = st.canvas_w.trim() == pw.to_string()
                            && st.canvas_h.trim() == ph.to_string();
                        if ui.selectable_label(active, label).clicked() {
                            st.canvas_w = pw.to_string();
                            st.canvas_h = ph.to_string();
                        }
                    }
                });

                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    show_display_toggles(ui, st);
                    ui.separator();
                    if widgets::action_button(ui, true, "清空连线").clicked() {
                        st.clear_strokes();
                    }
                    if widgets::action_button(ui, cx.connected && !cx.busy && supported, "清空")
                        .clicked()
                    {
                        action = Some(TouchPageAction::Cmd(IntTouchCmd::Clear));
                    }
                    if widgets::quiet_button(ui, !st.log.is_empty(), "导出 CSV").clicked() {
                        st.export_csv();
                    }
                });

                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    show_live_badges(ui, st);
                    if !cx.connected {
                        widgets::badge(ui, "请先连接设备", Tone::Neutral);
                    } else if !supported {
                        widgets::badge(ui, "设备不支持", Tone::Red);
                    } else if !master_ok {
                        widgets::badge(ui, "需先设为 CH0 主机", Tone::Amber);
                    }
                    if let Some(err) = st.panel_size_error() {
                        widgets::badge(ui, &err, Tone::Amber);
                    }
                    if let Some((msg, tone)) = &st.note {
                        widgets::badge(ui, msg, *tone);
                    }
                });
            });

            ui.add_space(10.0);

            let (res_w, res_h) = st.canvas_resolution();
            let stage_h = (ui.available_height() - 120.0).clamp(280.0, 520.0);
            widgets::panel(
                ui,
                "实时点位图",
                |ui| {
                    ui.label(
                        egui::RichText::new(format!("{res_w}×{res_h} · 等比例"))
                            .size(11.5)
                            .color(ui.visuals().weak_text_color()),
                    );
                },
                |ui| {
                    paint_touch_canvas(ui, st, res_w, res_h, stage_h);
                },
            );

            ui.add_space(10.0);

            widgets::section(ui, "当前点位", |ui| {
                ui.horizontal_wrapped(|ui| {
                    if st.latest_points.is_empty() {
                        ui.label(
                            egui::RichText::new("无触点")
                                .size(12.0)
                                .color(ui.visuals().weak_text_color()),
                        );
                    } else {
                        let transformed = st.swap_xy || st.invert_x || st.invert_y;
                        for pt in &st.latest_points {
                            let mapped = map_point(
                                pt.x,
                                pt.y,
                                res_w,
                                res_h,
                                st.swap_xy,
                                st.invert_x,
                                st.invert_y,
                            );
                            let mx = mapped.mapped_x.round() as i32;
                            let my = mapped.mapped_y.round() as i32;
                            let tone = if mapped.out_of_bounds {
                                Tone::Red
                            } else if pt.event == TouchEventKind::LiftUp {
                                Tone::Neutral
                            } else {
                                Tone::Green
                            };
                            let text = if transformed {
                                format!(
                                    "#{} {} 映射后 ({mx},{my}) 原始 ({},{})",
                                    pt.id,
                                    event_label(pt.event),
                                    pt.x,
                                    pt.y
                                )
                            } else {
                                format!("#{} {} ({mx},{my})", pt.id, event_label(pt.event))
                            };
                            widgets::badge(ui, &text, tone);
                        }
                    }
                    if let Some(oob) = &st.last_oob_text {
                        widgets::badge(ui, &format!("超出范围：{oob}"), Tone::Red);
                    }
                });
            });
        });

    action
}

fn paint_touch_canvas(
    ui: &mut egui::Ui,
    st: &IntTouchPanel,
    res_w: u16,
    res_h: u16,
    stage_h: f32,
) {
    let t = theme::of(ui);
    let avail_w = ui.available_width().max(240.0);
    let stage_h = stage_h.max(160.0);
    let (stage_rect, _) =
        ui.allocate_exact_size(egui::vec2(avail_w, stage_h), egui::Sense::hover());
    let painter = ui.painter_at(stage_rect);

    painter.rect_filled(stage_rect, egui::CornerRadius::same(8), t.bg);
    painter.rect_stroke(
        stage_rect,
        egui::CornerRadius::same(8),
        egui::Stroke::new(1.0, t.line2),
        egui::StrokeKind::Inside,
    );

    let panel_rect = fit_panel_rect(stage_rect.shrink(10.0), res_w, res_h);
    painter.rect_filled(panel_rect, egui::CornerRadius::same(6), t.card2);
    painter.rect_stroke(
        panel_rect,
        egui::CornerRadius::same(6),
        egui::Stroke::new(1.5, t.line),
        egui::StrokeKind::Inside,
    );

    if st.show_grid {
        for step in 1..4 {
            let frac = step as f32 / 4.0;
            let x = egui::lerp(panel_rect.left()..=panel_rect.right(), frac);
            let y = egui::lerp(panel_rect.top()..=panel_rect.bottom(), frac);
            painter.vline(x, panel_rect.y_range(), egui::Stroke::new(0.6, t.line2));
            painter.hline(panel_rect.x_range(), y, egui::Stroke::new(0.6, t.line2));
        }
    }

    let palette = [t.green, t.amber, t.red, t.ctl, t.ink];
    let w_f = f32::from(res_w.max(1));
    let h_f = f32::from(res_h.max(1));
    let to_screen = |raw_x: u16, raw_y: u16| -> (egui::Pos2, MappedPoint) {
        let mapped = map_point(
            raw_x,
            raw_y,
            res_w,
            res_h,
            st.swap_xy,
            st.invert_x,
            st.invert_y,
        );
        let nx = (mapped.clamped_x / w_f).clamp(0.0, 1.0);
        let ny = (mapped.clamped_y / h_f).clamp(0.0, 1.0);
        let pos = egui::pos2(
            egui::lerp(panel_rect.left() + 6.0..=panel_rect.right() - 6.0, nx),
            egui::lerp(panel_rect.top() + 6.0..=panel_rect.bottom() - 6.0, ny),
        );
        (pos, mapped)
    };

    let finished_total = st.finished_strokes.len().max(1);
    for (idx, stroke) in st.finished_strokes.iter().enumerate() {
        let base = palette[usize::from(stroke.id) % palette.len()];
        let age = (idx + 1) as f32 / (finished_total as f32);
        let alpha = ((90.0 + 110.0 * age) as u8).clamp(80, 200);
        let color = base.gamma_multiply(f32::from(alpha) / 255.0);
        let pts: Vec<egui::Pos2> = stroke
            .points
            .iter()
            .map(|&(x, y)| to_screen(x, y).0)
            .collect();
        for win in pts.windows(2) {
            painter.line_segment([win[0], win[1]], egui::Stroke::new(1.5, color));
        }
    }

    for stroke in &st.active_strokes {
        let color = palette[usize::from(stroke.id) % palette.len()];
        let pts: Vec<egui::Pos2> = stroke
            .points
            .iter()
            .map(|&(x, y)| to_screen(x, y).0)
            .collect();
        for win in pts.windows(2) {
            painter.line_segment([win[0], win[1]], egui::Stroke::new(2.2, color));
        }
    }

    for pt in &st.latest_points {
        let color = palette[usize::from(pt.id) % palette.len()];
        let (pos, mapped) = to_screen(pt.x, pt.y);
        if st.show_crosshair && pt.event != TouchEventKind::LiftUp {
            let guide = color.gamma_multiply(0.45);
            painter.vline(pos.x, panel_rect.y_range(), egui::Stroke::new(0.8, guide));
            painter.hline(panel_rect.x_range(), pos.y, egui::Stroke::new(0.8, guide));
        }
        if pt.size > 0 && pt.event != TouchEventKind::LiftUp {
            let halo = (f32::from(pt.size) * 0.25).clamp(10.0, 26.0);
            painter.circle_stroke(pos, halo, egui::Stroke::new(1.0, color.gamma_multiply(0.5)));
        }
        let radius = if pt.event == TouchEventKind::LiftUp {
            5.5
        } else {
            7.5
        };
        if pt.event == TouchEventKind::LiftUp {
            painter.circle_stroke(pos, radius, egui::Stroke::new(2.0, color));
        } else {
            painter.circle_filled(pos, radius, color);
        }
        if mapped.out_of_bounds {
            painter.circle_stroke(pos, radius + 4.0, egui::Stroke::new(1.8, t.red));
        }

        let near_right = pos.x > panel_rect.right() - 105.0;
        let near_top = pos.y < panel_rect.top() + 26.0;
        let offset = egui::vec2(
            if near_right { -10.0 } else { 10.0 },
            if near_top { 10.0 } else { -8.0 },
        );
        let align = match (near_right, near_top) {
            (true, true) => egui::Align2::RIGHT_TOP,
            (true, false) => egui::Align2::RIGHT_BOTTOM,
            (false, true) => egui::Align2::LEFT_TOP,
            (false, false) => egui::Align2::LEFT_BOTTOM,
        };
        let label = format!(
            "#{} ({},{})",
            pt.id,
            mapped.mapped_x.round() as i32,
            mapped.mapped_y.round() as i32
        );
        painter.text(
            pos + offset,
            align,
            label,
            egui::FontId::monospace(11.0),
            if mapped.out_of_bounds { t.red } else { t.fg },
        );
    }

    if st.latest_points.is_empty() && st.finished_strokes.is_empty() && st.active_strokes.is_empty()
    {
        painter.text(
            panel_rect.center(),
            egui::Align2::CENTER_CENTER,
            "等待读取点位数据…",
            egui::FontId::proportional(12.5),
            t.muted,
        );
    }

    painter.text(
        panel_rect.left_top() + egui::vec2(6.0, 4.0),
        egui::Align2::LEFT_TOP,
        "(0,0)",
        egui::FontId::monospace(10.0),
        t.muted,
    );
    painter.text(
        panel_rect.right_bottom() - egui::vec2(6.0, 4.0),
        egui::Align2::RIGHT_BOTTOM,
        format!("({res_w},{res_h})"),
        egui::FontId::monospace(10.0),
        t.muted,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(seq: u32, ts_us: u64, data: Vec<u8>) -> I2cIntRecord {
        I2cIntRecord {
            seq,
            timestamp_us: ts_us,
            status: 0,
            trigger_flags: 0,
            hpm_stat: 0,
            data,
        }
    }

    fn gt911_packet(points: &[(u8, u16, u16)]) -> Vec<u8> {
        let mut raw = vec![0u8; 41];
        raw[0] = 0x80 | (points.len() as u8);
        for (idx, &(id, x, y)) in points.iter().take(5).enumerate() {
            let off = 1 + idx * 8;
            raw[off] = id;
            raw[off + 1..off + 3].copy_from_slice(&x.to_le_bytes());
            raw[off + 3..off + 5].copy_from_slice(&y.to_le_bytes());
            raw[off + 5..off + 7].copy_from_slice(&32u16.to_le_bytes());
        }
        raw
    }

    #[test]
    fn aspect_ratio_fit_preserves_portrait_square_and_ultrawide() {
        let outer = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0));

        let sq = fit_panel_rect(outer, 240, 240);
        assert!((sq.width() - 400.0).abs() < 0.1);
        assert!((sq.height() - 400.0).abs() < 0.1);

        let portrait = fit_panel_rect(outer, 480, 800);
        assert!((portrait.height() - 400.0).abs() < 0.1);
        assert!((portrait.width() - 240.0).abs() < 0.1);

        let ultrawide = fit_panel_rect(outer, 1920, 720);
        assert!((ultrawide.width() - 600.0).abs() < 0.1);
        assert!((ultrawide.height() - 225.0).abs() < 0.1);
    }

    #[test]
    fn coordinate_transform_swap_mirror_and_oob_detection() {
        let normal = map_point(100, 50, 800, 480, false, false, false);
        assert_eq!((normal.mapped_x, normal.mapped_y, normal.out_of_bounds), (100.0, 50.0, false));

        let transformed = map_point(100, 50, 800, 480, true, true, true);
        assert_eq!(
            (transformed.mapped_x, transformed.mapped_y, transformed.out_of_bounds),
            (750.0, 380.0, false)
        );

        let oob = map_point(950, 400, 800, 480, false, false, false);
        assert!(oob.out_of_bounds);
        assert_eq!((oob.clamped_x, oob.clamped_y), (800.0, 400.0));
    }

    #[test]
    fn lift_and_disappear_split_strokes_without_connecting_lines() {
        let mut panel = IntTouchPanel::default();
        panel.ingest_record(rec(1, 10_000, gt911_packet(&[(0, 100, 100)])), None);
        panel.ingest_record(rec(2, 20_000, gt911_packet(&[(0, 120, 120)])), None);
        assert_eq!(panel.active_strokes.len(), 1);
        assert_eq!(panel.active_strokes[0].points.len(), 2);
        assert_eq!(panel.finished_strokes.len(), 0);

        // Finger disappears (ready + 0 points) -> closes stroke cleanly.
        panel.ingest_record(rec(3, 30_000, gt911_packet(&[])), None);
        assert_eq!(panel.active_strokes.len(), 0);
        assert_eq!(panel.finished_strokes.len(), 1);
        assert_eq!(panel.finished_strokes[0].points, vec![(100, 100), (120, 120)]);

        // New touch starts a separate active stroke instead of connecting to old endpoint.
        panel.ingest_record(rec(4, 40_000, gt911_packet(&[(0, 400, 300)])), None);
        assert_eq!(panel.active_strokes.len(), 1);
        assert_eq!(panel.active_strokes[0].points, vec![(400, 300)]);
        assert_eq!(panel.finished_strokes.len(), 1);

        // FT5x06 LiftUp also splits stroke.
        panel.apply_preset(TouchPreset::Ft5x06);
        panel.clear_strokes();
        let mut ft_down = vec![0u8; 31];
        ft_down[0] = 1;
        ft_down[1] = 0x00; // PressDown
        ft_down[2] = 50;
        ft_down[4] = 60;
        panel.ingest_record(rec(5, 50_000, ft_down), None);
        assert_eq!(panel.active_strokes.len(), 1);

        let mut ft_up = vec![0u8; 31];
        ft_up[0] = 1;
        ft_up[1] = 0x40; // LiftUp (event 1 << 6)
        ft_up[2] = 55;
        ft_up[4] = 65;
        panel.ingest_record(rec(6, 60_000, ft_up), None);
        assert_eq!(panel.active_strokes.len(), 0);
        assert_eq!(panel.finished_strokes.len(), 1);
    }

    #[test]
    fn report_rate_hz_computes_from_firmware_timestamps() {
        let mut panel = IntTouchPanel::default();
        assert!(panel.report_rate_hz().is_none());
        // 10_000 us step = 100 Hz over 4 intervals (5 samples).
        for i in 0..5u64 {
            panel.ingest_record(rec(i as u32 + 1, (i + 1) * 10_000, gt911_packet(&[(0, 10, 20)])), None);
        }
        let hz = panel.report_rate_hz().unwrap();
        assert!((hz - 100.0).abs() < 0.1, "expected 100 Hz, got {hz}");
    }

    #[test]
    fn headless_touch_panel_page_fits_900px_both_themes() {
        for dark in [false, true] {
            let mut panel = IntTouchPanel::default();
            let ctx = egui::Context::default();
            crate::theme::install(&ctx);
            crate::fonts::install(&ctx);
            ctx.set_theme(if dark {
                egui::Theme::Dark
            } else {
                egui::Theme::Light
            });
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 700.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::Panel::left("tp_test_nav")
                        .exact_size(crate::nav::WIDTH)
                        .show(ui, |_| {});
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(20, 16)))
                        .show(ui, |ui| {
                            widgets::page_width(ui, |ui| {
                                let right = ui.max_rect().right();
                                assert!(touch_panel_page(
                                    ui,
                                    &mut panel,
                                    Ctx {
                                        connected: false,
                                        busy: false,
                                        now: Duration::ZERO,
                                    },
                                )
                                .is_none());
                                assert!(
                                    ui.min_rect().right() <= right + 0.5,
                                    "touch panel overflow at dark={dark}: {:?} > {right}",
                                    ui.min_rect()
                                );
                            });
                        });
                },
            );
            output.textures_delta.clear();
            for primitive in ctx.tessellate(output.shapes, output.pixels_per_point) {
                assert!(primitive.clip_rect.is_finite());
            }
        }
    }
}
