use super::*;

struct Fixture {
    model: Model,
    words: [u16; 4],
    clock: Duration,
    ready_at: Duration,
    calls: Vec<TransferRequest>,
    prepared: bool,
    stuck: bool,
    short: bool,
    wrong_config: bool,
    fail_write: bool,
    bad_format: bool,
    wrong_threshold: bool,
}

impl Default for Fixture {
    fn default() -> Self {
        Self {
            model: Model::Ads1115,
            words: [0x1234, 0x8583, 0x8000, 0x7fff],
            clock: Duration::ZERO,
            ready_at: Duration::ZERO,
            calls: Vec::new(),
            prepared: false,
            stuck: false,
            short: false,
            wrong_config: false,
            fail_write: false,
            bad_format: false,
            wrong_threshold: false,
        }
    }
}

impl Fixture {
    fn writes(&self) -> Vec<&TransferRequest> {
        self.calls.iter().filter(|r| r.wdata.len() == 3).collect()
    }
}

impl Bus for Fixture {
    fn prepare(&mut self, _: Target) -> Result<(), DeviceError> {
        self.prepared = true;
        Ok(())
    }
    fn now(&self) -> Duration {
        self.clock
    }
    fn wait(&mut self, delay: Duration) -> Result<(), DeviceError> {
        self.clock += delay;
        Ok(())
    }
    fn transfer(&mut self, request: &TransferRequest) -> Result<Vec<u8>, DeviceError> {
        self.calls.push(request.clone());
        assert_eq!(request.port, 0);
        assert_eq!(request.addr, 0x48);
        assert!(matches!(request.speed_hz, 100_000 | 400_000));
        let pointer = usize::from(request.wdata[0]);
        if request.rlen == 0 {
            assert_eq!(request.wdata.len(), 3);
            if self.fail_write {
                let mut e = error("injected uncertain write");
                e.session_invalidated = true;
                e.result_unknown = true;
                return Err(e);
            }
            let value = u16::from_be_bytes([request.wdata[1], request.wdata[2]]);
            if pointer == 1 {
                let old = self.words[1];
                // Model an old 8-SPS continuous conversion still in progress.
                // Switching MODE preserves it until it completes; the next
                // conversion uses the new data rate.
                let old_continuous = old & 0x100 == 0;
                let sps = if old_continuous && value & 0x100 != 0 {
                    self.model.data_rates()[usize::from((old >> 5) & 7)]
                } else {
                    self.model.data_rates()[usize::from((value >> 5) & 7)]
                };
                self.ready_at =
                    self.clock + Duration::from_micros(1_000_000_u64.div_ceil(u64::from(sps)));
            }
            self.words[pointer] = value;
            return Ok(Vec::new());
        }
        assert_eq!(request.rlen, 2);
        assert_eq!(request.wdata.len(), 1);
        if self.clock >= self.ready_at && self.ready_at != Duration::ZERO && !self.stuck {
            self.words[0] = if self.model.bits() == 12 {
                0xff80
            } else {
                0xfff8
            };
        }
        let mut word = self.words[pointer];
        if self.model.bits() == 12 {
            if pointer == 0 && self.bad_format {
                word |= 1;
            }
            if pointer == 2 {
                word &= 0xfff0;
            }
            if pointer == 3 {
                word |= 0xf;
            }
        }
        if pointer == 3 && self.wrong_threshold && !self.writes().is_empty() {
            word ^= 0x10;
        }
        if pointer == 1 {
            word &= 0x7fff;
            // The power-down fixture starts idle. Inject a stuck conversion
            // only after a Config write has actually started one.
            if self.words[1] & 0x100 != 0
                && self.clock >= self.ready_at
                && (!self.stuck || self.ready_at == Duration::ZERO)
            {
                word |= 0x8000;
            }
            if self.wrong_config && !self.writes().is_empty() {
                word ^= 0x1000;
            }
        }
        if self.short {
            return Ok(vec![(word >> 8) as u8]);
        }
        Ok(word.to_be_bytes().to_vec())
    }
}

fn request(operation: Operation) -> Request {
    Request {
        model: Model::Ads1115,
        target: Target::default(),
        operation,
    }
}

#[test]
fn ads1115_configuration_words_and_all_eight_rates_match_datasheet() {
    let mut c = Config::default();
    assert_eq!(c.register(), 0xc383);
    let words = [
        0xc303, 0xc323, 0xc343, 0xc363, 0xc383, 0xc3a3, 0xc3c3, 0xc3e3,
    ];
    for (rate, word) in words.into_iter().enumerate() {
        c.rate = rate as u8;
        assert_eq!(c.register(), word);
    }
    c = Config {
        single: false,
        ..Config::default()
    };
    assert_eq!(c.register(), 0x4283);
    c.single = true;
    c.comparator = Comparator::Window;
    assert_eq!(c.register(), 0xc390);
    c.comparator = Comparator::Traditional;
    assert_eq!(c.register(), 0xc380);
}

#[test]
fn full_sixteen_bit_signed_codes_keep_low_bits_and_use_readback_pga() {
    for (raw, code, volts) in [
        (0, 0, 0.0),
        (1, 1, 0.000125),
        (0x4b00, 19200, 2.4),
        (0xfff8, -8, -0.001),
        (0x8000, -32768, -4.096),
        (0x7fff, 32767, 4.095875),
    ] {
        let r = Registers {
            model: Model::Ads1115,
            conversion: raw,
            config: 0xc383,
            low_threshold: Some(0),
            high_threshold: Some(0),
        };
        assert_eq!(r.code(), code);
        assert!((r.volts() - volts).abs() < 1e-9);
        assert_eq!(r.saturated(), code == i16::MIN || code == i16::MAX);
    }
    let r = Registers {
        model: Model::Ads1115,
        conversion: 1,
        config: 0x0503,
        low_threshold: Some(0),
        high_threshold: Some(0),
    };
    assert_eq!(r.lsb_volts(), 0.0000625);
}

#[test]
fn register_snapshot_sends_only_four_pointer_writes_with_repeated_start() {
    let mut f = Fixture::default();
    let r = execute_on(&mut f, request(Operation::ReadRegisters)).unwrap();
    assert_eq!(
        r,
        Registers {
            model: Model::Ads1115,
            conversion: 0x1234,
            config: 0x8583,
            low_threshold: Some(0x8000),
            high_threshold: Some(0x7fff)
        }
    );
    assert_eq!(
        f.calls
            .iter()
            .map(|r| (r.wdata.clone(), r.rlen))
            .collect::<Vec<_>>(),
        vec![(vec![1], 2), (vec![0], 2), (vec![2], 2), (vec![3], 2)]
    );
    assert!(f.writes().is_empty());
}

#[test]
fn single_shot_waits_for_ready_and_reads_new_result_at_400khz() {
    let mut f = Fixture::default();
    let r = execute_on(
        &mut f,
        Request {
            model: Model::Ads1115,
            target: Target {
                speed_hz: 400_000,
                ..Target::default()
            },
            operation: Operation::Sample(Config::default()),
        },
    )
    .unwrap();
    assert_eq!(r.conversion, 0xfff8);
    assert_eq!(r.config, 0xc383);
    assert_eq!(f.writes().len(), 1);
    assert_eq!(f.writes()[0].wdata, vec![1, 0xc3, 0x83]);
    assert!(f.clock >= Duration::from_micros(7813));
    assert!(f.calls.iter().all(|r| r.speed_hz == 400_000));
}

#[test]
fn changing_slow_continuous_input_settles_old_conversion_before_new_settings() {
    let mut f = Fixture::default();
    f.words[1] = 0x4003; // AIN0, ±6.144 V, continuous, 8 SPS
    let c = Config {
        mux: 7,
        rate: 7,
        single: false,
        ..Config::default()
    };
    let r = execute_on(&mut f, request(Operation::Sample(c))).unwrap();
    let writes = f.writes();
    assert_eq!(writes.len(), 2);
    assert_eq!(writes[0].wdata, vec![1, 0x41, 0x03]); // Stop old 8-SPS conversion first.
    assert_eq!(writes[1].wdata, vec![1, 0x72, 0xe3]);
    assert!(f.clock >= Duration::from_millis(126));
    assert_eq!(r.config, 0x72e3);
    assert_eq!(r.conversion, 0xfff8);
}

#[test]
fn repeated_continuous_read_does_not_restart_converter() {
    let c = Config {
        single: false,
        ..Config::default()
    };
    let mut f = Fixture::default();
    f.words[1] = c.register();
    execute_on(&mut f, request(Operation::Sample(c))).unwrap();
    assert!(f.writes().is_empty());
    assert!(f.clock >= Duration::from_millis(11));
}

#[test]
fn standby_preserves_settings_and_waits_for_pending_conversion() {
    let mut f = Fixture::default();
    f.words[1] = 0x4283;
    let r = execute_on(&mut f, request(Operation::Standby)).unwrap();
    assert_eq!(f.writes()[0].wdata, vec![1, 0x43, 0x83]);
    assert_eq!(r.config, 0xc383);
    assert!(f.clock >= Duration::from_micros(7813));
}

#[test]
fn comparator_thresholds_are_signed_msb_first_and_verified_before_enabling() {
    let mut f = Fixture::default();
    let c = Config {
        comparator: Comparator::Window,
        low_threshold: -123,
        high_threshold: 321,
        ..Config::default()
    };
    let r = execute_on(&mut f, request(Operation::Sample(c))).unwrap();
    let writes = f.writes();
    assert_eq!(
        writes.iter().map(|r| r.wdata.clone()).collect::<Vec<_>>(),
        vec![vec![2, 0xff, 0x85], vec![3, 1, 0x41], vec![1, 0xc3, 0x90]]
    );
    assert_eq!(r.low_threshold.unwrap() as i16, -123);
    assert_eq!(r.high_threshold.unwrap() as i16, 321);
}

#[test]
fn invalid_settings_and_offline_backend_fail_before_transfer() {
    for r in [
        Request {
            model: Model::Ads1115,
            target: Target {
                address: 0x50,
                ..Target::default()
            },
            operation: Operation::ReadRegisters,
        },
        Request {
            model: Model::Ads1115,
            target: Target {
                speed_hz: 400_001,
                ..Target::default()
            },
            operation: Operation::ReadRegisters,
        },
        request(Operation::Sample(Config {
            mux: 8,
            ..Config::default()
        })),
        request(Operation::Sample(Config {
            rate: 8,
            ..Config::default()
        })),
        request(Operation::Sample(Config {
            pga: 8,
            ..Config::default()
        })),
        request(Operation::Sample(Config {
            comparator: Comparator::Traditional,
            low_threshold: 1,
            high_threshold: -1,
            ..Config::default()
        })),
    ] {
        let mut f = Fixture::default();
        assert!(execute_on(&mut f, r).is_err());
        assert!(!f.prepared && f.calls.is_empty());
    }
    let e = execute(&mut Device::offline(), request(Operation::ReadRegisters)).unwrap_err();
    assert!(e.message.contains("真实 USB"));
}

#[test]
fn malformed_read_and_config_mismatch_do_not_yield_samples_or_retry() {
    let mut f = Fixture {
        short: true,
        ..Fixture::default()
    };
    assert!(
        execute_on(&mut f, request(Operation::Sample(Config::default())))
            .unwrap_err()
            .message
            .contains("期望 2 B")
    );
    assert_eq!(f.calls.len(), 1);
    assert!(f.writes().is_empty());
    let mut f = Fixture {
        wrong_config: true,
        ..Fixture::default()
    };
    assert!(
        execute_on(&mut f, request(Operation::Sample(Config::default())))
            .unwrap_err()
            .message
            .contains("读回不一致")
    );
    assert_eq!(f.writes().len(), 1);
}

#[test]
fn uncertain_write_preserves_diagnostics_and_is_not_replayed() {
    let mut f = Fixture {
        fail_write: true,
        ..Fixture::default()
    };
    let e = execute_on(&mut f, request(Operation::Sample(Config::default()))).unwrap_err();
    assert!(e.result_unknown && e.session_invalidated);
    assert_eq!(f.calls.len(), 5);
    assert_eq!(f.writes().len(), 1);
}

#[test]
fn stuck_os_has_a_finite_deadline() {
    let mut f = Fixture {
        stuck: true,
        ..Fixture::default()
    };
    let e = execute_on(&mut f, request(Operation::Sample(Config::default()))).unwrap_err();
    assert!(e.message.contains("超时"));
    assert!(f.clock >= Duration::from_millis(30) && f.clock < Duration::from_millis(50));
    assert_eq!(f.writes().len(), 1);
}

#[test]
fn six_model_capabilities_and_defaults_match_ti_family_tables() {
    for (model, bits, mux, pga, word) in [
        (Model::Ads1013, 12, false, false, 0x8583),
        (Model::Ads1014, 12, false, true, 0x8383),
        (Model::Ads1015, 12, true, true, 0xc383),
        (Model::Ads1113, 16, false, false, 0x8583),
        (Model::Ads1114, 16, false, true, 0x8383),
        (Model::Ads1115, 16, true, true, 0xc383),
    ] {
        assert_eq!(model.bits(), bits);
        assert_eq!(model.has_mux(), mux);
        assert_eq!(model.has_pga(), pga);
        assert_eq!(model.has_comparator(), pga);
        let c = model.default_config();
        assert!(c.validate_for(model).is_ok());
        assert_eq!(c.register_for(model), word, "{}", model.name());
    }
    assert_eq!(
        Model::Ads1015.data_rates(),
        &[128, 250, 490, 920, 1600, 2400, 3300, 3300]
    );
    assert_eq!(
        Model::Ads1115.data_rates(),
        &[8, 16, 32, 64, 128, 250, 475, 860]
    );
}

#[test]
fn twelve_bit_signed_format_scaling_and_saturation_use_upper_twelve_bits() {
    for model in [Model::Ads1013, Model::Ads1014, Model::Ads1015] {
        for (raw, code, saturated) in [
            (0, 0, false),
            (0x10, 1, false),
            (0xff80, -8, false),
            (0x8000, -2048, true),
            (0x7ff0, 2047, true),
        ] {
            let r = Registers {
                model,
                conversion: raw,
                config: 0x0503,
                low_threshold: None,
                high_threshold: None,
            };
            assert_eq!(r.code(), code);
            assert_eq!(r.lsb_volts(), 0.001);
            assert!((r.volts() - f64::from(code) * 0.001).abs() < 1e-12);
            assert_eq!(r.saturated(), saturated);
        }
        assert_eq!(model.encode_threshold(-123), 0xf850);
        assert_eq!(model.encode_threshold(321), 0x1410);
    }
    // ADS1113's reserved PGA readback cannot change its fixed full scale.
    for pga in 0..8 {
        let r = Registers {
            model: Model::Ads1113,
            conversion: 1,
            config: pga << 9,
            low_threshold: None,
            high_threshold: None,
        };
        assert_eq!(r.lsb_volts(), 0.0000625);
    }
}

#[test]
fn every_model_and_rate_supports_single_and_continuous_samples_with_bounded_waits() {
    for model in Model::ALL {
        for rate in 0..8 {
            for single in [true, false] {
                let mut f = Fixture {
                    model,
                    ..Fixture::default()
                };
                let c = Config {
                    rate,
                    single,
                    ..model.default_config()
                };
                let r = execute_on(
                    &mut f,
                    Request {
                        model,
                        target: Target::default(),
                        operation: Operation::Sample(c),
                    },
                )
                .unwrap();
                assert_eq!(r.model, model);
                assert_eq!(r.code(), -8);
                assert_eq!(r.config & 0x7fff, c.register_for(model) & 0x7fff);
                let period = Duration::from_micros(
                    1_000_000_u64.div_ceil(u64::from(model.data_rates()[usize::from(rate)])),
                );
                assert!(f.clock >= period, "{} / {rate} / {single}", model.name());
                assert!(f.clock < Duration::from_millis(200));
                if !model.has_comparator() {
                    assert!(r.low_threshold.is_none() && r.high_threshold.is_none());
                    assert!(f.calls.iter().all(|r| r.wdata[0] <= 1));
                }
            }
        }
    }
}

#[test]
fn fixed_gain_models_read_only_existing_registers_and_canonicalize_reserved_writes() {
    for model in [Model::Ads1013, Model::Ads1113] {
        let mut f = Fixture {
            model,
            ..Fixture::default()
        };
        let req = Request {
            model,
            ..request(Operation::ReadRegisters)
        };
        let r = execute_on(&mut f, req).unwrap();
        assert_eq!(r.low_threshold, None);
        assert_eq!(r.high_threshold, None);
        assert_eq!(
            f.calls.iter().map(|r| r.wdata.clone()).collect::<Vec<_>>(),
            [vec![1], vec![0]]
        );
        f.words[1] = 0x7c83; // Continuous; deliberately noncanonical reserved bits.
        execute_on(
            &mut f,
            Request {
                operation: Operation::Standby,
                ..req
            },
        )
        .unwrap();
        assert_eq!(f.writes()[0].wdata, [1, 0x05, 0x83]);
    }
    for model in [Model::Ads1014, Model::Ads1114] {
        let mut f = Fixture {
            model,
            ..Fixture::default()
        };
        f.words[1] = 0x7c83;
        execute_on(
            &mut f,
            Request {
                model,
                ..request(Operation::Standby)
            },
        )
        .unwrap();
        assert_eq!(f.writes()[0].wdata, [1, 0x0d, 0x83]);
    }
}

#[test]
fn unsupported_features_and_threshold_boundaries_are_rejected_before_usb() {
    for model in Model::ALL {
        let base = model.default_config();
        let mut bad = Vec::new();
        if !model.has_mux() {
            bad.push(Config { mux: 4, ..base });
        }
        if !model.has_pga() {
            bad.push(Config { pga: 1, ..base });
        }
        if !model.has_comparator() {
            bad.push(Config {
                comparator: Comparator::Window,
                ..base
            });
        } else {
            bad.push(Config {
                comparator: Comparator::Window,
                low_threshold: 1,
                high_threshold: 1,
                ..base
            });
            if model.bits() == 12 {
                bad.push(Config {
                    comparator: Comparator::Window,
                    low_threshold: -2049,
                    ..base
                });
                bad.push(Config {
                    comparator: Comparator::Traditional,
                    high_threshold: 2048,
                    ..base
                });
            }
        }
        for config in bad {
            let mut f = Fixture::default();
            assert!(execute_on(
                &mut f,
                Request {
                    model,
                    ..request(Operation::Sample(config))
                }
            )
            .is_err());
            assert!(!f.prepared && f.calls.is_empty());
        }
    }
}

#[test]
fn twelve_bit_threshold_writes_are_left_aligned_and_reserved_hi_nibble_is_ignored() {
    for model in [Model::Ads1014, Model::Ads1015] {
        let mut f = Fixture {
            model,
            ..Fixture::default()
        };
        let c = Config {
            comparator: Comparator::Window,
            low_threshold: -123,
            high_threshold: 321,
            single: false,
            ..model.default_config()
        };
        let req = Request {
            model,
            ..request(Operation::Sample(c))
        };
        let r = execute_on(&mut f, req).unwrap();
        let writes: Vec<_> = f.writes().iter().map(|r| r.wdata.clone()).collect();
        assert_eq!(writes[0], [2, 0xf8, 0x50]);
        assert_eq!(writes[1], [3, 0x14, 0x10]);
        assert_eq!(r.low_threshold, Some(0xf850));
        assert_eq!(r.high_threshold, Some(0x141f));
        let before = f.writes().len();
        execute_on(&mut f, req).unwrap();
        assert_eq!(
            f.writes().len(),
            before,
            "reserved nibble must not restart continuous conversion"
        );
    }
}

#[test]
fn only_model_supported_config_bits_participate_in_readback_verification() {
    for model in Model::ALL {
        let expected = model.default_config().register_for(model);
        assert!(verify_config(model, expected ^ 0x8000, expected).is_ok());
        assert!(verify_config(model, expected ^ 0x20, expected).is_err());
        if !model.has_mux() {
            assert!(verify_config(model, expected ^ 0x7000, expected).is_ok());
        }
        if !model.has_pga() {
            assert!(verify_config(model, expected ^ 0x0e1f, expected).is_ok());
        }
    }
}

#[test]
fn incompatible_twelve_bit_conversion_format_and_wrong_threshold_do_not_yield_samples() {
    for model in [Model::Ads1013, Model::Ads1014, Model::Ads1015] {
        let mut f = Fixture {
            model,
            bad_format: true,
            ..Fixture::default()
        };
        let e = execute_on(
            &mut f,
            Request {
                model,
                ..request(Operation::Sample(model.default_config()))
            },
        )
        .unwrap_err();
        assert!(e.message.contains("低 4 位不为 0"));
        assert_eq!(f.writes().len(), 1);
    }
    for model in [
        Model::Ads1014,
        Model::Ads1015,
        Model::Ads1114,
        Model::Ads1115,
    ] {
        let mut f = Fixture {
            model,
            wrong_threshold: true,
            ..Fixture::default()
        };
        let c = Config {
            comparator: Comparator::Traditional,
            ..model.default_config()
        };
        let e = execute_on(
            &mut f,
            Request {
                model,
                ..request(Operation::Sample(c))
            },
        )
        .unwrap_err();
        assert!(e.message.contains("阈值读回不一致"));
        assert_eq!(f.writes().len(), 2); // Never enable the comparator after a failed verification.
    }
}

#[test]
fn slowest_rate_os_timeout_is_bounded_for_each_model() {
    for model in Model::ALL {
        let mut f = Fixture {
            model,
            stuck: true,
            ..Fixture::default()
        };
        let c = Config {
            rate: 0,
            ..model.default_config()
        };
        let e = execute_on(
            &mut f,
            Request {
                model,
                ..request(Operation::Sample(c))
            },
        )
        .unwrap_err();
        assert!(e.message.contains("超时"));
        let (min, max) = if model.bits() == 12 {
            (30, 34)
        } else {
            (183, 186)
        };
        assert!(f.clock >= Duration::from_millis(min) && f.clock < Duration::from_millis(max));
        assert_eq!(f.writes().len(), 1);
    }
}
