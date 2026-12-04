//! USB-I2C desktop window. Device, I2C, ADS101x / ADS111x, EEPROM, PWM, capture, SPI and Flash
//! operations share a single USB worker. Local demos remain explicit.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ads1x1x;
mod app;
mod boot;
mod chart;
mod device;
mod eeprom;
mod flash;
mod fonts;
mod frame;
mod gpio;
mod i2c;
mod job;
mod lin;
mod local;
mod multibus;
mod nav;
mod prefs;
mod pwm;
mod spi;
mod theme;
mod uart;
mod widgets;
mod worker;

#[cfg(test)]
mod multibus_ui_tests;
#[cfg(test)]
mod smoke_tests;

use eframe::egui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(app::SIZE)
            .with_min_inner_size(app::MIN_SIZE),
        ..Default::default()
    };
    eframe::run_native(
        "USB-I2C",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc.egui_ctx.clone())))),
    )
}
