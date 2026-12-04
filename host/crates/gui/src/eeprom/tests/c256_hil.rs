//! Explicitly opted-in, bounded 24C256 fixture regression over the GUI worker.
//! A separately acquired backup is mandatory. Any failure stops the test; an
//! uncertain write is never retried and restoration is not attempted blindly.

use super::*;
use crate::worker::{self, Event};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    Never,
    Before,
    AtPageWait,
}

struct Fixture {
    tx: Sender<Job>,
    rx: Receiver<Event>,
    serial: String,
    out: PathBuf,
    cases: Vec<serde_json::Value>,
}

impl Fixture {
    fn perform(&mut self, label: &str, request: Request, stop: Stop) -> Report {
        let id = self.cases.len() as u64 + 1;
        let cancel = Arc::new(AtomicBool::new(stop == Stop::Before));
        self.tx
            .send(Job::Eeprom {
                id,
                request,
                cancel: cancel.clone(),
            })
            .unwrap();
        let mut progress = Vec::new();
        let (report, lost) = loop {
            match self.rx.recv_timeout(Duration::from_secs(20)).unwrap() {
                Event::EepromProgress {
                    id: got,
                    progress: p,
                } => {
                    assert_eq!(got, id);
                    if stop == Stop::AtPageWait && p.stage == Stage::Waiting {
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
                    break (report, connection_lost);
                }
                _ => panic!("unexpected worker event"),
            }
        };
        let mut json = report_json(&Recorded {
            report: report.clone(),
            serial: self.serial.clone(),
            ended: Duration::ZERO,
        });
        json["case"] = serde_json::json!(label);
        json["connection_lost"] = serde_json::json!(lost);
        json["progress"] = serde_json::json!(progress.iter().map(|p| {
            serde_json::json!({"stage":format!("{:?}",p.stage),"completed":p.completed,"total":p.total})
        }).collect::<Vec<_>>());
        std::fs::write(
            self.out.join(format!("{id:03}-{label}.json")),
            serde_json::to_vec_pretty(&json).unwrap(),
        )
        .unwrap();
        self.cases.push(json);
        // Preserve the device result even if an assertion below fails.
        assert!(!lost, "{label}: connection lost");
        assert_eq!(
            report.outcome,
            if stop == Stop::Never {
                Outcome::Complete
            } else {
                Outcome::Cancelled
            },
            "{label}: {:?}",
            report.error
        );
        assert!(report.error.is_none(), "{label}: {:?}", report.error);
        assert!(report.uncertain_range.is_none(), "{label}");
        assert_eq!(report.mismatches, 0, "{label}");
        assert!(report.first_mismatch.is_none(), "{label}");
        println!(
            "{id:03} {label}: {:?}, read {} B, verified {} B",
            report.outcome,
            report.readback.len(),
            report.verified
        );
        report
    }

    fn read(&mut self, label: &str, template: &Request, offset: usize, expected: &[u8]) {
        let mut q = template.clone();
        q.offset = offset as u32;
        q.operation = Operation::Read(expected.len() as u32);
        let r = self.perform(label, q, Stop::Never);
        assert_eq!(r.readback, expected, "{label}");
        assert_eq!(r.acknowledged, 0);
        assert_eq!(r.verified, 0);
    }

    fn write(&mut self, label: &str, template: &Request, offset: usize, data: &[u8]) {
        let mut q = template.clone();
        q.offset = offset as u32;
        q.operation = Operation::Write(data.to_vec());
        let r = self.perform(label, q, Stop::Never);
        assert_eq!(r.readback, data, "{label}");
        assert_eq!(r.acknowledged, data.len());
        assert_eq!(r.verified, data.len());
    }
}

#[test]
#[ignore = "requires a 24C256 fixture, an independent 32 KiB backup and explicit write opt-in"]
fn real_usb_worker_24c256_matrix_and_restore() {
    const CAP: usize = 32768;
    assert_eq!(
        std::env::var("EEPROM_HIL_WRITE_ACK").unwrap(),
        "24C256-fixture"
    );
    let original = std::fs::read(std::env::var("EEPROM_HIL_BACKUP").unwrap()).unwrap();
    assert_eq!(
        original.len(),
        CAP,
        "independent backup must cover the entire device"
    );
    let out = PathBuf::from(std::env::var("EEPROM_HIL_OUTPUT").unwrap());
    // Never overwrite a previous run's restoration image or evidence.
    std::fs::create_dir(&out).expect("use a new output directory with an existing parent");
    std::fs::write(out.join("original.bin"), &original).unwrap();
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
    let mut f = Fixture {
        tx,
        rx,
        serial,
        out,
        cases: Vec::new(),
    };
    let mut template = Request {
        chip: Chip::C256,
        base_address: 0x50,
        page_size: 64,
        speed_hz: 100000,
        offset: 0,
        operation: Operation::Read(CAP as u32),
        wait: WriteWait::Fixed(10),
    };
    f.read("initial-backup-match", &template, 0, &original);
    let mut expected = original.clone();
    let mut random = 0x24c25601u32;
    for speed in [100000u32, 400000] {
        template.speed_hz = speed;
        // Both wait policies run at both requested data speeds. ACK probes
        // retain the existing persistent port speed, as documented by the API.
        for (label, wait, data) in [
            ("zeros", WriteWait::Fixed(10), vec![0; CAP]),
            ("ones", WriteWait::AckPoll(100), vec![255; CAP]),
            (
                "address-pattern",
                WriteWait::AckPoll(100),
                (0..CAP)
                    .map(|i| ((i * 73) ^ (i >> 8) ^ (speed as usize / 1000)) as u8)
                    .collect(),
            ),
        ] {
            template.wait = wait;
            f.write(&format!("{speed}-full-{label}"), &template, 0, &data);
            expected = data;
            f.read(
                &format!("{speed}-full-{label}-check"),
                &template,
                0,
                &expected,
            );
        }
        for (i, &(offset, len)) in [
            (0, 1),
            (1, 63),
            (0x3f, 2),
            (0x40, 64),
            (0x7f, 65),
            (0xff, 257),
            (0x100, 255),
            (0x1ff, 256),
            (0x7ff, 129),
            (0xfff, 257),
            (0x3fff, 257),
            (0x7fbf, 65),
            (0x7fff, 1),
        ]
        .iter()
        .enumerate()
        {
            template.wait = if i % 2 == 0 {
                WriteWait::Fixed(10)
            } else {
                WriteWait::AckPoll(100)
            };
            let data = (0..len)
                .map(|j| (j * 19 + i * 37 + 0x53) as u8)
                .collect::<Vec<_>>();
            f.write(
                &format!("{speed}-edge-{offset:04x}-{len}"),
                &template,
                offset,
                &data,
            );
            expected[offset..offset + len].copy_from_slice(&data);
            let lo = offset.saturating_sub(8);
            let hi = (offset + len + 8).min(CAP);
            f.read(
                &format!("{speed}-edge-guard-{i}"),
                &template,
                lo,
                &expected[lo..hi],
            );
        }
        // Match low address bytes in separated regions to expose address aliasing.
        for bit in 8..15 {
            let offset = (1usize << bit) + 0x20;
            let data = [bit as u8, !(bit as u8), 0xA5, 0x5A];
            f.write(&format!("{speed}-high-bit-{bit}"), &template, offset, &data);
            expected[offset..offset + data.len()].copy_from_slice(&data);
        }
        f.read(
            &format!("{speed}-edge-alias-full-guard"),
            &template,
            0,
            &expected,
        );
        for len in [1, 2, 63, 64, 65, 255, 256, 257, 1023] {
            let offset = CAP - len;
            f.read(
                &format!("{speed}-tail-read-{len}"),
                &template,
                offset,
                &expected[offset..],
            );
        }
        for round in 0..64 {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            let len = 1 + random as usize % 601;
            let offset = ((random >> 7) as usize) % (CAP - len + 1);
            let data = (0..len)
                .map(|j| ((j * 97) ^ random as usize ^ (j >> 8)) as u8)
                .collect::<Vec<_>>();
            template.wait = if round % 2 == 0 {
                WriteWait::Fixed(10)
            } else {
                WriteWait::AckPoll(100)
            };
            f.write(
                &format!("{speed}-random-{round:02}-{offset:04x}-{len}"),
                &template,
                offset,
                &data,
            );
            expected[offset..offset + len].copy_from_slice(&data);
            if round % 16 == 15 {
                f.read(
                    &format!("{speed}-random-full-guard-{round}"),
                    &template,
                    0,
                    &expected,
                );
            }
        }
        template.wait = WriteWait::Fixed(10);
        let mut q = template.clone();
        let payload = expected.iter().map(|b| !b).collect::<Vec<_>>();
        q.operation = Operation::Write(payload.clone());
        let before = f.perform(&format!("{speed}-cancel-before"), q.clone(), Stop::Before);
        assert_eq!(before.acknowledged, 0);
        assert_eq!(before.verified, 0);
        assert!(before.readback.is_empty());
        f.read(
            &format!("{speed}-cancel-before-guard"),
            &template,
            0,
            &expected,
        );
        let partial = f.perform(&format!("{speed}-cancel-at-page-wait"), q, Stop::AtPageWait);
        assert!(partial.verified > 0 && partial.verified < CAP);
        assert_eq!(partial.verified % 64, 0);
        assert_eq!(partial.acknowledged, partial.verified);
        assert_eq!(partial.readback, payload[..partial.verified]);
        expected[..partial.verified].copy_from_slice(&payload[..partial.verified]);
        f.read(
            &format!("{speed}-cancel-page-full-guard"),
            &template,
            0,
            &expected,
        );
    }
    template.speed_hz = 100000;
    template.wait = WriteWait::Fixed(10);
    f.write("restore-original", &template, 0, &original);
    f.read("final-full-read-100000", &template, 0, &original);
    template.speed_hz = 400000;
    f.read("final-full-read-400000", &template, 0, &original);
    f.tx.send(Job::Disconnect).unwrap();
    assert!(matches!(
        f.rx.recv_timeout(Duration::from_secs(3)).unwrap(),
        Event::Disconnected
    ));
    std::fs::write(
        f.out.join("results.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "status":"PASS", "backend":"production GUI worker / USB", "device_serial":f.serial,
            "chip":"24C256", "capacity":CAP, "page_size":64, "random_seed":"0x24c25601",
            "random_rounds_per_speed":64, "cases":f.cases, "restored_original":true
        }))
        .unwrap(),
    )
    .unwrap();
}
