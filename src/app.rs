//! Interface : accueil (installation pas à pas), activité, réglages, essais d'effets,
//! profils, journal. Anglais par défaut, français dans les réglages.

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText, Sense, Stroke, Vec2};
use egui_plot::{Legend, Line, Plot, PlotPoints};

use crate::config::{ButtonLayout, Config, PedalMode, Settings};
use crate::diagnostics::{self, G920State, Level, Overview, ReceiverState, Vjoy1State, VjoyState};
use crate::engine::{Engine, SlotView};
use crate::i18n::{self, Language};
use crate::journal;
use crate::protocol::{button, SLOTS};
use crate::setup::Action;
use crate::vjoy;
use crate::{tr, trf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Home,
    Activity,
    Settings,
    Tests,
    Profiles,
    Journal,
}

struct Task {
    action: Action,
    handle: JoinHandle<Result<String, String>>,
    restart_bridge: bool,
}

pub struct App {
    engine: Arc<Engine>,
    config: Config,
    edit: Settings,
    tab: Tab,
    overview: Overview,
    overview_at: Instant,
    pending: Option<Action>,
    task: Option<Task>,
    last_result: Option<(Action, Result<String, String>)>,
    zadig_steps: bool,
    /// Un réglage attend le redémarrage de Windows : proposer de redémarrer.
    restart_needed: bool,
    restart_prompt: bool,
    test_slot: usize,
    test_percent: f32,
    test_secs: f32,
    test_armed: bool,
    new_profile: String,
    rename_to: String,
    message: Option<(String, Instant)>,
}

const GREEN: Color32 = Color32::from_rgb(70, 180, 90);
const ORANGE: Color32 = Color32::from_rgb(230, 150, 40);
const RED: Color32 = Color32::from_rgb(220, 70, 60);
const BLUE: Color32 = Color32::from_rgb(80, 150, 230);

fn player(n: usize) -> String {
    trf!("P{}", "J{}", n + 1)
}

impl App {
    pub fn new(engine: Arc<Engine>, config: Config, load_error: Option<String>) -> App {
        let edit = config.active();
        let overview = diagnostics::run(engine.receiver_open(), config.active().outputs);
        let mut app = App {
            engine,
            config,
            edit,
            tab: Tab::Home,
            overview,
            overview_at: Instant::now(),
            pending: None,
            task: None,
            last_result: None,
            zadig_steps: false,
            restart_needed: false,
            restart_prompt: false,
            test_slot: 0,
            test_percent: 40.0,
            test_secs: 2.0,
            test_armed: false,
            new_profile: String::new(),
            rename_to: String::new(),
            message: None,
        };
        if let Some(e) = load_error {
            app.flash(trf!("Settings not read, defaults used: {e}", "Configuration non lue, valeurs par défaut : {e}"));
        }
        app
    }

    fn flash(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        journal::push(msg.clone());
        self.message = Some((msg, Instant::now()));
    }

    fn refresh(&mut self) {
        self.overview = diagnostics::run(self.engine.receiver_open(), self.edit.outputs);
        self.overview_at = Instant::now();
    }

    fn save_config(&mut self) {
        match self.config.save() {
            Ok(p) => self.flash(trf!("Settings saved: {}", "Configuration enregistrée : {}", p.display())),
            Err(e) => self.flash(trf!("Cannot save: {e}", "Enregistrement impossible : {e}")),
        }
    }

    fn profile_dirty(&self) -> bool {
        self.config.profiles.get(&self.config.active_profile) != Some(&self.edit)
    }

    fn switch_profile(&mut self, name: String) {
        self.config.active_profile = name;
        self.edit = self.config.active();
        self.engine.set_settings(self.edit.clone());
        self.save_config();
    }

    fn start_bridge(&mut self) {
        self.engine.set_settings(self.edit.clone());
        if let Err(e) = self.engine.start() {
            self.flash(trf!("Cannot start: {e}", "Démarrage impossible : {e}"));
            self.tab = Tab::Home;
        }
        self.refresh();
    }

    fn launch(&mut self, action: Action) {
        let restart_bridge = action.needs_bridge_stopped() && self.engine.is_running();
        if action.needs_bridge_stopped() {
            self.engine.stop();
        }
        if action == Action::OpenZadig {
            self.zadig_steps = true;
        }
        // Un périphérique vJoy par volant connecté (au moins un).
        vjoy::WANTED_DEVICES.store(self.wanted_vjoy_devices(), std::sync::atomic::Ordering::Relaxed);
        journal::push(action.label());
        let handle = std::thread::spawn(move || action.run());
        self.task = Some(Task { action, handle, restart_bridge });
        self.last_result = None;
    }

    /// Périphériques vJoy voulus : le réglage « Nombre de volants », ou plus si un volant
    /// d'un numéro plus élevé est allumé.
    fn wanted_vjoy_devices(&self) -> usize {
        let highest = (0..SLOTS).filter(|n| self.engine.view(*n).connected).map(|n| n + 1).max().unwrap_or(1);
        self.config.wheels.clamp(1, SLOTS).max(highest)
    }

    /// Périphériques vJoy voulus qui n'existent pas encore.
    fn missing_vjoy_devices(&self) -> Vec<u32> {
        (0..self.wanted_vjoy_devices()).map(vjoy::device_for_slot).filter(|rid| !self.overview.vjoy_existing.contains(rid)).collect()
    }

    fn poll_task(&mut self) {
        if self.task.as_ref().is_some_and(|t| t.handle.is_finished()) {
            let t = self.task.take().unwrap();
            let result = t.handle.join().unwrap_or_else(|_| Err("panic".into()));
            match &result {
                Ok(m) => journal::push(m.clone()),
                Err(e) => journal::push(trf!("Failed: {e}", "Échec : {e}")),
            }
            if t.action.needs_restart() && result.is_ok() {
                self.restart_needed = true;
                self.restart_prompt = true;
            }
            self.last_result = Some((t.action, result));
            self.refresh();
            if t.restart_bridge || (self.overview.ready() && !self.engine.is_running() && self.config.autostart) {
                self.start_bridge();
            }
        }
    }

    // ---------------------------------------------------------------- barre du haut

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading(tr!("Xbox 360 Wheel — Force Feedback", "Volant Xbox 360 — retour de force"));
            ui.separator();
            if self.engine.is_running() {
                ui.label(RichText::new(tr!("● Bridge running", "● Pont actif")).color(GREEN).strong());
                if ui
                    .button(tr!("Stop", "Arrêter"))
                    .on_hover_text(tr!(
                        "Force to zero, auto-centering restored, receiver and vJoy released",
                        "Force à zéro, autocentrage rétabli, récepteur et vJoy libérés"
                    ))
                    .clicked()
                {
                    self.engine.stop();
                    self.refresh();
                }
            } else {
                ui.label(RichText::new(tr!("● Bridge stopped", "● Pont arrêté")).color(ORANGE).strong());
                if ui.add_enabled(self.task.is_none(), egui::Button::new(tr!("Start", "Démarrer"))).clicked() {
                    self.start_bridge();
                }
            }
            ui.separator();
            ui.label(tr!("Profile:", "Profil :"));
            let mut chosen = None;
            egui::ComboBox::from_id_salt("profile")
                .selected_text(self.config.active_profile.clone())
                .show_ui(ui, |ui| {
                    for name in self.config.profiles.keys() {
                        if ui.selectable_label(*name == self.config.active_profile, name).clicked() {
                            chosen = Some(name.clone());
                        }
                    }
                });
            if let Some(name) = chosen.filter(|n| *n != self.config.active_profile) {
                self.switch_profile(name);
            }
            if self.profile_dirty() {
                ui.label(RichText::new(tr!("modified", "modifié")).color(ORANGE));
                if ui.button(tr!("Save", "Enregistrer")).clicked() {
                    self.config.profiles.insert(self.config.active_profile.clone(), self.edit.clone());
                    self.save_config();
                }
            }
        });
        if let Some((msg, at)) = &self.message {
            if at.elapsed() < Duration::from_secs(6) {
                ui.label(RichText::new(msg).italics());
            }
        }
    }

    /// Où en est l'utilisateur, en une phrase (à droite des onglets).
    fn status_line(&self) -> (String, Color32) {
        let ov = &self.overview;
        let wheels = (0..SLOTS).any(|n| self.engine.view(n).connected);
        if !ov.ready() {
            let mut steps = vec![ov.receiver == ReceiverState::Ready, ov.outputs.any()];
            if ov.outputs.vjoy {
                steps.extend([ov.vjoy == VjoyState::Ready, ov.vjoy1 == Vjoy1State::Ready]);
            }
            if ov.outputs.g920 {
                steps.push(ov.g920 == G920State::Ready);
            }
            if ov.outputs.xinput {
                steps.push(ov.vigem);
            }
            let left = steps
                .iter()
                .filter(|ok| !**ok)
                .count();
            (trf!("Setup: {left} step(s) left", "Installation : il reste {left} étape(s)"), ORANGE)
        } else if !self.engine.is_running() {
            (tr!("Everything is installed. Start the bridge.", "Tout est installé. Démarrez le pont.").to_string(), ORANGE)
        } else if !wheels {
            (tr!("Ready. Turn on the wheel.", "Prêt. Allumez le volant.").to_string(), ORANGE)
        } else {
            (tr!("✔ All set. Launch your game!", "✔ Tout est prêt. Lancez votre jeu !").to_string(), GREEN)
        }
    }

    fn tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (tab, label) in [
                (Tab::Home, tr!("Home", "Accueil")),
                (Tab::Activity, tr!("Activity", "Activité")),
                (Tab::Settings, tr!("Settings", "Réglages")),
                (Tab::Tests, tr!("Effect tests", "Tests des effets")),
                (Tab::Profiles, tr!("Profiles", "Profils")),
                (Tab::Journal, tr!("Log", "Journal")),
            ] {
                let mut text = RichText::new(label);
                if tab == Tab::Home && !self.overview.ready() {
                    text = text.color(RED);
                }
                if ui.selectable_label(self.tab == tab, text).clicked() {
                    self.tab = tab;
                    if tab == Tab::Home {
                        self.refresh();
                    }
                }
            }
            // État général à droite, raccourci si la fenêtre est étroite.
            let (text, color) = self.status_line();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(RichText::new(text).size(16.0).strong().color(color)).truncate());
            });
        });
    }

    // ---------------------------------------------------------------- Accueil

    fn home(&mut self, ui: &mut egui::Ui) {
        // Vérification périodique (branchement du récepteur, installation terminée…).
        if self.task.is_none() && self.overview_at.elapsed() > Duration::from_secs(3) {
            self.refresh();
        }
        let wheels: Vec<usize> = (0..SLOTS).filter(|&n| self.engine.view(n).connected).collect();
        let ov = self.overview.clone();

        egui::ScrollArea::vertical().show(ui, |ui| {
            // Étape 1 : récepteur.
            let (lvl, title) = match ov.receiver {
                ReceiverState::Ready => (Level::Ok, tr!("Wireless receiver", "Récepteur sans fil")),
                ReceiverState::WrongDriver => (Level::Error, tr!("Wireless receiver: driver to change", "Récepteur sans fil : pilote à changer")),
                ReceiverState::Missing => (Level::Error, tr!("Wireless receiver: not found", "Récepteur sans fil : introuvable")),
            };
            let busy = self.task.is_some();
            step_card(ui, 1, lvl, title, &ov.receiver_text, |ui| {
                ui.label(RichText::new(tr!(
                    "The Xbox 360 wireless receiver for PC must use the WinUSB driver so that this application can talk to the wheel.",
                    "Le récepteur sans fil Xbox 360 pour PC doit utiliser le pilote WinUSB pour que l'application puisse parler au volant."
                )).weak());
                ui.horizontal(|ui| {
                    if ov.receiver != ReceiverState::Ready
                        && ui.add_enabled(!busy, egui::Button::new(RichText::new(Action::InstallWinUsb.label()).strong())).clicked()
                    {
                        self.pending = Some(Action::InstallWinUsb);
                    }
                    if ov.receiver != ReceiverState::Ready
                        && ui.add_enabled(!busy, egui::Button::new(Action::OpenZadig.label()))
                            .on_hover_text(tr!("If the direct installation fails", "Si l'installation directe échoue"))
                            .clicked()
                    {
                        self.pending = Some(Action::OpenZadig);
                    }
                    if ov.receiver == ReceiverState::Ready
                        && ui.add_enabled(!busy, egui::Button::new(Action::RestoreMicrosoftDriver.label())).clicked()
                    {
                        self.pending = Some(Action::RestoreMicrosoftDriver);
                    }
                    if ui.button(tr!("Check again", "Vérifier à nouveau")).clicked() {
                        self.refresh();
                    }
                });
                if self.zadig_steps && ov.receiver != ReceiverState::Ready {
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.label(RichText::new(tr!("In Zadig:", "Dans Zadig :")).strong());
                        ui.label(tr!(
                            "1. In the list, choose « Xbox 360 Wireless Receiver for Windows » (USB ID 045E 0719). If it is missing: Options → List All Devices.",
                            "1. Dans la liste, choisissez « Xbox 360 Wireless Receiver for Windows » (USB ID 045E 0719). S'il n'apparaît pas : Options → List All Devices."
                        ));
                        ui.label(tr!(
                            "2. Check that the driver on the right of the green arrow is WinUSB.",
                            "2. Vérifiez que le pilote à droite de la flèche verte est WinUSB."
                        ));
                        ui.label(tr!(
                            "3. Click « Replace Driver » (or « Install Driver ») and wait for the success message.",
                            "3. Cliquez sur « Replace Driver » (ou « Install Driver ») et attendez le message de réussite."
                        ));
                        ui.label(tr!(
                            "4. Come back here: the check runs again by itself.",
                            "4. Revenez ici : la vérification se refait toute seule."
                        ));
                    });
                } else if ov.receiver == ReceiverState::Ready {
                    self.zadig_steps = false;
                }
            });

            // Étape 2 : sorties vues par les jeux (vJoy, G920, manette XInput), chacune activée
            // séparément ; puis l'installation de chaque sortie active.
            self.outputs_step(ui, &ov, busy);
            let mut n = 3;
            if ov.outputs.vjoy {
            // vJoy.
            let (lvl, title) = match ov.vjoy {
                VjoyState::Ready => (Level::Ok, tr!("vJoy (virtual wheel for games)", "vJoy (volant virtuel pour les jeux)")),
                VjoyState::WrongVersion => (Level::Warning, tr!("vJoy: other version", "vJoy : autre version")),
                VjoyState::Disabled => (Level::Error, tr!("vJoy: disabled", "vJoy : désactivé")),
                VjoyState::NotInstalled => (Level::Error, tr!("vJoy: not installed", "vJoy : non installé")),
            };
            step_card(ui, n, lvl, title, &ov.vjoy_text, |ui| {
                ui.label(RichText::new(tr!(
                    "Games see the wheel through vJoy, a virtual DirectInput wheel with force feedback.",
                    "Les jeux voient le volant à travers vJoy, un volant DirectInput virtuel avec retour de force."
                )).weak());
                ui.horizontal(|ui| {
                    if matches!(ov.vjoy, VjoyState::NotInstalled | VjoyState::WrongVersion)
                        && ui.add_enabled(!busy, egui::Button::new(RichText::new(Action::InstallVjoy.label()).strong())).clicked()
                    {
                        self.pending = Some(Action::InstallVjoy);
                    }
                    if ov.vjoy_uninstaller
                        && ui.add_enabled(!busy, egui::Button::new(Action::UninstallVjoy.label())).clicked()
                    {
                        self.pending = Some(Action::UninstallVjoy);
                    }
                });
            });

            // Étape 3 : vJoy 11.
            let (lvl, title) = match ov.vjoy1 {
                Vjoy1State::Ready => (Level::Ok, tr!("vJoy device 11", "Périphérique vJoy 11")),
                Vjoy1State::Busy => (Level::Error, tr!("vJoy device 11: used by another program", "Périphérique vJoy 11 : utilisé par un autre programme")),
                Vjoy1State::Unknown => (Level::Info, tr!("vJoy device 11", "Périphérique vJoy 11")),
                _ => (Level::Error, tr!("vJoy device 11: to configure", "Périphérique vJoy 11 : à configurer")),
            };
            step_card(ui, n + 1, lvl, title, &ov.vjoy1_text, |ui| {
                ui.label(RichText::new(tr!(
                    "Needs: steering axis X, pedal axes Y and Z, 16 buttons, a 4-direction D-pad, every effect.",
                    "Il faut : axe X pour la direction, axes Y et Z pour les pédales, 16 boutons, une croix 4 directions, tous les effets."
                )).weak());
                let can = ov.vjoy != VjoyState::NotInstalled && !busy;
                let label = if ov.vjoy1 == Vjoy1State::Ready {
                    RichText::new(tr!("Reconfigure vJoy 11", "Reconfigurer vJoy 11"))
                } else {
                    RichText::new(Action::ConfigureVjoy1.label()).strong()
                };
                if ui.add_enabled(can, egui::Button::new(label)).clicked() {
                    self.pending = Some(Action::ConfigureVjoy1);
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(tr!("Number of wheels:", "Nombre de volants :"));
                    let mut n = self.config.wheels.clamp(1, SLOTS);
                    for k in 1..=SLOTS {
                        ui.selectable_value(&mut n, k, k.to_string());
                    }
                    if n != self.config.wheels {
                        self.config.wheels = n;
                        self.save_config();
                    }
                    ui.label(RichText::new(tr!(
                        "One vJoy device each (11 to 14). vJoy 1 to 10 stay free for other software.",
                        "Un périphérique vJoy chacun (11 à 14). vJoy 1 à 10 restent libres pour d'autres logiciels."
                    )).weak());
                });
                self.add_vjoy_button(ui, busy);
                let conf = vjoy::dll_path().with_file_name("vJoyConf.exe");
                if conf.exists()
                    && ui
                        .button(tr!("Open the vJoy configuration tool", "Ouvrir l'outil de configuration de vJoy"))
                        .on_hover_text(tr!("To view or delete vJoy devices (vJoy 1…) by hand", "Pour voir ou supprimer des périphériques vJoy (vJoy 1…) à la main"))
                        .clicked()
                {
                    if let Err(e) = crate::system::launch(&conf, &[]) {
                        self.flash(trf!("Cannot open {}: {e}", "Impossible d'ouvrir {} : {e}", conf.display()));
                    }
                }
            });
            n += 2;
            }
            if ov.outputs.g920 {
                self.g920_step(ui, n, &ov, busy);
                n += 1;
            }
            if ov.outputs.xinput {
                self.xinput_step(ui, n, busy);
                n += 1;
            }
            let n = n - 1;

            // Dernière étape : volant et pont.
            let lvl = if self.engine.is_running() && !wheels.is_empty() { Level::Ok } else { Level::Warning };
            let text = if !self.engine.is_running() {
                tr!("The bridge is stopped.", "Le pont est arrêté.").to_string()
            } else if wheels.is_empty() {
                tr!("No wheel yet.", "Aucun volant pour l'instant.").to_string()
            } else {
                trf!("Connected: {}", "Connecté(s) : {}", wheels.iter().map(|&n| player(n)).collect::<Vec<_>>().join(", "))
            };
            step_card(ui, n + 1, lvl, tr!("Wheel", "Volant"), &text, |ui| {
                // Un volant de plus allumé sans son périphérique vJoy : le proposer ici aussi.
                if ov.outputs.vjoy {
                    self.add_vjoy_button(ui, busy);
                }
                if !self.engine.is_running() {
                    if ui.add_enabled(self.overview.ready() && !busy, egui::Button::new(RichText::new(tr!("Start the bridge", "Démarrer le pont")).strong())).clicked() {
                        self.start_bridge();
                    }
                } else if wheels.is_empty() {
                    ui.label(tr!(
                        "Plug in the wheel's power supply (needed for force feedback), press the Guide button, then turn the wheel a little: it only reports when something changes.",
                        "Branchez le bloc secteur du volant (nécessaire au retour de force), appuyez sur le bouton Guide, puis tournez un peu le volant : il ne se signale que quand quelque chose change."
                    ));
                } else if ui.button(tr!("See the activity", "Voir l'activité")).clicked() {
                    self.tab = Tab::Activity;
                }
            });

            ui.add_space(8.0);
            ui.collapsing(tr!("Details of every check", "Détail de toutes les vérifications"), |ui| {
                egui::Grid::new("details").striped(true).num_columns(3).show(ui, |ui| {
                    for c in &ov.details {
                        let (icon, color) = level_icon(c.level);
                        ui.label(RichText::new(icon).color(color).strong());
                        ui.label(RichText::new(&c.title).strong());
                        ui.vertical(|ui| {
                            if !c.detail.is_empty() {
                                ui.label(&c.detail);
                            }
                            if !c.hint.is_empty() && c.level != Level::Ok {
                                ui.label(RichText::new(&c.hint).italics().color(color));
                            }
                        });
                        ui.end_row();
                    }
                });
                ui.label(RichText::new(tr!(
                    "If a game sees the wheel twice (vJoy plus another device), hide the other one with HidHide.",
                    "Si un jeu voit le volant en double (vJoy et un autre périphérique), cachez l'autre avec HidHide."
                )).weak());
            });
        });
    }

    /// « Ajouter vJoy 12… » quand des périphériques voulus manquent (vJoy installé).
    fn add_vjoy_button(&mut self, ui: &mut egui::Ui, busy: bool) {
        let missing = self.missing_vjoy_devices();
        if missing.is_empty() || self.overview.vjoy == VjoyState::NotInstalled || self.overview.vjoy1 == Vjoy1State::Missing {
            return;
        }
        let list = missing.iter().map(|n| format!("vJoy {n}")).collect::<Vec<_>>().join(", ");
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(ORANGE, trf!("Missing for your wheels: {list}.", "Manquant pour vos volants : {list}."));
            if ui.add_enabled(!busy, egui::Button::new(RichText::new(trf!("Add {list}", "Ajouter {list}")).strong())).clicked() {
                self.pending = Some(Action::ConfigureVjoy1);
            }
        });
        ui.label(RichText::new(tr!(
            "Adding a device restarts vJoy for a second: do it outside a game.",
            "Ajouter un périphérique redémarre vJoy une seconde : faites-le hors d'un jeu."
        )).weak());
    }

    /// Étape facultative : manette XInput en plus du périphérique de jeu, pilote ViGEmBus et options.
    fn xinput_step(&mut self, ui: &mut egui::Ui, n: u32, busy: bool) {
        let vigem = crate::xinput::available();
        let on = self.edit.outputs.xinput;
        let (lvl, text) = match (on, vigem) {
            (false, _) => (Level::Info, tr!("Off. Optional: for games that only take an Xbox controller.", "Désactivée. Facultatif : pour les jeux qui ne prennent qu'une manette Xbox.")),
            (true, true) => (Level::Ok, tr!("On: each wheel also appears as an Xbox 360 controller.", "Activée : chaque volant apparaît aussi comme une manette Xbox 360.")),
            (true, false) => (Level::Warning, tr!("On, but the ViGEmBus driver is not installed.", "Activée, mais le pilote ViGEmBus n'est pas installé.")),
        };
        let mut s = self.edit.clone();
        let mut action = None;
        step_card(ui, n, lvl, tr!("XInput controller (optional)", "Manette XInput (facultatif)"), text, |ui| {
            ui.label(RichText::new(tr!(
                "In addition to the device above, the wheel appears as an Xbox 360 controller with its original layout: steering on the left stick, throttle on the right trigger, brake on the left trigger. Bind the controls to it in the game, and the force feedback to the device above. Games see a gamepad, not a wheel.",
                "En plus du périphérique ci-dessus, le volant apparaît comme une manette Xbox 360 avec sa disposition d'origine : direction sur le stick gauche, accélérateur sur la gâchette droite, frein sur la gâchette gauche. Dans le jeu, réglez les commandes sur elle et le retour de force sur le périphérique ci-dessus. Les jeux voient une manette, pas un volant."
            )).weak());
            ui.horizontal(|ui| {
                if vigem {
                    ui.label(RichText::new(tr!("✔ ViGEmBus driver installed", "✔ Pilote ViGEmBus installé")).color(GREEN));
                    if ui.add_enabled(!busy, egui::Button::new(Action::UninstallVigem.label())).clicked() {
                        action = Some(Action::UninstallVigem);
                    }
                } else {
                    ui.label(RichText::new(tr!("○ ViGEmBus driver not installed", "○ Pilote ViGEmBus non installé")).color(if on { ORANGE } else { ui.visuals().weak_text_color() }));
                    if ui.add_enabled(!busy && crate::vigempkg::bundled_inf().is_some(), egui::Button::new(RichText::new(Action::InstallVigem.label()).strong())).clicked() {
                        action = Some(Action::InstallVigem);
                    }
                }
            });
            ui.checkbox(&mut s.xinput_rumble, tr!("Pass the controller's vibration to the wheel", "Transmettre la vibration de la manette au volant"))
                .on_hover_text(tr!(
                    "Combined with the force feedback vibration: the stronger of the two, motor by motor. Turn off if you don't want both.",
                    "Combinée avec la vibration du retour de force : la plus forte des deux, moteur par moteur. À couper si vous ne voulez pas les deux."
                ));
        });
        if action.is_some() {
            self.pending = action;
        }
        if s != self.edit {
            // Enregistré tout de suite dans le profil actif, comme le choix du périphérique.
            self.edit = s;
            self.engine.set_settings(self.edit.clone());
            self.config.profiles.insert(self.config.active_profile.clone(), self.edit.clone());
            self.save_config();
        }
    }

    /// Étape 2 : sorties vues par les jeux, chacune activée séparément (plusieurs à la fois
    /// possible). Les trois interrupteurs restent visibles quand l'étape est repliée.
    fn outputs_step(&mut self, ui: &mut egui::Ui, ov: &Overview, busy: bool) {
        let o = std::cell::Cell::new(self.edit.outputs);
        let vjoy_ready = ov.vjoy_ready();
        let g920_ready = ov.g920 == G920State::Ready;
        let xinput_ready = ov.vigem;
        let all_ready = (!ov.outputs.vjoy || vjoy_ready) && (!ov.outputs.g920 || g920_ready) && (!ov.outputs.xinput || xinput_ready);
        let level = if !ov.outputs.any() {
            Level::Error
        } else if all_ready {
            Level::Ok
        } else {
            Level::Warning
        };
        let summary = if !ov.outputs.any() {
            tr!("No output: turn on at least one.", "Aucune sortie : activez-en au moins une.").to_string()
        } else if ov.outputs.vjoy && ov.outputs.g920 {
            tr!("vJoy and G920 together: games see two wheels.", "vJoy et G920 ensemble : les jeux voient deux volants.").to_string()
        } else if all_ready {
            tr!("Ready.", "Prêt.").to_string()
        } else {
            tr!("To install: see the steps below.", "À installer : voir les étapes ci-dessous.").to_string()
        };
        let (icon, color) = level_icon(level);
        let folded = matches!(level, Level::Ok | Level::Info);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let id = ui.make_persistent_id(("step", 2, folded));
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, !folded)
                .show_header(ui, |ui| {
                    ui.label(RichText::new("2").size(18.0).strong().weak());
                    ui.label(RichText::new(icon).size(18.0).color(color));
                    ui.label(RichText::new(tr!("Outputs seen by games", "Sorties vues par les jeux")).size(16.0).strong());
                    let mut cur = o.get();
                    output_toggle(ui, &mut cur.vjoy, "vJoy", BLUE, busy);
                    output_toggle(ui, &mut cur.g920, "G920", GREEN, busy);
                    output_toggle(ui, &mut cur.xinput, "XInput", PURPLE, busy);
                    o.set(cur);
                    ui.add(egui::Label::new(RichText::new(summary).color(color)).truncate());
                })
                .body(|ui| {
                    ui.label(RichText::new(tr!(
                        "Games cannot use the Xbox 360 wheel directly: the application shows them virtual devices instead. Turn on one or several; with several, the wheel is mirrored to each, and the first one a game sends force feedback to takes it. Per profile (one per game).",
                        "Les jeux ne savent pas utiliser le volant Xbox 360 directement : l'application leur présente des périphériques virtuels. Activez-en un ou plusieurs ; à plusieurs, le volant est recopié sur chacun, et le premier auquel un jeu envoie du retour de force le prend. Par profil (un par jeu)."
                    )).weak());
                    ui.add_space(4.0);
                    ui.columns(3, |cols| {
                        let columns: [(u8, &str, &str, Color32, Vec<(bool, &str)>, Vec<(bool, &str)>, bool); 3] = [
                            (
                                VJOY,
                                tr!("vJoy — generic wheel", "vJoy — volant générique"),
                                tr!("Simple, recommended to start.", "Simple, conseillé pour commencer."),
                                BLUE,
                                vec![
                                    (true, tr!("Works with most DirectInput games", "Marche avec la plupart des jeux DirectInput")),
                                    (true, tr!("Nothing to keep open as administrator", "Rien à garder ouvert en administrateur")),
                                    (false, tr!("Unknown wheel: some recent games ignore it or need every control bound by hand", "Volant inconnu : certains jeux récents l'ignorent ou demandent d'attribuer chaque commande à la main")),
                                ],
                                vec![
                                    (ov.vjoy == VjoyState::Ready, tr!("vJoy 2.2.2 installed", "vJoy 2.2.2 installé")),
                                    (ov.vjoy1 == Vjoy1State::Ready, tr!("vJoy device 11 configured", "Périphérique vJoy 11 configuré")),
                                ],
                                vjoy_ready,
                            ),
                            (
                                G920,
                                tr!("Virtual Logitech G920", "Logitech G920 virtuel"),
                                tr!("For games that only know retail wheels.", "Pour les jeux qui ne connaissent que les volants du commerce."),
                                GREEN,
                                vec![
                                    (true, tr!("Recognized as a G920: games load their G920 profile", "Reconnu comme un G920 : les jeux chargent leur profil G920")),
                                    (true, tr!("Announces the real 270° rotation", "Annonce la vraie rotation de 270°")),
                                    (false, tr!("Needs the application running as administrator", "Demande l'application en administrateur")),
                                ],
                                g920_requirements(ov),
                                g920_ready,
                            ),
                            (
                                XINPUT,
                                tr!("Xbox 360 controller (XInput)", "Manette Xbox 360 (XInput)"),
                                tr!("For games that only take a controller.", "Pour les jeux qui ne prennent qu'une manette."),
                                PURPLE,
                                vec![
                                    (true, tr!("The wheel's original layout: steering on the left stick, pedals on the triggers", "Disposition d'origine du volant : direction sur le stick gauche, pédales sur les gâchettes")),
                                    (false, tr!("Seen as a gamepad, not a wheel: vibration only, no force feedback", "Vue comme une manette, pas un volant : vibration seulement, pas de retour de force")),
                                ],
                                vec![(ov.vigem, tr!("ViGEmBus driver installed", "Pilote ViGEmBus installé"))],
                                xinput_ready,
                            ),
                        ];
                        for (col, (bit, title, tagline, tint, in_game, needs, ready)) in cols.iter_mut().zip(columns) {
                            let mut cur = o.get();
                            let flag = match bit {
                                VJOY => &mut cur.vjoy,
                                G920 => &mut cur.g920,
                                _ => &mut cur.xinput,
                            };
                            let on = *flag;
                            let mut frame = egui::Frame::group(col.style());
                            if on {
                                frame = frame.stroke(Stroke::new(2.0, tint));
                            }
                            frame.show(col, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new(title).size(16.0).strong());
                                ui.label(RichText::new(tagline).italics());
                                ui.add_space(6.0);
                                ui.label(RichText::new(tr!("In game", "En jeu")).strong());
                                for (good, text) in in_game {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(RichText::new(if good { "+" } else { "−" }).strong().color(if good { GREEN } else { ORANGE }));
                                        ui.label(text);
                                    });
                                }
                                ui.add_space(6.0);
                                ui.label(RichText::new(tr!("Needed on this PC", "À avoir sur ce PC")).strong());
                                requirement_list(ui, &needs);
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(if ready { tr!("Ready", "Prêt") } else { tr!("Not ready yet", "Pas encore prêt") })
                                        .color(if ready { GREEN } else { ORANGE })
                                        .strong(),
                                );
                                ui.add_space(4.0);
                                let label = if on { tr!("✔ On", "✔ Activée") } else { tr!("Turn on", "Activer") };
                                output_toggle(ui, flag, label, tint, busy);
                            });
                            o.set(cur);
                        }
                    });
                });
        });
        ui.add_space(4.0);
        let new = o.get();
        if new != self.edit.outputs {
            self.edit.outputs = new;
            self.engine.set_settings(self.edit.clone());
            self.config.profiles.insert(self.config.active_profile.clone(), self.edit.clone());
            self.save_config();
            self.refresh();
        }
    }

    /// Étape 3 quand le G920 virtuel est choisi : pilote WinUHid et droits administrateur.
    fn g920_step(&mut self, ui: &mut egui::Ui, n: u32, ov: &Overview, busy: bool) {
        let (lvl, title) = match ov.g920 {
            G920State::Ready => (Level::Ok, tr!("Virtual G920 (WinUHid)", "G920 virtuel (WinUHid)")),
            G920State::NeedsAdmin => (Level::Warning, tr!("Virtual G920: administrator rights needed", "G920 virtuel : droits administrateur nécessaires")),
            G920State::NotInstalled => (Level::Error, tr!("Virtual G920: driver not installed", "G920 virtuel : pilote non installé")),
            G920State::NotBuilt => (Level::Error, tr!("Virtual G920: driver not built", "G920 virtuel : pilote non compilé")),
        };
        step_card(ui, n, lvl, title, &ov.g920_text, |ui| {
            ui.label(RichText::new(tr!(
                "Games see a Logitech G920 (046D:C262) with force feedback. Needs the WinUHid driver, Windows test signing during its installation, and the application running as administrator.",
                "Les jeux voient un Logitech G920 (046D:C262) avec retour de force. Il faut le pilote WinUHid, le mode test de Windows pendant son installation, et l'application lancée en administrateur."
            )).weak());
            requirement_list(ui, &g920_requirements(ov));
            if ov.winuhid_installed && ov.winuhid_update {
                ui.colored_label(
                    ORANGE,
                    tr!(
                        "A newer WinUHid driver comes with this version of the application. Reinstalling it is recommended (Uninstall WinUHid, then install it again); the installed one keeps working meanwhile.",
                        "Un pilote WinUHid plus récent est livré avec cette version de l'application. Sa réinstallation est conseillée (Désinstaller WinUHid, puis l'installer à nouveau) ; celui installé continue de fonctionner en attendant."
                    ),
                );
            }
            if self.restart_needed {
                ui.horizontal(|ui| {
                    ui.colored_label(ORANGE, tr!("Windows must restart for the test mode change.", "Windows doit redémarrer pour le changement de mode test."));
                    if ui.button(tr!("Restart now…", "Redémarrer maintenant…")).clicked() {
                        self.restart_prompt = true;
                        self.last_result = Some((Action::EnableTestMode, Ok(String::new())));
                    }
                });
            } else if !ov.winuhid_installed && !ov.test_signing && ov.secure_boot {
                ui.colored_label(ORANGE, tr!(
                    "Secure Boot is on, so Windows refuses test mode: turn Secure Boot off in the PC's UEFI/BIOS settings first.",
                    "Secure Boot est actif, Windows refuse donc le mode test : désactivez d'abord Secure Boot dans les réglages UEFI/BIOS du PC."
                ));
            }
            ui.horizontal(|ui| {
                // Mode test : à activer avant l'installation, désactivable ensuite.
                if !ov.test_signing && !ov.winuhid_installed && !self.restart_needed
                    && ui.add_enabled(!busy, egui::Button::new(RichText::new(Action::EnableTestMode.label()).strong())).clicked()
                {
                    self.pending = Some(Action::EnableTestMode);
                }
                if ov.test_signing && !self.restart_needed
                    && ui.add_enabled(!busy, egui::Button::new(Action::DisableTestMode.label())).clicked()
                {
                    self.pending = Some(Action::DisableTestMode);
                }
                if ov.g920 == G920State::NotInstalled
                    && ui.add_enabled(!busy && ov.test_signing, egui::Button::new(RichText::new(Action::InstallWinUhid.label()).strong()))
                        .on_disabled_hover_text(tr!("Turn on test mode and restart first", "Activez d'abord le mode test et redémarrez"))
                        .clicked()
                {
                    self.pending = Some(Action::InstallWinUhid);
                }
                if ov.g920 == G920State::NeedsAdmin
                    && ui.add_enabled(!busy, egui::Button::new(RichText::new(tr!("Restart as administrator", "Relancer en administrateur")).strong())).clicked()
                {
                    self.engine.stop();
                    match crate::system::relaunch_elevated() {
                        Ok(()) => std::process::exit(0),
                        Err(e) => {
                            self.flash(trf!("Restart refused: {e}", "Relance refusée : {e}"));
                            self.start_bridge();
                        }
                    }
                }
                if matches!(ov.g920, G920State::Ready | G920State::NeedsAdmin)
                    && ui.add_enabled(!busy, egui::Button::new(Action::UninstallWinUhid.label())).clicked()
                {
                    self.pending = Some(Action::UninstallWinUhid);
                }
            });
        });
    }

    /// Confirmation, progression et résultat des actions d'installation, dans une fenêtre
    /// centrée : les boutons sont souvent en bas de la page, hors de vue du haut de page.
    fn action_dialogs(&mut self, ctx: &egui::Context) {
        if let Some(t) = &self.task {
            let label = t.action.label();
            egui::Modal::new(egui::Id::unique("action_task")).show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(label).strong());
                });
                ui.label(tr!(
                    "In progress… A Windows prompt may ask for administrator rights, or an installer window may open behind this one.",
                    "En cours… Windows peut demander les droits administrateur, ou une fenêtre d'installation peut s'ouvrir derrière celle-ci."
                ));
            });
            return;
        }
        if let Some(action) = self.pending {
            let mut go = false;
            let mut close = false;
            let mut force_all = false;
            let r = egui::Modal::new(egui::Id::unique("action_confirm")).show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.heading(action.label());
                ui.add_space(4.0);
                ui.label(action.confirmation());
                // Désinstallation de vJoy : signaler les périphériques vJoy d'autres logiciels.
                let others = if action == Action::UninstallVjoy { crate::setup::other_vjoy_devices() } else { Vec::new() };
                if !others.is_empty() {
                    let list = others.iter().map(|n| format!("vJoy {n}")).collect::<Vec<_>>().join(", ");
                    ui.add_space(6.0);
                    ui.label(RichText::new(trf!(
                        "Other vJoy devices exist: {list}. They may belong to other software or to you. « Continue » keeps them and the vJoy driver; « Uninstall vJoy completely » removes them too.",
                        "D'autres périphériques vJoy existent : {list}. Ils peuvent appartenir à d'autres logiciels ou à vous. « Continuer » les garde, ainsi que le pilote vJoy ; « Désinstaller vJoy entièrement » les retire aussi."
                    )).color(RED).strong());
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(RichText::new(tr!("Continue", "Continuer")).strong()).clicked() {
                        go = true;
                    }
                    if !others.is_empty() && ui.button(RichText::new(Action::UninstallVjoyAll.label()).color(RED)).clicked() {
                        force_all = true;
                    }
                    if ui.button(tr!("Cancel", "Annuler")).clicked() {
                        close = true;
                    }
                });
            });
            if go {
                self.pending = None;
                self.launch(action);
            } else if force_all {
                self.pending = None;
                self.launch(Action::UninstallVjoyAll);
            } else if close || r.should_close() {
                self.pending = None;
            }
            return;
        }
        if self.restart_prompt && self.last_result.as_ref().is_some_and(|(a, _)| a.needs_restart()) {
            let msg = match &self.last_result {
                Some((_, Ok(m))) => m.clone(),
                _ => String::new(),
            };
            let mut now = false;
            let mut later = false;
            egui::Modal::new(egui::Id::unique("restart_prompt")).show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.heading(tr!("Restart Windows?", "Redémarrer Windows ?"));
                ui.add_space(4.0);
                ui.label(format!("✔ {msg}"));
                ui.label(tr!(
                    "The change only applies after a restart. Save your work in other programs first.",
                    "Le changement ne s'applique qu'après un redémarrage. Enregistrez d'abord votre travail dans les autres programmes."
                ));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(RichText::new(tr!("Restart now", "Redémarrer maintenant")).strong()).clicked() {
                        now = true;
                    }
                    if ui.button(tr!("Later", "Plus tard")).clicked() {
                        later = true;
                    }
                });
            });
            if now {
                self.engine.stop();
                if let Err(e) = crate::system::restart_windows() {
                    self.flash(trf!("Restart failed: {e}", "Redémarrage impossible : {e}"));
                }
            }
            if now || later {
                self.restart_prompt = false;
                self.last_result = None;
            }
            return;
        }
        if let Some((action, result)) = &self.last_result {
            let (text, color) = match result {
                Ok(m) => (format!("✔ {m}"), GREEN),
                Err(e) => (format!("✖ {e}"), RED),
            };
            let label = action.label();
            let mut close = false;
            let r = egui::Modal::new(egui::Id::unique("action_result")).show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.heading(label);
                ui.add_space(4.0);
                egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    ui.colored_label(color, text);
                });
                ui.add_space(8.0);
                if ui.button(RichText::new("OK").strong()).clicked() {
                    close = true;
                }
            });
            if close || r.should_close() {
                self.last_result = None;
            }
        }
    }

    // ---------------------------------------------------------------- Activité

    fn activity(&mut self, ui: &mut egui::Ui) {
        if !self.engine.is_running() {
            ui.label(tr!("The bridge is stopped. Start it from the Home tab.", "Le pont est arrêté. Démarrez-le depuis l'onglet Accueil."));
            return;
        }
        let views: Vec<(usize, SlotView)> = (0..SLOTS).map(|n| (n, self.engine.view(n))).collect();
        if views.iter().all(|(_, v)| !v.connected) {
            ui.label(tr!(
                "No wheel detected. Turn it on (Guide button), then touch it: it only reports when something changes.",
                "Aucun volant détecté. Allumez-le (bouton Guide), puis touchez-le : il ne se signale que quand quelque chose change."
            ));
            return;
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (n, v) in views.iter().filter(|(_, v)| v.connected) {
                egui::Frame::group(ui.style()).show(ui, |ui| wheel_card(ui, *n, v));
                ui.add_space(8.0);
            }
        });
    }

    // ---------------------------------------------------------------- Réglages

    fn settings(&mut self, ui: &mut egui::Ui) {
        let before = self.edit.clone();
        // Position actuelle du premier volant connecté, pour la courbe de direction.
        let wheel_x = (0..SLOTS)
            .map(|n| self.engine.view(n))
            .find(|v| v.connected)
            .map(|v| v.state.steering as f32 / 32768.0);
        let mut save_app = false;
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.collapsing(RichText::new(tr!("Application", "Application")).strong(), |ui| {
                ui.horizontal(|ui| {
                    ui.label("Language / Langue :");
                    for (lang, name) in [(Language::English, "English"), (Language::French, "Français")] {
                        if ui.selectable_label(self.config.language == lang, name).clicked() && self.config.language != lang {
                            self.config.language = lang;
                            i18n::set(lang);
                            save_app = true;
                        }
                    }
                });
                if ui.checkbox(&mut self.config.autostart, tr!("Start the bridge when the application opens", "Démarrer le pont à l'ouverture de l'application")).changed() {
                    save_app = true;
                }
            });
            let s = &mut self.edit;
            let busy = self.task.is_some();
            let mut action = None;
            ui.collapsing(RichText::new(tr!("Outputs seen by games", "Sorties vues par les jeux")).strong(), |ui| {
                ui.horizontal(|ui| {
                    output_toggle(ui, &mut s.outputs.vjoy, "vJoy", BLUE, busy);
                    output_toggle(ui, &mut s.outputs.g920, "G920", GREEN, busy);
                    output_toggle(ui, &mut s.outputs.xinput, "XInput", PURPLE, busy);
                });
                ui.label(RichText::new(tr!(
                    "vJoy: generic virtual wheel, works with most DirectInput games. G920: recognized as a Logitech wheel by recent games (administrator rights). XInput: an Xbox 360 controller with the wheel's original layout, for games that only take a controller (vibration only). Several at once: the wheel is mirrored to each, and the first one a game sends force feedback to takes it. Installation: Home page.",
                    "vJoy : volant virtuel générique, fonctionne avec la plupart des jeux DirectInput. G920 : reconnu comme un volant Logitech par les jeux récents (droits administrateur). XInput : une manette Xbox 360 avec la disposition d'origine du volant, pour les jeux qui ne prennent qu'une manette (vibration seulement). Plusieurs à la fois : le volant est recopié sur chacune, et la première à laquelle un jeu envoie du retour de force le prend. Installation : page d'accueil."
                )).weak());
                ui.separator();
                ui.add_enabled_ui(s.outputs.xinput, |ui| {
                    ui.checkbox(&mut s.xinput_rumble, tr!("Pass the controller's vibration to the wheel", "Transmettre la vibration de la manette au volant"))
                        .on_hover_text(tr!(
                            "Vibration the game sends to the XInput controller plays on the wheel's rumble motors, combined with the force feedback vibration (the stronger of the two, motor by motor). Turn off if the game already gives force feedback through the device above and you don't want both.",
                            "La vibration que le jeu envoie à la manette XInput passe dans les moteurs de vibration du volant, combinée avec la vibration du retour de force (la plus forte des deux, moteur par moteur). À couper si le jeu donne déjà le retour de force par le périphérique ci-dessus et que vous ne voulez pas les deux."
                        ));
                });
                ui.horizontal(|ui| {
                    if crate::xinput::available() {
                        ui.label(RichText::new(tr!("✔ ViGEmBus installed", "✔ ViGEmBus installé")).color(egui::Color32::from_rgb(80, 180, 90)));
                        if ui.add_enabled(!busy, egui::Button::new(Action::UninstallVigem.label())).clicked() {
                            action = Some(Action::UninstallVigem);
                        }
                    } else {
                        let color = if s.outputs.xinput { egui::Color32::from_rgb(230, 150, 40) } else { ui.visuals().weak_text_color() };
                        ui.label(RichText::new(tr!("○ ViGEmBus not installed", "○ ViGEmBus non installé")).color(color));
                        if ui.add_enabled(!busy && crate::vigempkg::bundled_inf().is_some(), egui::Button::new(RichText::new(Action::InstallVigem.label()).strong())).clicked() {
                            action = Some(Action::InstallVigem);
                        }
                    }
                });
            });
            if action.is_some() {
                self.pending = action;
            }
            let active = active_devices(&self.edit);
            let s = &mut self.edit;
            section(ui, tr!("Force feedback", "Retour de force"), VJOY | G920, active, |ui| {
                ui.add(egui::Slider::new(&mut s.max_force, 1..=127).text(tr!("force at 100 % from the game", "force pour 100 % du jeu")))
                    .on_hover_text(tr!("Wheel force when the game asks for 100 %. 127 = the wheel's maximum.", "Force du volant quand le jeu demande 100 %. 127 = maximum du volant."));
                ui.add(egui::Slider::new(&mut s.min_force, 0..=40).text(tr!("minimum force", "force minimale")))
                    .on_hover_text(tr!("Applied as soon as the game asks for a force: overcomes the wheel's friction. 0 = off.", "Appliquée dès que le jeu demande une force : compense les frottements du volant. 0 = désactivé."));
                ui.add(egui::Slider::new(&mut s.slew, 0.0..=5000.0).text(tr!("smoothing (units/s)", "lissage (unités/s)")))
                    .on_hover_text(tr!("Maximum rate of change of the force. Lower = softer, removes jolts. 0 = no smoothing.", "Vitesse maximale de variation de la force. Plus bas = plus doux, sans à-coups. 0 = sans lissage."));
                ui.checkbox(&mut s.invert, tr!("Invert force direction", "Inverser le sens des forces"))
                    .on_hover_text(tr!("Turn on if the wheel pulls the wrong way in a game.", "À activer si le volant tire du mauvais côté dans un jeu."));
                ui.checkbox(&mut s.keep_autocenter, tr!("Keep the wheel's auto-centering", "Garder l'autocentrage du volant"))
                    .on_hover_text(tr!("By default it is turned off while the game has effects: the game centers the wheel.", "Par défaut, il est coupé tant que le jeu a des effets : c'est le jeu qui centre le volant."));
                tagged(ui, G920, active, |ui| {
                    ui.checkbox(&mut s.oem_auto_start, tr!("Start effects the game only configures", "Démarrer les effets que le jeu règle sans les lancer"))
                        .on_hover_text(tr!(
                            "Some games never ask to play an effect: they only keep sending its values (NFS Unbound), or recreate it every frame (Forza). With this on, conditions play as soon as they are created and other effects as soon as they get a non-zero value, except the very first ones a game creates at startup.",
                            "Certains jeux ne demandent jamais de jouer un effet : ils se contentent d'envoyer ses valeurs (NFS Unbound), ou le recréent à chaque image (Forza). Avec cette option, les conditions jouent dès leur création et les autres effets dès qu'ils reçoivent une valeur non nulle, sauf les tout premiers créés au démarrage du jeu."
                        ))
                });
                ui.checkbox(&mut s.confirm_refresh, tr!("Resend unconfirmed effect refreshes", "Renvoyer les relances d'effet non confirmées"))
                    .on_hover_text(tr!(
                        "Every 2 s the application refreshes the playing effects so that they do not end. If the wheel does not confirm a refresh (packet lost over the radio), it is sent again, up to 3 times. Without it, a lost refresh can drop the force for up to 2 s.",
                        "Toutes les 2 s, l'application relance les effets en cours pour qu'ils ne s'arrêtent pas. Si le volant ne confirme pas une relance (paquet perdu en radio), elle est renvoyée, jusqu'à 3 fois. Sans cette option, une relance perdue peut couper la force jusqu'à 2 s."
                    ));
                ui.label(RichText::new(tr!("Effects sent to the wheel", "Effets transmis au volant")).strong())
                    .on_hover_text(tr!("Untick an effect to ignore it when a game asks for it.", "Décochez un effet pour l'ignorer quand un jeu le demande."));
                ui.horizontal_wrapped(|ui| {
                    for kind in [vjoy::ET_CONST, vjoy::ET_RAMP] {
                        if let Some(on) = s.effects.get_mut(kind) {
                            ui.checkbox(on, vjoy::effect_name(kind));
                        }
                    }
                });
                // Conditions : une case et le gain du type sur la même ligne.
                for (kind, gain) in [
                    (vjoy::ET_SPRING, &mut s.spring_gain),
                    (vjoy::ET_DAMPER, &mut s.damper_gain),
                    (vjoy::ET_FRICTION, &mut s.friction_gain),
                    (vjoy::ET_INERTIA, &mut s.inertia_gain),
                ] {
                    ui.horizontal(|ui| {
                        let on = s.effects.get_mut(kind).expect("condition");
                        ui.add_sized([110.0, 18.0], egui::Checkbox::new(on, vjoy::effect_name(kind)));
                        let enabled = *on;
                        ui.add_enabled(enabled, egui::Slider::new(gain, 0.0..=2.0).text(tr!("gain", "gain")));
                    });
                }
                ui.horizontal_wrapped(|ui| {
                    for kind in [vjoy::ET_SINE, vjoy::ET_SQUARE, vjoy::ET_TRIANGLE, vjoy::ET_SAW_UP, vjoy::ET_SAW_DOWN] {
                        if let Some(on) = s.effects.get_mut(kind) {
                            ui.checkbox(on, vjoy::effect_name(kind));
                        }
                    }
                });
                ui.checkbox(&mut s.periodic_steering, tr!("Slow periodic effects on the steering", "Effets périodiques lents sur la direction"))
                    .on_hover_text(tr!(
                        "Sine, square, triangle, sawtooth: computed by the application and played by the steering motor up to the frequency below (measured: the motor follows up to about 15 Hz). Faster ones go to rumble.",
                        "Sinus, carré, triangle, dents de scie : calculés par l'application et rendus par le moteur de direction jusqu'à la fréquence ci-dessous (mesuré : le moteur suit jusqu'à 15 Hz environ). Les plus rapides vont vers la vibration."
                    ));
                ui.add_enabled_ui(s.periodic_steering, |ui| {
                    ui.add(egui::Slider::new(&mut s.periodic_steering_max_hz, 1.0..=30.0).text(tr!("up to (Hz)", "jusqu'à (Hz)")));
                    ui.add(egui::Slider::new(&mut s.periodic_steering_gain, 0.0..=2.0).text(tr!("periodic gain", "gain périodiques")));
                });
            });
            section(ui, tr!("Rumble", "Vibration"), VJOY | G920, active, |ui| {
                ui.checkbox(&mut s.periodic_rumble, tr!("Send the game's fast periodic effects to rumble", "Effets périodiques rapides du jeu vers la vibration"))
                    .on_hover_text(tr!("Sine, square, triangle… too fast for the steering motor (or all of them if « on the steering » is off): played by the rumble motors.", "Sinus, carré, triangle… trop rapides pour le moteur de direction (ou tous si « sur la direction » est désactivé) : rendus par les moteurs de vibration."));
                ui.checkbox(&mut s.shock_rumble, tr!("Rumble pulse on impacts", "Impulsion de vibration sur les chocs"))
                    .on_hover_text(tr!("When the force rises or reverses suddenly (collision, kerb).", "Quand la force monte ou s'inverse brusquement (collision, vibreur)."));
                // L'intensité s'applique aussi à la vibration de la manette XInput.
                tagged(ui, VJOY | G920 | XINPUT, active, |ui| ui.add(egui::Slider::new(&mut s.rumble_gain, 0.0..=1.0).text(tr!("strength", "intensité"))));
                ui.add(egui::Slider::new(&mut s.rumble_split_hz, 1.0..=200.0).text(tr!("low / high motor split (Hz)", "séparation grave / aigu (Hz)")));
                ui.add(egui::Slider::new(&mut s.shock_threshold, 0.05..=1.0).text(tr!("impact threshold (fraction of force)", "seuil de choc (fraction de la force)")));
                ui.add(egui::Slider::new(&mut s.shock_ms, 20..=1000).text(tr!("pulse length (ms)", "durée de l'impulsion (ms)")));
            });
            section(ui, tr!("Steering", "Direction"), VJOY | G920 | XINPUT, active, |ui| {
                ui.label(RichText::new(tr!(
                    "This wheel turns about 270°, many games expect 900°. Tell the application what the game expects: it then keeps a realistic ratio around the center and speeds it up near the stops so that full lock is still reached.",
                    "Ce volant tourne d'environ 270°, beaucoup de jeux attendent 900°. Indiquez ce que le jeu attend : l'application garde alors un rapport réaliste autour du centre et l'accélère près des butées pour atteindre quand même le braquage complet."
                )).weak());
                ui.add(egui::Slider::new(&mut s.rotation, 90.0..=1080.0).text(tr!("wheel rotation (°)", "rotation du volant (°)")))
                    .on_hover_text(tr!("Real lock-to-lock rotation: about 270° for this wheel.", "Rotation réelle de butée à butée : environ 270° pour ce volant."));
                ui.horizontal(|ui| {
                    ui.add(egui::Slider::new(&mut s.game_rotation, 90.0..=1080.0).text(tr!("rotation expected by the game (°)", "rotation attendue par le jeu (°)")))
                        .on_hover_text(tr!("Usually in the game's wheel settings (« steering rotation », « wheel range »). 900 for most games tuned for Logitech wheels.", "Souvent dans les réglages volant du jeu (« rotation », « wheel range »). 900 pour la plupart des jeux réglés pour les volants Logitech."));
                    for preset in [270.0, 540.0, 900.0] {
                        if ui.small_button(format!("{preset:.0}°")).clicked() {
                            s.game_rotation = preset;
                        }
                    }
                });
                ui.add_enabled_ui(s.game_rotation > s.rotation, |ui| {
                    ui.checkbox(&mut s.full_lock, tr!("Variable ratio: keep full lock", "Rapport variable : garder le braquage complet"))
                        .on_hover_text(tr!("Off: fixed real ratio, natural but full lock is never reached.", "Désactivé : rapport réel fixe, naturel mais le braquage complet n'est jamais atteint."));
                    ui.add_enabled(s.full_lock, egui::Slider::new(&mut s.full_lock_exponent, 2.0..=6.0).text(tr!("progressivity", "progressivité")))
                        .on_hover_text(tr!("Higher = the realistic ratio is kept further from the center, and the speed-up near the stops is sharper.", "Plus haut = le rapport réaliste est gardé plus loin du centre, et l'accélération près des butées est plus franche."));
                });
                ui.add(egui::Slider::new(&mut s.steering_gamma, 0.3..=4.0).text(tr!("sensitivity curve", "courbe de sensibilité")))
                    .on_hover_text(tr!("1 = linear. Above 1: softer around the center.", "1 = linéaire. Au-dessus de 1 : plus doux au centre."));
                ui.add(egui::Slider::new(&mut s.steering_deadzone, 0.0..=0.2).text(tr!("center dead zone", "zone morte au centre")));
                ui.add(egui::Slider::new(&mut s.center_soften, 0.0..=1.0).text(tr!("center softening", "adoucissement du centre")))
                    .on_hover_text(tr!(
                        "Less sensitive around the center only: 50 % = half the steering sent to the game at the exact center, back to normal smoothly at the edge of the zone below. Full lock is unchanged. 0 = off.",
                        "Moins sensible seulement autour du centre : 50 % = deux fois moins d'angle envoyé au jeu au centre exact, retour progressif à la normale au bord de la zone ci-dessous. Le braquage complet ne change pas. 0 = désactivé."
                    ));
                let half = (s.rotation / 2.0).max(1.0);
                ui.add_enabled(s.center_soften > 0.0, egui::Slider::new(&mut s.center_soften_deg, 1.0..=half).suffix("°").text(tr!("zone each side", "zone de chaque côté")))
                    .on_hover_text(tr!("Wheel angle on each side of the center where the softening applies.", "Angle du volant, de chaque côté du centre, sur lequel l'adoucissement agit."));
                steering_preview(ui, s, wheel_x);
            });
            // Le G920 virtuel garde les pédales et les boutons d'un vrai G920, la manette XInput
            // ceux du volant d'origine : ces réglages ne concernent que vJoy.
            section(ui, tr!("Pedals", "Pédales"), 0, active, |ui| {
                tagged(ui, VJOY, active, |ui| ui.radio_value(&mut s.pedal_mode, PedalMode::Separate, tr!("Separate: Y throttle, Z brake", "Séparées : Y accélérateur, Z frein")));
                tagged(ui, VJOY, active, |ui| {
                    ui.radio_value(&mut s.pedal_mode, PedalMode::Combined, tr!("Combined on Y, centered at rest", "Combinées sur Y, centrées au repos"))
                        .on_hover_text(tr!("For games or browsers that read vJoy as a gamepad and scroll menus when a pedal axis is at its minimum.", "Pour les jeux ou navigateurs qui lisent vJoy comme une manette et font défiler les menus quand un axe de pédale est au minimum."))
                });
                tagged(ui, VJOY, active, |ui| {
                    ui.checkbox(&mut s.pedal_invert, tr!("Released pedals at maximum", "Pédales relâchées au maximum"))
                        .on_hover_text(tr!("Like most retail wheels. The virtual G920 always behaves like a real G920.", "Comme la plupart des volants du commerce. Le G920 virtuel se comporte toujours comme un vrai G920."))
                });
                tagged(ui, VJOY | G920 | XINPUT, active, |ui| ui.add(egui::Slider::new(&mut s.pedal_deadzone, 0.0..=0.3).text(tr!("dead zone at the start of travel", "zone morte en début de course"))));
            });
            section(ui, tr!("Buttons", "Boutons"), VJOY, active, |ui| {
                ui.radio_value(&mut s.button_layout, ButtonLayout::G920, tr!("Logitech G920 order (A, B, X, Y, RB, LB, Start, Back, RS, LS, Guide)", "Ordre Logitech G920 (A, B, X, Y, RB, LB, Start, Back, RS, LS, Guide)"))
                    .on_hover_text(tr!("An order many games know. The virtual G920 and the XInput controller always use their own layout.", "Un ordre que beaucoup de jeux connaissent. Le G920 virtuel et la manette XInput gardent toujours leur propre disposition."));
                ui.radio_value(&mut s.button_layout, ButtonLayout::Gamepad, tr!("Gamepad order (A, B, X, Y, LB, RB, Back, Start, LS, RS, Guide)", "Ordre manette (A, B, X, Y, LB, RB, Back, Start, LS, RS, Guide)"));
            });
            ui.separator();
            if ui.button(tr!("Reset to defaults", "Valeurs par défaut")).clicked() {
                *s = Settings::default();
            }
        });
        if save_app {
            self.save_config();
        }
        if self.edit != before {
            self.edit = self.edit.clone().sanitized();
            self.engine.set_settings(self.edit.clone());
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(tr!("Changes apply immediately.", "Les réglages s'appliquent immédiatement."));
            let dirty = self.profile_dirty();
            if ui.add_enabled(dirty, egui::Button::new(trf!("Save to « {} »", "Enregistrer dans « {} »", self.config.active_profile))).clicked() {
                self.config.profiles.insert(self.config.active_profile.clone(), self.edit.clone());
                self.save_config();
            }
            if ui.add_enabled(dirty, egui::Button::new(tr!("Undo changes", "Annuler les modifications"))).clicked() {
                self.edit = self.config.active();
                self.engine.set_settings(self.edit.clone());
            }
        });
    }

    // ---------------------------------------------------------------- Tests

    fn tests(&mut self, ui: &mut egui::Ui) {
        if !self.engine.is_running() {
            ui.label(tr!("Start the bridge to test effects.", "Démarrez le pont pour tester les effets."));
            return;
        }
        let connected: Vec<usize> = (0..SLOTS).filter(|&n| self.engine.view(n).connected).collect();
        if connected.is_empty() {
            ui.label(tr!("No wheel detected: touch the wheel so that it reports.", "Aucun volant détecté : touchez le volant pour qu'il se signale."));
            return;
        }
        if !connected.contains(&self.test_slot) {
            self.test_slot = connected[0];
        }
        ui.horizontal(|ui| {
            ui.label(tr!("Wheel:", "Volant :"));
            for &n in &connected {
                ui.selectable_value(&mut self.test_slot, n, player(n));
            }
        });
        ui.colored_label(ORANGE, tr!("⚠ The wheel really moves. Let go of it or hold it lightly.", "⚠ Le volant bouge réellement. Lâchez-le ou tenez-le légèrement."));
        ui.checkbox(&mut self.test_armed, tr!("I understand, allow force tests", "J'ai compris, autoriser les essais de force"));
        ui.add(egui::Slider::new(&mut self.test_percent, 5.0..=100.0).text(tr!("strength (% of the profile's maximum force)", "intensité (% de la force maximale du profil)")));
        ui.add(egui::Slider::new(&mut self.test_secs, 0.5..=10.0).text(tr!("duration (s)", "durée (s)")));
        let (slot, pct, secs, armed) = (self.test_slot, self.test_percent, self.test_secs, self.test_armed);
        let off: Vec<&str> = (1..=11).filter(|&k| !self.edit.effects.allows(k)).map(vjoy::effect_name).collect();
        if !off.is_empty() {
            ui.colored_label(
                ORANGE,
                trf!("Turned off in the settings (their tests do nothing): {}", "Désactivés dans les réglages (leurs essais ne font rien) : {}", off.join(", ")),
            );
        }
        ui.separator();
        ui.label(RichText::new(tr!("Constant force", "Force constante")).strong());
        ui.horizontal(|ui| {
            if ui.add_enabled(armed, egui::Button::new(tr!("◀ Pull left", "◀ Tirer à gauche"))).clicked() {
                self.engine.test_constant(slot, false, pct, secs);
            }
            if ui.add_enabled(armed, egui::Button::new(tr!("Pull right ▶", "Tirer à droite ▶"))).clicked() {
                self.engine.test_constant(slot, true, pct, secs);
            }
            if ui
                .add_enabled(armed, egui::Button::new(tr!("Impact", "Choc")))
                .on_hover_text(tr!("Short force jump; with « Rumble pulse on impacts », rumble too", "Saut de force bref ; avec « impulsion sur les chocs », vibration en plus"))
                .clicked()
            {
                self.engine.test_shock(slot, pct);
            }
        });
        ui.label(RichText::new(tr!("Conditions", "Conditions")).strong());
        ui.label(tr!("Turn the wheel by hand during the test to feel the effect.", "Tournez le volant à la main pendant l'essai pour sentir l'effet."));
        ui.horizontal(|ui| {
            for kind in [vjoy::ET_SPRING, vjoy::ET_DAMPER, vjoy::ET_FRICTION, vjoy::ET_INERTIA] {
                if ui.add_enabled(armed, egui::Button::new(vjoy::effect_name(kind))).clicked() {
                    self.engine.test_condition(slot, kind, pct, secs);
                }
            }
        });

        ui.label(RichText::new(tr!("Periodic and ramp", "Périodiques et rampe")).strong());
        ui.horizontal(|ui| {
            for (kind, hz) in [(vjoy::ET_SINE, 2.0), (vjoy::ET_SINE, 8.0), (vjoy::ET_SQUARE, 4.0), (vjoy::ET_TRIANGLE, 4.0), (vjoy::ET_SINE, 40.0)] {
                let label = format!("{} {hz} Hz", vjoy::effect_name(kind));
                if ui
                    .add_enabled(armed, egui::Button::new(label))
                    .on_hover_text(tr!("Played by the steering up to the frequency set in Settings, by rumble above", "Rendu par la direction jusqu'à la fréquence choisie dans les réglages, par la vibration au-dessus"))
                    .clicked()
                {
                    self.engine.test_periodic(slot, kind, hz, pct, secs);
                }
            }
            if ui
                .add_enabled(armed, egui::Button::new(tr!("Ramp ◀ ▶", "Rampe ◀ ▶")))
                .on_hover_text(tr!("Force going from left to right over the duration", "Force qui passe de la gauche à la droite pendant la durée"))
                .clicked()
            {
                self.engine.test_ramp(slot, pct, secs);
            }
        });
        ui.label(RichText::new(tr!("Rumble", "Vibration")).strong());
        ui.horizontal(|ui| {
            let r = pct / 100.0;
            if ui.button(tr!("High motor", "Moteur aigu")).clicked() {
                self.engine.test_rumble(slot, r, 0.0, secs);
            }
            if ui.button(tr!("Low motor", "Moteur grave")).clicked() {
                self.engine.test_rumble(slot, 0.0, r, secs);
            }
            if ui.button(tr!("Both", "Les deux")).clicked() {
                self.engine.test_rumble(slot, r, r, secs);
            }
        });
        ui.separator();
        if ui.button(RichText::new(tr!("■ Stop everything", "■ Tout arrêter")).strong()).clicked() {
            self.engine.stop_tests(slot);
        }
        ui.separator();
        let v = self.engine.view(slot);
        ui.horizontal(|ui| {
            ui.label(trf!("Force sent {:+4}", "Force envoyée {:+4}", v.output));
            centered_bar(ui, v.output as f32 / 127.0, 220.0, ORANGE);
            ui.label(trf!("Wheel {:+6}", "Volant {:+6}", v.state.steering));
            centered_bar(ui, v.state.steering as f32 / 32768.0, 220.0, BLUE);
        });
    }

    // ---------------------------------------------------------------- Profils

    fn profiles(&mut self, ui: &mut egui::Ui) {
        ui.label(tr!(
            "A profile holds every setting, for example one per game. The active profile applies immediately.",
            "Un profil regroupe tous les réglages, par exemple un par jeu. Le profil actif s'applique immédiatement."
        ));
        ui.separator();
        let names: Vec<String> = self.config.profiles.keys().cloned().collect();
        let mut switch = None;
        let mut delete = None;
        egui::Grid::new("profiles").striped(true).show(ui, |ui| {
            for name in &names {
                let active = *name == self.config.active_profile;
                if ui.radio(active, name).clicked() && !active {
                    switch = Some(name.clone());
                }
                if ui.add_enabled(names.len() > 1, egui::Button::new(tr!("Delete", "Supprimer"))).clicked() {
                    delete = Some(name.clone());
                }
                ui.end_row();
            }
        });
        if let Some(name) = switch {
            self.switch_profile(name);
        }
        if let Some(name) = delete {
            self.config.profiles.remove(&name);
            if self.config.active_profile == name {
                let first = self.config.profiles.keys().next().unwrap().clone();
                self.switch_profile(first);
            } else {
                self.save_config();
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(tr!("New profile:", "Nouveau profil :"));
            ui.text_edit_singleline(&mut self.new_profile);
            let name = self.new_profile.trim().to_string();
            let ok = !name.is_empty() && !self.config.profiles.contains_key(&name);
            if ui.add_enabled(ok, egui::Button::new(tr!("Create (copy of current settings)", "Créer (copie des réglages actuels)"))).clicked() {
                self.config.profiles.insert(name.clone(), self.edit.clone());
                self.new_profile.clear();
                self.switch_profile(name);
            }
        });
        ui.horizontal(|ui| {
            ui.label(trf!("Rename « {} » to:", "Renommer « {} » en :", self.config.active_profile));
            ui.text_edit_singleline(&mut self.rename_to);
            let name = self.rename_to.trim().to_string();
            let ok = !name.is_empty() && !self.config.profiles.contains_key(&name);
            if ui.add_enabled(ok, egui::Button::new(tr!("Rename", "Renommer"))).clicked() {
                if let Some(s) = self.config.profiles.remove(&self.config.active_profile) {
                    self.config.profiles.insert(name.clone(), s);
                }
                self.rename_to.clear();
                self.switch_profile(name);
            }
        });
        ui.separator();
        ui.label(RichText::new(trf!("File: {}", "Fichier : {}", Config::path().display())).weak());
    }

    // ---------------------------------------------------------------- Journal

    fn journal(&mut self, ui: &mut egui::Ui) {
        let lines = journal::snapshot();
        ui.horizontal(|ui| {
            if ui.button(tr!("Copy", "Copier")).clicked() {
                ui.ctx().copy_text(lines.join("\n"));
            }
            if ui.button(tr!("Clear", "Effacer")).clicked() {
                journal::clear();
            }
        });
        ui.separator();
        egui::ScrollArea::vertical().stick_to_bottom(true).show(ui, |ui| {
            for l in &lines {
                ui.label(RichText::new(l).monospace());
            }
        });
    }
}

fn level_icon(level: Level) -> (&'static str, Color32) {
    match level {
        Level::Ok => ("✔", GREEN),
        Level::Info => ("ℹ", BLUE),
        Level::Warning => ("⚠", ORANGE),
        Level::Error => ("✖", RED),
    }
}

// ---------------------------------------------------------------- Étiquettes des réglages

/// Périphériques auxquels s'applique un réglage (masque de bits).
const VJOY: u8 = 1;
const G920: u8 = 2;
const XINPUT: u8 = 4;

/// Couleur de l'étiquette XInput.
const PURPLE: Color32 = Color32::from_rgb(150, 100, 200);

/// Sorties utilisées par le profil.
fn active_devices(s: &Settings) -> u8 {
    (if s.outputs.vjoy { VJOY } else { 0 }) | (if s.outputs.g920 { G920 } else { 0 }) | (if s.outputs.xinput { XINPUT } else { 0 })
}

/// Bouton d'une sortie : rempli de sa couleur quand elle est active, en contour sinon.
fn output_toggle(ui: &mut egui::Ui, on: &mut bool, label: &str, color: Color32, busy: bool) {
    let text = RichText::new(label).strong().color(if *on { Color32::WHITE } else { color });
    let button = egui::Button::new(text)
        .fill(if *on { color } else { Color32::TRANSPARENT })
        .stroke(Stroke::new(1.5, color))
        .corner_radius(4.0);
    let tip = if *on { tr!("On — click to turn off", "Activée — cliquer pour désactiver") } else { tr!("Off — click to turn on", "Désactivée — cliquer pour activer") };
    if ui.add_enabled(!busy, button).on_hover_text(tip).clicked() {
        *on = !*on;
    }
}

/// Étiquettes « vJoy », « G920 », « XInput » : pleine si le profil utilise ce périphérique,
/// en contour sinon.
fn device_tags(ui: &mut egui::Ui, mask: u8, active: u8) {
    for (bit, name, color) in [(VJOY, "vJoy", BLUE), (G920, "G920", GREEN), (XINPUT, "XInput", PURPLE)] {
        if mask & bit == 0 {
            continue;
        }
        let on = active & bit != 0;
        let weak = ui.visuals().weak_text_color();
        egui::Frame::new()
            .fill(if on { color } else { Color32::TRANSPARENT })
            .stroke(egui::Stroke::new(1.0, if on { color } else { weak }))
            .corner_radius(6.0)
            .inner_margin(egui::Margin::symmetric(5, 0))
            .show(ui, |ui| ui.label(RichText::new(name).small().color(if on { Color32::WHITE } else { weak })))
            .response
            .on_hover_text(if on {
                trf!("Applies to {name}, used by this profile", "S'applique à {name}, utilisé par ce profil")
            } else {
                trf!("Applies to {name}, not used by this profile", "S'applique à {name}, non utilisé par ce profil")
            });
    }
}

/// Section repliable des réglages, avec les périphériques concernés à côté du titre.
fn section(ui: &mut egui::Ui, title: &str, mask: u8, active: u8, body: impl FnOnce(&mut egui::Ui)) {
    let id = ui.make_persistent_id(("section", title));
    egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false)
        .show_header(ui, |ui| {
            ui.label(RichText::new(title).strong());
            device_tags(ui, mask, active);
        })
        .body(body);
}

/// Réglage suivi de ses étiquettes ; grisé s'il ne concerne aucun périphérique du profil.
fn tagged<R>(ui: &mut egui::Ui, mask: u8, active: u8, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let r = ui.add_enabled_ui(mask & active != 0, add);
        r.response.on_disabled_hover_text(tr!("No effect with the devices used by this profile", "Sans effet avec les périphériques utilisés par ce profil"));
        device_tags(ui, mask, active);
        r.inner
    })
    .inner
}

/// Carte d'une étape de l'installation : numéro, état, titre, explication, actions.
/// Une étape terminée (ou facultative et inactive) tient sur une ligne : ses détails et ses
/// boutons se déplient avec le triangle. Une étape qui demande une action reste ouverte.
fn step_card(ui: &mut egui::Ui, n: u32, level: Level, title: &str, text: &str, body: impl FnOnce(&mut egui::Ui)) {
    let (icon, color) = level_icon(level);
    let folded = matches!(level, Level::Ok | Level::Info);
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        // L'état replié/déplié repart de son défaut quand l'étape change d'état.
        let id = ui.make_persistent_id(("step", n, folded));
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, !folded)
            .show_header(ui, |ui| {
                ui.label(RichText::new(format!("{n}")).size(18.0).strong().weak());
                ui.label(RichText::new(icon).size(18.0).color(color));
                ui.label(RichText::new(title).size(16.0).strong());
                ui.add(egui::Label::new(RichText::new(text).color(color)).truncate());
            })
            .body(|ui| body(ui));
    });
    ui.add_space(4.0);
}

fn wheel_card(ui: &mut egui::Ui, n: usize, v: &SlotView) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(player(n)).heading().strong());
        ui.label(&v.device_status);
        if !v.xpad_status.is_empty() {
            ui.label(format!("+ {}", v.xpad_status));
        }
        ui.separator();
        let age = v.since_last_packet.map(|d| format!("{:.1} s", d.as_secs_f32())).unwrap_or("-".into());
        ui.label(trf!("{} reports, {} packets, last {age} ago", "{} rapports, {} paquets, dernier il y a {age}", v.reports, v.packets));
    });
    ui.columns(2, |cols| {
        let ui = &mut cols[0];
        ui.label(RichText::new(tr!("Inputs", "Entrées")).strong());
        ui.horizontal(|ui| {
            ui.label(trf!("Steering {:+6}", "Volant {:+6}", v.state.steering));
            centered_bar(ui, v.state.steering as f32 / 32768.0, 260.0, BLUE);
        });
        ui.horizontal(|ui| {
            ui.label(tr!("Throttle", "Accélérateur"));
            ui.add(egui::ProgressBar::new(v.state.throttle as f32 / 255.0).desired_width(200.0).text(format!("{}", v.state.throttle)));
        });
        ui.horizontal(|ui| {
            ui.label(tr!("Brake", "Frein"));
            ui.add(egui::ProgressBar::new(v.state.brake as f32 / 255.0).desired_width(200.0).text(format!("{}", v.state.brake)));
        });
        ui.horizontal_wrapped(|ui| {
            for (bit, name) in button::NAMES {
                let on = v.state.buttons & bit != 0;
                let text = RichText::new(name).monospace();
                ui.label(if on { text.color(Color32::BLACK).background_color(GREEN) } else { text.weak() });
            }
        });

        let ui = &mut cols[1];
        ui.label(RichText::new(tr!("Force feedback", "Retour de force")).strong());
        ui.horizontal(|ui| {
            ui.label(trf!("Force {:+4} / 127", "Force {:+4} / 127", v.output));
            centered_bar(ui, v.output as f32 / 127.0, 220.0, ORANGE);
        });
        ui.horizontal(|ui| {
            ui.label(if v.autocenter_off {
                tr!("Auto-centering: off (the game handles it)", "Autocentrage : coupé (le jeu le gère)")
            } else {
                tr!("Auto-centering: on", "Autocentrage : actif")
            });
            ui.separator();
            ui.label(trf!("Game gain: {:.0} %", "Gain du jeu : {:.0} %", v.device_gain * 100.0));
        });
        ui.horizontal(|ui| {
            ui.label(tr!("Rumble high", "Vibration aigu"));
            ui.add(egui::ProgressBar::new(v.rumble.0 as f32 / 255.0).desired_width(90.0));
            ui.label(tr!("low", "grave"));
            ui.add(egui::ProgressBar::new(v.rumble.1 as f32 / 255.0).desired_width(90.0));
        });
        if !v.conditions_playing.is_empty() {
            ui.label(trf!("Active conditions: {}", "Conditions actives : {}", v.conditions_playing.join(", ")));
        }
        ui.label(trf!(
            "Effects created on the wheel: {}   Rejected: {}   Refreshes resent: {}",
            "Effets créés sur le volant : {}   Rejets : {}   Relances renvoyées : {}",
            v.created,
            v.rejects,
            v.swap_resends
        ));
    });

    Plot::new(format!("plot{n}"))
        .height(150.0)
        .legend(Legend::default())
        .allow_drag(false)
        .allow_zoom(false)
        .allow_scroll(false)
        .include_y(-1.0)
        .include_y(1.0)
        .show(ui, |p| {
            let t_end = v.history.last().map(|s| s.t).unwrap_or(0.0);
            let force: Vec<[f64; 2]> = v.history.iter().map(|s| [s.t - t_end, s.force as f64]).collect();
            let steer: Vec<[f64; 2]> = v.history.iter().map(|s| [s.t - t_end, s.steering as f64]).collect();
            p.line(Line::new(tr!("force sent", "force envoyée"), PlotPoints::new(force)).color(ORANGE));
            p.line(Line::new(tr!("wheel angle", "angle du volant"), PlotPoints::new(steer)).color(BLUE));
        });

    ui.collapsing(trf!("Effects requested by the game ({})", "Effets demandés par le jeu ({})", v.effects.len()), |ui| {
        egui::Grid::new(format!("effects{n}")).striped(true).show(ui, |ui| {
            for h in [
                tr!("Index", "Index"),
                tr!("Type", "Type"),
                tr!("Playing", "Joue"),
                tr!("Strength", "Intensité"),
                tr!("Gain", "Gain"),
                tr!("Direction X", "Direction X"),
                tr!("Duration", "Durée"),
            ] {
                ui.label(RichText::new(h).strong());
            }
            ui.end_row();
            for (idx, e) in &v.effects {
                ui.label(idx.to_string());
                ui.label(e.name());
                ui.label(if e.playing { tr!("yes", "oui") } else { tr!("no", "non") });
                let strength = match e.condition {
                    Some(c) => format!("coef {:+.2}/{:+.2}", c.pos_coeff, c.neg_coeff),
                    None if e.period_ms > 0 => format!("{:.2} @ {:.0} Hz", e.magnitude, 1000.0 / e.period_ms as f32),
                    None => format!("{:+.2}", e.magnitude),
                };
                ui.label(strength);
                ui.label(format!("{:.0} %", e.gain * 100.0));
                ui.label(format!("{:+.2}", e.direction_x));
                ui.label(e.duration.map(|d| format!("{:.2} s", d.as_secs_f32())).unwrap_or(tr!("unlimited", "illimitée").into()));
                ui.end_row();
            }
        });
        ui.label(tr!("Packets received:", "Paquets reçus :"));
        ui.label(v.counts.iter().map(|(k, c)| format!("{k} ×{c}")).collect::<Vec<_>>().join(", "));
        ui.label(trf!(
            "Received from: vJoy ×{}, G920 driver (DirectInput) ×{}, HID++ ×{}",
            "Reçus de : vJoy ×{}, pilote G920 (DirectInput) ×{}, HID++ ×{}",
            v.sources[0],
            v.sources[1],
            v.sources[2]
        ));
    });
}

/// Courbe de direction : angle du vrai volant (abscisse) → angle dans le jeu (ordonnée),
/// avec la position actuelle du volant.
fn steering_preview(ui: &mut egui::Ui, s: &Settings, wheel_x: Option<f32>) {
    let half_wheel = s.rotation as f64 / 2.0;
    let half_game = s.game_rotation as f64 / 2.0;
    let curve: Vec<[f64; 2]> = (0..=100)
        .map(|i| {
            let x = i as f32 / 100.0;
            [x as f64 * half_wheel, s.map_steering(x) as f64 * half_game]
        })
        .collect();
    let one_to_one: Vec<[f64; 2]> = vec![[0.0, 0.0], [half_wheel, half_wheel.min(half_game)]];
    // Degrés dans le jeu pour un degré du vrai volant, au centre et en butée.
    let slope = |x: f32| {
        let h = 0.005;
        ((s.map_steering(x) - s.map_steering(x - h)) / h) as f64 * half_game / half_wheel
    };
    ui.label(trf!(
        "Near the center: 1° of the wheel = {:.1}° in the game. Near the stops: 1° = {:.1}°. At full lock: {:.0}° of the game's {:.0}°.",
        "Au centre : 1° du volant = {:.1}° dans le jeu. Près des butées : 1° = {:.1}°. En butée : {:.0}° sur les {:.0}° du jeu.",
        slope(0.02),
        slope(1.0),
        s.map_steering(1.0) as f64 * half_game,
        half_game
    ));
    Plot::new("steering_curve")
        .height(180.0)
        .legend(Legend::default())
        .allow_drag(false)
        .allow_zoom(false)
        .allow_scroll(false)
        .x_axis_label(tr!("wheel (°)", "volant (°)"))
        .y_axis_label(tr!("game (°)", "jeu (°)"))
        .show(ui, |p| {
            p.line(Line::new(tr!("response", "réponse"), PlotPoints::new(curve)).color(BLUE).width(2.0));
            p.line(Line::new("1:1", PlotPoints::new(one_to_one)).color(Color32::GRAY));
            if let Some(x) = wheel_x {
                let pt = [x.abs() as f64 * half_wheel, s.map_steering(x.abs()) as f64 * half_game];
                p.points(egui_plot::Points::new(tr!("wheel now", "volant maintenant"), vec![pt]).radius(5.0).color(ORANGE));
            }
        });
}

/// Barre horizontale centrée sur zéro, valeur -1 à 1.
fn centered_bar(ui: &mut egui::Ui, value: f32, width: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 14.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 3.0, ui.visuals().extreme_bg_color);
    let mid = rect.center().x;
    let x = mid + value.clamp(-1.0, 1.0) * rect.width() / 2.0;
    let bar = egui::Rect::from_min_max(egui::pos2(mid.min(x), rect.top()), egui::pos2(mid.max(x), rect.bottom()));
    p.rect_filled(bar, 2.0, color);
    p.line_segment([egui::pos2(mid, rect.top()), egui::pos2(mid, rect.bottom())], Stroke::new(1.0, ui.visuals().weak_text_color()));
}

/// Prérequis du G920 virtuel, dans l'ordre où les remplir.
fn g920_requirements(ov: &Overview) -> Vec<(bool, &'static str)> {
    let mut v = Vec::new();
    if !ov.winuhid_built {
        v.push((false, tr!("WinUHid driver built (tools/build-winuhid.ps1)", "Pilote WinUHid compilé (tools/build-winuhid.ps1)")));
    }
    if ov.winuhid_installed {
        v.push((true, tr!("WinUHid driver installed", "Pilote WinUHid installé")));
    } else {
        v.push((ov.test_signing, tr!("Windows test mode on (only to install the driver)", "Mode test de Windows actif (seulement pour installer le pilote)")));
        v.push((false, tr!("WinUHid driver installed", "Pilote WinUHid installé")));
    }
    v.push((ov.admin, tr!("This application running as administrator", "Cette application lancée en administrateur")));
    v
}

/// Liste de prérequis : ✔ vert si rempli, ○ orange sinon.
fn requirement_list(ui: &mut egui::Ui, items: &[(bool, &str)]) {
    for (ok, text) in items {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(if *ok { "✔" } else { "○" }).strong().color(if *ok { GREEN } else { ORANGE }));
            ui.label(*text);
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_task();
        egui::Panel::top("top").show(ui, |ui| {
            ui.add_space(4.0);
            self.top_bar(ui);
            ui.add_space(2.0);
            self.tabs(ui);
            ui.add_space(2.0);
        });
        egui::CentralPanel::default().show(ui, |ui| match self.tab {
            Tab::Home => self.home(ui),
            Tab::Activity => self.activity(ui),
            Tab::Settings => self.settings(ui),
            Tab::Tests => self.tests(ui),
            Tab::Profiles => self.profiles(ui),
            Tab::Journal => self.journal(ui),
        });
        self.action_dialogs(&ui.ctx().clone());
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // Fermeture de la fenêtre : force à zéro, autocentrage rétabli, ressources libérées.
        self.engine.stop();
    }
}
