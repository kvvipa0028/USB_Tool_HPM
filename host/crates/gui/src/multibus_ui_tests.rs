//! Pointer-level regression against production pages; no USB or file dialogs.
use crate::{
    multibus::{self, Live},
    nav::Page,
    worker::Job,
};
use eframe::egui;
use usb_i2c::{flash, multibus as mb};
struct Harness {
    ctx: egui::Context,
    texts: Vec<(String, egui::Pos2)>,
    jobs: Vec<Job>,
    connected: bool,
    busy: bool,
    offline: bool,
}
impl Harness {
    fn new(live: &mut Live, page: Page) -> Self {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let mut h = Self {
            ctx,
            texts: vec![],
            jobs: vec![],
            connected: true,
            busy: false,
            offline: false,
        };
        h.frame(live, page, vec![]);
        h.frame(live, page, vec![]);
        h
    }
    fn frame(&mut self, live: &mut Live, page: Page, events: Vec<egui::Event>) {
        let mut out = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 1000.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    if let Some(job) =
                        multibus::page(ui, live, page, self.connected, self.busy, self.offline)
                    {
                        self.jobs.push(job);
                    }
                });
            },
        );
        out.textures_delta.clear();
        self.texts.clear();
        for s in out.shapes {
            self.collect(&s.shape, s.clip_rect);
        }
    }
    fn collect(&mut self, s: &egui::Shape, clip: egui::Rect) {
        match s {
            egui::Shape::Text(t) => {
                let p = t.pos + t.galley.rect.center().to_vec2();
                if clip.contains(p) {
                    self.texts.push((t.galley.text().into(), p));
                }
            }
            egui::Shape::Vec(v) => {
                for s in v {
                    self.collect(s, clip);
                }
            }
            _ => {}
        }
    }
    fn click(&mut self, live: &mut Live, page: Page, label: &str) {
        let pos = self
            .texts
            .iter()
            .find(|(s, _)| s == label)
            .unwrap_or_else(|| panic!("missing {label}: {:?}", self.texts))
            .1;
        self.frame(live, page, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(
                live,
                page,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::default(),
                }],
            );
        }
        self.frame(live, page, vec![]);
    }
}
fn live() -> Live {
    let mut l = Live::default();
    l.connected(
        "DUT-A",
        Some(mb::Capabilities {
            version: 2,
            max_spi: 480,
            pwm_min_hz: 1,
            pwm_max_hz: 500000,
            spi_min_hz: 100000,
            spi_max_hz: 8000000,
            lease_ms: 2000,
            capture_max_hz: 500000,
        }),
        None,
    );
    l
}
#[test]
fn real_spi_button_queues_exact_bytes_and_no_fake_reply() {
    let mut l = live();
    let mut h = Harness::new(&mut l, Page::Spi);
    assert!(h.jobs.is_empty());
    h.click(&mut l, Page::Spi, "执行一次");
    assert_eq!(h.jobs.len(), 1);
    assert!(
        matches!(&h.jobs[0],Job::Multibus(mb::Request::Spi{hz:1000000,mode:0,lsb:false,tx}) if tx==&[0x9f,0xff,0xff,0xff])
    );
    assert_eq!(
        l.spi.record_count(),
        0,
        "submission alone cannot manufacture RX"
    );
}
#[test]
fn pwm_and_capture_buttons_are_independent_real_requests() {
    let mut l = live();
    let mut h = Harness::new(&mut l, Page::Pwm);
    h.click(&mut l, Page::Pwm, "应用并启动输出");
    h.click(&mut l, Page::Pwm, "启动捕获");
    h.click(&mut l, Page::Pwm, "停止输出");
    h.click(&mut l, Page::Pwm, "停止捕获");
    assert_eq!(h.jobs.len(), 4);
    assert!(matches!(
        &h.jobs[0],
        Job::Multibus(mb::Request::PwmMilliHz {
            enabled: true,
            millihz: 1000000,
            duty_ppm: 500000
        })
    ));
    assert!(matches!(
        &h.jobs[1],
        Job::Multibus(mb::Request::Capture {
            enabled: true,
            timeout_ms: 3000
        })
    ));
    assert!(matches!(
        &h.jobs[2],
        Job::Multibus(mb::Request::Pwm {
            enabled: false,
            hz: 0,
            duty_ppm: 0
        })
    ));
    assert!(matches!(
        &h.jobs[3],
        Job::Multibus(mb::Request::Capture {
            enabled: false,
            timeout_ms: 0
        })
    ));
    assert!(
        l.state.is_none(),
        "configuration cannot create measurements"
    );
}
#[test]
fn flash_erase_requires_identification_then_two_separate_actions() {
    let mut l = live();
    let mut h = Harness::new(&mut l, Page::Flash);
    h.click(&mut l, Page::Flash, "读取 BIN");
    h.click(&mut l, Page::Flash, "区域擦除");
    h.click(&mut l, Page::Flash, "检查操作范围");
    assert!(h.jobs.is_empty());
    let request = flash::Request {
        offset: 0,
        hz: 1000000,
        operation: flash::Operation::Identify,
        output_dir: std::path::PathBuf::new(),
    };
    let mut r = flash::Report::rejected(&request, "");
    r.complete = true;
    r.error = None;
    r.jedec = Some([0xef, 0x40, 0x18]);
    l.finish(r);
    h.frame(&mut l, Page::Flash, vec![]);
    h.click(&mut l, Page::Flash, "检查操作范围");
    assert!(h.jobs.is_empty());
    h.click(&mut l, Page::Flash, "确认执行此范围");
    assert_eq!(h.jobs.len(), 1);
    assert!(matches!(
        &h.jobs[0],
        Job::Flash {
            request: flash::Request {
                offset: 0,
                operation: flash::Operation::Erase(4096),
                ..
            },
            ..
        }
    ));
    assert!(l.running());
    let Job::Flash { cancel, .. } = &h.jobs[0] else {
        panic!("Flash job expected")
    };
    let cancel = cancel.clone();
    h.busy = true;
    h.frame(
        &mut l,
        Page::Flash,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::default(),
        }],
    );
    assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
    assert!(
        l.running(),
        "cancel request must not release the worker before its report"
    );
}
#[test]
fn unsupported_offline_disconnected_and_busy_pages_cannot_execute() {
    for page in [Page::Spi, Page::Pwm, Page::Flash] {
        for case in 0..4 {
            let mut l = live();
            let mut h = Harness::new(&mut l, page);
            match case {
                0 => h.connected = false,
                1 => h.offline = true,
                2 => h.busy = true,
                _ => l.caps = None,
            }
            h.frame(&mut l, page, vec![]);
            h.click(
                &mut l,
                page,
                match page {
                    Page::Spi => "执行一次",
                    Page::Pwm => "应用并启动输出",
                    _ => "识别器件",
                },
            );
            assert!(h.jobs.is_empty());
            assert!(!l.running());
        }
    }
}

#[test]
fn maximum_spi_reply_remains_accessible_after_switching_pages() {
    let mut l = live();
    let req = mb::Request::Spi {
        hz: 1000000,
        mode: 0,
        lsb: false,
        tx: vec![0xff; 480],
    };
    l.submitted(&Job::Multibus(req));
    l.response(
        Ok(mb::Response::Spi {
            actual_hz: 1000000,
            rx: vec![0xa5; 480],
        }),
        false,
    );
    let mut h = Harness::new(&mut l, Page::Spi);
    assert!(h.texts.iter().any(|(s, _)| s == "1 / 2 页 · 480 B"));
    h.click(&mut l, Page::Spi, "下一页");
    assert!(h.texts.iter().any(|(s, _)| s.starts_with("000100  A5")));
    for page in [Page::Pwm, Page::Flash, Page::Spi] {
        h.frame(&mut l, page, vec![]);
        h.frame(&mut l, page, vec![]);
    }
    assert!(h.texts.iter().any(|(s, _)| s == "SPI Master"));
    assert!(h.texts.iter().any(|(s, _)| s == "2 / 2 页 · 480 B"));
}
