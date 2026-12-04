//! Shared layout and hex-display helpers used by EEPROM.

use eframe::egui;

use crate::theme;
use crate::widgets;

pub const STEPS: [&str; 3] = ["配置与检查", "执行任务", "验证与报告"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    Check,
    Run,
    Report,
}

/// Key and value on one line, the key in a fixed column.
pub fn line(ui: &mut egui::Ui, key: &str, value: &str, mono: bool, last: bool) {
    let t = theme::of(ui);
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(104.0, 20.0), egui::Sense::hover());
        ui.painter().text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            key,
            egui::FontId::proportional(12.0),
            t.muted,
        );
        let text = egui::RichText::new(value).color(t.fg);
        let text = if mono {
            text.monospace()
        } else {
            text.size(12.5)
        };
        ui.add(egui::Label::new(text).wrap());
    });
    if !last {
        widgets::hairline(ui);
    }
}

/// Offset, 16 hex bytes, and ASCII per row; bytes for which `mark` holds
/// sit on the accent's soft fill.
pub fn hex_rows(ui: &mut egui::Ui, base: u32, data: &[u8], mark: impl Fn(u32) -> bool) {
    let t = theme::of(ui);
    let mono = egui::FontId::monospace(11.5);
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(6), t.card2);
    let hex_x = rect.left() + 86.0;
    let cell = 22.0;
    let ascii_x = hex_x + 16.0 * cell + 14.0;
    for (x, name) in [
        (rect.left() + 8.0, "偏移"),
        (hex_x, "数据 / HEX · 16 B"),
        (ascii_x, "ASCII"),
    ] {
        ui.painter().text(
            egui::pos2(x, rect.center().y),
            egui::Align2::LEFT_CENTER,
            name,
            egui::FontId::proportional(11.0),
            t.muted,
        );
    }
    for (r, row) in data.chunks(16).enumerate() {
        let addr = base + r as u32 * 16;
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), egui::Sense::hover());
        let p = ui.painter();
        p.hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            egui::Stroke::new(1.0, t.line2),
        );
        p.text(
            egui::pos2(rect.left() + 8.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            format!("{addr:08X}"),
            mono.clone(),
            t.muted,
        );
        let mut ascii = String::new();
        for (i, b) in row.iter().enumerate() {
            let x = hex_x + i as f32 * cell;
            if mark(addr + i as u32) {
                p.rect_filled(
                    egui::Rect::from_min_size(
                        egui::pos2(x - 3.0, rect.top() + 3.0),
                        egui::vec2(cell - 2.0, rect.height() - 6.0),
                    ),
                    egui::CornerRadius::same(3),
                    t.accent_soft,
                );
            }
            p.text(
                egui::pos2(x, rect.center().y),
                egui::Align2::LEFT_CENTER,
                format!("{b:02X}"),
                mono.clone(),
                t.fg,
            );
            ascii.push(if (0x20..0x7f).contains(b) {
                *b as char
            } else {
                '.'
            });
        }
        p.text(
            egui::pos2(ascii_x, rect.center().y),
            egui::Align2::LEFT_CENTER,
            ascii,
            mono.clone(),
            t.fg2,
        );
    }
}

/// `0x0000–0x007F` for `len` bytes at `start`, `digits` hex digits wide.
pub fn range_text(start: u32, len: u32, digits: usize) -> String {
    let end = start + (len.max(1) - 1);
    format!("0x{start:0digits$X} – 0x{end:0digits$X}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_read_well() {
        assert_eq!(range_text(0, 128, 4), "0x0000 – 0x007F");
        assert_eq!(range_text(0x10000, 0x40000, 8), "0x00010000 – 0x0004FFFF");
        assert_eq!(range_text(0xffff_fff0, 16, 8), "0xFFFFFFF0 – 0xFFFFFFFF");
    }
}
