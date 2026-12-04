//! Built-in capacitive touch controller presets, custom decoder, offline demo
//! synthesis, and CSV export.

use std::fmt::Write as _;

use crate::i2c_int::{I2cIntConfig, IntEdge, IntPull};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchPreset {
    Gt911,
    Ft5x06,
    Cst816,
    Custom,
}

impl TouchPreset {
    pub const ALL: [Self; 4] = [Self::Gt911, Self::Ft5x06, Self::Cst816, Self::Custom];

    pub fn slug(self) -> &'static str {
        match self {
            Self::Gt911 => "gt911",
            Self::Ft5x06 => "ft5x06",
            Self::Cst816 => "cst816",
            Self::Custom => "custom",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Gt911 => "GT911",
            Self::Ft5x06 => "FT5x06",
            Self::Cst816 => "CST816",
            Self::Custom => "自定义",
        }
    }

    pub fn default_resolution(self) -> (u16, u16) {
        match self {
            Self::Gt911 => (800, 480),
            Self::Ft5x06 => (480, 320),
            Self::Cst816 => (240, 240),
            Self::Custom => (480, 320),
        }
    }

    pub fn alternate_addr(self) -> Option<u8> {
        match self {
            Self::Gt911 => Some(0x14),
            _ => None,
        }
    }

    pub fn default_config(self) -> I2cIntConfig {
        match self {
            Self::Gt911 => I2cIntConfig {
                enable: true,
                edge: IntEdge::Falling,
                pull: IntPull::Up,
                slave_addr: 0x5D,
                write_data: vec![0x81, 0x4E],
                post_write_data: vec![0x81, 0x4E, 0x00],
                read_len: 41,
                initial_read: true,
                clear_on_arm: true,
                speed_hz: 400_000,
                min_interval_us: 1000,
            },
            Self::Ft5x06 => I2cIntConfig {
                enable: true,
                edge: IntEdge::Falling,
                pull: IntPull::Up,
                slave_addr: 0x38,
                write_data: vec![0x02],
                post_write_data: Vec::new(),
                read_len: 31,
                initial_read: false,
                clear_on_arm: true,
                speed_hz: 400_000,
                min_interval_us: 1000,
            },
            Self::Cst816 => I2cIntConfig {
                enable: true,
                edge: IntEdge::Falling,
                pull: IntPull::Up,
                slave_addr: 0x15,
                write_data: vec![0x01],
                post_write_data: Vec::new(),
                read_len: 6,
                initial_read: false,
                clear_on_arm: true,
                speed_hz: 400_000,
                min_interval_us: 1000,
            },
            Self::Custom => I2cIntConfig {
                enable: true,
                edge: IntEdge::Falling,
                pull: IntPull::Up,
                slave_addr: 0x38,
                write_data: vec![0x02],
                post_write_data: Vec::new(),
                read_len: 7,
                initial_read: false,
                clear_on_arm: true,
                speed_hz: 400_000,
                min_interval_us: 0,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomTouchLayout {
    pub enabled: bool,
    pub x_offset: u8,
    pub y_offset: u8,
    pub big_endian: bool,
    pub x_mask: u16,
    pub y_mask: u16,
    pub touch_offset: Option<u8>,
    pub touch_mask: u8,
}

impl Default for CustomTouchLayout {
    fn default() -> Self {
        Self {
            enabled: true,
            x_offset: 1,
            y_offset: 3,
            big_endian: false,
            x_mask: 0x0FFF,
            y_mask: 0x0FFF,
            touch_offset: Some(0),
            touch_mask: 0x0F,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchEventKind {
    Unknown,
    PressDown,
    LiftUp,
    Contact,
}

impl TouchEventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::PressDown => "down",
            Self::LiftUp => "up",
            Self::Contact => "contact",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TouchPoint {
    pub id: u8,
    pub x: u16,
    pub y: u16,
    pub size: u16,
    pub event: TouchEventKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TouchFrame {
    pub preset: TouchPreset,
    pub gesture: Option<u8>,
    pub reported_count: u8,
    pub ready: Option<bool>,
    pub points: Vec<TouchPoint>,
}

pub fn decode_touch_frame(
    preset: TouchPreset,
    custom: Option<&CustomTouchLayout>,
    data: &[u8],
) -> Result<Option<TouchFrame>, String> {
    match preset {
        TouchPreset::Gt911 => Ok(Some(decode_gt911(data)?)),
        TouchPreset::Ft5x06 => Ok(Some(decode_ft5x06(data)?)),
        TouchPreset::Cst816 => Ok(Some(decode_cst816(data)?)),
        TouchPreset::Custom => match custom {
            Some(layout) if layout.enabled => decode_custom(layout, data),
            _ => Ok(None),
        },
    }
}

fn decode_gt911(data: &[u8]) -> Result<TouchFrame, String> {
    if data.is_empty() {
        return Err("GT911 数据为空".into());
    }
    let status = data[0];
    let ready = status & 0x80 != 0;
    let count = (status & 0x0F).min(5);
    let mut points = Vec::new();
    if ready {
        for i in 0..usize::from(count) {
            let off = 1 + i * 8;
            if off + 8 > data.len() {
                break;
            }
            let slot = &data[off..off + 8];
            points.push(TouchPoint {
                id: slot[0],
                x: u16::from_le_bytes([slot[1], slot[2]]),
                y: u16::from_le_bytes([slot[3], slot[4]]),
                size: u16::from_le_bytes([slot[5], slot[6]]),
                event: TouchEventKind::Contact,
            });
        }
    }
    Ok(TouchFrame {
        preset: TouchPreset::Gt911,
        gesture: None,
        reported_count: count,
        ready: Some(ready),
        points,
    })
}

fn ft_event(bits: u8) -> TouchEventKind {
    match bits {
        0 => TouchEventKind::PressDown,
        1 => TouchEventKind::LiftUp,
        2 => TouchEventKind::Contact,
        _ => TouchEventKind::Unknown,
    }
}

fn decode_ft5x06(data: &[u8]) -> Result<TouchFrame, String> {
    if data.is_empty() {
        return Err("FT5x06 数据为空".into());
    }
    let count = (data[0] & 0x0F).min(5);
    let mut points = Vec::new();
    for i in 0..usize::from(count) {
        let off = 1 + i * 6;
        if off + 4 > data.len() {
            break;
        }
        let slot = &data[off..off + 4];
        let ev = ft_event((slot[0] >> 6) & 0x03);
        let x = ((u16::from(slot[0]) & 0x0F) << 8) | u16::from(slot[1]);
        let id = slot[2] >> 4;
        let y = ((u16::from(slot[2]) & 0x0F) << 8) | u16::from(slot[3]);
        points.push(TouchPoint {
            id,
            x,
            y,
            size: 0,
            event: ev,
        });
    }
    Ok(TouchFrame {
        preset: TouchPreset::Ft5x06,
        gesture: None,
        reported_count: count,
        ready: None,
        points,
    })
}

fn decode_cst816(data: &[u8]) -> Result<TouchFrame, String> {
    if data.len() < 6 {
        return Err("CST816 至少需要 6 字节数据".into());
    }
    let gesture = data[0];
    let count = data[1] & 0x0F;
    let ev = ft_event((data[2] >> 6) & 0x03);
    let x = ((u16::from(data[2]) & 0x0F) << 8) | u16::from(data[3]);
    let y = ((u16::from(data[4]) & 0x0F) << 8) | u16::from(data[5]);
    let points = if count > 0 || ev == TouchEventKind::LiftUp {
        vec![TouchPoint {
            id: 0,
            x,
            y,
            size: 0,
            event: ev,
        }]
    } else {
        Vec::new()
    };
    Ok(TouchFrame {
        preset: TouchPreset::Cst816,
        gesture: Some(gesture),
        reported_count: count,
        ready: None,
        points,
    })
}

fn read_u16(b: &[u8], off: usize, big_endian: bool) -> Result<u16, String> {
    if off + 2 > b.len() {
        return Err(format!("偏移 {off} 超出数据长度 {}", b.len()));
    }
    Ok(if big_endian {
        u16::from_be_bytes([b[off], b[off + 1]])
    } else {
        u16::from_le_bytes([b[off], b[off + 1]])
    })
}

fn decode_custom(layout: &CustomTouchLayout, data: &[u8]) -> Result<Option<TouchFrame>, String> {
    let count = if let Some(toff) = layout.touch_offset {
        let idx = usize::from(toff);
        let &byte = data
            .get(idx)
            .ok_or_else(|| format!("点数偏移 {toff} 超出数据长度 {}", data.len()))?;
        byte & layout.touch_mask
    } else {
        1
    };
    let mut points = Vec::new();
    if count > 0 {
        let x = read_u16(data, usize::from(layout.x_offset), layout.big_endian)? & layout.x_mask;
        let y = read_u16(data, usize::from(layout.y_offset), layout.big_endian)? & layout.y_mask;
        points.push(TouchPoint {
            id: 0,
            x,
            y,
            size: 0,
            event: TouchEventKind::Contact,
        });
    }
    Ok(Some(TouchFrame {
        preset: TouchPreset::Custom,
        gesture: None,
        reported_count: count,
        ready: None,
        points,
    }))
}

/// Generates synthetic wire bytes for the explicit `--offline` model so CLI and
/// GUI offline previews can exercise touch decoding without hardware.
pub fn encode_demo_frame(preset: TouchPreset, step: u32, width: u16, height: u16) -> Vec<u8> {
    let angle = f64::from(step % 32) * (std::f64::consts::TAU / 32.0);
    let w = f64::from(width.max(20));
    let h = f64::from(height.max(20));
    let x = ((w * 0.5) + (w * 0.30) * angle.cos())
        .round()
        .clamp(0.0, w - 1.0) as u16;
    let y = ((h * 0.5) + (h * 0.30) * angle.sin())
        .round()
        .clamp(0.0, h - 1.0) as u16;
    let release = step % 32 == 31;

    match preset {
        TouchPreset::Gt911 => {
            let mut buf = vec![0u8; 41];
            if release {
                buf[0] = 0x80;
            } else {
                buf[0] = 0x81;
                buf[1] = 0;
                buf[2..4].copy_from_slice(&x.to_le_bytes());
                buf[4..6].copy_from_slice(&y.to_le_bytes());
                buf[6..8].copy_from_slice(&36u16.to_le_bytes());
            }
            buf
        }
        TouchPreset::Ft5x06 => {
            let mut buf = vec![0u8; 31];
            if release {
                buf[0] = 1;
                buf[1] = (1 << 6) | (((x >> 8) as u8) & 0x0F);
                buf[2] = x as u8;
                buf[3] = ((y >> 8) as u8) & 0x0F;
                buf[4] = y as u8;
            } else {
                buf[0] = 1;
                let ev = if step.is_multiple_of(32) { 0u8 } else { 2u8 };
                buf[1] = (ev << 6) | (((x >> 8) as u8) & 0x0F);
                buf[2] = x as u8;
                buf[3] = ((y >> 8) as u8) & 0x0F;
                buf[4] = y as u8;
            }
            buf
        }
        TouchPreset::Cst816 => {
            let ev = if release {
                1u8
            } else if step.is_multiple_of(32) {
                0u8
            } else {
                2u8
            };
            vec![
                0x00,
                u8::from(!release),
                (ev << 6) | (((x >> 8) as u8) & 0x0F),
                x as u8,
                ((y >> 8) as u8) & 0x0F,
                y as u8,
            ]
        }
        TouchPreset::Custom => {
            let mut buf = vec![0u8; 7];
            buf[0] = u8::from(!release);
            buf[1..3].copy_from_slice(&x.to_le_bytes());
            buf[3..5].copy_from_slice(&y.to_le_bytes());
            buf
        }
    }
}

pub type TouchCsvRow = (u32, u64, u8, u8, Vec<u8>, Option<TouchFrame>);

pub fn format_csv_rows(rows: &[TouchCsvRow]) -> String {
    let mut out = String::from("seq,timestamp_us,status,trigger_flags,points,coords,raw_hex\n");
    for (seq, ts, status, flags, raw, frame) in rows {
        let hex: String = raw.iter().map(|b| format!("{b:02X}")).collect();
        let (pt_count, coords) = match frame {
            Some(f) => {
                let pts = f
                    .points
                    .iter()
                    .map(|p| format!("id{}:({},{})", p.id, p.x, p.y))
                    .collect::<Vec<_>>()
                    .join(" ");
                (f.points.len(), pts)
            }
            None => (0, String::new()),
        };
        let _ = writeln!(
            out,
            "{seq},{ts},{status},0x{flags:02X},{pt_count},\"{coords}\",{hex}"
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_gt911_multi_and_idle() {
        let mut raw = vec![0u8; 41];
        raw[0] = 0x82; // ready + 2 points
        raw[1] = 0; // id 0
        raw[2..4].copy_from_slice(&412u16.to_le_bytes());
        raw[4..6].copy_from_slice(&268u16.to_le_bytes());
        raw[6..8].copy_from_slice(&48u16.to_le_bytes());
        raw[9] = 3; // id 3
        raw[10..12].copy_from_slice(&120u16.to_le_bytes());
        raw[12..14].copy_from_slice(&95u16.to_le_bytes());
        raw[14..16].copy_from_slice(&22u16.to_le_bytes());

        let f = decode_touch_frame(TouchPreset::Gt911, None, &raw)
            .unwrap()
            .unwrap();
        assert_eq!(f.ready, Some(true));
        assert_eq!(f.reported_count, 2);
        assert_eq!(f.points.len(), 2);
        assert_eq!((f.points[0].id, f.points[0].x, f.points[0].y), (0, 412, 268));
        assert_eq!((f.points[1].id, f.points[1].x, f.points[1].y), (3, 120, 95));

        raw[0] = 0x01; // buffer not ready -> points stay empty
        let not_ready = decode_touch_frame(TouchPreset::Gt911, None, &raw)
            .unwrap()
            .unwrap();
        assert_eq!(not_ready.ready, Some(false));
        assert!(not_ready.points.is_empty());
    }

    #[test]
    fn decode_ft5x06_and_cst816_and_custom() {
        let mut ft = vec![0u8; 31];
        ft[0] = 1;
        ft[1] = 0x80 | 0x01; // Contact (2 << 6) | x_hi=1 -> x = 0x123 = 291
        ft[2] = 0x23;
        ft[3] = 2 << 4; // id = 2, y_hi = 0 -> y = 0x0F0 = 240
        ft[4] = 0xF0;
        let f_ft = decode_touch_frame(TouchPreset::Ft5x06, None, &ft)
            .unwrap()
            .unwrap();
        assert_eq!(f_ft.points.len(), 1);
        assert_eq!(
            (
                f_ft.points[0].id,
                f_ft.points[0].x,
                f_ft.points[0].y,
                f_ft.points[0].event
            ),
            (2, 0x123, 0x0F0, TouchEventKind::Contact)
        );

        let cst = [0x05u8, 0x01, 0x00, 100, 0x00, 150];
        let f_cst = decode_touch_frame(TouchPreset::Cst816, None, &cst)
            .unwrap()
            .unwrap();
        assert_eq!(f_cst.gesture, Some(0x05));
        assert_eq!(f_cst.points[0].x, 100);
        assert_eq!(f_cst.points[0].y, 150);
        assert_eq!(f_cst.points[0].event, TouchEventKind::PressDown);

        let layout = CustomTouchLayout {
            enabled: true,
            x_offset: 2,
            y_offset: 4,
            big_endian: true,
            x_mask: 0x0FFF,
            y_mask: 0x0FFF,
            touch_offset: Some(1),
            touch_mask: 0x0F,
        };
        let custom_raw = [0xAA, 0x81, 0x01, 0x90, 0x00, 0xC8];
        let f_custom = decode_touch_frame(TouchPreset::Custom, Some(&layout), &custom_raw)
            .unwrap()
            .unwrap();
        assert_eq!(f_custom.points[0].x, 400);
        assert_eq!(f_custom.points[0].y, 200);
    }

    #[test]
    fn demo_frames_roundtrip_all_presets() {
        for preset in TouchPreset::ALL {
            let (w, h) = preset.default_resolution();
            let raw = encode_demo_frame(preset, 4, w, h);
            let layout = CustomTouchLayout::default();
            let frame = decode_touch_frame(preset, Some(&layout), &raw)
                .unwrap()
                .unwrap();
            assert_eq!(frame.points.len(), 1);
            assert!(frame.points[0].x < w && frame.points[0].y < h);
        }
    }
}
