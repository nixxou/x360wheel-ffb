//! Réglages, profils et enregistrement (%APPDATA%\x360wheel-ffb\config.toml).

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PedalMode {
    /// Y accélérateur, Z frein (au minimum au repos).
    Separate,
    /// Y = accélérateur moins frein, centré au repos (comme le pilote Xbox) ; Z inutilisé.
    Combined,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ButtonLayout {
    /// Ordre d'un Logitech G920 : A, B, X, Y, RB, LB, Start, Back, RS, LS, Guide.
    G920,
    /// Ordre d'une manette : A, B, X, Y, LB, RB, Back, Start, LS, RS, Guide.
    Gamepad,
}

/// Effets du jeu transmis au volant, un interrupteur par type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EffectSwitches {
    pub constant: bool,
    pub ramp: bool,
    pub spring: bool,
    pub damper: bool,
    pub friction: bool,
    pub inertia: bool,
    pub sine: bool,
    pub square: bool,
    pub triangle: bool,
    pub sawtooth_up: bool,
    pub sawtooth_down: bool,
}

impl Default for EffectSwitches {
    fn default() -> Self {
        EffectSwitches {
            constant: true,
            ramp: true,
            spring: true,
            damper: true,
            friction: true,
            inertia: true,
            sine: true,
            square: true,
            triangle: true,
            sawtooth_up: true,
            sawtooth_down: true,
        }
    }
}

impl EffectSwitches {
    /// Interrupteur d'un type d'effet (numérotation vJoy 1 à 11).
    pub fn get_mut(&mut self, kind: u32) -> Option<&mut bool> {
        use crate::vjoy::*;
        Some(match kind {
            ET_CONST => &mut self.constant,
            ET_RAMP => &mut self.ramp,
            ET_SQUARE => &mut self.square,
            ET_SINE => &mut self.sine,
            ET_TRIANGLE => &mut self.triangle,
            ET_SAW_UP => &mut self.sawtooth_up,
            ET_SAW_DOWN => &mut self.sawtooth_down,
            ET_SPRING => &mut self.spring,
            ET_DAMPER => &mut self.damper,
            ET_INERTIA => &mut self.inertia,
            ET_FRICTION => &mut self.friction,
            _ => return None,
        })
    }

    pub fn allows(&self, kind: u32) -> bool {
        let mut copy = *self;
        copy.get_mut(kind).map(|b| *b).unwrap_or(true)
    }
}

/// Sorties présentées aux jeux.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Outputs {
    /// Volant DirectInput générique (vJoy).
    pub vjoy: bool,
    /// Logitech G920 virtuel (WinUHid + pilote d'effets OEM).
    pub g920: bool,
    /// Manette Xbox 360 (ViGEmBus).
    pub xinput: bool,
}

impl Default for Outputs {
    fn default() -> Self {
        Outputs { vjoy: true, g920: false, xinput: false }
    }
}

impl Outputs {
    pub fn any(&self) -> bool {
        self.vjoy || self.g920 || self.xinput
    }
}

/// Tous les réglages d'un profil. Valeurs par défaut : celles validées en conduite
/// le 3 décembre 2026 dans LibreCorsa.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // --- Retour de force ---
    /// Force du volant pour 100 % demandés par le jeu (1 à 127).
    pub max_force: u8,
    /// Force minimale appliquée dès qu'une force est demandée (compense les frottements), 0 à 40.
    pub min_force: u8,
    /// Variation maximale de la force, en unités par seconde (0 = sans lissage).
    pub slew: f32,
    /// Inverser le sens des forces.
    pub invert: bool,
    /// Garder l'autocentrage du volant même quand un jeu a des effets.
    pub keep_autocenter: bool,
    /// Renvoyer la relance d'un effet si le volant ne l'a pas confirmée (paquet perdu en radio).
    pub confirm_refresh: bool,
    /// G920 virtuel : démarrer les effets que le jeu règle sans jamais demander de les jouer.
    pub oem_auto_start: bool,
    /// Effets transmis, un par un.
    pub effects: EffectSwitches,
    /// Anciens interrupteurs généraux (force constante + rampe, conditions), repris dans
    /// `effects` au chargement puis plus enregistrés.
    #[serde(skip_serializing)]
    pub constant_enabled: bool,
    #[serde(skip_serializing)]
    pub conditions_enabled: bool,
    /// Gains par effet de condition, 0 à 2.
    pub spring_gain: f32,
    pub damper_gain: f32,
    pub friction_gain: f32,
    pub inertia_gain: f32,
    /// Effets périodiques lents (sinus, carré…) calculés et rendus par le moteur de direction.
    pub periodic_steering: bool,
    /// Fréquence maximale rendue par la direction ; au-dessus, vers la vibration.
    pub periodic_steering_max_hz: f32,
    /// Gain des effets périodiques sur la direction, 0 à 2.
    pub periodic_steering_gain: f32,

    // --- Vibration ---
    pub periodic_rumble: bool,
    pub shock_rumble: bool,
    /// Intensité de la vibration, 0 à 1.
    pub rumble_gain: f32,
    /// Fréquence séparant moteur grave (dessous) et aigu (dessus).
    pub rumble_split_hz: f32,
    /// Saut de force (fraction de la force maximale) qui déclenche une impulsion.
    pub shock_threshold: f32,
    pub shock_ms: u32,

    // --- Direction ---
    /// Rotation réelle du volant, en degrés.
    pub rotation: f32,
    /// Rotation que suppose le jeu (égale à `rotation` : pas de changement).
    pub game_rotation: f32,
    /// Courbe de sensibilité : 1 = linéaire, plus grand = plus doux au centre.
    pub steering_gamma: f32,
    /// Zone morte au centre, fraction de la course (0 à 0,2).
    pub steering_deadzone: f32,
    /// Adoucissement du centre : réduction de la sensibilité au centre exact (0 à 1)…
    pub center_soften: f32,
    /// …sur cette étendue de chaque côté, en degrés de volant (au-delà : inchangé).
    pub center_soften_deg: f32,
    /// Quand le jeu suppose une rotation plus grande : rapport réel au centre, puis rapport
    /// qui s'accélère pour atteindre quand même le braquage complet en butée.
    pub full_lock: bool,
    /// Progressivité du rapport variable (2 à 6) : plus haut = rapport réel gardé plus loin.
    pub full_lock_exponent: f32,

    // --- Pédales ---
    pub pedal_mode: PedalMode,
    /// Pédales relâchées au maximum, comme sur la plupart des volants du commerce.
    pub pedal_invert: bool,
    /// Zone morte en début de course, fraction (0 à 0,3).
    pub pedal_deadzone: f32,

    // --- Boutons ---
    pub button_layout: ButtonLayout,

    // --- Sorties vues par les jeux ---
    /// vJoy, G920 virtuel, manette XInput : chacune activée séparément, plusieurs à la fois.
    pub outputs: Outputs,
    /// Anciens réglages (un seul périphérique, manette XInput en plus) : repris dans `outputs`
    /// au chargement, plus enregistrés.
    #[serde(skip_serializing)]
    pub virtual_device: Option<crate::gamedev::Kind>,
    #[serde(skip_serializing)]
    pub xinput_pad: Option<bool>,
    /// Vibration demandée par le jeu à la manette XInput rendue au volant.
    pub xinput_rumble: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            max_force: 80,
            min_force: 0,
            slew: 1000.0,
            invert: false,
            keep_autocenter: false,
            confirm_refresh: false,
            oem_auto_start: true,
            effects: EffectSwitches::default(),
            constant_enabled: true,
            conditions_enabled: true,
            spring_gain: 1.0,
            damper_gain: 1.0,
            friction_gain: 1.0,
            inertia_gain: 1.0,
            periodic_steering: true,
            periodic_steering_max_hz: 15.0,
            periodic_steering_gain: 1.0,
            periodic_rumble: false,
            shock_rumble: false,
            rumble_gain: 1.0,
            rumble_split_hz: 25.0,
            shock_threshold: 0.3,
            shock_ms: 120,
            rotation: 270.0,
            game_rotation: 270.0,
            steering_gamma: 1.0,
            steering_deadzone: 0.0,
            center_soften: 0.0,
            center_soften_deg: 30.0,
            full_lock: true,
            full_lock_exponent: 3.0,
            pedal_mode: PedalMode::Separate,
            pedal_invert: false,
            pedal_deadzone: 0.0,
            button_layout: ButtonLayout::G920,
            outputs: Outputs::default(),
            virtual_device: None,
            xinput_pad: None,
            xinput_rumble: true,
        }
    }
}

impl Settings {
    /// Rapport réel au centre : rotation du volant / rotation supposée par le jeu.
    pub fn center_ratio(&self) -> f32 {
        (self.rotation / self.game_rotation).min(1.0)
    }

    /// Angle du volant (-1 à 1) vers l'axe envoyé au jeu (-1 à 1) : zone morte, courbe de
    /// sensibilité, puis rapport (fixe, ou variable pour garder le braquage complet).
    pub fn map_steering(&self, x: f32) -> f32 {
        let x = x.clamp(-1.0, 1.0);
        let dz = self.steering_deadzone;
        let soft = self.soften_center(x.abs());
        let mut a = if soft < dz { 0.0 } else { (soft - dz) / (1.0 - dz) };
        a = a.powf(self.steering_gamma);
        let r = self.center_ratio();
        a = if self.full_lock && r < 1.0 {
            // Pente r au centre, 1 en butée : y = r·a + (1 − r)·a^n.
            r * a + (1.0 - r) * a.powf(self.full_lock_exponent)
        } else {
            a * r
        };
        x.signum() * a.min(1.0)
    }

    /// Adoucissement du centre sur `a` = |angle| (0 à 1, 1 = butée). Dans la zone de largeur `w`,
    /// on retire `force × w × t(1−t)²` (t = a / w) : pente `1 − force` au centre, rejoint la
    /// réponse normale sans cassure au bord de la zone (même valeur, même pente), toujours
    /// croissante ; au-delà, rien ne change, le braquage complet reste intact.
    pub fn soften_center(&self, a: f32) -> f32 {
        let half = (self.rotation / 2.0).max(1.0);
        let w = (self.center_soften_deg / half).clamp(0.0, 1.0);
        let s = self.center_soften.clamp(0.0, 1.0);
        if w <= 0.0 || s <= 0.0 || a >= w {
            return a;
        }
        let t = a / w;
        a - s * w * t * (1.0 - t) * (1.0 - t)
    }

    /// Ramène chaque valeur dans sa plage (fichier modifié à la main, profil ancien).
    pub fn sanitized(mut self) -> Self {
        if let Some(k) = self.virtual_device.take() {
            self.outputs.vjoy = k == crate::gamedev::Kind::Vjoy;
            self.outputs.g920 = k == crate::gamedev::Kind::G920;
        }
        if let Some(x) = self.xinput_pad.take() {
            self.outputs.xinput = x;
        }
        if !self.constant_enabled {
            self.effects.constant = false;
            self.effects.ramp = false;
            self.constant_enabled = true;
        }
        if !self.conditions_enabled {
            let e = &mut self.effects;
            (e.spring, e.damper, e.friction, e.inertia) = (false, false, false, false);
            self.conditions_enabled = true;
        }
        self.max_force = self.max_force.clamp(1, 127);
        self.min_force = self.min_force.min(40);
        self.slew = self.slew.clamp(0.0, 100_000.0);
        for g in [&mut self.spring_gain, &mut self.damper_gain, &mut self.friction_gain, &mut self.inertia_gain] {
            *g = g.clamp(0.0, 2.0);
        }
        self.periodic_steering_max_hz = self.periodic_steering_max_hz.clamp(1.0, 30.0);
        self.periodic_steering_gain = self.periodic_steering_gain.clamp(0.0, 2.0);
        self.rumble_gain = self.rumble_gain.clamp(0.0, 1.0);
        self.rumble_split_hz = self.rumble_split_hz.clamp(1.0, 500.0);
        self.shock_threshold = self.shock_threshold.clamp(0.05, 1.0);
        self.shock_ms = self.shock_ms.clamp(20, 1000);
        self.rotation = self.rotation.clamp(90.0, 1080.0);
        self.game_rotation = self.game_rotation.clamp(90.0, 1080.0);
        self.steering_gamma = self.steering_gamma.clamp(0.3, 4.0);
        self.steering_deadzone = self.steering_deadzone.clamp(0.0, 0.2);
        self.center_soften = self.center_soften.clamp(0.0, 1.0);
        self.center_soften_deg = self.center_soften_deg.clamp(1.0, 540.0);
        self.full_lock_exponent = self.full_lock_exponent.clamp(2.0, 6.0);
        self.pedal_deadzone = self.pedal_deadzone.clamp(0.0, 0.3);
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub active_profile: String,
    pub profiles: BTreeMap<String, Settings>,
    /// Démarrer le pont dès l'ouverture de l'application.
    pub autostart: bool,
    /// Langue de l'interface (anglais par défaut).
    pub language: crate::i18n::Language,
    /// Nombre de volants prévus (1 à 4) : autant de périphériques vJoy (11 à 14) créés.
    pub wheels: usize,
}

pub const DEFAULT_PROFILE: &str = "Default";

impl Default for Config {
    fn default() -> Self {
        let mut profiles = BTreeMap::new();
        profiles.insert(DEFAULT_PROFILE.to_string(), Settings::default());
        Config {
            active_profile: DEFAULT_PROFILE.to_string(),
            profiles,
            autostart: true,
            language: crate::i18n::Language::English,
            wheels: 1,
        }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("x360wheel-ffb")
            .join("config.toml")
    }

    /// Charge la configuration ; en cas d'erreur, renvoie les valeurs par défaut et le message.
    pub fn load() -> (Config, Option<String>) {
        let path = Self::path();
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Config::default(), None),
            Err(e) => return (Config::default(), Some(format!("{} : {e}", path.display()))),
        };
        match toml::from_str::<Config>(&text) {
            Ok(mut c) => {
                c.profiles = c.profiles.into_iter().map(|(k, v)| (k, v.sanitized())).collect();
                if c.profiles.is_empty() {
                    c.profiles.insert(DEFAULT_PROFILE.to_string(), Settings::default());
                }
                if !c.profiles.contains_key(&c.active_profile) {
                    c.active_profile = c.profiles.keys().next().unwrap().clone();
                }
                (c, None)
            }
            Err(e) => (Config::default(), Some(format!("{} illisible : {e}", path.display()))),
        }
    }

    pub fn save(&self) -> Result<PathBuf, String> {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&path, text).map_err(|e| e.to_string())?;
        Ok(path)
    }

    pub fn active(&self) -> Settings {
        self.profiles.get(&self.active_profile).cloned().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variable_ratio_keeps_full_lock_and_real_ratio_at_center() {
        let s = Settings { rotation: 270.0, game_rotation: 900.0, ..Default::default() };
        assert!((s.map_steering(1.0) - 1.0).abs() < 1e-6);
        assert!((s.map_steering(-1.0) + 1.0).abs() < 1e-6);
        // Au centre, la pente vaut le rapport réel 0,3.
        assert!((s.map_steering(0.01) / 0.01 - 0.3).abs() < 0.01);
        let fixed = Settings { full_lock: false, ..s.clone() };
        assert!((fixed.map_steering(1.0) - 0.3).abs() < 1e-6);
        let plain = Settings::default();
        assert!((plain.map_steering(0.5) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn center_softening_is_local_smooth_and_monotonic() {
        // 270° : demi-course 135°, zone de 27° = 0,2 de la demi-course ; force 50 %.
        let s = Settings { center_soften: 0.5, center_soften_deg: 27.0, ..Default::default() };
        // Pente au centre : 1 − force.
        assert!((s.soften_center(0.001) / 0.001 - 0.5).abs() < 0.01);
        // Hors de la zone : inchangé ; braquage complet intact.
        assert_eq!(s.soften_center(0.5), 0.5);
        assert!((s.map_steering(1.0) - 1.0).abs() < 1e-6);
        // Continu au bord de la zone, et toujours croissant.
        assert!((s.soften_center(0.1999) - 0.1999).abs() < 1e-4);
        let mut prev = 0.0;
        for i in 1..=1000 {
            let v = s.soften_center(i as f32 / 1000.0);
            assert!(v > prev, "croissante à {i}");
            prev = v;
        }
        // Force maximale : toujours croissante (pente nulle au centre seulement).
        let max = Settings { center_soften: 1.0, ..s.clone() };
        let mut prev = 0.0;
        for i in 1..=1000 {
            let v = max.soften_center(i as f32 / 1000.0);
            assert!(v >= prev);
            prev = v;
        }
        // Désactivé par défaut.
        assert_eq!(Settings::default().soften_center(0.05), 0.05);
    }

    #[test]
    fn round_trip_and_missing_fields() {
        let c = Config::default();
        let text = toml::to_string_pretty(&c).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.active(), Settings::default());
        // Un profil ancien sans certains champs prend leurs valeurs par défaut.
        let old: Config = toml::from_str("active_profile = \"a\"\n[profiles.a]\nmax_force = 200\n").unwrap();
        assert_eq!(old.active().sanitized().max_force, 127);
        assert!(old.active().effects.constant);
    }

    #[test]
    fn old_device_choice_becomes_outputs() {
        let old: Config = toml::from_str("active_profile = \"a\"
[profiles.a]
virtual_device = \"G920\"
xinput_pad = true
").unwrap();
        let s = old.active().sanitized();
        assert_eq!(s.outputs, Outputs { vjoy: false, g920: true, xinput: true });
        let text = toml::to_string(&s).unwrap();
        assert!(!text.contains("virtual_device") && !text.contains("xinput_pad"));
        // Nouveau format : gardé tel quel.
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.sanitized().outputs, s.outputs);
        assert_eq!(Settings::default().outputs, Outputs { vjoy: true, g920: false, xinput: false });
    }

    #[test]
    fn old_master_switches_carry_over() {
        let old: Config = toml::from_str("active_profile = \"a\"\n[profiles.a]\nconstant_enabled = false\nconditions_enabled = false\n").unwrap();
        let s = old.active().sanitized();
        assert!(!s.effects.constant && !s.effects.ramp && !s.effects.spring && !s.effects.inertia);
        assert!(s.effects.sine);
        assert!(!toml::to_string(&s).unwrap().contains("constant_enabled"));
    }
}
