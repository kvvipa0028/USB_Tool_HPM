//! W25Q128 GUI jobs. Confirmation owns immutable bytes/range/output snapshots.
use crate::{
    multibus::{self, Ctx},
    spi,
    widgets::{self, Tone},
    worker::Job,
};
use eframe::egui;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Instant,
};
use usb_i2c::flash::{self as nor, Operation, Report, Request};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Read,
    Program,
    Verify,
    Erase,
}
impl Mode {
    fn label(self) -> &'static str {
        match self {
            Self::Read => "读取 BIN",
            Self::Program => "编程 BIN",
            Self::Verify => "校验 BIN",
            Self::Erase => "区域擦除",
        }
    }
}
struct Running {
    cancel: Arc<AtomicBool>,
    started: Instant,
    operation: String,
}
pub struct Flash {
    hz: String,
    offset: String,
    length: String,
    mode: Mode,
    input: Option<(PathBuf, Vec<u8>)>,
    output: PathBuf,
    pending: Option<Request>,
    running: Option<Running>,
    identified: Option<[u8; 3]>,
    pub progress: Option<nor::Progress>,
    pub report: Option<Report>,
    message: String,
    input_page: usize,
    result_page: usize,
}
impl Default for Flash {
    fn default() -> Self {
        Self {
            hz: "1000000".into(),
            offset: "0x000000".into(),
            length: "4096".into(),
            mode: Mode::Read,
            input: None,
            output: std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join("Documents/USB-I2C/Flash"),
            pending: None,
            running: None,
            identified: None,
            progress: None,
            report: None,
            message: String::new(),
            input_page: 0,
            result_page: 0,
        }
    }
}
impl Flash {
    pub fn running(&self) -> bool {
        self.running.is_some()
    }
    pub fn cancel(&self) {
        if let Some(r) = &self.running {
            r.cancel.store(true, Ordering::Relaxed);
        }
    }
    pub fn connection_changed(&mut self) {
        self.pending = None;
        self.identified = None;
    }
    pub fn failed(&mut self, message: &str) {
        self.running = None;
        self.pending = None;
        self.message = message.into();
    }
    pub fn finish(&mut self, report: Report) {
        self.running = None;
        self.progress = None;
        self.result_page = 0;
        self.identified = report
            .jedec
            .filter(|id| matches!(id, [0xef, 0x40, 0x18] | [0xef, 0x70, 0x18]));
        self.message = if report.complete {
            "作业完成".into()
        } else {
            report.error.clone().unwrap_or_else(|| "作业未完成".into())
        };
        self.report = Some(report);
    }
    fn request(
        &self,
        operation: Operation,
        caps: Option<&usb_i2c::multibus::Capabilities>,
    ) -> Result<Request, String> {
        let hz = multibus::number(&self.hz)?;
        let caps = caps.ok_or("设备未提供 SPI 能力")?;
        if !(caps.spi_min_hz..=caps.spi_max_hz).contains(&hz) {
            return Err("SPI 速率超出当前设备能力".into());
        }
        let offset = if matches!(operation, Operation::Identify) {
            0
        } else {
            multibus::number(&self.offset)?
        };
        let r = Request {
            offset,
            hz,
            operation,
            output_dir: self.output.clone(),
        };
        r.validate().map_err(|e| e.to_string())?;
        Ok(r)
    }
    fn operation(&self) -> Result<Operation, String> {
        match self.mode {
            Mode::Read => Ok(Operation::Read(multibus::number(&self.length)?)),
            Mode::Erase => Ok(Operation::Erase(multibus::number(&self.length)?)),
            Mode::Program | Mode::Verify => {
                let data = self.input.as_ref().ok_or("先选择输入 BIN")?.1.clone();
                Ok(if self.mode == Mode::Program {
                    Operation::Program(data)
                } else {
                    Operation::Verify(data)
                })
            }
        }
    }
    fn begin(&mut self, r: Request) -> Job {
        let cancel = Arc::new(AtomicBool::new(false));
        self.running = Some(Running {
            cancel: cancel.clone(),
            started: Instant::now(),
            operation: r.operation.name().into(),
        });
        self.pending = None;
        self.progress = None;
        self.message.clear();
        Job::Flash { request: r, cancel }
    }
    fn load(&mut self, path: PathBuf) -> Result<(), String> {
        let size = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
        if size == 0 || size > u64::from(nor::CAPACITY) {
            return Err("BIN 大小应为 1 B–16 MiB".into());
        }
        // Bound reading even if the file grows after metadata was inspected.
        use std::io::Read;
        let file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
        let mut data = Vec::new();
        file.take(u64::from(nor::CAPACITY) + 1)
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        if data.is_empty() || data.len() > nor::CAPACITY as usize {
            return Err("BIN 大小应为 1 B–16 MiB".into());
        }
        self.input = Some((path, data));
        self.input_page = 0;
        self.pending = None;
        Ok(())
    }
}
fn length(r: &Request) -> usize {
    match &r.operation {
        Operation::Identify => 0,
        Operation::Read(n) | Operation::Erase(n) => *n as usize,
        Operation::Program(b) | Operation::Verify(b) => b.len(),
    }
}
pub fn page(ui: &mut egui::Ui, f: &mut Flash, cx: Ctx<'_>) -> Option<Job> {
    if f.running() && ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        f.cancel();
    }
    let mut job = None;
    widgets::page_head(
        ui,
        "SPI Flash",
        Some(("W25Q128", Tone::Neutral)),
        "16 MiB · SPI3 / CS0 · Mode 0 · MSB first",
        |_| {},
    );
    ui.add_space(10.0);
    widgets::panel(
        ui,
        "器件与文件",
        |_| {},
        |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("SPI 速率");
                ui.add_enabled(
                    !cx.busy && f.pending.is_none(),
                    egui::TextEdit::singleline(&mut f.hz).desired_width(100.0),
                );
                ui.label("Hz");
                if widgets::ink_button(ui, cx.ready() && f.pending.is_none(), "识别器件").clicked()
                {
                    match f.request(Operation::Identify, cx.caps) {
                        Ok(r) => job = Some(f.begin(r)),
                        Err(e) => f.message = e,
                    }
                }
                if let Some(id) = f.identified {
                    widgets::badge(ui, &format!("JEDEC {}", spi::hex(&id)), Tone::Green);
                } else {
                    widgets::badge(ui, "待识别", Tone::Neutral);
                }
            });
            ui.add_enabled_ui(!cx.busy && f.pending.is_none(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    if widgets::quiet_button(ui, true, "选择输入 BIN").clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("Binary", &["bin"])
                            .pick_file()
                        {
                            if let Err(e) = f.load(path) {
                                f.message = e;
                            }
                        }
                    }
                    if let Some((path, bytes)) = &f.input {
                        ui.label(format!(
                            "{} · {} B",
                            path.file_name().unwrap_or_default().to_string_lossy(),
                            bytes.len()
                        ));
                    } else {
                        widgets::muted(ui, "尚未选择输入文件");
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if widgets::quiet_button(ui, true, "选择输出目录").clicked() {
                        if let Some(path) = rfd::FileDialog::new().pick_folder() {
                            f.output = path;
                        }
                    }
                    ui.label(f.output.to_string_lossy());
                });
            });
            widgets::note(ui,"仅支持 JEDEC EF4018 / EF7018；每次作业重新识别。读取 BIN、报告和擦写前备份保存在独立作业目录。");
        },
    );
    ui.add_space(12.0);
    widgets::panel(
        ui,
        "作业与范围",
        |_| {},
        |ui| {
            ui.add_enabled_ui(!cx.busy && f.pending.is_none(), |ui| {
                widgets::pick(
                    ui,
                    &mut f.mode,
                    &[
                        (Mode::Read, "读取 BIN"),
                        (Mode::Program, "编程 BIN"),
                        (Mode::Verify, "校验 BIN"),
                        (Mode::Erase, "区域擦除"),
                    ],
                );
                ui.horizontal_wrapped(|ui| {
                    ui.label("起始地址");
                    ui.add(egui::TextEdit::singleline(&mut f.offset).desired_width(120.0));
                    if matches!(f.mode, Mode::Read | Mode::Erase) {
                        ui.label("长度");
                        ui.add(egui::TextEdit::singleline(&mut f.length).desired_width(100.0));
                        ui.label("B");
                    } else {
                        ui.label(format!(
                            "输入长度 {} B",
                            f.input.as_ref().map_or(0, |(_, b)| b.len())
                        ));
                    }
                });
                let ready = cx.ready() && f.identified.is_some();
                let button = if matches!(f.mode, Mode::Program | Mode::Erase) {
                    "检查操作范围"
                } else {
                    f.mode.label()
                };
                if widgets::ink_button(ui, ready, button).clicked() {
                    match f.operation().and_then(|op| f.request(op, cx.caps)) {
                        Ok(r)
                            if matches!(
                                r.operation,
                                Operation::Program(_) | Operation::Erase(_)
                            ) =>
                        {
                            f.pending = Some(r)
                        }
                        Ok(r) => job = Some(f.begin(r)),
                        Err(e) => f.message = e,
                    }
                }
            });
            if let Some(r) = &f.pending {
                let (start, end) = r.affected_range();
                widgets::summary_strip(
                    ui,
                    &[
                        ("操作", r.operation.name().into()),
                        ("写入范围", format!("0x{:06X} + {} B", r.offset, length(r))),
                        ("扇区范围", format!("0x{start:06X}–0x{:06X}", end - 1)),
                    ],
                    "已锁定参数和输入文件快照；执行期间不会使用修改后的内容。",
                );
                widgets::note(
                    ui,
                    &format!(
                        "备份目录：{}。编程先备份受影响扇区，擦除后恢复范围外数据并读回校验。",
                        r.output_dir.display()
                    ),
                );
                ui.horizontal_wrapped(|ui| {
                    if widgets::ink_button(ui, cx.ready(), "确认执行此范围").clicked() {
                        let r = f.pending.take().unwrap();
                        job = Some(f.begin(r));
                    }
                    if widgets::quiet_button(ui, !cx.busy, "放弃此快照").clicked() {
                        f.pending = None;
                    }
                });
            }
            widgets::note(
                ui,
                "区域擦除的地址与长度必须按 4096 B 对齐。编程可跨页、跨扇区，范围外数据保留。",
            );
        },
    );
    if let Some(run) = &f.running {
        ui.add_space(12.0);
        widgets::panel(
            ui,
            "作业进行中",
            |_| {},
            |ui| {
                ui.label(format!(
                    "{} · {:.1} s",
                    run.operation,
                    run.started.elapsed().as_secs_f64()
                ));
                if let Some(p) = f.progress {
                    ui.label(format!("{} · {} / {} B", phase(p.phase), p.done, p.total));
                    ui.add(
                        egui::ProgressBar::new(p.done as f32 / p.total.max(1) as f32)
                            .show_percentage(),
                    );
                } else {
                    ui.spinner();
                }
                if run.cancel.load(Ordering::Relaxed) {
                    widgets::note(ui, "已请求取消，等待当前安全边界完成。请保持设备连接。");
                } else if widgets::quiet_button(ui, true, "取消作业 · Esc").clicked() {
                    f.cancel();
                }
                widgets::note(
                    ui,
                    "取消会完成当前扇区恢复与校验后停止；已完成的扇区不会回滚。",
                );
            },
        );
    }
    ui.add_space(12.0);
    egui::CollapsingHeader::new("输入 BIN 预览")
        .id_salt("flash_input")
        .show(ui, |ui| {
            if let Some((path, data)) = &f.input {
                ui.label(path.to_string_lossy());
                pager(ui, &mut f.input_page, data.len());
                spi::hex_view(ui, data, 0, f.input_page);
            } else {
                widgets::note(ui, "选择 BIN 后可预览文件内容。");
            }
        });
    ui.add_space(10.0);
    widgets::panel(
        ui,
        "最近作业结果",
        |_| {},
        |ui| {
            if let Some(r) = &f.report {
                let label = if r.complete {
                    "完成"
                } else if r.cancelled {
                    "已取消"
                } else {
                    "失败"
                };
                widgets::summary_strip(
                    ui,
                    &[
                        ("操作", r.operation.clone()),
                        ("状态", label.into()),
                        (
                            "完成长度",
                            format!("{} / {} B", r.completed_bytes, r.requested_bytes),
                        ),
                        ("配置 SCLK", format!("{} Hz", r.actual_hz)),
                    ],
                    "最近一次已完成的作业结果；重新连接后保留为历史记录。",
                );
                if let Some(e) = &r.error {
                    widgets::error(ui, e);
                }
                if r.result_unknown {
                    widgets::error(
                        ui,
                        "部分操作结果未知。保留备份，重新识别并读回确认后再操作。",
                    );
                }
                if let Some(path) = &r.directory {
                    ui.label(format!("作业目录：{}", path.display()));
                }
                if let Some(path) = &r.backup {
                    ui.label(format!("原始备份：{}", path.display()));
                }
                ui.horizontal_wrapped(|ui| {
                    if widgets::quiet_button(ui, true, "导出报告 JSON").clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .set_file_name("flash-report.json")
                            .save_file()
                        {
                            f.message = match serde_json::to_vec_pretty(&r.value())
                                .map_err(|e| e.to_string())
                                .and_then(|b| std::fs::write(path, b).map_err(|e| e.to_string()))
                            {
                                Ok(_) => "报告已导出".into(),
                                Err(e) => e,
                            };
                        }
                    }
                    if widgets::quiet_button(ui, !r.data.is_empty(), "另存读取 BIN").clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .set_file_name("flash-read.bin")
                            .save_file()
                        {
                            f.message = match std::fs::write(path, &r.data) {
                                Ok(_) => "BIN 已保存".into(),
                                Err(e) => e.to_string(),
                            };
                        }
                    }
                });
                if !r.data.is_empty() {
                    pager(ui, &mut f.result_page, r.data.len());
                    spi::hex_view(ui, &r.data, r.offset, f.result_page);
                }
            } else {
                widgets::note(
                    ui,
                    "尚无作业结果。先识别器件，再选择读取、编程、校验或擦除。",
                );
            }
        },
    );
    if !f.message.is_empty() {
        widgets::note(ui, &f.message);
    }
    job
}
fn pager(ui: &mut egui::Ui, page: &mut usize, len: usize) {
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
fn phase(s: &str) -> &str {
    match s {
        "backup" => "备份原始扇区",
        "read" => "读取",
        "verify" => "校验",
        "program" => "编程",
        "erase" => "擦除",
        _ => s,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn confirmation_owns_snapshot_and_disconnect_invalidates_it() {
        let mut f = Flash::default();
        let r = Request {
            offset: 0x123,
            hz: 1000000,
            operation: Operation::Program(vec![0xa5; 300]),
            output_dir: PathBuf::from("original"),
        };
        f.pending = Some(r);
        f.offset = "0".into();
        f.input = Some((PathBuf::new(), vec![0]));
        let r = f.pending.as_ref().unwrap();
        assert_eq!(r.offset, 0x123);
        assert_eq!(length(r), 300);
        assert_eq!(r.output_dir, PathBuf::from("original"));
        f.identified = Some([0xef, 0x40, 0x18]);
        f.connection_changed();
        assert!(f.pending.is_none() && f.identified.is_none());
    }
    #[test]
    fn cancel_is_shared_with_worker_and_result_is_real() {
        let mut f = Flash::default();
        let r = Request {
            offset: 0,
            hz: 1000000,
            operation: Operation::Read(16),
            output_dir: PathBuf::new(),
        };
        let report = Report::rejected(&r, "timeout");
        let Job::Flash { cancel, .. } = f.begin(r) else {
            panic!()
        };
        assert!(f.running());
        f.cancel();
        assert!(cancel.load(Ordering::Relaxed));
        f.finish(report);
        assert!(!f.running());
        assert!(!f.report.as_ref().unwrap().complete);
        assert!(f.identified.is_none());
    }
    #[test]
    fn rejects_empty_or_outside_ranges() {
        let f = Flash {
            input: Some((PathBuf::new(), vec![])),
            mode: Mode::Program,
            ..Default::default()
        };
        let r = Request {
            offset: 0,
            hz: 1000000,
            operation: f.operation().unwrap(),
            output_dir: PathBuf::new(),
        };
        assert!(r.validate().is_err());
    }
}
