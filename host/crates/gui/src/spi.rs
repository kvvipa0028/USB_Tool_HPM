//! SPI Master: only completed USB transactions populate the receive log.
use crate::{
    multibus::Ctx,
    widgets::{self, Tone},
};
use eframe::egui;
use std::{
    collections::VecDeque,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use usb_i2c::multibus::{self as mb, Request, Response};

struct Active {
    request: Request,
    serial: String,
    started: Instant,
    unix_ms: u128,
}
struct Record {
    id: u64,
    active: Active,
    actual_hz: Option<u32>,
    rx: Vec<u8>,
    elapsed: Duration,
    error: Option<String>,
}
pub struct Spi {
    hz: String,
    mode: u8,
    lsb: bool,
    tx: String,
    interval: String,
    looping: bool,
    next: Option<Instant>,
    active: Option<Active>,
    records: VecDeque<Record>,
    selected: Option<u64>,
    rx_page: usize,
    next_id: u64,
    message: String,
}
impl Default for Spi {
    fn default() -> Self {
        Self {
            hz: "1000000".into(),
            mode: 0,
            lsb: false,
            tx: "9F FF FF FF".into(),
            interval: "500".into(),
            looping: false,
            next: None,
            active: None,
            records: VecDeque::new(),
            selected: None,
            rx_page: 0,
            next_id: 1,
            message: String::new(),
        }
    }
}
impl Spi {
    fn request(&self, caps: Option<&mb::Capabilities>) -> Result<Request, String> {
        let caps = caps.ok_or("设备未提供 SPI 能力")?;
        let hz = crate::multibus::number(&self.hz)?;
        if !(caps.spi_min_hz..=caps.spi_max_hz).contains(&hz) {
            return Err(format!(
                "速率范围 {}–{} Hz",
                caps.spi_min_hz, caps.spi_max_hz
            ));
        }
        let tx = parse_hex(&self.tx)?;
        if tx.len() > caps.max_spi {
            return Err(format!("当前设备每次最多 {} B", caps.max_spi));
        }
        let r = Request::Spi {
            hz,
            mode: self.mode,
            lsb: self.lsb,
            tx,
        };
        r.encode(0)?;
        Ok(r)
    }
    fn interval(&self) -> Result<Duration, String> {
        let n = crate::multibus::number(&self.interval)?;
        if !(50..=60000).contains(&n) {
            return Err("循环间隔应为 50–60000 ms".into());
        }
        Ok(Duration::from_millis(u64::from(n)))
    }
    pub fn stop_loop(&mut self) {
        self.looping = false;
        self.next = None;
    }
    pub fn looping(&self) -> bool {
        self.looping
    }
    pub fn submitted(&mut self, request: &Request, serial: &str) {
        if matches!(request, Request::Spi { .. }) {
            self.active = Some(Active {
                request: request.clone(),
                serial: serial.into(),
                started: Instant::now(),
                unix_ms: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis(),
            });
            self.next = None;
            self.message.clear();
        }
    }
    pub fn finished(&mut self, result: Result<Response, String>) {
        let Some(active) = self.active.take() else {
            return;
        };
        let (actual_hz, rx, error) = match result {
            Ok(Response::Spi { actual_hz, rx }) => (Some(actual_hz), rx, None),
            Ok(_) => (None, vec![], Some("SPI 回复类型错误".into())),
            Err(e) => (None, vec![], Some(e)),
        };
        if let Some(e) = &error {
            self.message = e.clone();
            self.stop_loop();
        } else if self.looping {
            match self.interval() {
                Ok(d) => self.next = Some(Instant::now() + d),
                Err(e) => {
                    self.message = e;
                    self.stop_loop();
                }
            }
        }
        let elapsed = active.started.elapsed();
        let id = self.next_id;
        self.next_id += 1;
        self.records.push_front(Record {
            id,
            active,
            actual_hz,
            rx,
            elapsed,
            error,
        });
        self.records.truncate(200);
        self.selected = Some(id);
        self.rx_page = 0;
    }
    pub fn loop_due(
        &mut self,
        connected: bool,
        busy: bool,
        caps: Option<&mb::Capabilities>,
    ) -> Option<Request> {
        if !connected {
            self.stop_loop();
        }
        if !self.looping
            || busy
            || self.active.is_some()
            || self.next.is_none_or(|t| Instant::now() < t)
        {
            return None;
        }
        match self.request(caps) {
            Ok(r) => {
                self.next = None;
                Some(r)
            }
            Err(e) => {
                self.message = e;
                self.stop_loop();
                None
            }
        }
    }
    #[cfg(test)]
    pub fn record_count(&self) -> usize {
        self.records.len()
    }
    fn csv(&self) -> String {
        let mut s =
            "id,unix_ms,serial,requested_hz,actual_hz,mode,lsb_first,host_elapsed_ms,tx,rx,error\n"
                .to_owned();
        for r in self.records.iter().rev() {
            if let Request::Spi { hz, mode, lsb, tx } = &r.active.request {
                s.push_str(&format!(
                    "{},{},{},{},{},{},{},{:.3},{},{},{}\n",
                    r.id,
                    r.active.unix_ms,
                    csv_text(&r.active.serial),
                    hz,
                    r.actual_hz.map_or(String::new(), |v| v.to_string()),
                    mode,
                    lsb,
                    r.elapsed.as_secs_f64() * 1000.0,
                    csv_text(&hex(tx)),
                    csv_text(&hex(&r.rx)),
                    csv_text(r.error.as_deref().unwrap_or(""))
                ));
            }
        }
        s
    }
}
pub fn parse_hex(s: &str) -> Result<Vec<u8>, String> {
    if s.len() > mb::MAX_SPI * 6 {
        return Err("SPI 数据长度应为 1–480 B".into());
    }
    let bytes = s
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|v| !v.is_empty())
        .map(|v| {
            let v = v
                .strip_prefix("0x")
                .or_else(|| v.strip_prefix("0X"))
                .unwrap_or(v);
            if v.is_empty() || v.len() > 2 {
                return Err(format!("无效 HEX 字节：{v}"));
            }
            u8::from_str_radix(v, 16).map_err(|_| format!("无效 HEX 字节：{v}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if bytes.is_empty() || bytes.len() > mb::MAX_SPI {
        return Err("SPI 数据长度应为 1–480 B".into());
    }
    Ok(bytes)
}
pub fn hex(b: &[u8]) -> String {
    b.iter()
        .map(|v| format!("{v:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}
pub fn csv_text(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}
pub fn micros_text(us: f64) -> String {
    if us >= 1000.0 {
        format!("{:.3} ms", us / 1000.0)
    } else if us >= 1.0 {
        format!("{} µs", trim(us, 2))
    } else if us > 0.0 {
        format!("{:.0} ns", us * 1000.0)
    } else {
        "0 µs".to_owned()
    }
}

/// At most `places` decimals, without trailing zeros.
pub fn trim(v: f64, places: usize) -> String {
    let s = format!("{v:.places$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        s
    }
}

pub fn page(ui: &mut egui::Ui, s: &mut Spi, cx: Ctx<'_>) -> Option<Request> {
    let mut job = None;
    widgets::page_head(
        ui,
        "SPI Master",
        Some(("USB", Tone::Neutral)),
        "SPI3 · 全双工事务 · 8-bit · CS0",
        |_| {},
    );
    ui.add_space(10.0);
    // Validate speed before entering work_columns so both columns can act on it.
    let hz_err = spi_hz_err(&s.hz, cx.caps);
    let hz_valid = hz_err.is_none();
    widgets::work_columns(
        ui,
        s,
        258.0,
        760.0,
        |ui, s| {
            widgets::panel(
                ui,
                "总线配置",
                |_| {},
                |ui| {
                    ui.add_enabled_ui(!cx.busy && !s.looping, |ui| {
                        widgets::field_row(ui, "速率", false, |ui| {
                            let resp = widgets::unit_edit(ui, &mut s.hz, "1000000", "Hz");
                            if resp.lost_focus() {
                                if let Some(caps) = cx.caps {
                                    clamp_u32_str(&mut s.hz, caps.spi_min_hz, caps.spi_max_hz);
                                }
                            }
                        });
                        if let Some(e) = &hz_err {
                            widgets::error(ui, e);
                        }
                        widgets::field_row(ui, "模式", false, |ui| {
                            widgets::pick(
                                ui,
                                &mut s.mode,
                                &[(0, "Mode 0"), (1, "Mode 1"), (2, "Mode 2"), (3, "Mode 3")],
                            );
                        });
                        widgets::field_row(ui, "位序", true, |ui| {
                            widgets::pick(
                                ui,
                                &mut s.lsb,
                                &[(false, "MSB first"), (true, "LSB first")],
                            );
                        });
                    });
                    widgets::note(
                        ui,
                        "CS 在单次事务内连续有效，结束后释放。配置 SCLK 由设备返回，未经外部测量。",
                    );
                },
            );
            ui.add_space(12.0);
            widgets::panel(
                ui,
                "接线 · 3.3 V",
                |_| {},
                |ui| {
                    ui.monospace("SCLK  J28[23]\nMOSI  J28[19]\nMISO  J28[21]\nCS0   J28[24]");
                    widgets::note(ui, "与目标共地。每次最多 480 B，读取时添加 dummy 字节。");
                },
            );
        },
        |ui, s| {
            widgets::panel(
                ui,
                "发送事务",
                |_| {},
                |ui| {
                    ui.add_enabled_ui(!cx.busy && !s.looping, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut s.tx)
                                .font(egui::TextStyle::Monospace)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY)
                                .hint_text("9F FF FF FF"),
                        );
                        ui.horizontal_wrapped(|ui| {
                            if widgets::quiet_button(ui, true, "JEDEC ID 模板").clicked() {
                                s.tx = "9F FF FF FF".into();
                            }
                            ui.label(format!(
                                "{} / 480 B",
                                parse_hex(&s.tx).map_or(0, |b| b.len())
                            ));
                        });
                    });
                    ui.horizontal_wrapped(|ui| {
                        if widgets::ink_button(ui, cx.ready() && !s.looping && hz_valid, "执行一次").clicked()
                        {
                            match s.request(cx.caps) {
                                Ok(r) => job = Some(r),
                                Err(e) => s.message = e,
                            }
                        }
                        if s.looping {
                            if widgets::quiet_button(ui, true, "停止循环").clicked() {
                                s.stop_loop();
                            }
                        } else if widgets::quiet_button(ui, cx.ready() && hz_valid, "启动循环").clicked() {
                            match s.interval().and_then(|_| s.request(cx.caps)) {
                                Ok(r) => {
                                    s.looping = true;
                                    job = Some(r)
                                }
                                Err(e) => s.message = e,
                            }
                        }
                        ui.add_enabled_ui(!s.looping && !cx.busy, |ui| {
                            ui.add(egui::TextEdit::singleline(&mut s.interval).desired_width(60.0));
                            ui.label("ms / 次");
                        });
                    });
                    widgets::note(ui,"循环按上次完成时间计时；错误立即停止。Host 耗时包含 USB 和调度，不等同于线上的传输时间。");
                },
            );
            ui.add_space(12.0);
            widgets::panel(
                ui,
                "接收结果",
                |_| {},
                |ui| {
                    if let Some(r) = s.records.iter().find(|r| Some(r.id) == s.selected) {
                        widgets::summary_strip(
                            ui,
                            &[
                                ("事务", format!("#{}", r.id)),
                                (
                                    "配置 SCLK",
                                    r.actual_hz.map_or("—".into(), |v| format!("{v} Hz")),
                                ),
                                (
                                    "Host 耗时",
                                    format!("{:.2} ms", r.elapsed.as_secs_f64() * 1000.0),
                                ),
                            ],
                            &format!("设备 {} · 历史事务", r.active.serial),
                        );
                        if let Some(e) = &r.error {
                            widgets::error(ui, e);
                        } else {
                            hex_pager(ui, &mut s.rx_page, r.rx.len());
                            hex_view(ui, &r.rx, 0, s.rx_page);
                        }
                        if let Request::Spi { hz, mode, lsb, tx } = &r.active.request {
                            widgets::note(
                                ui,
                                &format!(
                                    "请求 {hz} Hz · Mode {mode} · {} · {} B",
                                    if *lsb { "LSB first" } else { "MSB first" },
                                    tx.len()
                                ),
                            );
                            egui::CollapsingHeader::new("提交时的 TX").show(ui, |ui| {
                                for (i, bytes) in tx.chunks(256).enumerate() {
                                    hex_view(ui, bytes, (i * 256) as u32, 0);
                                }
                            });
                        }
                    } else {
                        widgets::note(ui, "执行后显示设备返回的 RX。尚无收发记录。");
                    }
                },
            );
            ui.add_space(12.0);
            widgets::panel(
                ui,
                "事务记录 · 最近 200 条",
                |_| {},
                |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if widgets::quiet_button(ui, !s.records.is_empty(), "导出 CSV").clicked()
                        {
                            if let Some(p) = rfd::FileDialog::new()
                                .set_file_name("spi-transactions.csv")
                                .save_file()
                            {
                                s.message = match std::fs::write(p, s.csv()) {
                                    Ok(_) => "CSV 已导出".into(),
                                    Err(e) => e.to_string(),
                                };
                            }
                        }
                        if widgets::quiet_button(ui, !cx.busy && !s.looping, "清空记录").clicked()
                        {
                            s.records.clear();
                            s.selected = None;
                        }
                    });
                    egui::ScrollArea::vertical()
                        .id_salt("spi_records")
                        .max_height(180.0)
                        .show(ui, |ui| {
                            for r in &s.records {
                                if let Request::Spi { tx, mode, .. } = &r.active.request {
                                    let text = format!(
                                        "#{:04}   {} B   M{}   {}   RX {}",
                                        r.id,
                                        tx.len(),
                                        mode,
                                        if r.error.is_some() {
                                            "失败"
                                        } else {
                                            "完成"
                                        },
                                        hex(&r.rx[..r.rx.len().min(12)])
                                    );
                                    if ui
                                        .selectable_label(
                                            s.selected == Some(r.id),
                                            egui::RichText::new(text).monospace(),
                                        )
                                        .clicked()
                                    {
                                        s.selected = Some(r.id);
                                        s.rx_page = 0;
                                    }
                                }
                            }
                        });
                },
            );
            if !s.message.is_empty() {
                widgets::note(ui, &s.message);
            }
        },
    );
    job
}
/// A bounded hex view; callers paginate large Flash files explicitly.
pub fn hex_view(ui: &mut egui::Ui, data: &[u8], base: u32, page: usize) {
    let start = (page * 256).min(data.len());
    let end = (start + 256).min(data.len());
    egui::ScrollArea::horizontal().show(ui, |ui| {
        for (i, row) in data[start..end].chunks(16).enumerate() {
            let ascii: String = row
                .iter()
                .map(|b| {
                    if (32..=126).contains(b) {
                        char::from(*b)
                    } else {
                        '.'
                    }
                })
                .collect();
            ui.monospace(format!(
                "{:06X}  {:47}  {}",
                u64::from(base) + (start + i * 16) as u64,
                hex(row),
                ascii
            ));
        }
    });
}
pub fn hex_pager(ui: &mut egui::Ui, page: &mut usize, len: usize) {
    let pages = len.div_ceil(256).max(1);
    *page = (*page).min(pages - 1);
    ui.horizontal(|ui| {
        if widgets::quiet_button(ui, *page > 0, "上一页").clicked() {
            *page -= 1;
        }
        ui.label(format!("{} / {} 页 · {} B", *page + 1, pages, len));
        if widgets::quiet_button(ui, *page + 1 < pages, "下一页").clicked() {
            *page += 1;
        }
    });
}

// --- input validation helpers ---

fn spi_hz_err(s: &str, caps: Option<&mb::Capabilities>) -> Option<String> {
    let caps = caps?;
    match crate::multibus::number(s) {
        Ok(v) if (caps.spi_min_hz..=caps.spi_max_hz).contains(&v) => None,
        Ok(_) => Some(format!("速率 {}–{} Hz", caps.spi_min_hz, caps.spi_max_hz)),
        Err(_) => Some("速率填整数，如 1000000".into()),
    }
}

/// Clamp a decimal/hex u32 string to `[lo, hi]` if it parses but is out of range.
fn clamp_u32_str(s: &mut String, lo: u32, hi: u32) {
    if let Ok(v) = crate::multibus::number(s) {
        if !(lo..=hi).contains(&v) {
            *s = v.clamp(lo, hi).to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn caps() -> mb::Capabilities {
        mb::Capabilities {
            version: 2,
            max_spi: 480,
            pwm_min_hz: 1,
            pwm_max_hz: 500000,
            spi_min_hz: 100000,
            spi_max_hz: 8000000,
            lease_ms: 2000,
            capture_max_hz: 500000,
        }
    }
    #[test]
    fn hex_boundaries_and_device_limits() {
        assert_eq!(parse_hex("0X9F, FF 00").unwrap(), [0x9f, 0xff, 0]);
        for s in ["", "GG", "123", "-1"] {
            assert!(parse_hex(s).is_err());
        }
        assert_eq!(parse_hex(&"FF ".repeat(480)).unwrap().len(), 480);
        assert!(parse_hex(&"FF ".repeat(481)).is_err());
        let mut s = Spi::default();
        assert!(s.request(None).is_err());
        s.hz = "8000001".into();
        assert!(s.request(Some(&caps())).is_err());
    }
    #[test]
    fn records_use_submitted_snapshot_and_errors_disarm_loop() {
        let mut s = Spi::default();
        let r = s.request(Some(&caps())).unwrap();
        s.looping = true;
        s.submitted(&r, "DEVICE-A");
        s.tx = "00".into();
        s.finished(Err("timeout; result unknown".into()));
        assert!(!s.looping());
        assert_eq!(s.records[0].active.request, r);
        assert!(s.records[0].rx.is_empty());
        assert!(s.loop_due(true, false, Some(&caps())).is_none());
        assert!(s.csv().contains("9F FF FF FF"));
    }
    #[test]
    fn loops_do_not_accumulate_or_resume_after_disconnect() {
        let mut s = Spi {
            looping: true,
            next: Some(Instant::now()),
            ..Default::default()
        };
        assert!(s.loop_due(true, true, Some(&caps())).is_none());
        assert!(s.loop_due(true, false, Some(&caps())).is_some());
        assert!(s.loop_due(true, false, Some(&caps())).is_none());
        s.loop_due(false, false, Some(&caps()));
        assert!(!s.looping());
    }
}
