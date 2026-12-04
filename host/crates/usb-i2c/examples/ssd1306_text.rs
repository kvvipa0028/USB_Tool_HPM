//! 128x64 SSD1306 text demo over the existing USB-I2C bridge, at 100 kHz.
//! See docs/i2c/ssd1306.md for wiring, commands, and the hardware evidence boundary.

use std::{path::PathBuf, thread, time::Duration};

use anyhow::{anyhow, bail, ensure, Context, Result};
use clap::Parser;
use usb_i2c::bridge::list_devices;
use usb_i2c::control::{PortActivity, PortRole};
use usb_i2c::device::Device;
use usb_i2c::proto::TransferRequest;

const WIDTH: usize = 128;
const HEIGHT: usize = 64;
const SPEED_HZ: u32 = 100_000;
type Framebuffer = [u8; WIDTH * HEIGHT / 8];

// SSD1306 Rev 1.1, sections 8.1.5 and 9; charge-pump application note.
// Common 128x64 module with internal charge pump and alternative COM wiring.
const INITIALIZE: &[u8] = &[
    0x00, // I2C control: command stream, Co=0, D/C#=0
    0xAE, // display off while replacing the complete frame
    0xD5, 0x80, // oscillator / clock divider
    0xA8, 0x3F, // multiplex ratio: 64 rows
    0xD3, 0x00, // display offset
    0x40, // display start line 0
    0x8D, 0x14, // internal charge pump on
    0x20, 0x02, // page addressing mode
    0xA1, // segment remap
    0xC8, // COM scan direction
    0xDA, 0x12, // alternative COM pins for this 128x64 panel
    0x81, 0x7F, // moderate contrast
    0xD9, 0xF1, // pre-charge for internal charge pump
    0xDB, 0x20, // VCOMH deselect level
    0xA4, // display GDDRAM contents
    0xA6, // normal (not inverted) pixels
    0x2E, // stop any previously enabled scrolling
];

#[derive(Parser)]
#[command(about = "Initialize a 128x64 SSD1306 and display four text lines at 100 kHz")]
struct Args {
    #[arg(long, default_value_t = 0)]
    port: u8,
    /// SSD1306 7-bit address: 0x3c or 0x3d.
    #[arg(long, default_value = "0x3c", value_parser = parse_address)]
    address: u8,
    /// Select a bridge explicitly when multiple boards are connected.
    #[arg(long)]
    serial: Option<String>,
    /// Repeat up to four times. First line: 10 characters; others: 20.
    /// ASCII letters are uppercased. Digits and space ! - . : / + are supported.
    #[arg(long)]
    line: Vec<String>,
    /// Save expected pixels as a PGM image and exit without opening USB.
    #[arg(long, value_name = "FILE.pgm")]
    preview_only: Option<PathBuf>,
}

fn parse_address(s: &str) -> std::result::Result<u8, String> {
    match s.to_ascii_lowercase().as_str() {
        "0x3c" | "60" => Ok(0x3C),
        "0x3d" | "61" => Ok(0x3D),
        _ => Err("use the 7-bit SSD1306 address 0x3c or 0x3d (not 0x78)".into()),
    }
}

fn default_lines(address: u8) -> Vec<String> {
    vec![
        "HPM6360".into(),
        "HELLO WORLD!".into(),
        "SSD1306 128X64".into(),
        format!("I2C 0X{address:02X} 100KHZ"),
    ]
}

// Each row contains five pixels, most significant of those five bits on the left.
fn glyph(c: char) -> Option<[u8; 7]> {
    Some(match c {
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'B' => [30, 17, 17, 30, 17, 17, 30],
        'C' => [14, 17, 16, 16, 16, 17, 14],
        'D' => [30, 17, 17, 17, 17, 17, 30],
        'E' => [31, 16, 16, 30, 16, 16, 31],
        'F' => [31, 16, 16, 30, 16, 16, 16],
        'G' => [14, 17, 16, 23, 17, 17, 15],
        'H' => [17, 17, 17, 31, 17, 17, 17],
        'I' => [31, 4, 4, 4, 4, 4, 31],
        'J' => [7, 2, 2, 2, 18, 18, 12],
        'K' => [17, 18, 20, 24, 20, 18, 17],
        'L' => [16, 16, 16, 16, 16, 16, 31],
        'M' => [17, 27, 21, 21, 17, 17, 17],
        'N' => [17, 25, 21, 19, 17, 17, 17],
        'O' => [14, 17, 17, 17, 17, 17, 14],
        'P' => [30, 17, 17, 30, 16, 16, 16],
        'Q' => [14, 17, 17, 17, 21, 18, 13],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'U' => [17, 17, 17, 17, 17, 17, 14],
        'V' => [17, 17, 17, 17, 17, 10, 4],
        'W' => [17, 17, 17, 21, 21, 21, 10],
        'X' => [17, 17, 10, 4, 10, 17, 17],
        'Y' => [17, 17, 10, 4, 4, 4, 4],
        'Z' => [31, 1, 2, 4, 8, 16, 31],
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [30, 1, 1, 14, 1, 1, 30],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 16, 30, 1, 1, 30],
        '6' => [14, 16, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 1, 14],
        ' ' => [0; 7],
        '!' => [4, 4, 4, 4, 4, 0, 4],
        '-' => [0, 0, 0, 31, 0, 0, 0],
        '.' => [0, 0, 0, 0, 0, 0, 4],
        ':' => [0, 4, 0, 0, 4, 0, 0],
        '/' => [1, 1, 2, 4, 8, 16, 16],
        '+' => [0, 4, 4, 31, 4, 4, 0],
        _ => return None,
    })
}

fn pixel(frame: &mut Framebuffer, x: usize, y: usize) {
    if x < WIDTH && y < HEIGHT {
        frame[(y / 8) * WIDTH + x] |= 1 << (y % 8);
    }
}

fn draw_glyph(frame: &mut Framebuffer, x: usize, y: usize, scale: usize, rows: [u8; 7]) {
    for (row, bits) in rows.iter().enumerate() {
        for col in 0..5 {
            if bits & (1 << (4 - col)) != 0 {
                for dy in 0..scale {
                    for dx in 0..scale {
                        pixel(frame, x + col * scale + dx, y + row * scale + dy);
                    }
                }
            }
        }
    }
}

fn render(lines: &[String]) -> Result<Framebuffer> {
    ensure!(lines.len() <= 4, "at most four text lines fit this layout");
    let mut frame = [0; WIDTH * HEIGHT / 8];
    for x in 0..WIDTH {
        pixel(&mut frame, x, 0);
        pixel(&mut frame, x, HEIGHT - 1);
    }
    for y in 0..HEIGHT {
        pixel(&mut frame, 0, y);
        pixel(&mut frame, WIDTH - 1, y);
    }
    for x in 4..WIDTH - 4 {
        pixel(&mut frame, x, 23);
    }
    for (line_index, line) in lines.iter().enumerate() {
        let scale = if line_index == 0 { 2 } else { 1 };
        let limit = 20 / scale;
        ensure!(
            line.is_ascii(),
            "line {} requires ASCII text",
            line_index + 1
        );
        ensure!(
            line.len() <= limit,
            "line {} exceeds {limit} characters",
            line_index + 1
        );
        for (column, c) in line.to_ascii_uppercase().chars().enumerate() {
            let rows = glyph(c).with_context(|| format!("unsupported character {c:?}"))?;
            draw_glyph(
                &mut frame,
                4 + column * 6 * scale,
                [4, 29, 41, 53][line_index],
                scale,
                rows,
            );
        }
    }
    Ok(frame)
}

fn write_frame(frame: &Framebuffer, mut write: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
    write(INITIALIZE).context("SSD1306 initialization failed")?;
    for (page, data) in frame.as_chunks::<WIDTH>().0.iter().enumerate() {
        // Reset both column nibbles on every page, including after a prior run.
        write(&[0x00, 0xB0 | page as u8, 0x00, 0x10])
            .with_context(|| format!("page {page} address failed"))?;
        let mut packet = [0x40; WIDTH + 1]; // Co=0, D/C#=1, then 128 pixels-bytes
        packet[1..].copy_from_slice(data);
        write(&packet).with_context(|| format!("page {page} pixels failed"))?;
    }
    // A partial or failed frame never reaches display-on; no automatic retry.
    write(&[0x00, 0xAF]).context("display-on command failed")
}

fn main() -> Result<()> {
    let args = Args::parse();
    let lines = if args.line.is_empty() {
        default_lines(args.address)
    } else {
        args.line
    };
    let frame = render(&lines)?; // All text/geometry checks precede USB access.
    if let Some(path) = args.preview_only {
        let mut pgm = format!("P5\n{WIDTH} {HEIGHT}\n255\n").into_bytes();
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                pgm.push(if frame[(y / 8) * WIDTH + x] & (1 << (y % 8)) != 0 {
                    255
                } else {
                    0
                });
            }
        }
        std::fs::write(&path, pgm).with_context(|| format!("write {}", path.display()))?;
        println!(
            "Expected pixels saved to {}; USB was not opened",
            path.display()
        );
        return Ok(());
    }

    let serial = match args.serial {
        Some(serial) => serial,
        None => {
            let devices = list_devices()?;
            ensure!(devices.len() == 1, "expected one USB-I2C bridge, found {}; use --serial when multiple boards are connected", devices.len());
            devices[0].serial.clone()
        }
    };
    let mut device = Device::open_usb(Some(&serial))?;
    let mut request = TransferRequest {
        port: args.port,
        addr: args.address,
        wdata: vec![0; WIDTH + 1],
        rlen: 0,
        speed_hz: SPEED_HZ,
    };
    device
        .capabilities()
        .validate_transfer(&request)
        .map_err(|e| anyhow!(e))?;
    if device.control_capabilities()[usize::from(args.port)].supports_role_config {
        let state = device.port_state(args.port)?;
        if state.config.role != PortRole::Master || state.activity != PortActivity::Idle {
            bail!(
                "CH{} must already be an idle master; current state: {:?}",
                args.port,
                state
            );
        }
    }
    println!("{}", device.ping_line()?);
    println!(
        "SSD1306 128x64 CH{} address=0x{:02X} requested_speed_hz={SPEED_HZ}",
        args.port, args.address
    );
    thread::sleep(Duration::from_millis(100));
    let mut acknowledged_writes = 0;
    let mut bus_payload_bytes = 0;
    write_frame(&frame, |bytes| {
        request.wdata.clear();
        request.wdata.extend_from_slice(bytes);
        device.i2c(&request).map_err(|e| {
            anyhow!(
                "{e}; session_invalidated={}; result_unknown={}",
                e.session_invalidated,
                e.result_unknown
            )
        })?;
        acknowledged_writes += 1;
        bus_payload_bytes += bytes.len();
        Ok(())
    })?;
    thread::sleep(Duration::from_millis(100)); // SSD1306 tAF after display-on.
    println!("acknowledged_writes={acknowledged_writes} framebuffer_bytes={} bus_payload_bytes={bus_payload_bytes}", frame.len());
    for line in lines {
        println!("  {}", line.to_ascii_uppercase());
    }
    println!("Display-on was acknowledged. Confirm the text on the physical screen.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaled_glyph_uses_vertical_page_bits_across_the_page_boundary() {
        let mut frame = [0; WIDTH * HEIGHT / 8];
        draw_glyph(&mut frame, 4, 6, 2, [16, 8, 0, 0, 0, 0, 0]);
        let nonzero: Vec<_> = frame
            .iter()
            .enumerate()
            .filter(|(_, b)| **b != 0)
            .map(|(i, b)| (i, *b))
            .collect();
        assert_eq!(nonzero, [(4, 0xC0), (5, 0xC0), (134, 0x03), (135, 0x03)]);
    }

    #[test]
    fn text_validation_rejects_overflow_and_missing_glyphs() {
        assert!(render(&["A".repeat(10), "B".repeat(20)]).is_ok());
        assert!(render(&["A".repeat(11)]).is_err());
        assert!(render(&["A".into(), "B".repeat(21)]).is_err());
        assert!(render(&vec!["A".into(); 5]).is_err());
        assert!(render(&["你好".into()]).is_err());
        assert!(render(&["@".into()]).is_err());
        assert_eq!(
            render(&["hello".into()]).unwrap(),
            render(&["HELLO".into()]).unwrap()
        );
        assert!(render(&default_lines(0x3C)).is_ok());
        assert!(parse_address("0x78").is_err());
    }

    #[test]
    fn protocol_covers_every_pixel_before_enabling_display() {
        let frame: Framebuffer = std::array::from_fn(|i| (i / WIDTH) as u8);
        let mut writes = Vec::new();
        write_frame(&frame, |data| {
            writes.push(data.to_vec());
            Ok(())
        })
        .unwrap();
        assert_eq!(writes.len(), 18);
        assert_eq!(writes[0][..2], [0x00, 0xAE]);
        for pair in [[0xA8, 0x3F], [0xDA, 0x12], [0x20, 0x02], [0x8D, 0x14]] {
            assert!(writes[0].windows(2).any(|w| w == pair));
        }
        for page in 0..8 {
            assert_eq!(writes[1 + 2 * page], [0x00, 0xB0 + page as u8, 0x00, 0x10]);
            assert_eq!(writes[2 + 2 * page][0], 0x40);
            assert_eq!(&writes[2 + 2 * page][1..], &[page as u8; 128]);
            assert_eq!(writes[2 + 2 * page].len(), 129);
        }
        assert_eq!(writes[17], [0x00, 0xAF]);
    }

    #[test]
    fn every_failed_write_stops_without_retry_or_later_commands() {
        for failed_index in 0..18 {
            let mut attempts = 0;
            let result = write_frame(&[0; WIDTH * HEIGHT / 8], |_| {
                let index = attempts;
                attempts += 1;
                if index == failed_index {
                    bail!("injected I2C failure");
                }
                Ok(())
            });
            assert!(result.is_err());
            assert_eq!(attempts, failed_index + 1);
        }
    }
}
