//! Retour de force : état des effets demandés par le jeu (`GameFfb`), puis traduction en
//! commandes pour le volant (`WheelDriver`).
//!
//! Choix établis par mesures (2-3 décembre 2026) :
//! - un seul effet par type sur le volant, créé une fois puis mis à jour (la mémoire d'effets
//!   du volant se remplit après 55 à 110 créations) ;
//! - durée `ff` (4,3 s mesurés le 3 décembre ; 2,55-2,7 s selon X360TrueWireless) relancée
//!   toutes les 2 s sans coupure, par permutation avec un effet jumeau : si l'application
//!   plante, le volant s'arrête seul ;
//! - autocentrage coupé tant que le jeu a des effets chargés, rétabli ensuite ;
//! - convention DirectInput : force constante négative = droite.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::config::Settings;
use crate::protocol::{self, ConditionBytes, Packet};
use crate::vjoy::{self, Ffb};

const REFRESH: Duration = Duration::from_secs(2);
const STOP_AFTER_ZERO: Duration = Duration::from_millis(500);
/// Délai d'attente de la confirmation d'une relance, et nombre de renvois au plus.
const SWAP_ACK_TIMEOUT: Duration = Duration::from_millis(150);
const SWAP_RETRIES: u8 = 3;

/// Index des effets sur le volant.
const IDX_CONSTANT: u8 = 1;
/// Effet jumeau de chaque effet (constante 6, conditions 7 à 10), pour les relances.
const TWIN_OFFSET: u8 = 5;
const CONDITION_TYPES: [(u32, u8); 4] = [
    (vjoy::ET_SPRING, protocol::TYPE_SPRING),
    (vjoy::ET_DAMPER, protocol::TYPE_DAMPER),
    (vjoy::ET_FRICTION, protocol::TYPE_FRICTION),
    (vjoy::ET_INERTIA, protocol::TYPE_INERTIA),
];

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Condition {
    pub center: f32,
    pub pos_coeff: f32,
    pub neg_coeff: f32,
    pub pos_sat: f32,
    pub neg_sat: f32,
    pub deadband: f32,
}

/// Montée et extinction d'un effet : niveaux 0 à 1, durées.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Envelope {
    pub attack_level: f32,
    pub attack: Duration,
    pub fade_level: f32,
    pub fade: Duration,
}

#[derive(Debug, Clone, Default)]
pub struct GameEffect {
    pub kind: u32,
    pub gain: f32,
    pub direction_x: f32,
    /// -1 à 1 (constante, et périodique : signe = onde inversée).
    pub magnitude: f32,
    pub ramp: Option<(f32, f32)>,
    /// Effet périodique : décalage -1 à 1 et phase de départ (0 à 1 période).
    pub offset: f32,
    pub phase: f32,
    pub envelope: Option<Envelope>,
    pub condition: Option<Condition>,
    pub period_ms: u32,
    pub duration: Option<Duration>,
    pub playing: bool,
    /// Début de la lecture : origine de la phase, de l'attaque et de la rampe. Un « jouer »
    /// reçu pendant la lecture ne le change pas (beaucoup de jeux en renvoient un à chaque image).
    pub started: Option<Instant>,
    /// Dernier « jouer » reçu : la durée et l'extinction comptent à partir de lui.
    pub restarted: Option<Instant>,
}

impl GameEffect {
    fn new() -> Self {
        GameEffect { gain: 1.0, direction_x: 1.0, ..Default::default() }
    }

    pub fn name(&self) -> &'static str {
        vjoy::effect_name(self.kind)
    }

    fn elapsed(&self, now: Instant) -> Duration {
        self.started.map(|s| now.saturating_duration_since(s)).unwrap_or_default()
    }

    /// Magnitude après l'enveloppe (calcul d'OpenFFBoard : montée depuis le niveau d'attaque,
    /// descente vers le niveau d'extinction à la fin d'un effet de durée connue).
    fn enveloped(&self, magnitude: f32, now: Instant) -> f32 {
        let Some(env) = self.envelope else { return magnitude };
        let m = magnitude.abs();
        let t = self.elapsed(now).as_secs_f32();
        let since_restart = self.restarted.map(|r| now.saturating_duration_since(r).as_secs_f32()).unwrap_or(t);
        let mut level = m;
        let attack = env.attack.as_secs_f32();
        if attack > 0.0 && t < attack {
            level = env.attack_level + (m - env.attack_level) * t / attack;
        }
        if let Some(d) = self.duration {
            let (d, fade) = (d.as_secs_f32(), env.fade.as_secs_f32());
            if fade > 0.0 && since_restart > d - fade {
                level = env.fade_level + (m - env.fade_level) * ((d - since_restart) / fade).max(0.0);
            }
        }
        level * magnitude.signum()
    }

    /// Force actuelle d'une constante ou d'une rampe, -1 à 1, direction comprise.
    fn force(&self, now: Instant) -> f32 {
        let m = match (self.ramp, self.duration, self.started) {
            (Some((a, b)), Some(d), Some(_)) => {
                let t = self.elapsed(now).as_secs_f32() / d.as_secs_f32().max(1e-3);
                a + (b - a) * t.clamp(0.0, 1.0)
            }
            (Some((a, b)), _, _) => (a + b) / 2.0,
            _ => self.enveloped(self.magnitude, now),
        };
        m * self.direction_x * self.gain
    }

    pub fn frequency(&self) -> f32 {
        if self.period_ms > 0 { 1000.0 / self.period_ms as f32 } else { 0.0 }
    }

    /// Valeur d'un effet périodique, -1 à 1 environ (décalage compris), direction et gain compris.
    fn periodic_value(&self, now: Instant) -> f32 {
        let period = self.period_ms.max(1) as f32 / 1000.0;
        let x = (self.elapsed(now).as_secs_f32() / period + self.phase).fract();
        let w = waveform(self.kind, x);
        (self.offset + self.enveloped(self.magnitude, now) * w) * self.direction_x * self.gain
    }
}

/// Forme d'onde au point `x` de la période (0 à 1), -1 à 1.
pub fn waveform(kind: u32, x: f32) -> f32 {
    match kind {
        vjoy::ET_SQUARE => if x < 0.5 { 1.0 } else { -1.0 },
        vjoy::ET_TRIANGLE => {
            if x < 0.25 { 4.0 * x } else if x < 0.75 { 2.0 - 4.0 * x } else { 4.0 * x - 4.0 }
        }
        vjoy::ET_SAW_UP => 2.0 * x - 1.0,
        vjoy::ET_SAW_DOWN => 1.0 - 2.0 * x,
        _ => (x * std::f32::consts::TAU).sin(),
    }
}

/// Ce que le jeu a demandé (paquets vJoy).
#[derive(Debug, Clone)]
pub struct GameFfb {
    pub effects: BTreeMap<u8, GameEffect>,
    pub device_gain: f32,
    pub enabled: bool,
    pub paused: bool,
    /// Nombre de paquets reçus par type.
    pub counts: BTreeMap<&'static str, u64>,
    pub last_packet: Option<Instant>,
}

impl Default for GameFfb {
    fn default() -> Self {
        GameFfb {
            effects: BTreeMap::new(),
            device_gain: 1.0,
            enabled: true,
            paused: false,
            counts: BTreeMap::new(),
            last_packet: None,
        }
    }
}

fn unit(v: i32) -> f32 {
    (v as f32 / 10000.0).clamp(-1.0, 1.0)
}

impl GameFfb {
    pub fn handle(&mut self, p: Ffb, now: Instant) {
        self.last_packet = Some(now);
        let label = match p {
            Ffb::Effect { .. } => crate::tr!("effect definition", "définition d'effet"),
            Ffb::Constant { .. } => crate::tr!("constant force", "force constante"),
            Ffb::Ramp { .. } => crate::tr!("ramp", "rampe"),
            Ffb::Condition { .. } => "condition",
            Ffb::Period { .. } => crate::tr!("periodic", "périodique"),
            Ffb::Envelope { .. } => crate::tr!("envelope", "enveloppe"),
            Ffb::Op { .. } => crate::tr!("start/stop", "démarrer/arrêter"),
            Ffb::Control(_) => crate::tr!("device control", "commande globale"),
            Ffb::Gain(_) => crate::tr!("device gain", "gain global"),
            Ffb::Free(_) => crate::tr!("free", "libération"),
            Ffb::Other(_) => crate::tr!("other", "autre"),
        };
        *self.counts.entry(label).or_default() += 1;

        match p {
            Ffb::Effect { index, kind, gain, duration_ms, direction_x } => {
                let e = self.effects.entry(index).or_insert_with(GameEffect::new);
                e.kind = kind;
                e.gain = gain as f32 / 255.0;
                e.direction_x = direction_x;
                e.duration = duration_ms.map(|d| Duration::from_millis(d as u64));
            }
            Ffb::Constant { index, magnitude } => {
                let e = self.effects.entry(index).or_insert_with(GameEffect::new);
                if e.kind == 0 {
                    // Effet créé avant le démarrage de l'application : le jeu met à jour une
                    // force constante qu'on ne connaît pas, on la suit.
                    e.kind = vjoy::ET_CONST;
                    e.playing = true;
                    e.started = Some(now);
                    e.restarted = Some(now);
                }
                e.magnitude = unit(magnitude);
                e.ramp = None;
            }
            Ffb::Ramp { index, start, end } => {
                let e = self.effects.entry(index).or_insert_with(GameEffect::new);
                e.ramp = Some((unit(start), unit(end)));
            }
            Ffb::Condition { index, is_y, center, pos_coeff, neg_coeff, pos_sat, neg_sat, deadband } => {
                if is_y {
                    return; // seul l'axe X (direction) a un moteur
                }
                let sat = |s: i32| if s == 0 { 1.0 } else { (s as f32 / 10000.0).clamp(0.0, 1.0) };
                let e = self.effects.entry(index).or_insert_with(GameEffect::new);
                e.condition = Some(Condition {
                    center: unit(center),
                    pos_coeff: unit(pos_coeff),
                    neg_coeff: unit(neg_coeff),
                    pos_sat: sat(pos_sat),
                    neg_sat: sat(neg_sat),
                    deadband: (deadband as f32 / 10000.0).clamp(0.0, 1.0),
                });
            }
            Ffb::Period { index, magnitude, offset, period_ms, phase } => {
                let e = self.effects.entry(index).or_insert_with(GameEffect::new);
                e.magnitude = unit(magnitude);
                e.offset = unit(offset);
                e.period_ms = period_ms;
                e.phase = (phase % 36000) as f32 / 36000.0;
            }
            Ffb::Envelope { index, attack_level, attack_ms, fade_level, fade_ms } => {
                let e = self.effects.entry(index).or_insert_with(GameEffect::new);
                e.envelope = Some(Envelope {
                    attack_level: unit(attack_level).abs(),
                    attack: Duration::from_millis(attack_ms as u64),
                    fade_level: unit(fade_level).abs(),
                    fade: Duration::from_millis(fade_ms as u64),
                });
            }
            Ffb::Other(_) => {}
            Ffb::Op { index, op } => {
                if op == vjoy::EFF_SOLO {
                    for e in self.effects.values_mut() {
                        e.playing = false;
                    }
                }
                let e = self.effects.entry(index).or_insert_with(GameEffect::new);
                let play = op == vjoy::EFF_START || op == vjoy::EFF_SOLO;
                if !play {
                    e.started = None;
                    e.restarted = None;
                } else if !e.playing || e.started.is_none() {
                    e.started = Some(now);
                }
                if play {
                    e.restarted = Some(now);
                }
                e.playing = play;
            }
            Ffb::Free(index) => {
                self.effects.remove(&index);
            }
            Ffb::Gain(g) => self.device_gain = g as f32 / 255.0,
            Ffb::Control(c) => match c {
                vjoy::CTRL_STOPALL => self.effects.values_mut().for_each(|e| e.playing = false),
                vjoy::CTRL_DEVRST => {
                    self.effects.clear();
                    self.enabled = true;
                    self.paused = false;
                }
                vjoy::CTRL_DISACT => self.enabled = false,
                vjoy::CTRL_ENACT => self.enabled = true,
                vjoy::CTRL_DEVPAUSE => self.paused = true,
                vjoy::CTRL_DEVCONT => self.paused = false,
                _ => {}
            },
        }
    }

    /// Arrête les effets dont la durée est écoulée.
    fn expire(&mut self, now: Instant) {
        for e in self.effects.values_mut() {
            if let (true, Some(d), Some(s)) = (e.playing, e.duration, e.restarted.or(e.started)) {
                if now - s >= d {
                    e.playing = false;
                }
            }
        }
    }

    pub fn targets(&mut self, now: Instant, s: &Settings) -> Targets {
        self.expire(now);
        let mut t = Targets::default();
        if !self.enabled || self.paused {
            return t;
        }
        let strength = s.max_force as f32 / 127.0;
        for e in self.effects.values().filter(|e| e.playing && s.effects.allows(e.kind)) {
            match e.kind {
                vjoy::ET_CONST | vjoy::ET_RAMP => t.force += e.force(now),
                k if vjoy::is_periodic(k) => {
                    let freq = e.frequency();
                    if s.periodic_steering && freq > 0.0 && freq <= s.periodic_steering_max_hz {
                        // Onde assez lente pour le moteur de direction (mesuré : rendue jusqu'à ~15 Hz).
                        t.periodic_force += e.periodic_value(now) * s.periodic_steering_gain;
                    } else {
                        let amp = e.enveloped(e.magnitude, now).abs() * e.gain * self.device_gain;
                        t.periodic.push((freq, amp));
                    }
                }
                _ => {}
            }
        }
        // DirectInput : force négative = droite ; volant : positive = droite.
        let sign = if s.invert { 1.0 } else { -1.0 };
        t.force = (sign * t.force * self.device_gain).clamp(-1.0, 1.0);
        t.periodic_force = (sign * t.periodic_force * self.device_gain).clamp(-1.0, 1.0);

        {
            for (slot, &(kind, _)) in CONDITION_TYPES.iter().enumerate() {
                let type_gain = match kind {
                    vjoy::ET_SPRING => s.spring_gain,
                    vjoy::ET_DAMPER => s.damper_gain,
                    vjoy::ET_FRICTION => s.friction_gain,
                    _ => s.inertia_gain,
                };
                let mut acc: Option<ConditionF> = None;
                if !s.effects.allows(kind) {
                    continue;
                }
                for e in self.effects.values().filter(|e| e.playing && e.kind == kind) {
                    let Some(c) = e.condition else { continue };
                    let g = e.gain * self.device_gain * type_gain * strength;
                    let a = acc.get_or_insert(ConditionF::default());
                    a.center = c.center;
                    a.right_coeff += c.pos_coeff * g;
                    a.left_coeff += c.neg_coeff * g;
                    a.right_sat = a.right_sat.max(c.pos_sat * g.min(1.0));
                    a.left_sat = a.left_sat.max(c.neg_sat * g.min(1.0));
                    a.deadband = c.deadband;
                }
                t.conditions[slot] = acc.map(|a| a.bytes());
            }
        }
        t
    }

    pub fn has_effects(&self) -> bool {
        !self.effects.is_empty()
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct ConditionF {
    center: f32,
    right_coeff: f32,
    left_coeff: f32,
    right_sat: f32,
    left_sat: f32,
    deadband: f32,
}

fn to_i8(v: f32) -> i8 {
    (v.clamp(-1.0, 1.0) * 127.0).round() as i8
}

impl ConditionF {
    fn bytes(&self) -> ConditionBytes {
        ConditionBytes {
            center: to_i8(self.center),
            right_coeff: to_i8(self.right_coeff),
            left_coeff: to_i8(self.left_coeff),
            right_sat: to_i8(self.right_sat),
            left_sat: to_i8(self.left_sat),
            deadband: to_i8(self.deadband),
        }
    }
}

/// Ce qu'il faut rendre au volant à un instant donné.
#[derive(Debug, Clone, Default)]
pub struct Targets {
    /// Force constante, -1 (gauche) à 1 (droite), avant la force maximale.
    pub force: f32,
    /// Effets périodiques lents rendus par le moteur de direction, même échelle ; ajoutés après
    /// le lissage et sans déclencher l'impulsion de choc.
    pub periodic_force: f32,
    /// Ressort, amortisseur, friction, inertie.
    pub conditions: [Option<ConditionBytes>; 4],
    /// Effets périodiques : (fréquence Hz, amplitude 0-1).
    pub periodic: Vec<(f32, f32)>,
    /// Vibration demandée à la manette XInput : (moteur grave, moteur aigu), 0-1.
    pub xinput_rumble: (f32, f32),
}

#[derive(Debug, Clone, Copy, Default)]
struct WheelEffect {
    created: bool,
    playing: bool,
    sent: Option<Packet>,
    last_start: Option<Instant>,
    /// Le jumeau existe aussi sur le volant.
    twin_created: bool,
    /// C'est le jumeau qui joue.
    twin: bool,
}

impl WheelEffect {
    fn index(&self, base: u8) -> u8 {
        if self.twin { base + TWIN_OFFSET } else { base }
    }
}

/// État du volant tel que l'application l'a réglé, et commandes à lui envoyer.
#[derive(Debug, Clone)]
pub struct WheelDriver {
    gain_sent: bool,
    autocenter_off: Option<bool>,
    constant: WheelEffect,
    conditions: [WheelEffect; 4],
    rumble_sent: (u8, u8),
    smoothed: f32,
    last_nonzero: Option<Instant>,
    last_tick: Option<Instant>,
    last_wanted: f32,
    shock_until: Option<Instant>,
    shock_level: f32,
    /// Relances (permutations) en attente de confirmation : paquet, envoi, renvois faits.
    pending_swaps: Vec<(Packet, Instant, u8)>,
    /// Relances renvoyées faute de confirmation.
    pub swap_resends: u32,
    /// Dernière force envoyée, -127 à 127.
    pub output: i8,
    pub rumble: (u8, u8),
    pub rejects: u32,
    pub created_count: u32,
}

impl Default for WheelDriver {
    fn default() -> Self {
        WheelDriver {
            gain_sent: false,
            autocenter_off: None,
            constant: WheelEffect::default(),
            conditions: [WheelEffect::default(); 4],
            rumble_sent: (0, 0),
            smoothed: 0.0,
            last_nonzero: None,
            last_tick: None,
            last_wanted: 0.0,
            shock_until: None,
            shock_level: 0.0,
            pending_swaps: Vec::new(),
            swap_resends: 0,
            output: 0,
            rumble: (0, 0),
            rejects: 0,
            created_count: 0,
        }
    }
}

impl WheelDriver {
    pub fn autocenter_off(&self) -> bool {
        self.autocenter_off == Some(true)
    }

    pub fn conditions_playing(&self) -> Vec<&'static str> {
        CONDITION_TYPES
            .iter()
            .zip(self.conditions.iter())
            .filter(|(_, w)| w.playing)
            .map(|((kind, _), _)| vjoy::effect_name(*kind))
            .collect()
    }

    /// Le volant a refait sa liaison ou s'est reconnecté : sa mémoire d'effets est vide et
    /// ses réglages sont revenus par défaut.
    pub fn reset_link(&mut self) {
        let rejects = self.rejects;
        let created = self.created_count;
        let resends = self.swap_resends;
        *self = WheelDriver::default();
        self.rejects = rejects;
        self.created_count = created;
        self.swap_resends = resends;
    }

    pub fn on_ack(&mut self, status: u8) {
        if protocol::ack_rejected(status) {
            self.rejects += 1;
            // Effet perdu (volant réinitialisé ?) : on le recréera.
            self.constant = WheelEffect::default();
            self.conditions = [WheelEffect::default(); 4];
            self.pending_swaps.clear();
        }
    }

    /// Le volant a confirmé une commande démarrer/arrêter : la plus ancienne relance en attente
    /// est arrivée. Renvoyer une relance arrivée est sans effet (démarrer un effet qui joue ne le
    /// prolonge pas, arrêter un effet arrêté ne fait rien), donc une confirmation mal attribuée
    /// ne coûte au pire qu'un renvoi inutile.
    pub fn on_op_ack(&mut self) {
        if !self.pending_swaps.is_empty() {
            self.pending_swaps.remove(0);
        }
    }

    /// Relances non confirmées à temps : renvoyées, au plus `SWAP_RETRIES` fois.
    fn resend_swaps(&mut self, now: Instant, out: &mut Vec<Packet>) {
        for (p, sent, tries) in self.pending_swaps.iter_mut() {
            if now - *sent >= SWAP_ACK_TIMEOUT {
                out.push(*p);
                *sent = now;
                *tries += 1;
                self.swap_resends += 1;
            }
        }
        self.pending_swaps.retain(|&(_, _, tries)| tries < SWAP_RETRIES);
    }

    fn ensure(&mut self, which: Option<usize>, out: &mut Vec<Packet>) {
        let (eff, index, kind) = match which {
            None => (&mut self.constant, IDX_CONSTANT, protocol::TYPE_CONSTANT),
            Some(i) => (&mut self.conditions[i], 2 + i as u8, CONDITION_TYPES[i].1),
        };
        if !eff.created {
            out.push(protocol::create(index, kind));
            if which.is_none() {
                out.push(protocol::envelope_zero(index));
            }
            *eff = WheelEffect { created: true, ..Default::default() };
            self.created_count += 1;
        }
    }

    /// Calcule les commandes pour cet instant. `has_effects` : le jeu a des effets chargés.
    pub fn tick(&mut self, now: Instant, t: &Targets, has_effects: bool, s: &Settings, out: &mut Vec<Packet>) {
        let step = self
            .last_tick
            .map(|l| (now - l).as_secs_f32())
            .unwrap_or(0.01)
            .min(0.1);
        self.last_tick = Some(now);

        if !self.gain_sent {
            out.push(protocol::device(protocol::DEVICE_GAIN_FULL));
            self.gain_sent = true;
        }
        let want_off = has_effects && !s.keep_autocenter;
        if self.autocenter_off != Some(want_off) {
            out.push(protocol::device(if want_off { protocol::AUTOCENTER_OFF } else { protocol::AUTOCENTER_ON }));
            self.autocenter_off = Some(want_off);
        }

        if s.confirm_refresh {
            self.resend_swaps(now, out);
        } else {
            self.pending_swaps.clear();
        }
        let swaps_before = out.len();

        // --- Force constante ---
        let mut wanted = t.force * s.max_force as f32;
        if wanted.abs() >= 0.5 && s.min_force > 0 {
            wanted = wanted.signum() * wanted.abs().max(s.min_force as f32);
        }
        if s.slew > 0.0 && wanted != 0.0 {
            let limit = s.slew * step;
            self.smoothed += (wanted - self.smoothed).clamp(-limit, limit);
        } else {
            self.smoothed = wanted; // retour à zéro immédiat : la sécurité d'abord
        }
        let total = self.smoothed + t.periodic_force * s.max_force as f32;
        let force = total.round().clamp(-127.0, 127.0) as i8;
        if force != 0 {
            self.last_nonzero = Some(now);
        }
        if force != 0 || self.constant.playing {
            self.ensure(None, out);
            let index = self.constant.index(IDX_CONSTANT);
            let p = protocol::constant(index, force);
            if self.constant.sent != Some(p) {
                out.push(p);
                self.constant.sent = Some(p);
            }
            let idle = self.last_nonzero.is_none_or(|l| now - l > STOP_AFTER_ZERO);
            if force == 0 && self.constant.playing && idle {
                out.push(protocol::stop(index));
                self.constant.playing = false;
            } else {
                Self::play(&mut self.constant, IDX_CONSTANT, protocol::TYPE_CONSTANT, force != 0, now, out, &mut self.created_count);
            }
        }
        self.output = force;

        // --- Conditions ---
        for i in 0..4 {
            match t.conditions[i] {
                Some(c) => {
                    self.ensure(Some(i), out);
                    let base = 2 + i as u8;
                    let p = protocol::condition(self.conditions[i].index(base), &c);
                    if self.conditions[i].sent != Some(p) {
                        out.push(p);
                        self.conditions[i].sent = Some(p);
                    }
                    Self::play(&mut self.conditions[i], base, CONDITION_TYPES[i].1, true, now, out, &mut self.created_count);
                }
                None if self.conditions[i].playing => {
                    out.push(protocol::stop(self.conditions[i].index(2 + i as u8)));
                    self.conditions[i].playing = false;
                }
                None => {}
            }
        }

        if s.confirm_refresh {
            for p in &out[swaps_before..] {
                if p[4] == 0x0b && p[5] == 0x18 {
                    self.pending_swaps.push((*p, now, 0));
                }
            }
        }

        // --- Vibration ---
        let (mut high, mut low) = (0.0f32, 0.0f32);
        if s.periodic_rumble {
            for &(freq, amp) in &t.periodic {
                if freq >= s.rumble_split_hz {
                    high += amp;
                } else {
                    low += amp;
                }
            }
        }
        if s.shock_rumble {
            let jump = (wanted - self.last_wanted).abs() / s.max_force as f32;
            let rising = wanted.abs() > self.last_wanted.abs() || wanted * self.last_wanted < 0.0;
            if rising && jump >= s.shock_threshold {
                self.shock_until = Some(now + Duration::from_millis(s.shock_ms as u64));
                self.shock_level = jump.min(1.0);
            }
            if self.shock_until.is_some_and(|u| now < u) {
                low = low.max(self.shock_level);
            }
        }
        self.last_wanted = wanted;
        // Vibration de la manette XInput : une seule commande de vibration va au volant, on garde
        // la plus forte des deux sources pour chaque moteur.
        low = low.max(t.xinput_rumble.0);
        high = high.max(t.xinput_rumble.1);
        let g = s.rumble_gain * 255.0;
        let rumble = ((high * g).round().clamp(0.0, 255.0) as u8, (low * g).round().clamp(0.0, 255.0) as u8);
        if rumble != self.rumble_sent {
            out.push(protocol::rumble(rumble.0, rumble.1));
            self.rumble_sent = rumble;
        }
        self.rumble = rumble;
    }

    /// Démarre l'effet s'il doit jouer, et le relance avant que sa durée n'expire.
    fn play(eff: &mut WheelEffect, base: u8, kind: u8, active: bool, now: Instant, out: &mut Vec<Packet>, created: &mut u32) {
        let index = eff.index(base);
        if active && !eff.playing {
            out.push(protocol::start(index));
            eff.playing = true;
            eff.last_start = Some(now);
        } else if eff.playing && eff.last_start.is_none_or(|l| now - l > REFRESH) {
            // Mesuré : un démarrage ou une nouvelle création pendant la lecture ne remet pas la
            // durée à zéro, et arrêt + démarrage coupe la force un instant (à-coup ressenti).
            // Le jumeau, réglé pareil, démarre et l'actuel s'arrête dans le même paquet.
            let twin = if eff.twin { base } else { base + TWIN_OFFSET };
            if !eff.twin_created {
                out.push(protocol::create(twin, kind));
                if kind == protocol::TYPE_CONSTANT {
                    out.push(protocol::envelope_zero(twin));
                }
                eff.twin_created = true;
                *created += 1;
            }
            if let Some(mut p) = eff.sent {
                p[5] = twin;
                out.push(p);
                eff.sent = Some(p);
            }
            out.push(protocol::swap(twin, index));
            eff.twin = !eff.twin;
            eff.last_start = Some(now);
        }
    }

    /// Tout arrêter et rendre au volant son comportement par défaut (fermeture du pont).
    pub fn shutdown(&mut self, out: &mut Vec<Packet>) {
        // Commande globale « arrêter tous les effets », puis chaque effet connu par sécurité.
        out.push(protocol::device(protocol::STOP_ALL_EFFECTS));
        if self.constant.created {
            out.push(protocol::constant(self.constant.index(IDX_CONSTANT), 0));
            out.push(protocol::stop(IDX_CONSTANT));
            if self.constant.twin_created {
                out.push(protocol::stop(IDX_CONSTANT + TWIN_OFFSET));
            }
        }
        for i in 0..4 {
            if self.conditions[i].playing {
                out.push(protocol::stop(self.conditions[i].index(2 + i as u8)));
            }
        }
        if self.rumble_sent != (0, 0) {
            out.push(protocol::rumble(0, 0));
        }
        if self.autocenter_off != Some(false) {
            out.push(protocol::device(protocol::AUTOCENTER_ON));
        }
        self.reset_link();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(p: &[Packet]) -> Vec<String> {
        p.iter()
            .map(|p| p.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" "))
            .collect()
    }

    fn constant_game(magnitude: i32) -> GameFfb {
        let t = Instant::now();
        let mut g = GameFfb::default();
        g.handle(Ffb::Effect { index: 1, kind: vjoy::ET_CONST, gain: 255, duration_ms: None, direction_x: 1.0 }, t);
        g.handle(Ffb::Constant { index: 1, magnitude }, t);
        g.handle(Ffb::Op { index: 1, op: vjoy::EFF_START }, t);
        g
    }

    #[test]
    fn negative_directinput_force_pulls_right() {
        let s = Settings { slew: 0.0, max_force: 127, ..Default::default() };
        let mut g = constant_game(-5000);
        let t = g.targets(Instant::now(), &s);
        assert!((t.force - 0.5).abs() < 1e-3);
        let mut d = WheelDriver::default();
        let mut out = Vec::new();
        d.tick(Instant::now(), &t, true, &s, &mut out);
        assert_eq!(
            hex(&out),
            [
                "00 00 0b 7f 00 00 00 00 00 00 00 00",
                "00 00 0b 10 00 00 00 00 00 00 00 00",
                "00 01 0f c0 02 01 05 01 ff ff 00 01",
                "00 01 0f c0 03 01 00 00 00 00 00 00",
                "00 01 0f c0 08 01 40 00 00 00 00 00",
                "00 01 0f c0 0b 08 00 01 00 00 00 00",
            ]
        );
        assert_eq!(d.output, 64);
    }

    #[test]
    fn refresh_and_stop() {
        let s = Settings { slew: 0.0, ..Default::default() };
        let mut g = constant_game(-5000);
        let mut d = WheelDriver::default();
        let t0 = Instant::now();
        let mut out = Vec::new();
        d.tick(t0, &g.targets(t0, &s), true, &s, &mut out);
        out.clear();
        // Première relance : création du jumeau (index 6), même force, permutation en un paquet.
        let t1 = t0 + Duration::from_millis(2100);
        d.tick(t1, &g.targets(t1, &s), true, &s, &mut out);
        assert_eq!(
            hex(&out),
            [
                "00 01 0f c0 02 06 05 01 ff ff 00 01",
                "00 01 0f c0 03 06 00 00 00 00 00 00",
                "00 01 0f c0 08 06 28 00 00 00 00 00",
                "00 01 0f c0 0b 18 00 06 01 00 00 00",
            ]
        );
        // Deuxième relance : retour sur l'index 1, déjà créé.
        out.clear();
        let t2 = t1 + Duration::from_millis(2100);
        d.tick(t2, &g.targets(t2, &s), true, &s, &mut out);
        assert_eq!(hex(&out), ["00 01 0f c0 08 01 28 00 00 00 00 00", "00 01 0f c0 0b 18 00 01 06 00 00 00"]);
        g.handle(Ffb::Op { index: 1, op: vjoy::EFF_STOP }, t2);
        out.clear();
        let t3 = t2 + Duration::from_millis(600);
        d.tick(t3, &g.targets(t3, &s), true, &s, &mut out);
        assert!(hex(&out).iter().any(|p| p.starts_with("00 01 0f c0 0b 04 00 01")));
        assert_eq!(d.output, 0);
    }

    #[test]
    fn slew_limits_jumps() {
        let s = Settings { slew: 1000.0, max_force: 127, ..Default::default() };
        let mut g = constant_game(-10000);
        let mut d = WheelDriver::default();
        let t0 = Instant::now();
        let mut out = Vec::new();
        d.tick(t0, &g.targets(t0, &s), true, &s, &mut out);
        assert_eq!(d.output, 10); // 1000/s pendant 10 ms
        let t1 = t0 + Duration::from_millis(50);
        d.tick(t1, &g.targets(t1, &s), true, &s, &mut out);
        assert_eq!(d.output, 60);
    }

    #[test]
    fn autocenter_comes_back_when_the_game_resets() {
        let s = Settings::default();
        let mut g = constant_game(-5000);
        let mut d = WheelDriver::default();
        let t = Instant::now();
        let mut out = Vec::new();
        d.tick(t, &g.targets(t, &s), g.has_effects(), &s, &mut out);
        assert!(d.autocenter_off());
        g.handle(Ffb::Control(vjoy::CTRL_DEVRST), t);
        out.clear();
        d.tick(t, &g.targets(t, &s), g.has_effects(), &s, &mut out);
        assert!(!d.autocenter_off());
        assert!(hex(&out).contains(&"00 00 0b 20 00 00 00 00 00 00 00 00".to_string()));
    }

    #[test]
    fn spring_condition_is_sent() {
        let s = Settings { max_force: 127, ..Default::default() };
        let t = Instant::now();
        let mut g = GameFfb::default();
        g.handle(Ffb::Effect { index: 3, kind: vjoy::ET_SPRING, gain: 255, duration_ms: None, direction_x: 1.0 }, t);
        g.handle(Ffb::Condition { index: 3, is_y: false, center: 0, pos_coeff: 10000, neg_coeff: 10000, pos_sat: 10000, neg_sat: 10000, deadband: 0 }, t);
        g.handle(Ffb::Op { index: 3, op: vjoy::EFF_START }, t);
        let mut d = WheelDriver::default();
        let mut out = Vec::new();
        d.tick(t, &g.targets(t, &s), true, &s, &mut out);
        let h = hex(&out);
        assert!(h.contains(&"00 01 0f c0 02 02 05 08 ff ff 00 01".to_string()));
        assert!(h.contains(&"00 01 0f c0 04 02 00 7f 7f 7f 7f 00".to_string()));
        assert!(h.contains(&"00 01 0f c0 0b 08 00 02 00 00 00 00".to_string()));
    }

    #[test]
    fn periodic_goes_to_rumble_when_enabled() {
        let s = Settings { periodic_rumble: true, ..Default::default() };
        let t = Instant::now();
        let mut g = GameFfb::default();
        g.handle(Ffb::Effect { index: 2, kind: 4, gain: 255, duration_ms: None, direction_x: 1.0 }, t);
        g.handle(Ffb::Period { index: 2, magnitude: 5000, offset: 0, period_ms: 16, phase: 0 }, t);
        g.handle(Ffb::Op { index: 2, op: vjoy::EFF_START }, t);
        let mut d = WheelDriver::default();
        let mut out = Vec::new();
        d.tick(t, &g.targets(t, &s), true, &s, &mut out);
        assert_eq!(d.rumble, (128, 0));
    }

    #[test]
    fn xinput_rumble_merges_with_effect_rumble() {
        // Effet périodique : aigu 50 %. Manette XInput : grave 25 %, aigu 20 %.
        // Une seule commande, la plus forte par moteur : aigu 50 %, grave 25 %.
        let s = Settings { periodic_rumble: true, ..Default::default() };
        let t = Instant::now();
        let mut g = GameFfb::default();
        g.handle(Ffb::Effect { index: 2, kind: 4, gain: 255, duration_ms: None, direction_x: 1.0 }, t);
        g.handle(Ffb::Period { index: 2, magnitude: 5000, offset: 0, period_ms: 16, phase: 0 }, t);
        g.handle(Ffb::Op { index: 2, op: vjoy::EFF_START }, t);
        let mut targets = g.targets(t, &s);
        targets.xinput_rumble = (0.25, 0.2);
        let mut d = WheelDriver::default();
        let mut out = Vec::new();
        d.tick(t, &targets, true, &s, &mut out);
        assert_eq!(d.rumble, (128, 64));
        assert_eq!(out.iter().filter(|p| p[4] == 0x00 && p[1] == 0x01).count(), 1);
    }

    fn periodic_game(kind: u32, period_ms: u32, magnitude: i32, t: Instant) -> GameFfb {
        let mut g = GameFfb::default();
        g.handle(Ffb::Effect { index: 2, kind, gain: 255, duration_ms: None, direction_x: 1.0 }, t);
        g.handle(Ffb::Period { index: 2, magnitude, offset: 0, period_ms, phase: 0 }, t);
        g.handle(Ffb::Op { index: 2, op: vjoy::EFF_START }, t);
        g
    }

    #[test]
    fn slow_periodic_is_played_by_the_steering() {
        // Sinus 2 Hz à 50 % : au quart de période, sommet (DirectInput positif = gauche).
        let s = Settings { max_force: 127, periodic_rumble: true, ..Default::default() };
        let t = Instant::now();
        let mut g = periodic_game(vjoy::ET_SINE, 500, 5000, t);
        let mut d = WheelDriver::default();
        let mut out = Vec::new();
        let t1 = t + Duration::from_millis(125);
        d.tick(t1, &g.targets(t1, &s), true, &s, &mut out);
        assert_eq!(d.output, -64);
        assert_eq!(d.rumble, (0, 0));
        // Au-dessus de la limite, vers la vibration.
        let s = Settings { periodic_steering_max_hz: 1.0, ..s };
        d.tick(t1, &g.targets(t1, &s), true, &s, &mut out);
        assert_eq!(d.output, 0);
        assert_eq!(d.rumble, (0, 128));
    }

    #[test]
    fn periodic_on_steering_does_not_trigger_impacts() {
        let s = Settings { max_force: 127, shock_rumble: true, ..Default::default() };
        let t = Instant::now();
        let mut g = periodic_game(vjoy::ET_SQUARE, 250, 10000, t);
        let mut d = WheelDriver::default();
        let mut out = Vec::new();
        for ms in [10, 100, 140, 240, 260] {
            let tn = t + Duration::from_millis(ms);
            d.tick(tn, &g.targets(tn, &s), true, &s, &mut out);
            assert_eq!(d.output.unsigned_abs(), 127);
            assert_eq!(d.rumble, (0, 0));
        }
    }

    #[test]
    fn waveforms() {
        for (k, x, v) in [
            (vjoy::ET_SQUARE, 0.2, 1.0),
            (vjoy::ET_SQUARE, 0.7, -1.0),
            (vjoy::ET_TRIANGLE, 0.25, 1.0),
            (vjoy::ET_TRIANGLE, 0.75, -1.0),
            (vjoy::ET_SAW_UP, 0.75, 0.5),
            (vjoy::ET_SAW_DOWN, 0.75, -0.5),
            (vjoy::ET_SINE, 0.25, 1.0),
        ] {
            assert!((waveform(k, x) - v).abs() < 1e-5, "{k} {x}");
        }
    }

    #[test]
    fn envelope_attack_and_fade() {
        let s = Settings { max_force: 100, slew: 0.0, ..Default::default() };
        let t = Instant::now();
        let mut g = GameFfb::default();
        g.handle(Ffb::Effect { index: 1, kind: vjoy::ET_CONST, gain: 255, duration_ms: Some(1000), direction_x: 1.0 }, t);
        g.handle(Ffb::Constant { index: 1, magnitude: -10000 }, t);
        g.handle(Ffb::Envelope { index: 1, attack_level: 0, attack_ms: 500, fade_level: 0, fade_ms: 200 }, t);
        g.handle(Ffb::Op { index: 1, op: vjoy::EFF_START }, t);
        let at = |ms: u64, g: &mut GameFfb| g.targets(t + Duration::from_millis(ms), &s).force;
        assert!((at(250, &mut g) - 0.5).abs() < 0.01);
        assert!((at(600, &mut g) - 1.0).abs() < 0.01);
        assert!((at(900, &mut g) - 0.5).abs() < 0.01);
    }

    #[test]
    fn ramp_moves_across_its_duration() {
        let s = Settings::default();
        let t = Instant::now();
        let mut g = GameFfb::default();
        g.handle(Ffb::Effect { index: 1, kind: vjoy::ET_RAMP, gain: 255, duration_ms: Some(1000), direction_x: 1.0 }, t);
        g.handle(Ffb::Ramp { index: 1, start: 10000, end: -10000 }, t);
        g.handle(Ffb::Op { index: 1, op: vjoy::EFF_START }, t);
        assert!((g.targets(t, &s).force + 1.0).abs() < 0.01);
        assert!(g.targets(t + Duration::from_millis(500), &s).force.abs() < 0.01);
        assert!((g.targets(t + Duration::from_millis(990), &s).force - 0.98).abs() < 0.01);
    }

    #[test]
    fn replaying_a_playing_effect_keeps_its_phase_and_extends_it() {
        // Sinus 2 Hz relancé toutes les 16 ms comme par un jeu : la phase continue.
        let s = Settings { max_force: 127, ..Default::default() };
        let t = Instant::now();
        let mut g = GameFfb::default();
        g.handle(Ffb::Effect { index: 2, kind: vjoy::ET_SINE, gain: 255, duration_ms: Some(100), direction_x: 1.0 }, t);
        g.handle(Ffb::Period { index: 2, magnitude: 5000, offset: 0, period_ms: 500, phase: 0 }, t);
        for ms in (0..=120).step_by(16) {
            g.handle(Ffb::Op { index: 2, op: vjoy::EFF_START }, t + Duration::from_millis(ms));
        }
        let t1 = t + Duration::from_millis(125);
        // Au quart de période : sommet, et l'effet joue encore (relancé à 112 ms, durée 100 ms).
        assert!((g.targets(t1, &s).periodic_force + 0.5).abs() < 0.01);
        // Arrêt puis nouveau départ : la phase repart de zéro.
        g.handle(Ffb::Op { index: 2, op: 3 }, t1);
        g.handle(Ffb::Op { index: 2, op: vjoy::EFF_START }, t1);
        assert!(g.targets(t1, &s).periodic_force.abs() < 0.01);
    }

    #[test]
    fn shutdown_stops_every_effect_at_once() {
        let mut d = WheelDriver::default();
        let mut out = Vec::new();
        d.shutdown(&mut out);
        assert_eq!(hex(&out)[0], "00 00 0b 03 00 00 00 00 00 00 00 00");
    }

    #[test]
    fn unconfirmed_refresh_is_resent_when_enabled() {
        let s = Settings { slew: 0.0, confirm_refresh: true, ..Default::default() };
        let g = &mut constant_game(-5000);
        let mut d = WheelDriver::default();
        let t0 = Instant::now();
        let mut out = Vec::new();
        d.tick(t0, &g.targets(t0, &s), true, &s, &mut out);
        let t1 = t0 + Duration::from_millis(2100);
        d.tick(t1, &g.targets(t1, &s), true, &s, &mut out);
        let swap = "00 01 0f c0 0b 18 00 06 01 00 00 00".to_string();
        // Pas de confirmation après 150 ms : renvoyée.
        out.clear();
        let t2 = t1 + Duration::from_millis(160);
        d.tick(t2, &g.targets(t2, &s), true, &s, &mut out);
        assert_eq!(hex(&out), [swap.clone()]);
        assert_eq!(d.swap_resends, 1);
        // Confirmée : plus rien.
        d.on_op_ack();
        out.clear();
        let t3 = t2 + Duration::from_millis(400);
        d.tick(t3, &g.targets(t3, &s), true, &s, &mut out);
        assert!(out.is_empty());

        // Sans l'option, jamais de renvoi.
        let s = Settings { confirm_refresh: false, ..s };
        let t4 = t3 + Duration::from_millis(2000);
        d.tick(t4, &g.targets(t4, &s), true, &s, &mut out);
        out.clear();
        let t5 = t4 + Duration::from_millis(300);
        d.tick(t5, &g.targets(t5, &s), true, &s, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn refresh_resend_gives_up_after_three_tries() {
        let s = Settings { slew: 0.0, confirm_refresh: true, ..Default::default() };
        let g = &mut constant_game(-5000);
        let mut d = WheelDriver::default();
        let t0 = Instant::now();
        let mut out = Vec::new();
        d.tick(t0, &g.targets(t0, &s), true, &s, &mut out);
        let t1 = t0 + Duration::from_millis(2100);
        d.tick(t1, &g.targets(t1, &s), true, &s, &mut out);
        for k in 1..=5 {
            let t = t1 + Duration::from_millis(160 * k);
            d.tick(t, &g.targets(t, &s), true, &s, &mut out);
        }
        assert_eq!(d.swap_resends, 3);
    }

    #[test]
    fn a_turned_off_effect_is_ignored() {
        let mut s = Settings { max_force: 127, slew: 0.0, ..Default::default() };
        let t = Instant::now();
        let mut g = constant_game(-5000);
        assert!(g.targets(t, &s).force > 0.4);
        s.effects.constant = false;
        assert_eq!(g.targets(t, &s).force, 0.0);
        let mut g = periodic_game(vjoy::ET_SINE, 500, 5000, t);
        let t1 = t + Duration::from_millis(125);
        s.effects.sine = false;
        let tg = g.targets(t1, &s);
        assert_eq!(tg.periodic_force, 0.0);
        assert!(tg.periodic.is_empty());
    }
}
