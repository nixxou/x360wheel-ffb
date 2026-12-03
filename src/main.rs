//! Retour de force du volant Xbox 360 Wireless Racing Wheel sous Windows.
#![windows_subsystem = "windows"]

mod app;
mod config;
mod diagnostics;
mod engine;
mod ffb;
mod g920;
mod gamedev;
mod journal;
mod pid;
mod i18n;
mod protocol;
mod receiver;
mod setup;
mod system;
mod vjoy;
mod winuhid;

use eframe::egui;

fn main() -> eframe::Result<()> {
    journal::init();
    journal::push(format!("x360wheel-ffb {}", env!("CARGO_PKG_VERSION")));
    let (config, load_error) = config::Config::load();
    i18n::set(config.language);
    let engine = engine::Engine::new(config.active());
    if config.autostart {
        // En cas d'échec, l'erreur est affichée et l'onglet Diagnostic explique quoi faire.
        let _ = engine.start();
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Xbox 360 Wheel — Force Feedback")
            .with_inner_size([1100.0, 780.0])
            .with_min_inner_size([760.0, 520.0]),
        ..Default::default()
    };
    eframe::run_native(
        "x360wheel-ffb",
        options,
        Box::new(move |_cc| Ok(Box::new(app::App::new(engine, config, load_error)))),
    )
}
