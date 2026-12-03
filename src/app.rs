//! Interface : activité en direct, réglages, essais d'effets, profils, diagnostic, journal.

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText, Sense, Stroke, Vec2};
use egui_plot::{Legend, Line, Plot, PlotPoints};

use crate::config::{ButtonLayout, Config, PedalMode, Settings};
use crate::diagnostics::{self, Check, Level};
use crate::engine::{Engine, SlotView};
use crate::journal;
use crate::protocol::{button, SLOTS};
use crate::vjoy;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Activity,
    Settings,
    Tests,
    Profiles,
    Diagnostics,
    Journal,
}

pub struct App {
    engine: Arc<Engine>,
    config: Config,
    /// Réglages en cours d'édition (appliqués en direct au pont).
    edit: Settings,
    tab: Tab,
    diag: Vec<Check>,
    diag_at: Option<Instant>,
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

impl App {
    pub fn new(engine: Arc<Engine>, config: Config, load_error: Option<String>) -> App {
        let edit = config.active();
        let mut app = App {
            engine,
            config,
            edit,
            tab: Tab::Activity,
            diag: Vec::new(),
            diag_at: None,
            test_slot: 0,
            test_percent: 40.0,
            test_secs: 2.0,
            test_armed: false,
            new_profile: String::new(),
            rename_to: String::new(),
            message: None,
        };
        if let Some(e) = load_error {
            app.flash(format!("Configuration non lue, valeurs par défaut : {e}"));
        }
        app.refresh_diag();
        app
    }

    fn flash(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        journal::push(msg.clone());
        self.message = Some((msg, Instant::now()));
    }

    fn refresh_diag(&mut self) {
        self.diag = diagnostics::run(self.engine.receiver_open());
        self.diag_at = Some(Instant::now());
    }

    fn save_config(&mut self) {
        match self.config.save() {
            Ok(p) => self.flash(format!("Configuration enregistrée : {}", p.display())),
            Err(e) => self.flash(format!("Enregistrement impossible : {e}")),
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

    // ---------------------------------------------------------------- barre du haut

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Volant Xbox 360 — retour de force");
            ui.separator();
            if self.engine.is_running() {
                ui.label(RichText::new("● Pont actif").color(GREEN).strong());
                if ui.button("Arrêter").on_hover_text("Force à zéro, autocentrage rétabli, récepteur et vJoy libérés").clicked() {
                    self.engine.stop();
                    self.refresh_diag();
                }
            } else {
                ui.label(RichText::new("● Pont arrêté").color(ORANGE).strong());
                if ui.button("Démarrer").clicked() {
                    self.engine.set_settings(self.edit.clone());
                    if let Err(e) = self.engine.start() {
                        self.flash(format!("Démarrage impossible : {e}"));
                        self.tab = Tab::Diagnostics;
                    }
                    self.refresh_diag();
                }
            }
            ui.separator();
            ui.label("Profil :");
            let mut chosen = None;
            egui::ComboBox::from_id_salt("profil")
                .selected_text(self.config.active_profile.clone())
                .show_ui(ui, |ui| {
                    for name in self.config.profiles.keys() {
                        if ui.selectable_label(*name == self.config.active_profile, name).clicked() {
                            chosen = Some(name.clone());
                        }
                    }
                });
            if let Some(name) = chosen {
                if name != self.config.active_profile {
                    self.switch_profile(name);
                }
            }
            if self.profile_dirty() {
                ui.label(RichText::new("modifié").color(ORANGE)).on_hover_text("Réglages appliqués mais pas encore enregistrés dans le profil");
                if ui.button("Enregistrer").clicked() {
                    self.config.profiles.insert(self.config.active_profile.clone(), self.edit.clone());
                    self.save_config();
                }
            }
        });
        if let Some(e) = self.engine.last_error.lock().unwrap().clone() {
            if !self.engine.is_running() {
                ui.colored_label(RED, format!("Dernière erreur : {e}"));
            }
        }
        if let Some((msg, at)) = &self.message {
            if at.elapsed() < Duration::from_secs(6) {
                ui.label(RichText::new(msg).italics());
            }
        }
    }

    fn tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (tab, label) in [
                (Tab::Activity, "Activité"),
                (Tab::Settings, "Réglages"),
                (Tab::Tests, "Tests des effets"),
                (Tab::Profiles, "Profils"),
                (Tab::Diagnostics, "Diagnostic"),
                (Tab::Journal, "Journal"),
            ] {
                let mut text = RichText::new(label);
                if tab == Tab::Diagnostics && self.diag.iter().any(|c| c.level == Level::Error) {
                    text = text.color(RED);
                }
                if ui.selectable_label(self.tab == tab, text).clicked() {
                    self.tab = tab;
                    if tab == Tab::Diagnostics {
                        self.refresh_diag();
                    }
                }
            }
        });
    }

    // ---------------------------------------------------------------- Activité

    fn activity(&mut self, ui: &mut egui::Ui) {
        if !self.engine.is_running() {
            ui.label("Le pont est arrêté. Démarrez-le avec le bouton en haut.");
            return;
        }
        let views: Vec<(usize, SlotView)> = (0..SLOTS).map(|n| (n, self.engine.view(n))).collect();
        if views.iter().all(|(_, v)| !v.connected) {
            ui.label("Aucun volant détecté. Allumez le volant (bouton Guide), puis touchez-le : il n'émet que quand quelque chose change.");
            return;
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (n, v) in views.iter().filter(|(_, v)| v.connected) {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    self.wheel_card(ui, *n, v);
                });
                ui.add_space(8.0);
            }
        });
    }

    fn wheel_card(&self, ui: &mut egui::Ui, n: usize, v: &SlotView) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("J{}", n + 1)).heading().strong());
            ui.label(&v.vjoy_status);
            ui.separator();
            let age = v.since_last_packet.map(|d| format!("{:.1} s", d.as_secs_f32())).unwrap_or("-".into());
            ui.label(format!("{} rapports, {} paquets, dernier il y a {age}", v.reports, v.packets));
        });
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.label(RichText::new("Entrées").strong());
            ui.horizontal(|ui| {
                ui.label(format!("Volant {:+6}", v.state.steering));
                centered_bar(ui, v.state.steering as f32 / 32768.0, 260.0, BLUE);
            });
            ui.horizontal(|ui| {
                ui.label("Accélérateur");
                ui.add(egui::ProgressBar::new(v.state.throttle as f32 / 255.0).desired_width(200.0).text(format!("{}", v.state.throttle)));
            });
            ui.horizontal(|ui| {
                ui.label("Frein          ");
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
            ui.label(RichText::new("Retour de force").strong());
            ui.horizontal(|ui| {
                ui.label(format!("Force {:+4} / 127", v.output));
                centered_bar(ui, v.output as f32 / 127.0, 220.0, ORANGE);
            });
            ui.horizontal(|ui| {
                ui.label(format!(
                    "Autocentrage : {}",
                    if v.autocenter_off { "coupé (le jeu gère)" } else { "actif" }
                ));
                ui.separator();
                ui.label(format!("Gain du jeu : {:.0} %", v.device_gain * 100.0));
            });
            ui.horizontal(|ui| {
                ui.label("Vibration aigu");
                ui.add(egui::ProgressBar::new(v.rumble.0 as f32 / 255.0).desired_width(90.0));
                ui.label("grave");
                ui.add(egui::ProgressBar::new(v.rumble.1 as f32 / 255.0).desired_width(90.0));
            });
            if !v.conditions_playing.is_empty() {
                ui.label(format!("Conditions actives : {}", v.conditions_playing.join(", ")));
            }
            ui.label(format!("Effets créés sur le volant : {}   Rejets : {}", v.created, v.rejects));
        });

        Plot::new(format!("courbe{n}"))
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
                p.line(Line::new("force envoyée", PlotPoints::new(force)).color(ORANGE));
                p.line(Line::new("angle du volant", PlotPoints::new(steer)).color(BLUE));
            });

        ui.collapsing(format!("Effets demandés par le jeu ({})", v.effects.len()), |ui| {
            egui::Grid::new(format!("effets{n}")).striped(true).show(ui, |ui| {
                for h in ["Index", "Type", "Joue", "Intensité", "Gain", "Direction X", "Durée"] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for (idx, e) in &v.effects {
                    ui.label(idx.to_string());
                    ui.label(e.name());
                    ui.label(if e.playing { "oui" } else { "non" });
                    let strength = match e.condition {
                        Some(c) => format!("coef {:+.2}/{:+.2}", c.pos_coeff, c.neg_coeff),
                        None if e.period_ms > 0 => format!("{:.2} à {:.0} Hz", e.magnitude, 1000.0 / e.period_ms as f32),
                        None => format!("{:+.2}", e.magnitude),
                    };
                    ui.label(strength);
                    ui.label(format!("{:.0} %", e.gain * 100.0));
                    ui.label(format!("{:+.2}", e.direction_x));
                    ui.label(e.duration.map(|d| format!("{:.2} s", d.as_secs_f32())).unwrap_or("illimitée".into()));
                    ui.end_row();
                }
            });
            ui.label("Paquets reçus :");
            ui.label(v.counts.iter().map(|(k, c)| format!("{k} ×{c}")).collect::<Vec<_>>().join(", "));
        });
    }

    // ---------------------------------------------------------------- Réglages

    fn settings(&mut self, ui: &mut egui::Ui) {
        let before = self.edit.clone();
        egui::ScrollArea::vertical().show(ui, |ui| {
            let s = &mut self.edit;
            ui.collapsing(RichText::new("Retour de force").strong(), |ui| {
                ui.add(egui::Slider::new(&mut s.max_force, 1..=127).text("force pour 100 % du jeu"))
                    .on_hover_text("Force du volant quand le jeu demande 100 %. 127 = maximum du volant (comme le pilote Linux).");
                ui.add(egui::Slider::new(&mut s.min_force, 0..=40).text("force minimale"))
                    .on_hover_text("Appliquée dès que le jeu demande une force : compense les frottements du volant. 0 = désactivé.");
                ui.add(egui::Slider::new(&mut s.slew, 0.0..=5000.0).text("lissage (unités/s)"))
                    .on_hover_text("Vitesse maximale de variation de la force. Plus bas = plus doux, adoucit les à-coups. 0 = sans lissage.");
                ui.checkbox(&mut s.invert, "Inverser le sens des forces")
                    .on_hover_text("À activer si le volant tire du mauvais côté dans un jeu.");
                ui.checkbox(&mut s.keep_autocenter, "Garder l'autocentrage du volant")
                    .on_hover_text("Par défaut, l'autocentrage est coupé tant que le jeu a des effets : c'est au jeu de centrer le volant.");
                ui.checkbox(&mut s.constant_enabled, "Transmettre la force constante et la rampe");
                ui.checkbox(&mut s.conditions_enabled, "Transmettre ressort, amortisseur, friction, inertie")
                    .on_hover_text("Effets dont le format vient du pilote Linux ; le ressort fonctionne, les autres répondent faiblement d'après ses notes.");
                ui.add_enabled_ui(s.conditions_enabled, |ui| {
                    ui.add(egui::Slider::new(&mut s.spring_gain, 0.0..=2.0).text("gain ressort"));
                    ui.add(egui::Slider::new(&mut s.damper_gain, 0.0..=2.0).text("gain amortisseur"));
                    ui.add(egui::Slider::new(&mut s.friction_gain, 0.0..=2.0).text("gain friction"));
                    ui.add(egui::Slider::new(&mut s.inertia_gain, 0.0..=2.0).text("gain inertie"));
                });
            });
            ui.collapsing(RichText::new("Vibration").strong(), |ui| {
                ui.checkbox(&mut s.periodic_rumble, "Effets périodiques du jeu vers la vibration")
                    .on_hover_text("Sinus, carré, triangle… : rendus par les moteurs de vibration plutôt que par le moteur de direction.");
                ui.checkbox(&mut s.shock_rumble, "Impulsion de vibration sur les chocs")
                    .on_hover_text("Quand la force monte ou s'inverse brusquement (collision, vibreur).");
                ui.add(egui::Slider::new(&mut s.rumble_gain, 0.0..=1.0).text("intensité"));
                ui.add(egui::Slider::new(&mut s.rumble_split_hz, 1.0..=200.0).text("séparation grave / aigu (Hz)"));
                ui.add(egui::Slider::new(&mut s.shock_threshold, 0.05..=1.0).text("seuil de choc (fraction de la force)"));
                ui.add(egui::Slider::new(&mut s.shock_ms, 20..=1000).text("durée de l'impulsion (ms)"));
            });
            ui.collapsing(RichText::new("Direction").strong(), |ui| {
                ui.add(egui::Slider::new(&mut s.rotation, 90.0..=1080.0).text("rotation du volant (°)"))
                    .on_hover_text("Rotation réelle de butée à butée : environ 270° pour ce volant.");
                ui.add(egui::Slider::new(&mut s.game_rotation, 90.0..=1080.0).text("rotation supposée par le jeu (°)"))
                    .on_hover_text("Si le jeu suppose un volant de 900°, mettez 900 : les petits mouvements deviennent naturels, mais le braquage maximal n'est plus atteint.");
                ui.add(egui::Slider::new(&mut s.steering_gamma, 0.3..=4.0).text("courbe de sensibilité"))
                    .on_hover_text("1 = linéaire. Au-dessus de 1 : plus doux au centre, braquage complet toujours atteint en butée.");
                ui.add(egui::Slider::new(&mut s.steering_deadzone, 0.0..=0.2).text("zone morte au centre"));
            });
            ui.collapsing(RichText::new("Pédales").strong(), |ui| {
                ui.radio_value(&mut s.pedal_mode, PedalMode::Separate, "Séparées : Y accélérateur, Z frein");
                ui.radio_value(&mut s.pedal_mode, PedalMode::Combined, "Combinées sur Y, centrées au repos")
                    .on_hover_text("Pour les jeux (ou navigateurs) qui lisent vJoy comme une manette et font défiler les menus quand une pédale est au minimum.");
                ui.checkbox(&mut s.pedal_invert, "Pédales relâchées au maximum")
                    .on_hover_text("Comme la plupart des volants du commerce.");
                ui.add(egui::Slider::new(&mut s.pedal_deadzone, 0.0..=0.3).text("zone morte en début de course"));
            });
            ui.collapsing(RichText::new("Boutons").strong(), |ui| {
                ui.radio_value(&mut s.button_layout, ButtonLayout::G920, "Ordre Logitech G920 (A, B, X, Y, RB, LB, Start, Back, RS, LS, Guide)")
                    .on_hover_text("Ordre que beaucoup de jeux connaissent.");
                ui.radio_value(&mut s.button_layout, ButtonLayout::Gamepad, "Ordre manette (A, B, X, Y, LB, RB, Back, Start, LS, RS, Guide)");
            });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Valeurs par défaut").clicked() {
                    *s = Settings::default();
                }
            });
        });
        if self.edit != before {
            self.edit = self.edit.clone().sanitized();
            self.engine.set_settings(self.edit.clone());
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Les réglages s'appliquent immédiatement.");
            if ui.add_enabled(self.profile_dirty(), egui::Button::new(format!("Enregistrer dans « {} »", self.config.active_profile))).clicked() {
                self.config.profiles.insert(self.config.active_profile.clone(), self.edit.clone());
                self.save_config();
            }
            if ui.add_enabled(self.profile_dirty(), egui::Button::new("Annuler les modifications")).clicked() {
                self.edit = self.config.active();
                self.engine.set_settings(self.edit.clone());
            }
        });
    }

    // ---------------------------------------------------------------- Tests

    fn tests(&mut self, ui: &mut egui::Ui) {
        if !self.engine.is_running() {
            ui.label("Démarrez le pont pour tester les effets.");
            return;
        }
        let connected: Vec<usize> = (0..SLOTS).filter(|&n| self.engine.view(n).connected).collect();
        if connected.is_empty() {
            ui.label("Aucun volant détecté : touchez le volant pour qu'il se signale.");
            return;
        }
        if !connected.contains(&self.test_slot) {
            self.test_slot = connected[0];
        }
        ui.horizontal(|ui| {
            ui.label("Volant :");
            for &n in &connected {
                ui.selectable_value(&mut self.test_slot, n, format!("J{}", n + 1));
            }
        });
        ui.colored_label(ORANGE, "⚠ Le volant va bouger réellement. Lâchez-le ou tenez-le légèrement.");
        ui.checkbox(&mut self.test_armed, "J'ai compris, autoriser les essais de force");
        ui.add(egui::Slider::new(&mut self.test_percent, 5.0..=100.0).text("intensité (% de la force maximale du profil)"));
        ui.add(egui::Slider::new(&mut self.test_secs, 0.5..=10.0).text("durée (s)"));
        let (slot, pct, secs, armed) = (self.test_slot, self.test_percent, self.test_secs, self.test_armed);
        ui.separator();
        ui.label(RichText::new("Force constante").strong());
        ui.horizontal(|ui| {
            if ui.add_enabled(armed, egui::Button::new("◀ Tirer à gauche")).clicked() {
                self.engine.test_constant(slot, false, pct, secs);
            }
            if ui.add_enabled(armed, egui::Button::new("Tirer à droite ▶")).clicked() {
                self.engine.test_constant(slot, true, pct, secs);
            }
            if ui.add_enabled(armed, egui::Button::new("Choc")).on_hover_text("Saut de force bref ; avec l'option « impulsion sur les chocs », vibration en plus").clicked() {
                self.engine.test_shock(slot, pct);
            }
        });
        ui.label(RichText::new("Conditions").strong());
        ui.label("Tournez le volant à la main pendant l'essai pour sentir l'effet.");
        ui.horizontal(|ui| {
            for (kind, name) in [
                (vjoy::ET_SPRING, "Ressort"),
                (vjoy::ET_DAMPER, "Amortisseur"),
                (vjoy::ET_FRICTION, "Friction"),
                (vjoy::ET_INERTIA, "Inertie"),
            ] {
                if ui.add_enabled(armed, egui::Button::new(name)).clicked() {
                    self.engine.test_condition(slot, kind, pct, secs);
                }
            }
        });
        if !self.edit.conditions_enabled {
            ui.colored_label(ORANGE, "Les conditions sont désactivées dans les réglages : ces essais n'auront pas d'effet.");
        }
        ui.label(RichText::new("Vibration").strong());
        ui.horizontal(|ui| {
            let r = pct / 100.0;
            if ui.button("Moteur aigu").clicked() {
                self.engine.test_rumble(slot, r, 0.0, secs);
            }
            if ui.button("Moteur grave").clicked() {
                self.engine.test_rumble(slot, 0.0, r, secs);
            }
            if ui.button("Les deux").clicked() {
                self.engine.test_rumble(slot, r, r, secs);
            }
        });
        ui.separator();
        if ui.button(RichText::new("■ Tout arrêter").strong()).clicked() {
            self.engine.stop_tests(slot);
        }
        ui.separator();
        let v = self.engine.view(slot);
        ui.horizontal(|ui| {
            ui.label(format!("Force envoyée {:+4}", v.output));
            centered_bar(ui, v.output as f32 / 127.0, 220.0, ORANGE);
            ui.label(format!("Volant {:+6}", v.state.steering));
            centered_bar(ui, v.state.steering as f32 / 32768.0, 220.0, BLUE);
        });
    }

    // ---------------------------------------------------------------- Profils

    fn profiles(&mut self, ui: &mut egui::Ui) {
        ui.label("Un profil regroupe tous les réglages, par exemple un par jeu. Le profil actif s'applique immédiatement.");
        ui.separator();
        let names: Vec<String> = self.config.profiles.keys().cloned().collect();
        let mut switch = None;
        let mut delete = None;
        egui::Grid::new("profils").striped(true).show(ui, |ui| {
            for name in &names {
                let active = *name == self.config.active_profile;
                if ui.radio(active, name).clicked() && !active {
                    switch = Some(name.clone());
                }
                if ui.add_enabled(names.len() > 1, egui::Button::new("Supprimer")).clicked() {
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
            ui.label("Nouveau profil :");
            ui.text_edit_singleline(&mut self.new_profile);
            let name = self.new_profile.trim().to_string();
            let ok = !name.is_empty() && !self.config.profiles.contains_key(&name);
            if ui.add_enabled(ok, egui::Button::new("Créer (copie des réglages actuels)")).clicked() {
                self.config.profiles.insert(name.clone(), self.edit.clone());
                self.new_profile.clear();
                self.switch_profile(name);
            }
        });
        ui.horizontal(|ui| {
            ui.label(format!("Renommer « {} » en :", self.config.active_profile));
            ui.text_edit_singleline(&mut self.rename_to);
            let name = self.rename_to.trim().to_string();
            let ok = !name.is_empty() && !self.config.profiles.contains_key(&name);
            if ui.add_enabled(ok, egui::Button::new("Renommer")).clicked() {
                if let Some(s) = self.config.profiles.remove(&self.config.active_profile) {
                    self.config.profiles.insert(name.clone(), s);
                }
                self.rename_to.clear();
                self.switch_profile(name);
            }
        });
        ui.separator();
        ui.checkbox(&mut self.config.autostart, "Démarrer le pont à l'ouverture de l'application");
        if ui.button("Enregistrer").clicked() {
            self.save_config();
        }
        ui.label(RichText::new(format!("Fichier : {}", Config::path().display())).weak());
    }

    // ---------------------------------------------------------------- Diagnostic

    fn diagnostics(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("Relancer les vérifications").clicked() {
                self.refresh_diag();
            }
            if let Some(at) = self.diag_at {
                ui.label(format!("il y a {:.0} s", at.elapsed().as_secs_f32()));
            }
        });
        ui.separator();
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("diag").striped(true).num_columns(3).show(ui, |ui| {
                for c in &self.diag {
                    let (icon, color) = match c.level {
                        Level::Ok => ("✔", GREEN),
                        Level::Info => ("ℹ", BLUE),
                        Level::Warning => ("⚠", ORANGE),
                        Level::Error => ("✖", RED),
                    };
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
            ui.separator();
            ui.label(RichText::new("Non vérifiable automatiquement").strong());
            ui.label("• Le bloc secteur du volant doit être branché : sans lui, pas de retour de force.");
            ui.label("• Si un jeu voit le volant en double (vJoy et une manette), cachez l'autre périphérique avec HidHide.");
        });
    }

    // ---------------------------------------------------------------- Journal

    fn journal(&mut self, ui: &mut egui::Ui) {
        let lines = journal::snapshot();
        ui.horizontal(|ui| {
            if ui.button("Copier").clicked() {
                ui.ctx().copy_text(lines.join("\n"));
            }
            if ui.button("Effacer").clicked() {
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

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("haut").show(ui, |ui| {
            ui.add_space(4.0);
            self.top_bar(ui);
            ui.add_space(2.0);
            self.tabs(ui);
            ui.add_space(2.0);
        });
        egui::CentralPanel::default().show(ui, |ui| match self.tab {
            Tab::Activity => self.activity(ui),
            Tab::Settings => self.settings(ui),
            Tab::Tests => self.tests(ui),
            Tab::Profiles => self.profiles(ui),
            Tab::Diagnostics => self.diagnostics(ui),
            Tab::Journal => self.journal(ui),
        });
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // Fermeture de la fenêtre : force à zéro, autocentrage rétabli, ressources libérées.
        self.engine.stop();
    }
}
