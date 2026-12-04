use super::*;

fn cx() -> Ctx {
    Ctx {
        connected: true,
        offline: false,
        busy: false,
        now: Duration::from_secs(1),
    }
}
fn registers() -> Registers {
    Registers {
        model: Model::Ads1115,
        conversion: 0xfff8,
        config: 0xc383,
        low_threshold: Some(0x8000),
        high_threshold: Some(0x7fff),
    }
}
fn request(operation: Operation) -> Request {
    Request {
        model: Model::Ads1115,
        target: Target::default(),
        operation,
    }
}
fn begin(a: &mut Ads1x1x, operation: Operation) -> u64 {
    match a.begin(
        Request {
            model: Model::Ads1115,
            target: Target::default(),
            operation,
        },
        "fixture-A".into(),
    ) {
        Job::Ads1x1x { id, .. } => id,
        _ => unreachable!(),
    }
}

#[test]
fn initial_page_has_no_synthetic_samples_or_register_values() {
    let a = Ads1x1x::default();
    assert!(a.samples.is_empty() && a.registers.is_none());
    assert!(!a.current && !a.looping() && !a.active());
    assert_eq!(a.export().lines().count(), 1);
    assert_eq!(a.cfg.chip.register(), 0xc383);
}

#[test]
fn register_read_updates_snapshot_without_creating_a_conversion_sample() {
    let mut a = Ads1x1x::default();
    let id = begin(&mut a, Operation::ReadRegisters);
    a.finished(id, Ok(registers()), cx().now);
    assert!(a.samples.is_empty());
    assert!(a.current && !a.active());
    assert_eq!(a.registers.unwrap().registers, registers());
}

#[test]
fn matched_response_keeps_original_target_pga_and_signed_low_bits_in_csv() {
    let mut a = Ads1x1x::default();
    let id = begin(&mut a, Operation::Sample(Config::default()));
    a.finished(id + 1, Ok(registers()), cx().now);
    assert!(a.active() && a.samples.is_empty());
    a.finished(id, Ok(registers()), cx().now);
    a.cfg.chip.pga = 5;
    a.cfg.address = 0x4b;
    assert_eq!(a.samples.len(), 1);
    assert!(a.export().contains(
        "usb,ADS1115,fixture-A,0,0x48,100000,0.000000,4,0xC383,0xFFF8,-8,-0.0010000,false"
    ));
}

#[test]
fn loop_never_queues_while_busy_and_stops_on_error_or_connection_change() {
    let mut a = Ads1x1x::default();
    a.cfg.chip.single = false;
    a.looping = true;
    assert!(a.loop_due(Ctx { busy: true, ..cx() }).is_none());
    let request = a.loop_due(cx()).unwrap();
    let id = match a.begin(request, "fixture-A".into()) {
        Job::Ads1x1x { id, .. } => id,
        _ => unreachable!(),
    };
    assert!(a.loop_due(cx()).is_none());
    a.finished(
        id,
        Err(DeviceError {
            message: "address NACK".into(),
            session_invalidated: false,
            result_unknown: false,
            status: None,
            hpm_stat: Some(2003),
        }),
        cx().now,
    );
    assert!(!a.looping() && a.samples.is_empty());
    assert!(a.loop_due(cx()).is_none());
    a.looping = true;
    a.connection_changed();
    assert!(
        a.loop_due(cx()).is_none(),
        "reconnect must not rearm acquisition"
    );
}

#[test]
fn explicit_host_stop_allows_only_the_inflight_result_and_no_next_request() {
    let mut a = Ads1x1x::default();
    a.cfg.chip.single = false;
    a.looping = true;
    let request = a.loop_due(cx()).unwrap();
    let id = match a.begin(request, "fixture-A".into()) {
        Job::Ads1x1x { id, .. } => id,
        _ => unreachable!(),
    };
    a.stop_loop();
    a.finished(id, Ok(registers()), cx().now);
    assert_eq!(a.samples.len(), 1);
    assert!(!a.looping());
    assert!(a
        .loop_due(Ctx {
            now: Duration::from_secs(2),
            ..cx()
        })
        .is_none());
}

#[test]
fn recording_deadline_stops_at_the_boundary_while_busy_and_keeps_only_the_inflight_reply() {
    let mut a = Ads1x1x::default();
    a.cfg.chip.single = false;
    a.cfg.seconds = "2".into();
    let request = a.start_sampling(Duration::from_secs(1)).unwrap();
    let id = match a.begin(request, "fixture-A".into()) {
        Job::Ads1x1x { id, .. } => id,
        _ => unreachable!(),
    };
    assert!(a
        .loop_due(Ctx {
            now: Duration::from_millis(2999),
            busy: true,
            ..cx()
        })
        .is_none());
    assert!(a.looping() && !a.limit_reached && a.samples.is_empty());
    assert!(a
        .loop_due(Ctx {
            now: Duration::from_secs(3),
            busy: true,
            ..cx()
        })
        .is_none());
    assert!(!a.looping() && a.limit_reached && !a.message_is_error);
    a.finished(
        id,
        Ok(Registers {
            config: 0x4283,
            ..registers()
        }),
        Duration::from_millis(3050),
    );
    assert_eq!(a.samples.len(), 1);
    assert!(a
        .loop_due(Ctx {
            now: Duration::from_secs(10),
            ..cx()
        })
        .is_none());
}

#[test]
fn delayed_refresh_does_not_replay_expired_recording_requests() {
    let mut a = Ads1x1x::default();
    a.cfg.chip.single = false;
    a.cfg.seconds = "1".into();
    a.start_sampling(Duration::ZERO).unwrap();
    assert!(a
        .loop_due(Ctx {
            now: Duration::from_secs(1000),
            ..cx()
        })
        .is_none());
    assert!(a.limit_reached && !a.looping() && a.samples.is_empty());
    a.cfg.seconds = "3".into();
    a.start_sampling(Duration::from_secs(1000)).unwrap();
    assert!(!a.limit_reached && a.looping());
    assert_eq!(a.record_deadline, Some(Duration::from_secs(1003)));
    a.connection_changed();
    assert!(a
        .loop_due(Ctx {
            now: Duration::from_secs(1001),
            ..cx()
        })
        .is_none());
    assert!(!a.looping());
}

#[test]
fn unlimited_recording_preserves_existing_continuous_behavior() {
    let mut a = Ads1x1x::default();
    a.cfg.chip.single = false;
    a.start_sampling(Duration::ZERO).unwrap();
    assert!(a.record_deadline.is_none());
    assert!(a
        .loop_due(Ctx {
            now: Duration::from_secs(7200),
            ..cx()
        })
        .is_some());
    assert!(a.looping() && !a.limit_reached);
}

#[test]
fn invalid_recording_duration_cannot_arm_a_loop_and_single_reads_ignore_the_disabled_field() {
    let mut a = Ads1x1x::default();
    a.cfg.chip.single = false;
    for invalid in ["", "-1", "3601", "1.5"] {
        a.cfg.seconds = invalid.into();
        assert!(a.start_sampling(Duration::ZERO).is_err());
        assert!(!a.looping() && a.record_started.is_none() && !a.active());
    }
    a.cfg.chip.single = true;
    assert!(a.start_sampling(Duration::ZERO).is_ok());
    assert!(!a.looping() && a.record_deadline.is_none());
}

#[test]
fn sidebar_has_one_ad_recording_entry_backed_by_ads1x1x() {
    let labels: Vec<_> = crate::nav::GROUPS
        .iter()
        .flat_map(|(_, pages)| pages.iter())
        .map(|p| p.label())
        .filter(|label| label.contains("AD"))
        .collect();
    assert_eq!(labels, ["AD 记录"]);
}

#[test]
fn reconnect_and_register_read_do_not_make_old_samples_current() {
    let mut a = Ads1x1x::default();
    let id = begin(&mut a, Operation::Sample(Config::default()));
    a.finished(id, Ok(registers()), cx().now);
    assert_eq!(a.samples[0].epoch, a.epoch);
    a.connection_changed();
    let id = begin(&mut a, Operation::ReadRegisters);
    a.finished(id, Ok(registers()), cx().now);
    assert!(a.current);
    assert_ne!(a.samples[0].epoch, a.epoch);
}

#[test]
fn freeze_keeps_actual_rows_when_history_rolls_over() {
    let mut a = Ads1x1x::default();
    let id = begin(&mut a, Operation::Sample(Config::default()));
    a.finished(id, Ok(registers()), cx().now);
    a.frozen = Some(a.visible());
    for _ in 0..LOG_MAX {
        let id = begin(&mut a, Operation::Sample(Config::default()));
        a.finished(
            id,
            Ok(Registers {
                conversion: 7,
                ..registers()
            }),
            cx().now,
        );
    }
    assert_eq!(a.samples.len(), LOG_MAX);
    assert_eq!(a.visible()[0].registers.code(), -8);
}

#[test]
fn bad_target_interval_or_signed_thresholds_remain_visible_errors() {
    let mut d = Draft {
        speed: "1000000".into(),
        ..Draft::default()
    };
    assert!(d.target().is_err());
    d.speed = "400000".into();
    d.interval = "0".into();
    assert!(d.interval().is_err());
    d.chip.comparator = Comparator::Window;
    d.low = "32768".into();
    assert!(d.config().is_err());
    d.low = "10".into();
    d.high = "-10".into();
    assert!(d.config().is_err());
}

#[test]
fn pages_render_both_themes_connection_states_and_detail_table_without_auto_requests() {
    for dark in [false, true] {
        for size in [egui::vec2(648.0, 480.0), egui::vec2(948.0, 680.0)] {
            for context in [
                Ctx {
                    connected: false,
                    ..cx()
                },
                cx(),
                Ctx { busy: true, ..cx() },
                Ctx {
                    offline: true,
                    ..cx()
                },
            ] {
                let ctx = egui::Context::default();
                crate::fonts::install(&ctx);
                ctx.set_visuals(if dark {
                    egui::Visuals::dark()
                } else {
                    egui::Visuals::light()
                });
                let mut a = Ads1x1x {
                    open: true,
                    table: true,
                    ..Ads1x1x::default()
                };
                let id = begin(&mut a, Operation::Sample(Config::default()));
                a.finished(id, Ok(registers()), context.now);
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            assert!(page(ui, &mut a, context).is_none());
                        });
                    },
                );
                output.textures_delta.clear();
                for shape in output.shapes {
                    assert!(shape.clip_rect.is_finite());
                }
                assert_eq!(a.samples.len(), 1);
                assert!(!a.looping() && !a.active());
            }
        }
    }
}

struct Harness {
    ctx: egui::Context,
    context: Ctx,
    texts: Vec<(String, egui::Pos2)>,
    requests: Vec<Request>,
}

impl Harness {
    fn new(a: &mut Ads1x1x, context: Ctx) -> Self {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let mut h = Self {
            ctx,
            context,
            texts: Vec::new(),
            requests: Vec::new(),
        };
        h.frame(a, Vec::new());
        h.frame(a, Vec::new());
        h
    }
    fn frame(&mut self, a: &mut Ads1x1x, events: Vec<egui::Event>) {
        let mut output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 1100.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    if let Some(request) = page(ui, a, self.context) {
                        self.requests.push(request);
                    }
                });
            },
        );
        output.textures_delta.clear();
        self.texts.clear();
        for shape in output.shapes {
            self.collect(&shape.shape, shape.clip_rect);
        }
    }
    fn collect(&mut self, shape: &egui::Shape, clip: egui::Rect) {
        match shape {
            egui::Shape::Text(text) => {
                let pos = text.pos + text.galley.rect.center().to_vec2();
                if clip.contains(pos) {
                    self.texts.push((text.galley.text().into(), pos));
                }
            }
            egui::Shape::Vec(shapes) => {
                for s in shapes {
                    self.collect(s, clip);
                }
            }
            _ => {}
        }
    }
    fn click(&mut self, a: &mut Ads1x1x, label: &str) {
        let pos = self
            .texts
            .iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("missing {label}: {:?}", self.texts))
            .1;
        self.frame(a, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(
                a,
                vec![egui::Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::default(),
                }],
            );
        }
        self.frame(a, Vec::new());
    }
}

#[test]
fn pointer_buttons_submit_register_sample_and_standby_requests_without_fabricating_results() {
    let mut a = Ads1x1x::default();
    let mut h = Harness::new(&mut a, cx());
    h.click(&mut a, "读取寄存器");
    h.click(&mut a, "单次采集");
    h.click(&mut a, "芯片待机");
    assert_eq!(
        h.requests,
        vec![
            request(Operation::ReadRegisters),
            request(Operation::Sample(Config::default())),
            request(Operation::Standby)
        ]
    );
    assert!(a.samples.is_empty() && a.registers.is_none());
}

#[test]
fn pointer_stop_is_available_while_worker_is_busy_and_does_not_queue_another_conversion() {
    let mut a = Ads1x1x::default();
    a.cfg.chip.single = false;
    let mut h = Harness::new(&mut a, cx());
    h.click(&mut a, "开始连续读取");
    assert!(a.looping() && h.requests.len() == 1);
    h.context.busy = true;
    h.frame(&mut a, Vec::new());
    h.click(&mut a, "停止读取");
    assert!(!a.looping());
    assert_eq!(h.requests.len(), 1);
}

#[test]
fn pointer_start_captures_recording_duration_and_expiry_does_not_submit_again() {
    let mut a = Ads1x1x::default();
    a.cfg.chip.single = false;
    a.cfg.seconds = "1".into();
    let mut h = Harness::new(&mut a, cx());
    h.click(&mut a, "开始连续读取");
    assert!(a.looping());
    assert_eq!(a.record_deadline, Some(cx().now + Duration::from_secs(1)));
    h.context.now += Duration::from_secs(1);
    assert!(a.loop_due(h.context).is_none());
    h.frame(&mut a, Vec::new());
    assert!(!a.looping() && a.limit_reached);
    assert_eq!(h.requests.len(), 1);
    assert!(h.texts.iter().any(|(text, _)| text == "开始连续读取"));
}

#[test]
fn pointer_actions_cannot_submit_disconnected_offline_or_busy() {
    for context in [
        Ctx {
            connected: false,
            ..cx()
        },
        Ctx {
            offline: true,
            ..cx()
        },
        Ctx { busy: true, ..cx() },
    ] {
        let mut a = Ads1x1x::default();
        let mut h = Harness::new(&mut a, context);
        h.click(&mut a, "读取寄存器");
        h.click(&mut a, "单次采集");
        assert!(h.requests.is_empty() && a.samples.is_empty());
    }
}

mod hil;

#[test]
fn pointer_model_dropdown_selects_all_six_ics_and_never_starts_io() {
    let mut a = Ads1x1x::default();
    let mut h = Harness::new(&mut a, cx());
    for model in Model::ALL {
        let before = a.cfg.model;
        h.click(&mut a, before.name());
        h.click(&mut a, model.name());
        assert_eq!(a.cfg.model, model);
        assert_eq!(a.cfg.sample().unwrap().model, model);
        assert_eq!(a.cfg.chip, model.default_config());
        assert!(h.requests.is_empty() && a.samples.is_empty() && a.registers.is_none());
    }
}

#[test]
fn pointer_model_dropdown_is_locked_during_active_or_continuous_acquisition() {
    for in_flight in [true, false] {
        let mut a = Ads1x1x::default();
        if in_flight {
            begin(&mut a, Operation::ReadRegisters);
        } else {
            a.looping = true;
        }
        let mut h = Harness::new(&mut a, cx());
        h.click(&mut a, "ADS1115");
        assert!(!h.texts.iter().any(|(t, _)| t == "ADS1013"));
        assert_eq!(a.cfg.model, Model::Ads1115);
        assert!(h.requests.is_empty());
    }
}

#[test]
fn model_change_resets_only_chip_settings_and_keeps_original_sample_interpretation() {
    let mut a = Ads1x1x::default();
    a.cfg.speed = "400000".into();
    a.cfg.address = 0x4b;
    a.cfg.interval = "100".into();
    a.cfg.seconds = "30".into();
    let id = begin(&mut a, Operation::Sample(Config::default()));
    a.finished(id, Ok(registers()), cx().now);
    a.cfg.select_model(Model::Ads1013);
    assert_eq!(a.cfg.chip, Model::Ads1013.default_config());
    assert_eq!((a.cfg.low.as_str(), a.cfg.high.as_str()), ("-2048", "2047"));
    assert_eq!(
        (
            a.cfg.speed.as_str(),
            a.cfg.address,
            a.cfg.interval.as_str(),
            a.cfg.seconds.as_str()
        ),
        ("400000", 0x4b, "100", "30")
    );
    let req = a.cfg.sample().unwrap();
    let id = match a.begin(req, "fixture-A".into()) {
        Job::Ads1x1x { id, .. } => id,
        _ => unreachable!(),
    };
    a.finished(
        id,
        Ok(Registers {
            model: Model::Ads1013,
            conversion: 0xff80,
            config: 0x8583,
            low_threshold: None,
            high_threshold: None,
        }),
        cx().now + Duration::from_secs(1),
    );
    a.cfg.select_model(Model::Ads1115);
    assert_eq!(a.samples[0].registers.code(), -8);
    assert_eq!(a.samples[1].registers.code(), -8);
    assert!((a.samples[0].registers.volts() + 0.001).abs() < 1e-9);
    assert!((a.samples[1].registers.volts() + 0.008).abs() < 1e-9);
    let csv = a.export();
    assert!(csv.starts_with("source,model,device_serial,"));
    assert!(csv.contains(
        "usb,ADS1115,fixture-A,0,0x48,100000,0.000000,4,0xC383,0xFFF8,-8,-0.0010000,false"
    ));
    assert!(csv.contains(
        "usb,ADS1013,fixture-A,0,0x4B,400000,1.000000,0,0x8583,0xFF80,-8,-0.0080000,false"
    ));
}

#[test]
fn pointer_rates_and_comparator_options_follow_the_selected_model() {
    let mut a = Ads1x1x {
        open: true,
        ..Ads1x1x::default()
    };
    a.cfg.select_model(Model::Ads1013);
    let mut h = Harness::new(&mut a, cx());
    h.click(&mut a, "1600 SPS");
    assert!(h.texts.iter().any(|(t, _)| t == "3300 SPS"));
    assert!(!h.texts.iter().any(|(t, _)| t == "860 SPS"));
    h.click(&mut a, "3300 SPS");
    assert_eq!(a.cfg.chip.rate, 6);
    h.click(&mut a, "禁用");
    assert!(!h.texts.iter().any(|(t, _)| t == "传统比较器"));
    h.click(&mut a, "ADS1013");
    h.click(&mut a, "ADS1114");
    h.click(&mut a, "128 SPS");
    assert!(h.texts.iter().any(|(t, _)| t == "860 SPS"));
    assert!(!h.texts.iter().any(|(t, _)| t == "3300 SPS"));
    h.click(&mut a, "860 SPS");
    assert_eq!(a.cfg.chip.rate, 7);
    h.click(&mut a, "禁用");
    h.click(&mut a, "传统比较器");
    assert_eq!(a.cfg.chip.comparator, Comparator::Traditional);
    assert!(a.cfg.sample().is_ok());
    assert!(h.requests.is_empty());
}

#[test]
fn selecting_a_different_model_keeps_old_samples_historical_after_a_new_register_read() {
    let mut a = Ads1x1x::default();
    let id = begin(&mut a, Operation::Sample(Config::default()));
    a.finished(id, Ok(registers()), cx().now);
    let mut h = Harness::new(&mut a, cx());
    h.click(&mut a, "ADS1115");
    h.click(&mut a, "ADS1013");
    let req = a.cfg.request(Operation::ReadRegisters).unwrap();
    let id = match a.begin(req, "fixture-A".into()) {
        Job::Ads1x1x { id, .. } => id,
        _ => unreachable!(),
    };
    a.finished(
        id,
        Ok(Registers {
            model: Model::Ads1013,
            conversion: 0,
            config: 0x8583,
            low_threshold: None,
            high_threshold: None,
        }),
        cx().now,
    );
    assert!(a.current);
    assert_ne!(a.samples[0].epoch, a.epoch);
    assert_eq!(a.samples[0].registers.model, Model::Ads1115);
}
