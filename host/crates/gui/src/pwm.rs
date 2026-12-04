//! PWM configuration and capture telemetry from the device; no signal generator.
use crate::{
    multibus::{self, Ctx},
    spi::{csv_text, trim},
    theme,
    widgets::{self, Tone},
};
use eframe::egui;
use std::{
    collections::VecDeque,
    time::{SystemTime, UNIX_EPOCH},
};
use usb_i2c::multibus::{Request, State};

struct Sample {
    unix_ms: u128,
    serial: String,
    state: State,
}
pub struct Pwm {
    hz: String,
    duty: String,
    timeout: String,
    history: VecDeque<Sample>,
    message: String,
}
impl Default for Pwm {
    fn default() -> Self {
        Self {
            hz: "1000".into(),
            duty: "50".into(),
            timeout: "3000".into(),
            history: VecDeque::new(),
            message: String::new(),
        }
    }
}
impl Pwm {
    fn output_request(&self, cx: Ctx<'_>) -> Result<Request, String> {
        let hz = self
            .hz
            .trim()
            .parse::<f64>()
            .map_err(|_| "频率需为 1–500000 Hz 的数字，可输入小数")?;
        let duty = self
            .duty
            .trim()
            .parse::<f64>()
            .map_err(|_| "占空比需为 0–100 的数字")?;
        let caps = cx.caps.ok_or("设备未提供 PWM 能力")?;
        Request::pwm(caps, hz, duty)
    }
    fn capture_request(&self) -> Result<Request, String> {
        let r = Request::Capture {
            enabled: true,
            timeout_ms: multibus::number(&self.timeout)?,
        };
        r.encode(0)?;
        Ok(r)
    }
    pub fn observe(&mut self, s: &State, serial: &str) {
        if self.history.back().is_some_and(|p| {
            p.serial == serial
                && p.state.sequence == s.sequence
                && p.state.capture_status == s.capture_status
                && p.state.capture_enabled == s.capture_enabled
        }) {
            return;
        }
        self.history.push_back(Sample {
            unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
            serial: serial.into(),
            state: s.clone(),
        });
        while self.history.len() > 240 {
            self.history.pop_front();
        }
    }
    fn csv(&self) -> String {
        let mut out="unix_ms,serial,status,sequence,age_ms,clock_hz,period_ticks,high_ticks,frequency_hz,duty_percent,input_high\n".to_owned();
        for p in &self.history {
            let s = &p.state;
            out.push_str(&format!(
                "{},{},{},{},{},{},{},{},{},{},{}\n",
                p.unix_ms,
                csv_text(&p.serial),
                csv_text(s.capture_status.label()),
                s.sequence,
                s.age_ms,
                s.clock_hz,
                s.capture_period,
                s.capture_high,
                s.capture_hz().map_or(String::new(), |v| format!("{v:.6}")),
                s.capture_duty()
                    .map_or(String::new(), |v| format!("{v:.6}")),
                s.input_high
            ));
        }
        out
    }
}
fn measurement(cx: Ctx<'_>) -> Option<(f64, f64, f64, f64)> {
    let s = cx
        .state
        .filter(|_| cx.fresh && cx.connected && !cx.offline)?;
    Some((
        s.capture_hz()?,
        s.capture_duty()?,
        f64::from(s.capture_high) * 1e6 / f64::from(s.clock_hz),
        f64::from(s.capture_period - s.capture_high) * 1e6 / f64::from(s.clock_hz),
    ))
}
pub fn page(ui: &mut egui::Ui, p: &mut Pwm, cx: Ctx<'_>) -> Option<Request> {
    let mut job = None;
    widgets::page_head(
        ui,
        "PWM / 频率捕获",
        Some(("USB", Tone::Neutral)),
        "独立输出与输入 · GPTMR2 · 3.3 V",
        |ui| {
            if widgets::quiet_button(ui, cx.ready(), "刷新状态").clicked() {
                job = Some(Request::State);
            }
        },
    );
    ui.add_space(10.0);
    // Configuration and telemetry are separate: editing a field never changes hardware.
    let mut output_action = None;
    // Compute output-field validity before rendering so the button condition and error
    // display are both derived from the same evaluation.
    let min_hz = cx.caps.map_or(1, |c| c.pwm_min_hz);
    let max_hz = cx.caps.map_or(500_000, |c| c.pwm_max_hz);
    let hz_err = pwm_hz_err(&p.hz, min_hz, max_hz);
    let duty_err = pwm_duty_err(&p.duty);
    let output_valid = hz_err.is_none() && duty_err.is_none();
    widgets::panel(
        ui,
        "PWM 输出 · J28[12] PC09",
        |_| {},
        |ui| {
            ui.add_enabled_ui(!cx.busy, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("频率");
                    let hz_r =
                        ui.add(egui::TextEdit::singleline(&mut p.hz).desired_width(110.0));
                    ui.label("Hz");
                    ui.label("占空比");
                    let duty_r =
                        ui.add(egui::TextEdit::singleline(&mut p.duty).desired_width(70.0));
                    ui.label("%");
                    if widgets::ink_button(ui, cx.ready() && output_valid, "应用并启动输出")
                        .clicked()
                    {
                        output_action = Some(p.output_request(cx));
                    }
                    if widgets::quiet_button(ui, cx.ready(), "停止输出").clicked() {
                        output_action = Some(Ok(Request::Pwm {
                            enabled: false,
                            hz: 0,
                            duty_ppm: 0,
                        }));
                    }
                    // Clamp out-of-range values when the field loses focus.
                    if hz_r.lost_focus() {
                        clamp_f64_str(&mut p.hz, f64::from(min_hz), f64::from(max_hz));
                    }
                    if duty_r.lost_focus() {
                        clamp_f64_str(&mut p.duty, 0.0, 100.0);
                    }
                });
            });
            if let Some(e) = &hz_err {
                widgets::error(ui, e);
            }
            if let Some(e) = &duty_err {
                widgets::error(ui, e);
            }
            ui.add_enabled_ui(!cx.busy, |ui| {
                let mut duty = p.duty.parse::<f32>().unwrap_or(50.0).clamp(0.0, 100.0);
                if widgets::slider(ui, &mut duty, 0.0..=100.0, 0.1).changed() {
                    p.duty = format!("{duty:.1}");
                }
            });
            match cx.state {
                Some(s) if cx.fresh && cx.connected => {
                    let status = if s.pwm_enabled {
                        "输出运行"
                    } else {
                        "输出停止 · 低电平"
                    };
                    let hz = s
                        .output_hz()
                        .map_or("—".into(), |v| format!("{} Hz", trim(v, 3)));
                    let duty = if s.pwm_enabled && s.period > 0 {
                        format!(
                            "{}%",
                            trim(100.0 * f64::from(s.high) / f64::from(s.period), 3)
                        )
                    } else {
                        "—".into()
                    };
                    widgets::summary_strip(
                        ui,
                        &[
                            ("设备状态", status.into()),
                            ("配置计算值", hz),
                            ("实际配置占空比", duty),
                        ],
                        "以上由设备计数寄存器计算；外部实测值见输入捕获。",
                    );
                }
                Some(_) => widgets::note(ui, "状态暂未刷新，最后快照已过期。当前输出状态未知。"),
                None => widgets::note(ui, "尚未取得设备输出状态。"),
            }
            widgets::note(
                ui,
                "0% / 100% 输出恒定电平。停止输出为低电平；失联且 2 秒内未保活时自动停止。",
            );
            if let Some(caps) = cx.caps {
                widgets::note(ui, &format!(
                    "输出 {}–{} Hz · {}；显示实际计数量化结果。精度目标：频率 ≤1%，占空比 ≤1 个百分点。",
                    caps.pwm_min_hz, caps.pwm_max_hz,
                    if caps.version >= 2 { "支持 0.001 Hz 设置" } else { "旧固件仅支持整数 Hz" }
                ));
            }
        },
    );
    if let Some(r) = output_action {
        match r {
            Ok(r) => job = Some(r),
            Err(e) => p.message = e,
        }
    }
    ui.add_space(12.0);
    widgets::panel(
        ui,
        "输入捕获 · J28[40] PC06",
        |_| {},
        |ui| {
            let timeout_err = capture_timeout_err(&p.timeout);
            let timeout_valid = timeout_err.is_none();
            ui.horizontal_wrapped(|ui| {
                ui.label("无新周期超时");
                let timeout_r = ui.add_enabled(
                    !cx.busy,
                    egui::TextEdit::singleline(&mut p.timeout).desired_width(80.0),
                );
                ui.label("ms");
                if widgets::ink_button(ui, cx.ready() && timeout_valid, "启动捕获").clicked() {
                    match p.capture_request() {
                        Ok(r) => job = Some(r),
                        Err(e) => p.message = e,
                    }
                }
                if widgets::quiet_button(ui, cx.ready(), "停止捕获").clicked() {
                    job = Some(Request::Capture {
                        enabled: false,
                        timeout_ms: 0,
                    });
                }
                if timeout_r.lost_focus() {
                    clamp_u32_str(&mut p.timeout, 2000, 10000);
                }
            });
            if let Some(e) = &timeout_err {
                widgets::error(ui, e);
            }
            let status = if !cx.connected {
                "未连接"
            } else if !cx.fresh {
                "等待状态更新"
            } else {
                cx.state
                    .map_or("等待状态更新", |s| s.capture_status.label())
            };
            widgets::badge(
                ui,
                status,
                if measurement(cx).is_some() {
                    Tone::Green
                } else {
                    Tone::Neutral
                },
            );
            let measured = measurement(cx);
            widgets::summary_strip(
                ui,
                &[
                    (
                        "实测频率",
                        measured
                            .map_or("—".into(), |(hz, _, _, _)| format!("{} Hz", trim(hz, 3))),
                    ),
                    (
                        "实测占空比",
                        measured.map_or("—".into(), |(_, d, _, _)| format!("{}%", trim(d, 3))),
                    ),
                    (
                        "高电平时间",
                        measured.map_or("—".into(), |(_, _, h, _)| format!("{} µs", trim(h, 3))),
                    ),
                    (
                        "低电平时间",
                        measured.map_or("—".into(), |(_, _, _, l)| format!("{} µs", trim(l, 3))),
                    ),
                ],
                "无信号、超范围、停止或快照过期时不显示旧的有效测量值。",
            );
            if let Some(s) = cx.state.filter(|_| cx.fresh) {
                widgets::note(
                    ui,
                    &format!(
                        "样本 {} · 数据年龄 {} ms · 输入{}电平 · 超时 {} ms",
                        s.sequence,
                        s.age_ms,
                        if s.input_high { "高" } else { "低" },
                        s.timeout_ms
                    ),
                );
            }
            widgets::note(
                ui,
                "输入与 PWM 输出独立；连接外部方波并共地。超时可设 2000–10000 ms。",
            );
            if let Some(caps) = cx.caps {
                widgets::note(ui, &format!(
                    "输入测量范围 1–{} Hz · 占空比 1–99% · 允许跳过周期。完整精度验收需独立参考仪器。",
                    caps.capture_max_hz
                ));
            }
        },
    );
    ui.add_space(12.0);
    widgets::panel(
        ui,
        "捕获历史 · 最近 240 个状态样本",
        |_| {},
        |ui| {
            ui.horizontal_wrapped(|ui| {
                if widgets::quiet_button(ui, !p.history.is_empty(), "导出 CSV").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_file_name("capture-samples.csv")
                        .save_file()
                    {
                        p.message = match std::fs::write(path, p.csv()) {
                            Ok(_) => "捕获 CSV 已导出".into(),
                            Err(e) => e.to_string(),
                        };
                    }
                }
                if widgets::quiet_button(ui, true, "清空历史").clicked() {
                    p.history.clear();
                }
            });
            history_plot(ui, &p.history);
            widgets::note(
                ui,
                "曲线来自设备快照，不是逐周期采样；无效样本之间断开。历史记录可能来自先前连接。",
            );
        },
    );
    if !p.message.is_empty() {
        widgets::note(ui, &p.message);
    }
    job
}
fn history_plot(ui: &mut egui::Ui, history: &VecDeque<Sample>) {
    let t = theme::of(ui);
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 120.0),
        egui::Sense::hover(),
    );
    let valid: Vec<f64> = history
        .iter()
        .filter_map(|p| p.state.capture_hz())
        .collect();
    if valid.is_empty() {
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "暂无有效捕获历史",
            egui::FontId::proportional(12.0),
            t.muted,
        );
        return;
    }
    let low = valid.iter().copied().fold(f64::INFINITY, f64::min);
    let high = valid.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let pad = ((high - low) * 0.1).max(high.abs() * 0.002).max(0.01);
    let plot = egui::Rect::from_min_max(
        rect.min + egui::vec2(74.0, 10.0),
        rect.max - egui::vec2(8.0, 16.0),
    );
    for i in 0..=2 {
        let y = plot.top() + plot.height() * i as f32 / 2.0;
        ui.painter()
            .hline(plot.x_range(), y, egui::Stroke::new(1.0, t.line));
        let v = high + pad - (high - low + 2.0 * pad) * i as f64 / 2.0;
        ui.painter().text(
            egui::pos2(plot.left() - 8.0, y),
            egui::Align2::RIGHT_CENTER,
            format!("{v:.1} Hz"),
            egui::FontId::monospace(10.0),
            t.muted,
        );
    }
    let mut previous = None;
    for (i, p) in history.iter().enumerate() {
        if let Some(hz) = p.state.capture_hz() {
            let point = egui::pos2(
                plot.left()
                    + plot.width() * i as f32 / history.len().saturating_sub(1).max(1) as f32,
                plot.bottom()
                    - plot.height() * ((hz - low + pad) / (high - low + 2.0 * pad)) as f32,
            );
            if let Some((old, serial)) = previous {
                if serial == p.serial.as_str() {
                    ui.painter()
                        .line_segment([old, point], egui::Stroke::new(1.5, t.accent));
                }
            }
            ui.painter().circle_filled(point, 2.0, t.accent);
            previous = Some((point, p.serial.as_str()));
        } else {
            previous = None;
        }
    }
}

// --- input validation helpers ---

fn pwm_hz_err(s: &str, min: u32, max: u32) -> Option<String> {
    match s.trim().parse::<f64>() {
        Ok(v) if v.is_finite() && v >= f64::from(min) && v <= f64::from(max) => None,
        Ok(_) => Some(format!("频率 {}–{} Hz", min, max)),
        Err(_) => Some("频率填数字，如 1000".into()),
    }
}

fn pwm_duty_err(s: &str) -> Option<String> {
    match s.trim().parse::<f64>() {
        Ok(v) if v.is_finite() && (0.0..=100.0).contains(&v) => None,
        Ok(_) => Some("占空比 0–100".into()),
        Err(_) => Some("占空比填数字，如 50".into()),
    }
}

/// Clamp an f64 string to `[lo, hi]` if it parses but is out of range.
fn clamp_f64_str(s: &mut String, lo: f64, hi: f64) {
    if let Ok(v) = s.trim().parse::<f64>() {
        if v.is_finite() && (v < lo || v > hi) {
            let c = v.clamp(lo, hi);
            *s = if c.fract() == 0.0 {
                format!("{}", c as i64)
            } else {
                format!("{c}")
            };
        }
    }
}

fn capture_timeout_err(s: &str) -> Option<String> {
    match s.trim().parse::<u32>() {
        Ok(v) if (2000..=10000).contains(&v) => None,
        Ok(_) => Some("超时 2000–10000 ms".into()),
        Err(_) => Some("超时填整数，如 3000".into()),
    }
}

fn clamp_u32_str(s: &mut String, lo: u32, hi: u32) {
    if let Ok(v) = s.trim().parse::<u32>() {
        if !(lo..=hi).contains(&v) {
            *s = v.clamp(lo, hi).to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use usb_i2c::multibus::CaptureStatus;
    #[test]
    fn fractional_and_range_validation_matches_device_capabilities() {
        let caps = usb_i2c::multibus::Capabilities {
            version: 2,
            max_spi: 480,
            pwm_min_hz: 1,
            pwm_max_hz: 500000,
            spi_min_hz: 100000,
            spi_max_hz: 8000000,
            lease_ms: 2000,
            capture_max_hz: 500000,
        };
        let mut p = Pwm {
            hz: "1.5".into(),
            duty: "1".into(),
            ..Pwm::default()
        };
        let cx = Ctx {
            connected: true,
            offline: false,
            busy: false,
            caps: Some(&caps),
            state: None,
            fresh: true,
        };
        assert_eq!(
            p.output_request(cx).unwrap(),
            Request::PwmMilliHz {
                enabled: true,
                millihz: 1500,
                duty_ppm: 10000
            }
        );
        p.hz = "500000".into();
        assert!(p.output_request(cx).is_ok());
        for hz in ["0.999", "500000.001", "NaN", "bad"] {
            p.hz = hz.into();
            assert!(p.output_request(cx).is_err());
        }
    }
    fn state() -> State {
        State {
            pwm_enabled: false,
            capture_enabled: true,
            capture_status: CaptureStatus::Valid,
            requested_millihz: 0,
            period: 0,
            high: 0,
            clock_hz: 24000000,
            capture_period: 6000,
            capture_high: 3900,
            sequence: 1,
            age_ms: 0,
            input_high: false,
            lease_left_ms: 2000,
            timeout_ms: 3000,
        }
    }
    #[test]
    fn measurements_invalidate_on_stale_stop_or_no_signal() {
        let mut s = state();
        fn cx(s: &State, fresh: bool) -> Ctx<'_> {
            Ctx {
                connected: true,
                offline: false,
                busy: false,
                caps: None,
                state: Some(s),
                fresh,
            }
        }
        assert_eq!(measurement(cx(&s, true)), Some((4000.0, 65.0, 162.5, 87.5)));
        assert!(measurement(cx(&s, false)).is_none());
        s.capture_status = CaptureStatus::NoSignal;
        assert!(measurement(cx(&s, true)).is_none());
    }
    #[test]
    fn history_keeps_invalid_transitions_and_deduplicates_sequence() {
        let mut p = Pwm::default();
        let mut s = state();
        p.observe(&s, "A");
        s.age_ms = 50;
        p.observe(&s, "A");
        assert_eq!(p.history.len(), 1);
        s.capture_status = CaptureStatus::NoSignal;
        s.capture_period = 0;
        s.capture_high = 0;
        p.observe(&s, "A");
        assert_eq!(p.history.len(), 2);
        assert!(p.csv().contains("4000.000000,65.000000"));
        assert!(!p.csv().lines().last().unwrap().contains("4000.000000"));
    }
    #[test]
    fn timeout_range_is_checked_before_submit() {
        let mut p = Pwm::default();
        for v in ["0", "1999", "10001", "bad"] {
            p.timeout = v.into();
            assert!(p.capture_request().is_err());
        }
        p.timeout = "3000".into();
        assert!(p.capture_request().is_ok());
    }
}