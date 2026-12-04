//! Real USB pages share one worker and one connection-scoped state snapshot.
use crate::{flash::Flash, nav::Page, pwm::Pwm, spi::Spi, widgets, worker::Job};
use eframe::egui;
use std::time::{Duration, Instant};
use usb_i2c::{flash, multibus as mb};

#[derive(Default)]
pub struct Live {
    pub caps: Option<mb::Capabilities>,
    pub state: Option<mb::State>,
    received: Option<Instant>,
    serial: String,
    pub spi: Spi,
    pub pwm: Pwm,
    pub flash: Flash,
    pub message: String,
}
impl Live {
    pub fn connected(
        &mut self,
        serial: &str,
        caps: Option<mb::Capabilities>,
        state: Option<mb::State>,
    ) {
        self.disconnected();
        self.serial = serial.into();
        self.caps = caps;
        if let Some(s) = state {
            self.observe(s);
        }
    }
    pub fn disconnected(&mut self) {
        self.caps = None;
        self.state = None;
        self.received = None;
        self.serial.clear();
        self.spi.stop_loop();
        self.flash.connection_changed();
    }
    pub fn cancel(&self) {
        self.flash.cancel();
    }
    pub fn running(&self) -> bool {
        self.flash.running()
    }
    pub fn failed(&mut self, message: &str) {
        self.spi.finished(Err(message.into()));
        self.flash.failed(message);
        self.message = message.into();
        self.disconnected();
    }
    pub fn submitted(&mut self, job: &Job) {
        match job {
            Job::Multibus(r @ mb::Request::Spi { .. }) => self.spi.submitted(r, &self.serial),
            _ => self.spi.stop_loop(),
        }
        self.message.clear();
    }
    fn observe(&mut self, state: mb::State) {
        self.pwm.observe(&state, &self.serial);
        self.state = Some(state);
        self.received = Some(Instant::now());
    }
    pub fn response(&mut self, result: Result<mb::Response, String>, background: bool) {
        if !background {
            self.spi.finished(result.clone());
        }
        match result {
            Ok(mb::Response::Capabilities(c)) => self.caps = c,
            Ok(mb::Response::State(s)) => self.observe(s),
            Ok(_) => {}
            Err(e) => {
                self.message = e;
                self.state = None;
                self.received = None;
                self.spi.stop_loop();
            }
        }
    }
    pub fn finish(&mut self, report: flash::Report) {
        self.flash.finish(report);
    }
    pub fn fresh(&self) -> bool {
        self.received
            .is_some_and(|t| t.elapsed() <= Duration::from_millis(1500))
    }
    pub fn loop_due(&mut self, connected: bool, busy: bool) -> Option<Job> {
        self.spi
            .loop_due(connected && self.caps.is_some(), busy, self.caps.as_ref())
            .map(Job::Multibus)
    }
}
#[derive(Clone, Copy)]
pub struct Ctx<'a> {
    pub connected: bool,
    pub offline: bool,
    pub busy: bool,
    pub caps: Option<&'a mb::Capabilities>,
    pub state: Option<&'a mb::State>,
    pub fresh: bool,
}
impl Ctx<'_> {
    pub fn ready(self) -> bool {
        self.connected && !self.offline && self.caps.is_some() && !self.busy
    }
    pub fn notice(self, ui: &mut egui::Ui) {
        let text = if self.offline {
            Some("当前连接为 I2C 离线模型。此页面需要连接真实 USB 设备。")
        } else if !self.connected {
            Some("连接 USB 设备后可执行。历史结果保留，不代表当前设备状态。")
        } else if self.caps.is_none() {
            Some("当前固件不支持此功能。请更新支持 multibus 的固件后重新连接。")
        } else {
            None
        };
        if let Some(text) = text {
            widgets::note(ui, text);
            ui.add_space(8.0);
        }
    }
}
pub fn page(
    ui: &mut egui::Ui,
    live: &mut Live,
    page: Page,
    connected: bool,
    busy: bool,
    offline: bool,
) -> Option<Job> {
    let cx = Ctx {
        connected,
        busy,
        offline,
        caps: live.caps.as_ref(),
        state: live.state.as_ref(),
        fresh: live.fresh(),
    };
    ui.push_id(("device_page", page.label()), |ui| {
        egui::ScrollArea::vertical()
            .id_salt(("multibus", page.label()))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                cx.notice(ui);
                let job = match page {
                    Page::Spi => crate::spi::page(ui, &mut live.spi, cx).map(Job::Multibus),
                    Page::Pwm => crate::pwm::page(ui, &mut live.pwm, cx).map(Job::Multibus),
                    Page::Flash => crate::flash::page(ui, &mut live.flash, cx),
                    _ => None,
                };
                if !live.message.is_empty() {
                    widgets::error(ui, &live.message);
                }
                job
            })
            .inner
    })
    .inner
}
pub fn number(s: &str) -> Result<u32, String> {
    let s = s.trim();
    match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(s) => u32::from_str_radix(s, 16),
        None => s.parse(),
    }
    .map_err(|_| "请输入十进制或 0x 十六进制整数".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    pub fn caps() -> mb::Capabilities {
        mb::Capabilities {
            version: 2,
            max_spi: 480,
            pwm_min_hz: 1,
            pwm_max_hz: 500000,
            spi_min_hz: 100000,
            spi_max_hz: 8000000,
            lease_ms: 2000,
            capture_max_hz: 500000,
        }
    }
    #[test]
    fn pages_render_in_all_connection_states_without_submitting() {
        for dark in [false, true] {
            for size in [egui::vec2(650.0, 480.0), egui::vec2(950.0, 680.0)] {
                for which in [Page::Pwm, Page::Spi, Page::Flash] {
                    for (connected, supported, busy, offline) in [
                        (false, false, false, false),
                        (true, false, false, false),
                        (true, true, false, false),
                        (true, true, true, false),
                        (true, false, false, true),
                    ] {
                        let ctx = egui::Context::default();
                        crate::fonts::install(&ctx);
                        ctx.set_visuals(if dark {
                            egui::Visuals::dark()
                        } else {
                            egui::Visuals::light()
                        });
                        let mut live = Live::default();
                        if supported {
                            live.caps = Some(caps());
                        }
                        let mut output = ctx.run_ui(
                            egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    size,
                                )),
                                ..Default::default()
                            },
                            |ui| {
                                egui::CentralPanel::default().show(ui, |ui| {
                                    assert!(page(ui, &mut live, which, connected, busy, offline)
                                        .is_none());
                                });
                            },
                        );
                        output.textures_delta.clear();
                        for shape in output.shapes {
                            assert!(shape.clip_rect.is_finite());
                        }
                        assert!(!live.running() && !live.spi.looping());
                    }
                }
            }
        }
    }
    #[test]
    fn background_state_does_not_complete_foreground_spi() {
        let mut live = Live::default();
        live.submitted(&Job::Multibus(mb::Request::Spi {
            hz: 1000000,
            mode: 0,
            lsb: false,
            tx: vec![0x9f],
        }));
        live.response(Ok(mb::Response::Alive), true);
        assert_eq!(live.spi.record_count(), 0);
        live.response(
            Ok(mb::Response::Spi {
                actual_hz: 1000000,
                rx: vec![0],
            }),
            false,
        );
        assert_eq!(live.spi.record_count(), 1);
    }
}
