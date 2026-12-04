use super::*;

mod c256_hil;

fn connected() -> Ctx {
    Ctx {
        connected: true,
        offline: false,
        busy: false,
        max_transfer: 256,
        now: Duration::ZERO,
    }
}
fn finished(request: Request, bytes: Vec<u8>, outcome: Outcome) -> Report {
    Report {
        request,
        outcome,
        readback: bytes,
        acknowledged: 0,
        verified: 0,
        mismatches: 0,
        first_mismatch: None,
        uncertain_range: None,
        error: None,
        elapsed: Duration::from_millis(12),
    }
}
fn begin(e: &mut Eeprom) -> (u64, Arc<AtomicBool>, Request) {
    match e.begin(e.check().unwrap(), "DUT-A".into(), Duration::ZERO) {
        Job::Eeprom {
            id,
            request,
            cancel,
        } => (id, cancel, request),
        _ => unreachable!(),
    }
}

struct Harness {
    ctx: egui::Context,
    texts: Vec<(String, egui::Pos2)>,
    actions: Vec<Request>,
}
impl Harness {
    fn new(e: &mut Eeprom, cx: Ctx) -> Self {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let mut h = Self {
            ctx,
            texts: Vec::new(),
            actions: Vec::new(),
        };
        h.frame(e, cx, vec![]);
        h.frame(e, cx, vec![]);
        h
    }
    fn frame(&mut self, e: &mut Eeprom, cx: Ctx, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 900.0),
            )),
            events,
            ..Default::default()
        };
        let mut out = self.ctx.run_ui(raw, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                if let Some(r) = page(ui, e, cx) {
                    self.actions.push(r);
                }
            });
        });
        out.textures_delta.clear();
        self.texts.clear();
        for shape in out.shapes {
            self.collect(&shape.shape, shape.clip_rect);
        }
    }
    fn collect(&mut self, shape: &egui::Shape, clip: egui::Rect) {
        match shape {
            egui::Shape::Text(t) => {
                let pos = t.pos + t.galley.rect.center().to_vec2();
                if clip.contains(pos) {
                    self.texts.push((t.galley.text().into(), pos));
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
    fn click(&mut self, e: &mut Eeprom, cx: Ctx, label: &str) {
        let pos = self
            .texts
            .iter()
            .rev()
            .find(|(s, _)| s == label)
            .unwrap_or_else(|| panic!("missing {label}: {:?}", self.texts))
            .1;
        self.frame(e, cx, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(
                e,
                cx,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::default(),
                }],
            );
        }
        self.frame(e, cx, vec![]);
    }
    fn contains(&self, text: &str) -> bool {
        self.texts.iter().any(|(s, _)| s.contains(text))
    }
}

#[test]
fn pointer_read_requires_preview_and_a_separate_start_click() {
    let mut e = Eeprom::default();
    let cx = connected();
    let mut h = Harness::new(&mut e, cx);
    assert!(h.contains("当前连接尚无实读数据"));
    assert!(h.actions.is_empty());
    h.click(&mut e, cx, "检查并进入执行");
    assert_eq!(e.step, Step::Run);
    assert!(h.actions.is_empty());
    h.click(&mut e, cx, "开始读取");
    assert_eq!(h.actions.len(), 1);
    let r = &h.actions[0];
    assert_eq!(r.chip, Chip::C16);
    assert_eq!(r.operation, Operation::Read(128));
}

#[test]
fn disconnected_offline_and_busy_cannot_submit_requests() {
    for cx in [
        Ctx::disconnected(Duration::ZERO),
        Ctx {
            offline: true,
            ..connected()
        },
        Ctx {
            busy: true,
            ..connected()
        },
    ] {
        let mut e = Eeprom::default();
        let mut h = Harness::new(&mut e, cx);
        h.click(&mut e, cx, "检查并进入执行");
        assert!(h.actions.is_empty());
        assert!(e.pending.is_none());
        e.pending = Some(e.check().unwrap());
        e.step = Step::Run;
        h.frame(&mut e, cx, vec![]);
        h.click(&mut e, cx, "开始读取");
        assert!(h.actions.is_empty());
    }
}

#[test]
fn pointer_write_is_frozen_and_cancel_only_sets_the_worker_flag() {
    let mut e = Eeprom::default();
    e.mode = Mode::Write;
    e.data = "DE AD BE EF".into();
    let cx = connected();
    let mut h = Harness::new(&mut e, cx);
    h.click(&mut e, cx, "检查并进入执行");
    assert!(h.actions.is_empty());
    h.click(&mut e, cx, "开始写入并校验");
    assert_eq!(
        h.actions[0].operation,
        Operation::Write(vec![0xDE, 0xAD, 0xBE, 0xEF])
    );
    let (id, cancel, q) = begin(&mut e);
    let original = e.cfg.clone();
    h.frame(&mut e, Ctx { busy: true, ..cx }, vec![]);
    h.click(&mut e, Ctx { busy: true, ..cx }, "停止任务");
    assert!(cancel.load(Ordering::Relaxed));
    assert!(e.accepts(id));
    assert_eq!(e.cfg, original);
    assert!(e.report.is_none());
    assert_eq!(e.active.as_ref().unwrap().request, q);
}

#[test]
fn stale_events_do_not_replace_current_job_or_report() {
    let mut e = Eeprom::default();
    let (id, _, q) = begin(&mut e);
    e.update_progress(
        id + 1,
        Progress {
            stage: Stage::Reading,
            completed: 99,
            total: 128,
        },
    );
    assert_eq!(e.progress.unwrap().completed, 0);
    assert!(e
        .finish(
            id + 1,
            finished(q.clone(), vec![1], Outcome::Complete),
            Duration::ZERO
        )
        .is_none());
    assert!(e.running());
    assert!(e.report.is_none());
    e.finish(
        id,
        finished(q, vec![0x12, 0x34], Outcome::Cancelled),
        Duration::from_secs(1),
    );
    assert!(!e.running());
    assert_eq!(e.report.as_ref().unwrap().report.readback, vec![0x12, 0x34]);
    e.connection_changed();
    assert!(!e.current_snapshot);
    assert_eq!(e.report.as_ref().unwrap().serial, "DUT-A");
}

#[test]
fn bin_import_accepts_full_images_and_rejects_empty_or_oversized_files() {
    let path =
        std::env::temp_dir().join(format!("usb-i2c-eeprom-import-{}.bin", std::process::id()));
    let mut e = Eeprom::default();
    let data = (0..2048).map(|i| (i * 31) as u8).collect::<Vec<_>>();
    std::fs::write(&path, &data).unwrap();
    e.import_bin(&path).unwrap();
    assert_eq!(e.check().unwrap().operation, Operation::Write(data));
    assert_eq!(e.mode, Mode::Write);
    let prior = e.data.clone();
    for data in [vec![], vec![0; 32769]] {
        std::fs::write(&path, data).unwrap();
        assert!(e.import_bin(&path).is_err());
        assert_eq!(e.data, prior);
    }
    std::fs::remove_file(path).unwrap();
    assert!(parse_data("GG").is_err());
    assert!(parse_data(&"00 ".repeat(32769)).is_err());
}

#[test]
fn range_and_bank_address_errors_are_visible_before_submission() {
    let mut e = Eeprom::default();
    e.cfg.address = "0x51".into();
    assert!(e.check().is_err());
    e.cfg.address = "0x50".into();
    e.cfg.start = "0x07FF".into();
    e.cfg.len = "2".into();
    assert!(e.check().is_err());
    e.cfg.len = "1".into();
    assert!(e.check().is_ok());
    e.mode = Mode::Write;
    e.data = " ".into();
    assert!(e.check().is_err());
}

#[test]
fn partial_report_exports_only_actual_data_and_preserves_expected_input() {
    let mut e = Eeprom::default();
    e.mode = Mode::Write;
    e.data = "01 02 03 04".into();
    let (id, _, q) = begin(&mut e);
    let mut r = finished(q, vec![1, 0xEE], Outcome::Failed);
    r.acknowledged = 2;
    r.mismatches = 1;
    r.first_mismatch = Some((1, 2, 0xEE));
    e.finish(id, r, Duration::from_secs(2));
    let json = report_json(e.report.as_ref().unwrap());
    assert_eq!(json["readback"], serde_json::json!([1, 238]));
    assert_eq!(json["expected_write_data"], serde_json::json!([1, 2, 3, 4]));
    assert_eq!(json["outcome"], "Failed");
    assert_eq!(json["length"], 4);
    assert_eq!(json["verified_bytes"], 0);
    assert_eq!(json["measured_speed_hz"], serde_json::Value::Null);
    e.view = 500;
    let h = Harness::new(&mut e, connected());
    assert_eq!(e.view, 0);
    assert!(h.contains("首个差异"));
}

#[test]
fn worker_loss_and_empty_results_never_appear_as_a_real_snapshot() {
    for started in [false, true] {
        let mut e = Eeprom::default();
        e.mode = Mode::Write;
        e.data = "AA BB".into();
        let (_, cancel, _) = begin(&mut e);
        e.worker_failed("worker gone", Duration::ZERO, started);
        let r = &e.report.as_ref().unwrap().report;
        assert_eq!(r.outcome, Outcome::Failed);
        assert_eq!(r.uncertain_range, if started { Some((0, 2)) } else { None });
        assert_eq!(r.error.as_ref().unwrap().result_unknown, started);
        assert!(!e.current_snapshot);
        assert!(cancel.load(Ordering::Relaxed));
    }
}

/// Opt-in fixture test; the same production worker and engine used by the GUI.
/// Saves the initial image, writes and verifies test patterns, then restores it
/// only after all jobs succeed. A failed/unknown write is never replayed.
#[test]
#[ignore = "requires the connected 24C16 fixture and explicit destructive-test opt-in"]
fn real_usb_worker_24c16_read_write_cancel_and_restore() {
    use crate::worker::{self, Event};
    use std::sync::mpsc::{Receiver, Sender};
    assert_eq!(
        std::env::var("EEPROM_HIL_WRITE_ACK").unwrap(),
        "24C16-fixture"
    );
    let out = std::path::PathBuf::from(std::env::var("EEPROM_HIL_OUTPUT").unwrap());
    std::fs::create_dir_all(&out).unwrap();
    let devices = usb_i2c::bridge::list_devices().unwrap();
    assert_eq!(devices.len(), 1, "select the fixture unambiguously");
    let serial = devices[0].serial.clone();
    let (tx, rx) = worker::spawn(egui::Context::default());
    tx.send(Job::Connect(serial.clone())).unwrap();
    match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
        Event::Connected(Ok(c)) => assert!(!c.offline),
        Event::Connected(Err(e)) => panic!("{e}"),
        _ => panic!("unexpected connection event"),
    }
    fn job(
        tx: &Sender<Job>,
        rx: &Receiver<Event>,
        id: u64,
        q: Request,
        stop: bool,
    ) -> (Report, Vec<Progress>) {
        let cancel = Arc::new(AtomicBool::new(false));
        tx.send(Job::Eeprom {
            id,
            request: q,
            cancel: cancel.clone(),
        })
        .unwrap();
        let mut progress = Vec::new();
        loop {
            match rx
                .recv_timeout(Duration::from_secs(20))
                .expect("worker deadline")
            {
                Event::EepromProgress {
                    id: got,
                    progress: p,
                } => {
                    assert_eq!(got, id);
                    if stop && p.stage == Stage::Waiting {
                        cancel.store(true, Ordering::Relaxed);
                    }
                    progress.push(p);
                }
                Event::EepromFinished {
                    id: got,
                    report,
                    connection_lost,
                } => {
                    assert_eq!(got, id);
                    assert!(!connection_lost, "{:?}", report.error);
                    return (report, progress);
                }
                _ => panic!("unrelated worker event"),
            }
        }
    }
    let mut template = Eeprom::default().check().unwrap();
    template.operation = Operation::Read(2048);
    let mut id = 0;
    let mut records = Vec::new();
    let mut perform = |label: &str, q: Request, stop: bool| {
        id += 1;
        let (r, progress) = job(&tx, &rx, id, q, stop);
        let recorded = Recorded {
            report: r.clone(),
            serial: serial.clone(),
            ended: Duration::ZERO,
        };
        let mut json = report_json(&recorded);
        json["case"] = serde_json::json!(label);
        json["progress"]=serde_json::json!(progress.iter().map(|p|serde_json::json!({"stage":format!("{:?}",p.stage),"completed":p.completed,"total":p.total})).collect::<Vec<_>>());
        std::fs::write(
            out.join(format!("{id:02}-{label}.json")),
            serde_json::to_vec_pretty(&json).unwrap(),
        )
        .unwrap();
        records.push(json);
        assert_eq!(
            r.outcome,
            if stop {
                Outcome::Cancelled
            } else {
                Outcome::Complete
            },
            "{label}: {:?}",
            r.error
        );
        assert!(r.uncertain_range.is_none());
        assert_eq!(r.mismatches, 0);
        r
    };
    let original = perform("initial-full-read", template.clone(), false).readback;
    assert_eq!(original.len(), 2048);
    std::fs::write(out.join("original.bin"), &original).unwrap();
    let mut expected = original.clone();
    for (speed, wait) in [
        (100000, WriteWait::Fixed(10)),
        (400000, WriteWait::AckPoll(100)),
    ] {
        let full = (0..2048)
            .map(|i| ((i * 73) ^ (i >> 8) ^ (speed / 1000)) as u8)
            .collect::<Vec<_>>();
        let mut q = template.clone();
        q.speed_hz = speed;
        q.wait = wait;
        q.operation = Operation::Write(full.clone());
        let r = perform(&format!("full-write-{speed}"), q, false);
        assert_eq!(r.verified, 2048);
        assert_eq!(r.readback, full);
        expected = full;
        let boundary = (0..601).map(|i| (i * 19 + 0x53) as u8).collect::<Vec<_>>();
        let mut q = template.clone();
        q.speed_hz = speed;
        q.wait = wait;
        q.offset = 0xF7;
        q.operation = Operation::Write(boundary.clone());
        let r = perform(&format!("cross-page-bank-{speed}"), q, false);
        assert_eq!(r.readback, boundary);
        expected[0xF7..0xF7 + 601].copy_from_slice(&boundary);
        let r = perform(&format!("neighbor-check-{speed}"), template.clone(), false);
        assert_eq!(r.readback, expected);
    }
    let payload = vec![0x3C; 2048];
    let mut q = template.clone();
    q.operation = Operation::Write(payload.clone());
    q.wait = WriteWait::Fixed(10);
    let partial = perform("cancel-after-page", q, true);
    assert!(partial.verified > 0 && partial.verified < 2048);
    assert_eq!(partial.verified, partial.readback.len());
    assert_eq!(partial.verified, partial.acknowledged);
    expected[..partial.verified].copy_from_slice(&payload[..partial.verified]);
    assert_eq!(
        perform("cancel-readback", template.clone(), false).readback,
        expected
    );
    let mut q = template.clone();
    q.operation = Operation::Write(original.clone());
    q.wait = WriteWait::Fixed(10);
    assert_eq!(perform("restore-original", q, false).readback, original);
    let final_data = perform("final-full-read", template, false).readback;
    assert_eq!(final_data, original);
    std::fs::write(out.join("final.bin"), &final_data).unwrap();
    std::fs::write(out.join("results.json"),serde_json::to_vec_pretty(&serde_json::json!({"status":"PASS","backend":"production GUI worker / USB","device_serial":serial,"chip":"24C16","cases":records,"restored_original":true})).unwrap()).unwrap();
    tx.send(Job::Disconnect).unwrap();
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(3)).unwrap(),
        Event::Disconnected
    ));
}

#[test]
fn full_32kib_image_keeps_the_write_preview_button_visible() {
    let mut e = Eeprom::default();
    e.cfg.chip = Chip::C256;
    e.cfg.page = 64;
    e.mode = Mode::Write;
    e.data = "A5 ".repeat(32768);
    let cx = connected();
    let mut h = Harness::new(&mut e, cx);
    assert!(h.contains("检查并进入执行"));
    assert!(h.contains("0x0000 – 0x7FFF"));
    h.click(&mut e, cx, "检查并进入执行");
    assert_eq!(e.pending.as_ref().unwrap().len(), 32768);
    assert!(h.actions.is_empty(), "preview must not submit a write");
}
