//! What the window-only pages share: the 保存配置 snapshot, a tick counter
//! for their demo generators, and number
//! parsing for their text fields. Nothing here touches USB.

use std::time::Duration;

use eframe::egui;

use crate::i2c::parse::clock;
use crate::theme;
use crate::widgets::{self, Tone};

/// Rows a page log keeps; older ones drop off.
pub const LOG_MAX: usize = 200;
/// How often a running demo generator wants a frame.
pub const TICK: Duration = Duration::from_millis(50);
pub const SAVE_HOVER: &str = "保存在本窗口，关闭后不保留";

/// Page-head badge: what the page is, and whether its demo is running.
pub fn badge(running: Option<&'static str>) -> (&'static str, Tone) {
    match running {
        Some(text) => (text, Tone::Green),
        None => ("本地演示", Tone::Neutral),
    }
}

/// 保存配置: a snapshot of a page's config, kept in the window only.
pub struct Saved<C> {
    snap: Option<(C, Duration)>,
}

impl<C> Default for Saved<C> {
    fn default() -> Self {
        Self { snap: None }
    }
}

impl<C: Clone + PartialEq> Saved<C> {
    pub fn dirty(&self, c: &C) -> bool {
        self.snap.as_ref().is_none_or(|(s, _)| s != c)
    }

    pub fn save(&mut self, c: &C, at: Duration) {
        self.snap = Some((c.clone(), at));
    }

    /// The page-head 保存配置 button.
    pub fn button(&mut self, ui: &mut egui::Ui, c: &C, now: Duration) {
        if widgets::action_button(ui, self.dirty(c), "保存配置")
            .on_hover_text(SAVE_HOVER)
            .clicked()
        {
            self.save(c, now);
        }
    }

    /// Config card foot: whether the draft matches the snapshot, and 撤销修改
    /// to go back to it. Returns true when the draft was put back.
    pub fn foot(&self, ui: &mut egui::Ui, c: &mut C) -> bool {
        let t = theme::of(ui);
        let dirty = self.dirty(c);
        let mut back = false;
        ui.horizontal(|ui| {
            ui.set_min_height(30.0);
            let (status, color) = match (&self.snap, dirty) {
                (None, _) => ("尚未保存".to_owned(), t.muted),
                (Some(_), true) => ("参数有修改".to_owned(), t.amber),
                (Some((_, at)), false) => (format!("已保存 · {}", clock(*at)), t.muted),
            };
            ui.label(egui::RichText::new(status).size(12.0).color(color));
            widgets::trailing(ui, 27.0, |ui| {
                let can = dirty && self.snap.is_some();
                if widgets::quiet_button(ui, can, "撤销修改").clicked() {
                    if let Some((s, _)) = &self.snap {
                        *c = s.clone();
                        back = true;
                    }
                }
            });
        });
        back
    }
}

/// `0x7E0`, `7e0`, or `0X7E0` up to `max`.
pub fn parse_hex(s: &str, max: u32, what: &str) -> Result<u32, String> {
    let s = s.trim();
    let h = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    match u32::from_str_radix(h, 16) {
        Ok(v) if v <= max => Ok(v),
        Ok(_) => Err(format!("{what}最大 0x{max:X}")),
        Err(_) => Err(format!("{what}填十六进制，如 0x{max:X}")),
    }
}

/// A whole number in `lo..=hi`.
pub fn parse_num(s: &str, lo: u32, hi: u32, what: &str) -> Result<u32, String> {
    s.trim()
        .parse::<u32>()
        .ok()
        .filter(|v| (lo..=hi).contains(v))
        .ok_or_else(|| format!("{what}填 {lo} 到 {hi} 的整数"))
}

/// Label of `v` in a pick list.
pub fn label<T: PartialEq>(options: &[(T, &'static str)], v: T) -> &'static str {
    options.iter().find(|o| o.0 == v).map_or("?", |o| o.1)
}

/// Upper-case hex bytes, `01 02 0A`.
pub fn hex_upper(data: &[u8]) -> String {
    let v: Vec<String> = data.iter().map(|b| format!("{b:02X}")).collect();
    v.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_tracks_the_snapshot() {
        let mut s = Saved::default();
        assert!(s.dirty(&1));
        s.save(&1, Duration::ZERO);
        assert!(!s.dirty(&1));
        assert!(s.dirty(&2));
    }

    #[test]
    fn numbers_parse() {
        assert_eq!(parse_hex("0x7E0", 0x7ff, "ID"), Ok(0x7e0));
        assert_eq!(parse_hex("7e0", 0x7ff, "ID"), Ok(0x7e0));
        assert_eq!(parse_hex("0x800", 0x7ff, "ID").unwrap_err(), "ID最大 0x7FF");
        assert!(parse_hex("zz", 0xff, "ID").is_err());
        assert_eq!(parse_num("100", 1, 1000, "周期"), Ok(100));
        assert!(parse_num("0", 1, 1000, "周期").is_err());
        assert_eq!(hex_upper(&[1, 0xab]), "01 AB");
    }
}
