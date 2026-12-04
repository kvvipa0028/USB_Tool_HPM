//! Opt-in ADS1115 fixture checks through the production GUI USB worker.
use super::*;
use crate::worker::{self, Event};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};

struct Fixture {
    tx: Sender<Job>,
    rx: Receiver<Event>,
    out: PathBuf,
    cases: Vec<serde_json::Value>,
    ui: Ads1x1x,
}

impl Fixture {
    fn perform(&mut self, name: &str, request: Request, expect_ok: bool) -> Option<Registers> {
        let job = self.ui.begin(request, "ADS1115 fixture".into());
        let id = match &job {
            Job::Ads1x1x { id, .. } => *id,
            _ => unreachable!(),
        };
        self.tx.send(job).unwrap();
        loop {
            match self.rx.recv_timeout(Duration::from_secs(6)).unwrap() {
                Event::Multibus {
                    background: true,
                    connection_lost: false,
                    ..
                } => continue,
                Event::Ads1x1x {
                    id: got,
                    result,
                    connection_lost,
                } => {
                    assert_eq!(got, id);
                    let record = serde_json::json!({"case":name,"id":id,"request":format!("{request:?}"),
                        "result":format!("{result:?}"),"connection_lost":connection_lost});
                    self.cases.push(record);
                    std::fs::write(
                        self.out.join("worker-results.json"),
                        serde_json::to_vec_pretty(&self.cases).unwrap(),
                    )
                    .unwrap();
                    self.ui
                        .finished(id, result.clone(), Duration::from_secs(id));
                    assert!(!connection_lost, "{name}");
                    assert_eq!(result.is_ok(), expect_ok, "{name}: {result:?}");
                    println!("{name}: {result:?}");
                    return result.ok();
                }
                _ => panic!("unexpected worker event"),
            }
        }
    }
}

#[test]
#[ignore = "requires an ADS1115 on CH0 / 0x48 and ADS1115_HIL_OUTPUT pointing at a new directory"]
fn real_usb_ads1115_worker_registers_sampling_and_error_stop() {
    let out = PathBuf::from(std::env::var("ADS1115_HIL_OUTPUT").unwrap());
    std::fs::create_dir(&out).expect("preserve old evidence: provide a new output directory");
    let devices = usb_i2c::bridge::list_devices().unwrap();
    assert_eq!(devices.len(), 1, "fixture must be unambiguous");
    let (tx, rx) = worker::spawn(egui::Context::default());
    tx.send(Job::Connect(devices[0].serial.clone())).unwrap();
    match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
        Event::Connected(Ok(c)) => assert!(!c.offline),
        Event::Connected(Err(e)) => panic!("{e}"),
        _ => panic!("unexpected connection result"),
    }
    let mut f = Fixture {
        tx,
        rx,
        out,
        cases: Vec::new(),
        ui: Ads1x1x::default(),
    };
    let original = f
        .perform("initial-registers", request(Operation::ReadRegisters), true)
        .unwrap();
    assert_eq!(
        original.config, 0x8583,
        "fixture starts in the original idle configuration"
    );
    for speed in [100_000, 400_000] {
        let target = Target {
            speed_hz: speed,
            ..Target::default()
        };
        for mux in 0..8 {
            let c = Config {
                mux,
                ..Config::default()
            };
            let r = f
                .perform(
                    &format!("{speed}-single-mux-{mux}"),
                    Request {
                        model: Model::Ads1115,
                        target,
                        operation: Operation::Sample(c),
                    },
                    true,
                )
                .unwrap();
            assert_eq!(r.config & 0x7fff, c.register() & 0x7fff);
        }
        for pga in 0..6 {
            let c = Config {
                pga,
                ..Config::default()
            };
            let r = f
                .perform(
                    &format!("{speed}-single-pga-{pga}"),
                    Request {
                        model: Model::Ads1115,
                        target,
                        operation: Operation::Sample(c),
                    },
                    true,
                )
                .unwrap();
            assert_eq!(r.config & 0x7fff, c.register() & 0x7fff);
        }
        for rate in 0..8 {
            let c = Config {
                rate,
                ..Config::default()
            };
            let r = f
                .perform(
                    &format!("{speed}-single-rate-{rate}"),
                    Request {
                        model: Model::Ads1115,
                        target,
                        operation: Operation::Sample(c),
                    },
                    true,
                )
                .unwrap();
            assert_eq!(r.config & 0x7fff, c.register() & 0x7fff);
        }
        for mux in 4..8 {
            for rate in [0, 4, 7] {
                let c = Config {
                    mux,
                    rate,
                    single: false,
                    ..Config::default()
                };
                for round in 0..2 {
                    let r = f
                        .perform(
                            &format!("{speed}-continuous-{mux}-{rate}-{round}"),
                            Request {
                                model: Model::Ads1115,
                                target,
                                operation: Operation::Sample(c),
                            },
                            true,
                        )
                        .unwrap();
                    assert_eq!(r.config & 0x7fff, c.register() & 0x7fff);
                }
            }
        }
        let r = f
            .perform(
                &format!("{speed}-standby"),
                Request {
                    model: Model::Ads1115,
                    target,
                    operation: Operation::Standby,
                },
                true,
            )
            .unwrap();
        assert_eq!(r.config & 0x8100, 0x8100);
        let before = f.ui.samples.len();
        f.ui.looping = true;
        f.perform(
            &format!("{speed}-absent-address-stops-loop"),
            Request {
                model: Model::Ads1115,
                target: Target {
                    address: 0x49,
                    ..target
                },
                operation: Operation::Sample(Config::default()),
            },
            false,
        );
        assert!(!f.ui.looping() && f.ui.samples.len() == before);
        f.perform(
            &format!("{speed}-read-after-nack"),
            Request {
                model: Model::Ads1115,
                target,
                operation: Operation::ReadRegisters,
            },
            true,
        );
    }
    assert_eq!(f.ui.samples.len(), 92);
    std::fs::write(f.out.join("samples.csv"), f.ui.export()).unwrap();
    // Restore the initial chip configuration without starting a conversion.
    let [hi, lo] = (original.config & 0x7fff).to_be_bytes();
    f.tx.send(Job::Transfer(crate::worker::Transfer {
        port: 0,
        speed_hz: 100_000,
        offline: false,
        op: crate::worker::Op::Write,
        addr: 0x48,
        wdata: vec![1, hi, lo],
        rlen: 0,
    }))
    .unwrap();
    loop {
        match f.rx.recv_timeout(Duration::from_secs(5)).unwrap() {
            Event::Multibus {
                background: true,
                connection_lost: false,
                ..
            } => continue,
            Event::Transfer {
                result,
                connection_lost,
                ..
            } => {
                assert!(!connection_lost);
                result.unwrap();
                break;
            }
            _ => panic!("unexpected restore event"),
        }
    }
    let restored = f
        .perform(
            "restored-registers",
            request(Operation::ReadRegisters),
            true,
        )
        .unwrap();
    assert_eq!(restored.config, original.config);
    assert_eq!(restored.low_threshold, original.low_threshold);
    assert_eq!(restored.high_threshold, original.high_threshold);
    f.tx.send(Job::Disconnect).unwrap();
    loop {
        match f.rx.recv_timeout(Duration::from_secs(5)).unwrap() {
            Event::Multibus {
                background: true, ..
            } => continue,
            Event::Disconnected => break,
            _ => panic!("unexpected disconnect event"),
        }
    }
    println!(
        "{} worker requests passed; 92 real samples; original config restored",
        f.cases.len()
    );
}
