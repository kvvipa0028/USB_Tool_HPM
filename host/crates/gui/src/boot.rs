//! Device USB Bootloader upgrade page (`0x60..=0x66`).
//!
//! Executes on the single USB worker thread (against real USB or the explicit
//! `--offline` model) and never auto-retries failed mutating flash/commit ops.

use std::path::PathBuf;

use eframe::egui;
use usb_i2c::boot::{
    verify_image, BootDetail, BootInfo, BootMode, BootState, FlashEncMode, FwHeader,
    DEV_SIGN_PUBKEY,
};

use crate::theme;
use crate::widgets::{self, Tone};
use crate::worker::{BootFailure, BootJob, BootOp, BootOutcome, BootProgress};

#[derive(Clone, Copy)]
pub struct Ctx {
    pub connected: bool,
    pub offline: bool,
    pub busy: bool,
}

pub struct Boot {
    pub info: Option<BootInfo>,
    pub info_offline: bool,
    pub image_path: Option<PathBuf>,
    pub image_bytes: Option<Vec<u8>>,
    pub image_header: Option<FwHeader>,
    pub image_error: Option<String>,
    pub auto_confirm: bool,
    pub no_reboot: bool,
    pub ack_write: bool,
    pub running: bool,
    pub progress: Option<BootProgress>,
    pub last_error: Option<(String, bool)>,
    pub log: Vec<String>,
}

impl Default for Boot {
    fn default() -> Self {
        Self {
            info: None,
            info_offline: false,
            image_path: None,
            image_bytes: None,
            image_header: None,
            image_error: None,
            auto_confirm: true,
            no_reboot: false,
            ack_write: false,
            running: false,
            progress: None,
            last_error: None,
            log: Vec::new(),
        }
    }
}

impl Boot {
    pub fn running(&self) -> bool {
        self.running
    }

    pub fn load_bytes(&mut self, path: PathBuf, bytes: Vec<u8>) {
        self.image_path = Some(path);
        self.last_error = None;
        match verify_image(&bytes, &DEV_SIGN_PUBKEY) {
            Ok(hdr) => {
                self.push_log(format!(
                    "已校验镜像 v{} (seq {}, {} 字节)",
                    hdr.version, hdr.build_seq, hdr.payload_size
                ));
                self.image_header = Some(hdr);
                self.image_bytes = Some(bytes);
                self.image_error = None;
            }
            Err(e) => {
                self.image_header = None;
                self.image_bytes = None;
                self.image_error = Some(format!("镜像校验失败：{e}"));
                self.push_log(format!("镜像校验失败：{e}"));
            }
        }
    }

    pub fn load_file(&mut self, path: PathBuf) {
        match std::fs::read(&path) {
            Ok(bytes) => self.load_bytes(path, bytes),
            Err(e) => {
                self.image_path = Some(path);
                self.image_header = None;
                self.image_bytes = None;
                self.image_error = Some(format!("读取文件失败：{e}"));
            }
        }
    }

    pub fn clear_image(&mut self) {
        self.image_path = None;
        self.image_bytes = None;
        self.image_header = None;
        self.image_error = None;
        self.ack_write = false;
    }

    pub fn start(&mut self, job: &BootJob) {
        self.running = true;
        self.last_error = None;
        self.progress = match job {
            BootJob::Flash { .. } => Some(BootProgress {
                stage: "准备升级".into(),
                done_bytes: 0,
                total_bytes: self
                    .image_header
                    .as_ref()
                    .map_or(1, |h| u64::from(h.payload_size)),
            }),
            BootJob::Reboot { to_bootloader } => Some(BootProgress {
                stage: if *to_bootloader {
                    "正在重启进入 Bootloader".into()
                } else {
                    "正在重启进入应用".into()
                },
                done_bytes: 0,
                total_bytes: 2,
            }),
            _ => None,
        };
    }

    pub fn on_progress(&mut self, progress: BootProgress) {
        self.progress = Some(progress);
    }

    pub fn finish(&mut self, result: Result<BootOutcome, BootFailure>) -> (String, Tone) {
        self.running = false;
        self.progress = None;
        match result {
            Ok(out) => {
                self.last_error = None;
                self.info_offline = out.offline;
                if let Some(info) = out.info.clone() {
                    self.info = Some(info);
                }
                for line in out.log {
                    self.push_log(line);
                }
                let msg = match out.op {
                    BootOp::Info => self
                        .info
                        .as_ref()
                        .map(|i| {
                            format!(
                                "Boot 状态：{} / {} ({})",
                                mode_label(i.mode),
                                state_label(i.state),
                                i.running_version
                            )
                        })
                        .unwrap_or_else(|| "已读取 Boot 状态".into()),
                    BootOp::Confirm => "已确认当前应用固件".into(),
                    BootOp::RebootToBootloader => "已切换到 Bootloader 模式".into(),
                    BootOp::RebootToApp => "已重启进入应用模式".into(),
                    BootOp::Flash => {
                        let ver = out.verified_version.as_deref().unwrap_or("-");
                        if let Some(sha) = out.device_sha256_hex.as_deref() {
                            let short = if sha.len() >= 16 { &sha[..16] } else { sha };
                            self.push_log(format!("设备确认 SHA-256：{short}…"));
                        }
                        format!("本机固件 v{ver} 升级完成")
                    }
                };
                (msg, Tone::Green)
            }
            Err(fail) => {
                for line in fail.log {
                    self.push_log(line);
                }
                self.last_error = Some((fail.message.clone(), fail.result_unknown));
                let summary = if fail.result_unknown {
                    format!("{}：结果未知，未自动重试。{}", op_name(fail.op), fail.message)
                } else {
                    format!("{}失败：{}", op_name(fail.op), fail.message)
                };
                (summary, Tone::Red)
            }
        }
    }

    pub fn worker_failed(&mut self, msg: &str) {
        self.running = false;
        self.progress = None;
        self.last_error = Some((msg.to_owned(), false));
        self.push_log(msg.to_owned());
    }

    pub fn on_connection_changed(&mut self, offline: bool) {
        if self.info_offline != offline {
            self.info = None;
            self.info_offline = offline;
        }
    }

    fn push_log(&mut self, line: String) {
        self.log.push(line);
        if self.log.len() > 200 {
            let extra = self.log.len() - 200;
            self.log.drain(0..extra);
        }
    }
}

pub fn page(ui: &mut egui::Ui, state: &mut Boot, ctx: Ctx) -> Option<BootJob> {
    let mut job = None;

    let head_badge = match &state.info {
        _ if ctx.offline => Some(("离线模型", Tone::Amber)),
        Some(info) => Some((mode_label(info.mode), mode_tone(info.mode))),
        None => None,
    };

    widgets::page_head(
        ui,
        "本机固件升级",
        head_badge,
        "经 USB Bootloader（0x60..0x66）写入 .ubtfw 镜像、校验 Ed25519/SHA-256 并管理 Slot A/B/C 回滚。",
        |ui| {
            if widgets::action_button(ui, !ctx.busy, "刷新状态").clicked() {
                job = Some(BootJob::Info);
            }
        },
    );

    let summary = state.info.as_ref();
    let mode_text = summary.map_or("未读取", |i| mode_label(i.mode)).to_owned();
    let run_ver = summary.map_or("-", |i| i.running_version.as_str()).to_owned();
    let slot_state = summary.map_or("-", |i| state_label(i.state)).to_owned();
    let img_ver = state
        .image_header
        .as_ref()
        .map_or("未加载".to_owned(), |h| format!("v{}", h.version));
    let scope_note = if ctx.offline {
        "当前连接离线状态模型（未发送 USB）"
    } else if ctx.connected {
        "已连接应用：重启或升级将自动重连 USB"
    } else {
        "未连接顶栏也可在 Bootloader 模式下直接读取或刷写"
    };
    widgets::summary_strip(
        ui,
        &[
            ("模式", mode_text),
            ("运行版本", run_ver),
            ("槽位状态", slot_state),
            ("待刷镜像", img_ver),
        ],
        scope_note,
    );
    ui.add_space(12.0);

    widgets::work_columns(
        ui,
        state,
        360.0,
        780.0,
        |ui, st| {
            if let Some(j) = left_column(ui, st, ctx) {
                job = Some(j);
            }
        },
        |ui, st| {
            right_column(ui, st);
        },
    );

    job
}

fn left_column(ui: &mut egui::Ui, state: &mut Boot, ctx: Ctx) -> Option<BootJob> {
    let mut job = None;
    let t = theme::of(ui);

    let has_path = state.image_path.is_some();
    let mut clear_img = false;
    let mut pick_img = false;
    widgets::panel(
        ui,
        "固件镜像 (.ubtfw)",
        |ui| {
            clear_img = widgets::quiet_button(ui, has_path && !ctx.busy, "清空").clicked();
            pick_img = widgets::action_button(ui, !ctx.busy, "选择镜像").clicked();
        },
        |ui| {
            let (badge_text, badge_tone) = if state.image_header.is_some() {
                ("校验通过", Tone::Green)
            } else if state.image_error.is_some() {
                ("校验失败", Tone::Red)
            } else {
                ("未选择", Tone::Neutral)
            };
            ui.horizontal(|ui| {
                widgets::badge(ui, badge_text, badge_tone);
                let name = state
                    .image_path
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "尚未加载 .ubtfw 文件".into());
                ui.add(egui::Label::new(egui::RichText::new(name).size(12.0).color(t.fg2)).truncate());
            });
            if let Some(err) = &state.image_error {
                widgets::error(ui, err);
            }
            if let Some(hdr) = &state.image_header {
                ui.add_space(4.0);
                widgets::kv(ui, "目标版本", &format!("v{} (seq {})", hdr.version, hdr.build_seq), t.fg, false);
                widgets::kv(ui, "固件大小", &format!("{} B", hdr.payload_size), t.fg, false);
                widgets::kv(ui, "加载地址", &format!("0x{:08x}", hdr.load_addr), t.fg2, false);
                let sha_short = if hdr.payload_sha256_hex.len() >= 16 {
                    format!("{}…", &hdr.payload_sha256_hex[..16])
                } else {
                    hdr.payload_sha256_hex.clone()
                };
                widgets::kv(ui, "SHA-256", &sha_short, t.muted, true);
            } else {
                widgets::note(
                    ui,
                    "镜像加载时会立即使用内置开发密钥校验头 CRC32、Ed25519 与数据 SHA-256。",
                );
            }
        },
    );
    if clear_img {
        state.clear_image();
    }
    if pick_img {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("UBT Firmware", &["ubtfw"])
            .pick_file()
        {
            state.load_file(path);
        }
    }

    ui.add_space(12.0);

    let can_flash = !ctx.busy && state.image_bytes.is_some() && state.ack_write;
    let mut flash_clicked = false;
    widgets::panel(
        ui,
        "升级与模式控制",
        |ui| {
            flash_clicked = widgets::ink_button(ui, can_flash, "开始本机升级").clicked();
        },
        |ui| {
            ui.add_enabled_ui(!ctx.busy, |ui| {
                widgets::check(ui, &mut state.no_reboot, "仅写入并提交，暂不重启");
                if !state.no_reboot {
                    widgets::check(ui, &mut state.auto_confirm, "重启进入应用后自动确认固件");
                }
                widgets::check(
                    ui,
                    &mut state.ack_write,
                    "确认写入本机固件（仅开发测试密钥，不写入 OTP）",
                );
            });

            widgets::hairline(ui);

            ui.horizontal_wrapped(|ui| {
                let is_trial = state
                    .info
                    .as_ref()
                    .is_some_and(|i| i.state == BootState::Trial && i.mode == BootMode::SlotApp);
                let confirm_enabled = !ctx.busy
                    && state.info.as_ref().is_none_or(|i| i.mode != BootMode::Standalone)
                    && (is_trial || state.info.is_none());
                if widgets::action_button(ui, confirm_enabled, "确认当前固件").clicked() {
                    job = Some(BootJob::Confirm);
                }
                if widgets::action_button(ui, !ctx.busy, "重启到 Bootloader").clicked() {
                    job = Some(BootJob::Reboot {
                        to_bootloader: true,
                    });
                }
                if widgets::action_button(ui, !ctx.busy, "重启到应用").clicked() {
                    job = Some(BootJob::Reboot {
                        to_bootloader: false,
                    });
                }
            });

            widgets::note(
                ui,
                "注意：切入 Bootloader 或重启应用会重新连接 USB；写入阶段失败不自动重试，请先刷新状态确认。",
            );
        },
    );
    if flash_clicked {
        if let Some(bytes) = state.image_bytes.clone() {
            let confirm = state.auto_confirm && !state.no_reboot;
            job = Some(BootJob::Flash {
                image: bytes,
                confirm,
                no_reboot: state.no_reboot,
            });
        }
    }

    job
}

fn right_column(ui: &mut egui::Ui, state: &mut Boot) {
    let t = theme::of(ui);

    widgets::panel(
        ui,
        "设备 Bootloader 与槽位状态",
        |ui| {
            if let Some(info) = &state.info {
                widgets::badge(ui, state_label(info.state), state_tone(info.state));
            } else {
                widgets::badge(ui, "待读取", Tone::Neutral);
            }
        },
        |ui| {
            if let Some(info) = &state.info {
                widgets::kv(ui, "运行模式", mode_label(info.mode), t.fg, false);
                widgets::kv(ui, "运行版本", &info.running_version, t.fg, false);
                widgets::kv(
                    ui,
                    "Slot A 镜像",
                    &format!(
                        "v{} (seq {}, {} B)",
                        info.active_version, info.active_build_seq, info.slot_a_size
                    ),
                    t.fg2,
                    false,
                );
                widgets::kv(
                    ui,
                    "启动状态",
                    &format!(
                        "{}（计数 {}/{}）",
                        state_label(info.state),
                        info.boot_attempts,
                        info.max_attempts
                    ),
                    state_color(info.state, &t),
                    false,
                );
                let backup = match (&info.slot_c_valid, &info.slot_c_version) {
                    (true, Some(v)) => format!("有效 (v{v})"),
                    (true, None) => "有效".into(),
                    (false, _) => "无有效备份".into(),
                };
                widgets::kv(ui, "Slot C 备份", &backup, t.fg2, false);
                widgets::kv(
                    ui,
                    "信息区 / 错误",
                    &format!(
                        "M0:{} M1:{} seq={} · {}",
                        bool_tag(info.meta0_valid),
                        bool_tag(info.meta1_valid),
                        info.meta_seq,
                        detail_label(info.last_error)
                    ),
                    if info.last_error == BootDetail::None {
                        t.muted
                    } else {
                        t.amber
                    },
                    false,
                );
                widgets::kv(ui, "芯片编号", &info.uid_hex, t.muted, true);
                let fp_short = if info.binding_fingerprint_hex.len() >= 8 {
                    &info.binding_fingerprint_hex[..8]
                } else {
                    info.binding_fingerprint_hex.as_str()
                };
                let otp_tag = if info.otp_security_flags == 0 {
                    "未写入"
                } else {
                    "已配置"
                };
                let (enc_text, enc_color) = match info.flash_enc_mode {
                    FlashEncMode::PerDeviceExipV1 => {
                        let active_tag = if (info.flash_enc_flags & 0x10) != 0 {
                            " · EXIP实时解密中"
                        } else {
                            ""
                        };
                        let keym_tag = if (info.flash_enc_flags & 0x04) != 0 {
                            "KEYM"
                        } else {
                            "UID"
                        };
                        (
                            format!(
                                "一机一密 ({keym_tag}) · 标识 {fp_short}… · OTP {otp_tag}{active_tag}"
                            ),
                            if info.last_error == BootDetail::BindingMismatch {
                                t.red
                            } else {
                                t.green
                            },
                        )
                    }
                    FlashEncMode::None => ("未启用 (独立应用 / 旧固件)".into(), t.muted),
                    FlashEncMode::Unknown(v) => (format!("未知 ({v})"), t.amber),
                };
                widgets::kv(ui, "Flash 加密", &enc_text, enc_color, false);
            } else {
                widgets::muted(
                    ui,
                    "点击顶部「刷新状态」读取当前 Bootloader 模式、Slot A/B/C 版本与芯片编号。",
                );
            }
        },
    );

    ui.add_space(12.0);

    let has_log = !state.log.is_empty();
    let mut clear_log = false;
    widgets::panel(
        ui,
        "升级进度与日志",
        |ui| {
            clear_log = widgets::quiet_button(ui, has_log && !state.running, "清空").clicked();
        },
        |ui| {
            if let Some(p) = &state.progress {
                let frac = if p.total_bytes > 0 {
                    p.done_bytes as f32 / p.total_bytes as f32
                } else {
                    0.0
                };
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(&p.stage).size(12.0).color(t.fg));
                    widgets::trailing(ui, 18.0, |ui| {
                        ui.label(
                            egui::RichText::new(format!("{} / {} B", p.done_bytes, p.total_bytes))
                                .monospace()
                                .size(11.5)
                                .color(t.muted),
                        );
                    });
                });
                widgets::progress(ui, frac);
                ui.add_space(4.0);
            }

            if let Some((err, unknown)) = &state.last_error {
                let prefix = if *unknown {
                    "结果未知，未自动重试，请先刷新状态确认："
                } else {
                    "最近错误："
                };
                widgets::error(ui, &format!("{prefix}{err}"));
                ui.add_space(4.0);
            }

            if state.log.is_empty() {
                widgets::muted(ui, "暂无操作记录。");
            } else {
                egui::ScrollArea::vertical()
                    .max_height(210.0)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for line in &state.log {
                            ui.label(
                                egui::RichText::new(line)
                                    .monospace()
                                    .size(11.5)
                                    .color(t.fg2),
                            );
                        }
                    });
            }
        },
    );
    if clear_log {
        state.log.clear();
        state.last_error = None;
    }
}

fn mode_label(mode: BootMode) -> &'static str {
    match mode {
        BootMode::Standalone => "独立应用",
        BootMode::Bootloader => "Bootloader",
        BootMode::SlotApp => "应用槽位",
        BootMode::Unknown(_) => "未知模式",
    }
}

fn mode_tone(mode: BootMode) -> Tone {
    match mode {
        BootMode::Bootloader => Tone::Amber,
        BootMode::SlotApp => Tone::Green,
        BootMode::Standalone | BootMode::Unknown(_) => Tone::Neutral,
    }
}

fn state_label(state: BootState) -> &'static str {
    match state {
        BootState::Empty => "空",
        BootState::Confirmed => "已确认",
        BootState::CopyBToA => "复制 B 到 A",
        BootState::Trial => "试用",
        BootState::RollbackCToA => "回滚 C 到 A",
        BootState::Unknown(_) => "未知",
    }
}

fn state_tone(state: BootState) -> Tone {
    match state {
        BootState::Confirmed => Tone::Green,
        BootState::Trial | BootState::CopyBToA | BootState::RollbackCToA => Tone::Amber,
        BootState::Empty => Tone::Red,
        BootState::Unknown(_) => Tone::Neutral,
    }
}

fn state_color(state: BootState, t: &theme::Tokens) -> egui::Color32 {
    state_tone(state).colors(t).0
}

fn detail_label(detail: BootDetail) -> &'static str {
    match detail {
        BootDetail::None => "正常",
        BootDetail::RollbackMaxAttempts => "超过试用次数已回滚",
        BootDetail::BindingMismatch => "芯片绑定不匹配（换板 Flash 已禁止）",
        BootDetail::CryptoHw => "硬件加解密异常",
        other => other.as_str(),
    }
}

fn bool_tag(ok: bool) -> &'static str {
    if ok {
        "Y"
    } else {
        "N"
    }
}

fn op_name(op: BootOp) -> &'static str {
    match op {
        BootOp::Info => "读取状态",
        BootOp::Confirm => "确认固件",
        BootOp::RebootToBootloader => "重启到 Bootloader",
        BootOp::RebootToApp => "重启到应用",
        BootOp::Flash => "升级",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts;
    use usb_i2c::boot::{pack_image, DEV_SIGN_SEED, UBT_FW_HDR_SIZE, UBT_HPM_DFU_SIG};

    fn signed_image() -> Vec<u8> {
        let mut payload = vec![0x5Au8; 4096];
        payload[..4].copy_from_slice(&UBT_HPM_DFU_SIG.to_le_bytes());
        pack_image(&payload, 0, 7, 3, 12, &DEV_SIGN_SEED).unwrap()
    }

    #[test]
    fn load_valid_and_tampered_image() {
        let mut boot = Boot::default();
        let img = signed_image();
        boot.load_bytes(PathBuf::from("test-v0.7.3.ubtfw"), img.clone());
        assert!(boot.image_error.is_none());
        assert!(boot.image_bytes.is_some());
        assert_eq!(boot.image_header.as_ref().unwrap().version, "0.7.3");

        let mut bad = img;
        bad[UBT_FW_HDR_SIZE + 8] ^= 0xFF;
        boot.load_bytes(PathBuf::from("tampered.ubtfw"), bad);
        assert!(boot.image_error.is_some());
        assert!(boot.image_bytes.is_none());
        assert!(boot.image_header.is_none());
    }

    #[test]
    fn headless_render_all_states() {
        let sample_info = usb_i2c::boot::OfflineBootModel::new().info();
        for dark in [false, true] {
            for mode in 0..3 {
                let ctx = egui::Context::default();
                fonts::install(&ctx);
                ctx.set_visuals(if dark {
                    egui::Visuals::dark()
                } else {
                    egui::Visuals::light()
                });
                let mut boot = Boot::default();
                let page_ctx = match mode {
                    0 => Ctx {
                        connected: false,
                        offline: false,
                        busy: false,
                    },
                    1 => {
                        boot.info = Some(sample_info.clone());
                        boot.info_offline = true;
                        Ctx {
                            connected: true,
                            offline: true,
                            busy: false,
                        }
                    }
                    _ => {
                        boot.info = Some(sample_info.clone());
                        boot.load_bytes(PathBuf::from("demo.ubtfw"), signed_image());
                        boot.running = true;
                        boot.progress = Some(BootProgress {
                            stage: "写入固件分块".into(),
                            done_bytes: 2048,
                            total_bytes: 4096,
                        });
                        Ctx {
                            connected: true,
                            offline: false,
                            busy: true,
                        }
                    }
                };
                let raw = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200.0, 800.0),
                    )),
                    ..Default::default()
                };
                let mut emitted = None;
                let mut out = ctx.run_ui(raw, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        emitted = page(ui, &mut boot, page_ctx);
                    });
                });
                assert!(emitted.is_none());
                assert!(!out.shapes.is_empty());
                out.textures_delta.clear();
                let primitives = ctx.tessellate(out.shapes, out.pixels_per_point);
                assert!(!primitives.is_empty());
                for p in primitives {
                    assert!(p.clip_rect.is_finite());
                    if let egui::epaint::Primitive::Mesh(m) = p.primitive {
                        assert!(m.vertices.iter().all(|v| v.pos.is_finite()));
                    }
                }
            }
        }
    }
}
