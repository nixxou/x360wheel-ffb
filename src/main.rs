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
mod i18n;
mod protocol;
mod receiver;
mod setup;
mod system;
mod vjoy;
mod winuhid;
mod winusb;
mod oem;
mod oemreg;
mod xinput;
mod rootdrv;
mod vigempkg;
mod vjoypkg;

use eframe::egui;

/// Résultat d'une commande lancée en administrateur par l'application (lu par setup.rs).
pub const CLI_RESULT_FILE: &str = "cli-result.log";

/// Commandes sans fenêtre : `--install-winusb` (relancée en administrateur par le bouton
/// d'installation) et `--winusb-dry-run` (vérification sans modification).
fn run_cli(arg: &str) -> Option<i32> {
    let result = match arg {
        "--install-winusb" => winusb::install(false),
        "--winusb-dry-run" => winusb::install(true),
        "--install-vjoy" => {
            // Nombre de périphériques vJoy à créer, transmis par l'application non élevée.
            if let Some(n) = std::env::args().nth(2).and_then(|n| n.parse().ok()) {
                vjoy::WANTED_DEVICES.store(n, std::sync::atomic::Ordering::Relaxed);
            }
            setup::install_vjoy_bundled_elevated()
        }
        "--uninstall-vjoy" => setup::uninstall_vjoy_elevated(false),
        "--uninstall-vjoy-all" => setup::uninstall_vjoy_elevated(true),
        "--install-vigem" => vigempkg::install(),
        "--restore-vjoy" => setup::restore_our_vjoy_now(),
        "--uninstall-vigem" => vigempkg::uninstall(),
        _ => return None,
    };
    let (code, text) = match result {
        Ok(t) => (0, t),
        Err(e) => (1, e),
    };
    if let Ok(dir) = system::work_dir() {
        let _ = std::fs::write(dir.join(CLI_RESULT_FILE), &text);
    }
    Some(code)
}

fn main() -> eframe::Result<()> {
    if let Some(arg) = std::env::args().nth(1) {
        let (config, _) = config::Config::load();
        i18n::set(config.language);
        if let Some(code) = run_cli(&arg) {
            std::process::exit(code);
        }
    }
    journal::init();
    journal::push(format!("x360wheel-ffb {}", env!("CARGO_PKG_VERSION")));
    if system::is_elevated() {
        // Pilote G920 resté inscrit après un plantage : réglages d'origine restaurés.
        oemreg::end();
    }
    let (config, load_error) = config::Config::load();
    i18n::set(config.language);
    if system::is_elevated() {
        match config.active().virtual_device {
            // Retour en mode vJoy après des sessions G920 : vJoy remis.
            gamedev::Kind::Vjoy => setup::restore_our_vjoy(),
            // Mode G920 : vJoy retiré dès le lancement, même sans démarrer le pont.
            gamedev::Kind::G920 => setup::hide_our_vjoy(),
        }
    }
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
