//! Le pont : lit les volants, les recopie sur vJoy et rend au volant les effets du jeu.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::config::{ButtonLayout, PedalMode, Settings};
use crate::ffb::{GameEffect, GameFfb, Targets, WheelDriver};
use crate::gamedev;
use crate::journal;
use crate::protocol::{self, button, Incoming, Packet, WheelState, SLOTS};
use crate::receiver::{self, Receiver};
use crate::vjoy::{self, Ffb};

const TICK: Duration = Duration::from_millis(10);
const HISTORY: Duration = Duration::from_secs(10);
/// Index vJoy réservés aux effets lancés depuis l'onglet Tests.
const TEST_INDEX: u8 = 250;

#[derive(Debug, Clone, Copy)]
pub struct Sample {
    pub t: f64,
    /// Force envoyée, -1 à 1 (fraction de 127).
    pub force: f32,
    /// Angle du volant, -1 à 1.
    pub steering: f32,
}

#[derive(Default)]
struct SlotRt {
    connected: bool,
    state: WheelState,
    reports: u64,
    packets: u64,
    last_packet: Option<Instant>,
    last_led: Option<Instant>,
    game: GameFfb,
    driver: WheelDriver,
    /// Périphériques de jeu ouverts (vJoy, G920), par [`gamedev::Kind::index`], et leur état
    /// ou l'erreur rencontrée.
    devices: [Option<Box<dyn gamedev::GameDevice>>; 2],
    device_status: [String; 2],
    /// Source de retour de force qui a la main (voir [`Engine::accept_ffb`]), et son dernier paquet.
    ffb_owner: Option<(FfbSource, Instant)>,
    /// Manette XInput en plus (option), et son état ou l'erreur rencontrée.
    xpad: Option<crate::xinput::Pad>,
    xpad_status: String,
    history: VecDeque<Sample>,
    rumble_override: Option<((f32, f32), Instant)>,
    last_buttons: u16,
    /// Paquets de retour de force reçus par source (voir [`FfbSource`]).
    sources: [u64; 3],
}

/// D'où viennent les effets d'un jeu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FfbSource {
    Vjoy = 0,
    /// Pilote d'effets OEM du G920 virtuel (DirectInput).
    Oem = 1,
    /// HID++ du G920 virtuel (applications qui pilotent le volant directement).
    Hidpp = 2,
}

/// Une source sans paquet depuis ce délai, et sans effet en cours, rend la main.
const FFB_OWNER_IDLE: Duration = Duration::from_secs(2);

impl FfbSource {
    /// Index des effets de la source dans le volant (les essais sont à 250 et plus).
    fn range(self) -> std::ops::RangeInclusive<u8> {
        match self {
            FfbSource::Oem => 1..=99,
            FfbSource::Hidpp => 100..=139,
            FfbSource::Vjoy => 140..=249,
        }
    }

    fn label(self) -> &'static str {
        match self {
            FfbSource::Vjoy => "vJoy",
            FfbSource::Oem => crate::tr!("G920 (DirectInput)", "G920 (DirectInput)"),
            FfbSource::Hidpp => "G920 (HID++)",
        }
    }
}

/// Paquet vJoy décalé dans la plage d'index de vJoy (ses index 1-110 deviennent 140-249).
fn vjoy_index(p: Ffb) -> Option<Ffb> {
    let off = |i: u8| (i as u16 + 139 <= 249).then_some(i + 139);
    Some(match p {
        Ffb::Effect { index, kind, gain, duration_ms, direction_x } => Ffb::Effect { index: off(index)?, kind, gain, duration_ms, direction_x },
        Ffb::Constant { index, magnitude } => Ffb::Constant { index: off(index)?, magnitude },
        Ffb::Ramp { index, start, end } => Ffb::Ramp { index: off(index)?, start, end },
        Ffb::Condition { index, is_y, center, pos_coeff, neg_coeff, pos_sat, neg_sat, deadband } => {
            Ffb::Condition { index: off(index)?, is_y, center, pos_coeff, neg_coeff, pos_sat, neg_sat, deadband }
        }
        Ffb::Period { index, magnitude, offset, period_ms, phase } => Ffb::Period { index: off(index)?, magnitude, offset, period_ms, phase },
        Ffb::Envelope { index, attack_level, attack_ms, fade_level, fade_ms } => Ffb::Envelope { index: off(index)?, attack_level, attack_ms, fade_level, fade_ms },
        Ffb::Op { index, op } => Ffb::Op { index: off(index)?, op },
        Ffb::Free(index) => Ffb::Free(off(index)?),
        other => other,
    })
}

/// Ce que l'interface affiche pour un volant.
#[derive(Debug, Clone, Default)]
pub struct SlotView {
    pub connected: bool,
    pub state: WheelState,
    pub reports: u64,
    pub packets: u64,
    pub since_last_packet: Option<Duration>,
    pub output: i8,
    pub rumble: (u8, u8),
    pub autocenter_off: bool,
    pub rejects: u32,
    pub swap_resends: u32,
    pub created: u32,
    pub effects: Vec<(u8, GameEffect)>,
    pub counts: Vec<(&'static str, u64)>,
    /// Paquets reçus : vJoy, pilote G920 (DirectInput), HID++.
    pub sources: [u64; 3],
    pub device_gain: f32,
    pub conditions_playing: Vec<&'static str>,
    pub device_status: String,
    pub xpad_status: String,
    pub history: Vec<Sample>,
}

pub struct Engine {
    me: Weak<Engine>,
    settings: Mutex<Settings>,
    slots: [Mutex<SlotRt>; SLOTS],
    receiver: Mutex<Option<Arc<Receiver>>>,
    running: AtomicBool,
    stop: Arc<AtomicBool>,
    tick_thread: Mutex<Option<JoinHandle<()>>>,
    /// Pilote d'effets OEM du G920 virtuel : file lue, et inscription dans Windows.
    oem: Mutex<Option<crate::oem::Host>>,
    oem_registered: AtomicBool,
    oem_last_pin: Mutex<Option<Instant>>,
    /// Dernier essai de désactivation de vJoy (sortie vJoy désactivée, vJoy ouvert ailleurs).
    vjoy_last_hide: Mutex<Option<Instant>>,
    t0: Instant,
    pub last_error: Mutex<Option<String>>,
}

static FFB_ROUTE: OnceLock<Mutex<Weak<Engine>>> = OnceLock::new();

impl Engine {
    pub fn new(settings: Settings) -> Arc<Engine> {
        Arc::new_cyclic(|me| Engine {
            me: me.clone(),
            settings: Mutex::new(settings),
            slots: Default::default(),
            receiver: Mutex::new(None),
            running: AtomicBool::new(false),
            stop: Arc::new(AtomicBool::new(false)),
            tick_thread: Mutex::new(None),
            oem: Mutex::new(None),
            oem_registered: AtomicBool::new(false),
            oem_last_pin: Mutex::new(None),
            vjoy_last_hide: Mutex::new(None),
            t0: Instant::now(),
            last_error: Mutex::new(None),
        })
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Les réglages s'appliquent immédiatement, même pendant un jeu.
    pub fn set_settings(&self, s: Settings) {
        let (old, new) = {
            let mut cur = self.settings.lock().unwrap();
            let old = cur.outputs;
            *cur = s;
            (old, cur.outputs)
        };
        if old.xinput != new.xinput {
            // Manette XInput ajoutée au prochain rapport, ou retirée maintenant.
            for slot in &self.slots {
                let old = {
                    let mut s = slot.lock().unwrap();
                    s.xpad_status.clear();
                    s.xpad.take()
                };
                drop(old);
            }
        }
        if old.vjoy != new.vjoy || old.g920 != new.g920 {
            // Sorties vJoy ou G920 changées, dans l'ordre : arrêt du pont, vJoy retiré ou remis,
            // puis redémarrage du pont qui ouvre les sorties actives et, pour le G920, inscrit le
            // pilote d'effets. Dans un fil à part : l'interface ne se fige pas.
            let running = self.is_running();
            let me = self.me.upgrade();
            std::thread::spawn(move || {
                if running {
                    if let Some(e) = &me {
                        e.stop();
                    }
                }
                if crate::system::is_elevated() {
                    if !new.vjoy {
                        crate::setup::hide_our_vjoy_now();
                    } else if crate::setup::vjoy_hidden() {
                        if let Err(e) = crate::setup::restore_our_vjoy_now() {
                            journal::push(e);
                        }
                    }
                }
                if running {
                    if let Some(e) = &me {
                        let _ = e.start();
                    }
                }
            });
        }
    }

    pub fn start(self: &Arc<Self>) -> Result<(), String> {
        if self.is_running() {
            return Ok(());
        }
        let result = self.start_inner();
        *self.last_error.lock().unwrap() = result.as_ref().err().cloned();
        if let Err(e) = &result {
            journal::push(crate::trf!("Cannot start: {e}", "Démarrage impossible : {e}"));
        }
        result
    }

    fn start_inner(self: &Arc<Self>) -> Result<(), String> {
        let outputs = self.settings.lock().unwrap().outputs;
        let vjoy_mode = outputs.vjoy;
        if !vjoy_mode && crate::system::is_elevated() {
            // vJoy désactivé : nos vJoy restent retirés (vérifié à chaque démarrage).
            crate::setup::hide_our_vjoy();
        }
        if vjoy_mode && crate::setup::vjoy_hidden() {
            // vJoy retiré par une session G920 : remis avant de s'en servir.
            let r = if crate::system::is_elevated() { crate::setup::restore_our_vjoy_now() } else { crate::setup::restore_our_vjoy_elevated() };
            match r {
                Ok(m) if !m.is_empty() => journal::push(m),
                Ok(_) => {}
                Err(e) => return Err(crate::trf!("vJoy not restored: {e}", "vJoy non remis : {e}")),
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        // vJoy n'est exigé que si sa sortie est active ; sinon, ses effets sont ignorés.
        match vjoy::get() {
            Ok(vj) if vj.enabled() => {
                // vJoy ne permet qu'une fonction de rappel : elle passe par une route vers le moteur actif.
                let route = FFB_ROUTE.get_or_init(|| {
                    let route = Mutex::new(Weak::new());
                    vj.register_ffb(Arc::new(|rid, p| {
                        if let (Some(engine), Some(slot)) = (FFB_ROUTE.get().and_then(|r| r.lock().unwrap().upgrade()), vjoy::slot_for_device(rid)) {
                            if engine.settings.lock().unwrap().outputs.vjoy {
                                if let Some(p) = vjoy_index(p) {
                                    engine.on_ffb(slot, p, FfbSource::Vjoy);
                                }
                            }
                        }
                    }));
                    route
                });
                *route.lock().unwrap() = Arc::downgrade(self);
            }
            Ok(_) if vjoy_mode => return Err(crate::tr!("vJoy is disabled", "vJoy est désactivé").into()),
            Err(e) if vjoy_mode => return Err(crate::trf!("vJoy unavailable: {e}", "vJoy indisponible : {e}")),
            _ => {}
        }

        let weak = Arc::downgrade(self);
        let handler: receiver::Handler = Arc::new(move |slot, data| {
            if let Some(engine) = weak.upgrade() {
                engine.on_packet(slot, data);
            }
        });
        let rx = Arc::new(Receiver::open(handler)?);
        for (slot, err) in &rx.unavailable {
            journal::push(crate::trf!("Slot {slot} unavailable: {err}", "Emplacement {slot} indisponible : {err}"));
        }
        journal::push(crate::trf!(
            "Bridge started: receiver {:04x}:{:04x} ({})",
            "Pont démarré : récepteur {:04x}:{:04x} ({})",
            rx.info.vendor_id,
            rx.info.product_id,
            rx.info.driver.as_deref().unwrap_or("?")
        ));
        *self.receiver.lock().unwrap() = Some(rx);

        self.open_oem();
        self.stop.store(false, Ordering::SeqCst);
        self.running.store(true, Ordering::SeqCst);
        // Le périphérique de jeu du joueur 1 existe dès le démarrage (au neutre), même si le
        // volant dort encore : un jeu lancé avant le réveil du volant le trouve.
        {
            let settings = self.settings.lock().unwrap().clone();
            let mut s = self.slots[0].lock().unwrap();
            self.feed_game_device(0, &mut s, &settings);
        }
        let me = self.clone();
        *self.tick_thread.lock().unwrap() = Some(
            std::thread::Builder::new()
                .name("retour-de-force".into())
                .spawn(move || me.tick_loop())
                .map_err(|e| e.to_string())?,
        );
        Ok(())
    }

    /// Arrête le pont : force nulle, vibration coupée, autocentrage rétabli, vJoy et récepteur libérés.
    pub fn stop(&self) {
        if !self.is_running() {
            return;
        }
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.tick_thread.lock().unwrap().take() {
            let _ = t.join();
        }
        self.close_oem();
        let rx = self.receiver.lock().unwrap().take();
        for (n, slot) in self.slots.iter().enumerate() {
            let mut out = Vec::new();
            let mut s = slot.lock().unwrap();
            if s.connected {
                s.driver.shutdown(&mut out);
            }
            let old = std::mem::take(&mut *s);
            drop(s);
            drop(old); // fermeture du périphérique de jeu hors du verrou
            if let Some(rx) = &rx {
                for p in &out {
                    let _ = rx.write(n, p);
                }
            }
        }
        drop(rx);
        self.running.store(false, Ordering::SeqCst);
        journal::push(crate::tr!("Bridge stopped", "Pont arrêté"));
    }

    /// Sortie G920 active : inscrit le pilote d'effets OEM et ouvre sa file.
    fn open_oem(&self) {
        if !self.settings.lock().unwrap().outputs.g920 {
            return;
        }
        match crate::oemreg::begin() {
            Ok(_) => self.oem_registered.store(true, Ordering::SeqCst),
            Err(e) => journal::push(e),
        }
        match crate::oem::Host::open() {
            Ok(h) => *self.oem.lock().unwrap() = Some(h),
            Err(e) => journal::push(crate::trf!("G920 force feedback queue unavailable: {e}", "File du retour de force G920 indisponible : {e}")),
        }
    }

    fn close_oem(&self) {
        drop(self.oem.lock().unwrap().take());
        if self.oem_registered.swap(false, Ordering::SeqCst) {
            crate::oemreg::end();
        }
    }

    /// Effets envoyés par les jeux au pilote OEM depuis le dernier passage.
    fn poll_oem(&self, auto_start: bool, now: Instant) {
        // Pilote remis en place s'il a été remplacé (G HUB, DirectInput) : vérifié toutes les 5 s.
        if self.oem_registered.load(Ordering::SeqCst) {
            let mut last = self.oem_last_pin.lock().unwrap();
            if last.is_none_or(|l| now - l >= Duration::from_secs(5)) {
                *last = Some(now);
                if crate::oemreg::pin_clsid() {
                    journal::push(crate::tr!("G920 force feedback driver put back in place", "Pilote de retour de force G920 remis en place"));
                }
            }
        }
        let msgs = match self.oem.lock().unwrap().as_mut() {
            Some(h) => h.poll(auto_start, 0),
            None => return,
        };
        for (slot, p) in msgs {
            if slot < SLOTS {
                let mut s = self.slots[slot].lock().unwrap();
                s.sources[FfbSource::Oem as usize] += 1;
                if Self::accept_ffb(slot, &mut s, FfbSource::Oem, now) {
                    s.game.handle(p, now);
                }
            }
        }
    }

    fn write(&self, slot: usize, packets: &[Packet]) {
        let rx = self.receiver.lock().unwrap().clone();
        if let Some(rx) = rx {
            for p in packets {
                if let Err(e) = rx.write(slot, p) {
                    log::warn!("{}", crate::trf!("P{}: cannot send ({e})", "J{} : envoi impossible ({e})", slot + 1));
                    break;
                }
            }
        }
    }

    fn send_led(&self, slot: usize, s: &mut SlotRt, now: Instant) -> Option<Packet> {
        if s.last_led.is_some_and(|l| now - l < Duration::from_secs(1)) {
            return None;
        }
        s.last_led = Some(now);
        Some(protocol::led(slot))
    }

    fn on_packet(&self, slot: usize, data: &[u8]) {
        let now = Instant::now();
        let incoming = protocol::parse(data);
        let mut to_send = Vec::new();
        {
            let mut s = self.slots[slot].lock().unwrap();
            s.packets += 1;
            s.last_packet = Some(now);
            if incoming.shows_presence() && !s.connected {
                s.connected = true;
                s.driver.reset_link();
                journal::push(crate::trf!("P{}: wheel connected", "J{} : volant connecté", slot + 1));
                to_send.extend(self.send_led(slot, &mut s, now));
                // Le périphérique de jeu est créé tout de suite (au neutre), sans attendre que
                // le volant bouge : un jeu déjà lancé le voit dès que le volant s'allume.
                let settings = self.settings.lock().unwrap().clone();
                self.feed_game_device(slot, &mut s, &settings);
            }
            match incoming {
                Incoming::Presence(false) => {
                    if s.connected {
                        journal::push(crate::trf!("P{}: wheel disconnected", "J{} : volant déconnecté", slot + 1));
                    }
                    s.connected = false;
                    s.driver.reset_link();
                    for d in s.devices.iter().flatten() {
                        d.reset();
                    }
                    if let Some(p) = &s.xpad {
                        p.reset();
                    }
                }
                Incoming::State(state) => {
                    s.state = state;
                    s.reports += 1;
                    if state.buttons != s.last_buttons {
                        s.last_buttons = state.buttons;
                    }
                    let settings = self.settings.lock().unwrap().clone();
                    self.feed_game_device(slot, &mut s, &settings);
                }
                Incoming::Ack(status) => {
                    if protocol::ack_rejected(status) {
                        journal::push(crate::trf!("P{}: command rejected by the wheel (status {status:x})", "J{} : commande refusée par le volant (statut {status:x})", slot + 1));
                    }
                    s.driver.on_ack(status);
                }
                Incoming::OpAck => s.driver.on_op_ack(),
                Incoming::Link => {
                    // Le volant a refait sa liaison : mémoire d'effets vide, plus de numéro de joueur.
                    s.driver.reset_link();
                    s.last_led = None;
                    to_send.extend(self.send_led(slot, &mut s, now));
                }
                Incoming::Unreported => to_send.extend(self.send_led(slot, &mut s, now)),
                _ => {}
            }
        }
        if !to_send.is_empty() {
            self.write(slot, &to_send);
        }
    }

    fn feed_game_device(&self, slot: usize, s: &mut SlotRt, cfg: &Settings) {
        for kind in gamedev::Kind::ALL {
            let i = kind.index();
            if !kind.enabled(&cfg.outputs) || s.devices[i].is_some() || !s.device_status[i].is_empty() {
                continue;
            }
            let me = self.me.clone();
            let sink: gamedev::FfbSink = Arc::new(move |p| {
                if let Some(engine) = me.upgrade() {
                    engine.on_ffb(slot, p, FfbSource::Hidpp);
                }
            });
            match gamedev::open(kind, slot, sink, cfg.rotation.round() as u16) {
                Ok(d) => {
                    s.device_status[i] = d.description();
                    journal::push(crate::trf!("P{}: {}", "J{} : {}", slot + 1, s.device_status[i]));
                    s.devices[i] = Some(d);
                }
                Err(e) => {
                    journal::push(crate::trf!("P{}: not mirrored to {} ({e})", "J{} : pas de recopie sur {} ({e})", slot + 1, kind.label()));
                    s.device_status[i] = e;
                }
            }
        }
        if cfg.outputs.xinput && s.xpad.is_none() && s.xpad_status.is_empty() {
            match crate::xinput::Pad::open(slot) {
                Ok(p) => {
                    s.xpad_status = p.description();
                    s.xpad = Some(p);
                }
                Err(e) => {
                    journal::push(crate::trf!("P{}: no XInput controller ({e})", "J{} : pas de manette XInput ({e})", slot + 1));
                    s.xpad_status = e;
                }
            }
        }
        if s.devices.iter().all(Option::is_none) && s.xpad.is_none() {
            return;
        }
        let st = s.state;
        let dz = |v: u8| ((v as f32 / 255.0 - cfg.pedal_deadzone) / (1.0 - cfg.pedal_deadzone)).clamp(0.0, 1.0);
        let mut out = gamedev::Output {
            steering: cfg.map_steering(st.steering as f32 / 32768.0),
            raw_buttons: st.buttons,
            throttle: dz(st.throttle),
            brake: dz(st.brake),
            ..Default::default()
        };

        let pedal = |v: u8| {
            let p = v as f32 / 255.0;
            let p = ((p - cfg.pedal_deadzone) / (1.0 - cfg.pedal_deadzone)).clamp(0.0, 1.0);
            if cfg.pedal_invert { 1.0 - p } else { p }
        };
        match cfg.pedal_mode {
            PedalMode::Separate => {
                out.axis_y = pedal(st.throttle);
                out.axis_z = pedal(st.brake);
            }
            PedalMode::Combined => {
                let thr = (st.throttle as f32 / 255.0 - cfg.pedal_deadzone).max(0.0) / (1.0 - cfg.pedal_deadzone);
                let brk = (st.brake as f32 / 255.0 - cfg.pedal_deadzone).max(0.0) / (1.0 - cfg.pedal_deadzone);
                let mut y = 0.5 - thr / 2.0 + brk / 2.0;
                if cfg.pedal_invert {
                    y = 1.0 - y;
                }
                out.axis_y = y;
                out.axis_z = 0.0;
            }
        }

        let order: [u16; 11] = match cfg.button_layout {
            ButtonLayout::G920 => [
                button::A, button::B, button::X, button::Y, button::RB, button::LB,
                button::START, button::BACK, button::RS, button::LS, button::GUIDE,
            ],
            ButtonLayout::Gamepad => [
                button::A, button::B, button::X, button::Y, button::LB, button::RB,
                button::BACK, button::START, button::LS, button::RS, button::GUIDE,
            ],
        };
        for (i, bit) in order.iter().enumerate() {
            out.buttons[i] = st.buttons & bit != 0;
        }
        out.pov = if st.buttons & button::UP != 0 {
            0
        } else if st.buttons & button::RIGHT != 0 {
            1
        } else if st.buttons & button::DOWN != 0 {
            2
        } else if st.buttons & button::LEFT != 0 {
            3
        } else {
            -1
        };
        for dev in s.devices.iter().flatten() {
            dev.send(&out);
        }
        if let Some(p) = &s.xpad {
            p.send(&out);
        }
    }

    /// Effet envoyé par le jeu au périphérique du volant `slot`.
    fn on_ffb(&self, slot: usize, p: Ffb, source: FfbSource) {
        if slot < SLOTS {
            let now = Instant::now();
            let mut s = self.slots[slot].lock().unwrap();
            s.sources[source as usize] += 1;
            if Self::accept_ffb(slot, &mut s, source, now) {
                s.game.handle(p, now);
            }
        }
    }

    /// Plusieurs sorties actives : un jeu qui voit deux volants peut envoyer des effets aux deux,
    /// et les forces s'additionneraient. La première source qui envoie des effets prend la main ;
    /// les autres sont ignorées tant qu'elle reste active (un paquet il y a moins de 2 s, ou un
    /// effet en cours). Une source qui reprend la main efface les effets de la précédente.
    fn accept_ffb(slot: usize, s: &mut SlotRt, source: FfbSource, now: Instant) -> bool {
        if let Some((owner, last)) = s.ffb_owner {
            if owner == source {
                s.ffb_owner = Some((source, now));
                return true;
            }
            let range = owner.range();
            let busy = now - last < FFB_OWNER_IDLE || s.game.effects.iter().any(|(k, e)| range.contains(k) && e.playing);
            if busy {
                return false;
            }
            s.game.effects.retain(|k, _| !range.contains(k));
        }
        if s.ffb_owner.map(|(o, _)| o) != Some(source) {
            journal::push(crate::trf!(
                "P{}: force feedback from {}",
                "J{} : retour de force reçu de {}",
                slot + 1,
                source.label()
            ));
        }
        s.ffb_owner = Some((source, now));
        true
    }

    fn tick_loop(self: Arc<Self>) {
        let mut next = Instant::now();
        while !self.stop.load(Ordering::SeqCst) {
            let now = Instant::now();
            let settings = self.settings.lock().unwrap().clone();
            self.poll_oem(settings.oem_auto_start, now);
            if !settings.outputs.vjoy && crate::system::is_elevated() {
                // vJoy à désactiver : réessayé toutes les 15 s s'il était ouvert ailleurs.
                let mut last = self.vjoy_last_hide.lock().unwrap();
                if last.is_none_or(|l| now - l >= Duration::from_secs(15)) {
                    *last = Some(now);
                    crate::setup::hide_our_vjoy();
                }
            }
            for slot in 0..SLOTS {
                let mut out = Vec::new();
                {
                    let mut s = self.slots[slot].lock().unwrap();
                    if !s.connected {
                        continue;
                    }
                    let mut targets: Targets = s.game.targets(now, &settings);
                    if settings.xinput_rumble {
                        if let Some(p) = &s.xpad {
                            targets.xinput_rumble = p.rumble();
                        }
                    }
                    if let Some((r, until)) = s.rumble_override {
                        if now < until {
                            // Essai de vibration : envoyé tel quel, indépendamment des options.
                            targets.periodic = vec![(1000.0, r.0), (0.0, r.1)];
                        } else {
                            s.rumble_override = None;
                        }
                    }
                    let mut tick_settings = settings.clone();
                    if s.rumble_override.is_some() {
                        tick_settings.periodic_rumble = true;
                        tick_settings.rumble_split_hz = 500.0;
                    }
                    let has_effects = s.game.has_effects();
                    s.driver.tick(now, &targets, has_effects, &tick_settings, &mut out);
                    let t = (now - self.t0).as_secs_f64();
                    let sample = Sample {
                        t,
                        force: s.driver.output as f32 / 127.0,
                        steering: s.state.steering as f32 / 32768.0,
                    };
                    s.history.push_back(sample);
                    while s.history.front().is_some_and(|f| t - f.t > HISTORY.as_secs_f64()) {
                        s.history.pop_front();
                    }
                }
                if !out.is_empty() {
                    self.write(slot, &out);
                }
            }
            next += TICK;
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else {
                next = now;
            }
        }
    }

    pub fn view(&self, slot: usize) -> SlotView {
        let s = self.slots[slot].lock().unwrap();
        SlotView {
            connected: s.connected,
            state: s.state,
            reports: s.reports,
            packets: s.packets,
            since_last_packet: s.last_packet.map(|l| l.elapsed()),
            output: s.driver.output,
            rumble: s.driver.rumble,
            autocenter_off: s.driver.autocenter_off(),
            rejects: s.driver.rejects,
            swap_resends: s.driver.swap_resends,
            created: s.driver.created_count,
            effects: s.game.effects.iter().map(|(k, v)| (*k, v.clone())).collect(),
            counts: s.game.counts.iter().map(|(k, v)| (*k, *v)).collect(),
            sources: s.sources,
            device_gain: s.game.device_gain,
            conditions_playing: s.driver.conditions_playing(),
            device_status: s.device_status.iter().filter(|t| !t.is_empty()).cloned().collect::<Vec<_>>().join(" ; "),
            xpad_status: s.xpad_status.clone(),
            history: s.history.iter().copied().collect(),
        }
    }

    pub fn receiver_open(&self) -> bool {
        self.receiver.lock().unwrap().is_some()
    }

    // --- Essais lancés depuis l'interface ---

    fn inject(&self, slot: usize, packets: &[Ffb]) {
        let mut s = self.slots[slot].lock().unwrap();
        let now = Instant::now();
        for p in packets {
            s.game.handle(*p, now);
        }
    }

    /// Force constante vers la droite (`right`) ou la gauche, `percent` de la force maximale.
    pub fn test_constant(&self, slot: usize, right: bool, percent: f32, secs: f32) {
        // Convention DirectInput : négatif = droite.
        let m = (percent.clamp(0.0, 100.0) * 100.0) as i32 * if right { -1 } else { 1 };
        self.inject(
            slot,
            &[
                Ffb::Effect { index: TEST_INDEX, kind: vjoy::ET_CONST, gain: 255, duration_ms: Some((secs * 1000.0) as u32), direction_x: 1.0 },
                Ffb::Constant { index: TEST_INDEX, magnitude: m },
                Ffb::Op { index: TEST_INDEX, op: vjoy::EFF_START },
            ],
        );
        journal::push(crate::trf!("Test P{}: force {} {percent:.0} % for {secs:.1} s", "Essai J{} : force {} {percent:.0} % pendant {secs:.1} s", slot + 1, if right { crate::tr!("right", "droite") } else { crate::tr!("left", "gauche") }));
    }

    /// Effet de condition (ressort, amortisseur, friction, inertie) d'intensité `percent`.
    pub fn test_condition(&self, slot: usize, kind: u32, percent: f32, secs: f32) {
        let c = (percent.clamp(0.0, 100.0) * 100.0) as i32;
        let index = TEST_INDEX + 1;
        self.inject(
            slot,
            &[
                Ffb::Effect { index, kind, gain: 255, duration_ms: Some((secs * 1000.0) as u32), direction_x: 1.0 },
                Ffb::Condition { index, is_y: false, center: 0, pos_coeff: c, neg_coeff: c, pos_sat: 10000, neg_sat: 10000, deadband: 0 },
                Ffb::Op { index, op: vjoy::EFF_START },
            ],
        );
        let name = vjoy::effect_name(kind);
        journal::push(crate::trf!("Test P{}: {name} {percent:.0} % for {secs:.1} s", "Essai J{} : {name} {percent:.0} % pendant {secs:.1} s", slot + 1));
    }

    /// Effet périodique (`kind` vJoy 3 à 7) de fréquence `hz`, `percent` de la force maximale.
    pub fn test_periodic(&self, slot: usize, kind: u32, hz: f32, percent: f32, secs: f32) {
        let index = TEST_INDEX + 2;
        self.inject(
            slot,
            &[
                Ffb::Effect { index, kind, gain: 255, duration_ms: Some((secs * 1000.0) as u32), direction_x: 1.0 },
                Ffb::Period { index, magnitude: (percent.clamp(0.0, 100.0) * 100.0) as i32, offset: 0, period_ms: (1000.0 / hz.max(0.1)) as u32, phase: 0 },
                Ffb::Op { index, op: vjoy::EFF_START },
            ],
        );
        let name = vjoy::effect_name(kind);
        journal::push(crate::trf!("Test P{}: {name} {hz} Hz {percent:.0} % for {secs:.1} s", "Essai J{} : {name} {hz} Hz {percent:.0} % pendant {secs:.1} s", slot + 1));
    }

    /// Rampe de la gauche vers la droite pendant `secs`.
    pub fn test_ramp(&self, slot: usize, percent: f32, secs: f32) {
        let m = (percent.clamp(0.0, 100.0) * 100.0) as i32;
        self.inject(
            slot,
            &[
                Ffb::Effect { index: TEST_INDEX, kind: vjoy::ET_RAMP, gain: 255, duration_ms: Some((secs * 1000.0) as u32), direction_x: 1.0 },
                // Convention DirectInput : positif = gauche.
                Ffb::Ramp { index: TEST_INDEX, start: m, end: -m },
                Ffb::Op { index: TEST_INDEX, op: vjoy::EFF_START },
            ],
        );
        journal::push(crate::trf!("Test P{}: ramp {percent:.0} % for {secs:.1} s", "Essai J{} : rampe {percent:.0} % pendant {secs:.1} s", slot + 1));
    }

    /// Vibration directe des moteurs aigu et grave (0 à 1).
    pub fn test_rumble(&self, slot: usize, high: f32, low: f32, secs: f32) {
        let mut s = self.slots[slot].lock().unwrap();
        s.rumble_override = Some(((high, low), Instant::now() + Duration::from_secs_f32(secs)));
        journal::push(crate::trf!("Test P{}: rumble high {:.0} %, low {:.0} %", "Essai J{} : vibration aigu {:.0} %, grave {:.0} %", slot + 1, high * 100.0, low * 100.0));
    }

    /// Choc : saut de force bref, avec impulsion de vibration si l'option est active.
    pub fn test_shock(&self, slot: usize, percent: f32) {
        self.test_constant(slot, true, percent, 0.3);
    }

    pub fn stop_tests(&self, slot: usize) {
        let mut s = self.slots[slot].lock().unwrap();
        s.game.effects.retain(|&k, _| k < TEST_INDEX);
        s.rumble_override = None;
        journal::push(crate::trf!("Tests P{} stopped", "Essais J{} arrêtés", slot + 1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn effect(index: u8) -> [Ffb; 3] {
        [
            Ffb::Effect { index, kind: vjoy::ET_CONST, gain: 255, duration_ms: None, direction_x: 1.0 },
            Ffb::Constant { index, magnitude: 1000 },
            Ffb::Op { index, op: vjoy::EFF_START },
        ]
    }

    #[test]
    fn first_force_feedback_source_keeps_the_wheel() {
        let mut s = SlotRt::default();
        let t = Instant::now();
        assert!(Engine::accept_ffb(0, &mut s, FfbSource::Oem, t));
        for p in effect(1) {
            s.game.handle(p, t);
        }
        // Une autre source pendant que le G920 joue : ignorée.
        assert!(!Engine::accept_ffb(0, &mut s, FfbSource::Vjoy, t + Duration::from_millis(100)));
        // Effet toujours en cours, même 5 s plus tard : toujours ignorée.
        assert!(!Engine::accept_ffb(0, &mut s, FfbSource::Vjoy, t + Duration::from_secs(5)));
        // Effet arrêté et plus de paquet depuis 2 s : vJoy prend la main, les effets G920 partent.
        s.game.handle(Ffb::Op { index: 1, op: 3 }, t);
        assert!(Engine::accept_ffb(0, &mut s, FfbSource::Vjoy, t + Duration::from_secs(5)));
        assert!(s.game.effects.is_empty());
        assert_eq!(s.ffb_owner.map(|(o, _)| o), Some(FfbSource::Vjoy));
    }

    #[test]
    fn vjoy_effects_get_their_own_index_range() {
        assert_eq!(vjoy_index(Ffb::Constant { index: 1, magnitude: 5 }), Some(Ffb::Constant { index: 140, magnitude: 5 }));
        assert_eq!(vjoy_index(Ffb::Free(110)), Some(Ffb::Free(249)));
        assert_eq!(vjoy_index(Ffb::Free(111)), None);
        assert_eq!(vjoy_index(Ffb::Gain(200)), Some(Ffb::Gain(200)));
        assert!(FfbSource::Vjoy.range().contains(&140) && !FfbSource::Oem.range().contains(&140));
    }
}

