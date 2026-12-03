//! Côté application du pilote d'effets OEM du G920 virtuel : lit la file en mémoire partagée
//! remplie par la DLL (chargée dans les jeux) et la traduit en paquets [`Ffb`], les mêmes que
//! pour vJoy, pour la traduction vers le volant.
//!
//! - Chaque effet d'un jeu est identifié par (processus, instance du pilote, poignée) et reçoit
//!   un index de 1 à 99 dans le volant visé (100+ : HID++, 250+ : essais).
//! - Un processus de jeu qui disparaît (fermé, planté) perd aussitôt ses effets.
//! - Démarrage automatique (réglage) : certains jeux n'appellent jamais « démarrer » et
//!   envoient seulement des réglages (NFS Unbound), d'autres recréent leurs effets à chaque
//!   image (Forza). Comme SteeringWheelEmulator : les conditions jouent dès leur création, les
//!   autres effets dès qu'on leur envoie une valeur non nulle, sauf les premiers effets créés
//!   par le jeu (valeurs de démarrage factices).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use x360wheel_ffb_oem::kind;
use x360wheel_ffb_oem::shm::{self, Msg, msg};

use crate::protocol::SLOTS;
use crate::vjoy::{self, Ffb};
use crate::{journal, trf};

/// Index réservés aux effets OEM dans un volant.
const FIRST_INDEX: u8 = 1;
const LAST_INDEX: u8 = 99;
/// Effets créés par un processus avant qu'un téléchargement sans « jouer » démarre l'effet.
const BOOT_DOWNLOADS: u32 = 24;

const DIEP_START: u32 = 0x2000_0000;
const DIES_SOLO: u32 = 0x1;
const DISFFC_RESET: u32 = 0x1;
const DISFFC_STOPALL: u32 = 0x2;
const DISFFC_PAUSE: u32 = 0x4;
const DISFFC_CONTINUE: u32 = 0x8;
const DISFFC_SETACTUATORSON: u32 = 0x10;
const DISFFC_SETACTUATORSOFF: u32 = 0x20;

type Key = (u32, u32, u32); // processus, pilote, poignée

struct Placed {
    slot: usize,
    index: u8,
    /// L'application joue l'effet (démarré par le jeu ou automatiquement).
    armed: bool,
}

struct Process {
    exe: String,
    downloads: u32,
    handle: Option<isize>,
}

pub struct Host {
    _mapping: Option<shm::win::Mapping>,
    reader: shm::Reader,
    effects: HashMap<Key, Placed>,
    /// Volant visé par chaque instance du pilote.
    drivers: HashMap<(u32, u32), usize>,
    procs: HashMap<u32, Process>,
    used: [[bool; LAST_INDEX as usize + 1]; SLOTS],
    last_check: Instant,
    buf: Vec<Msg>,
    lost_reported: u64,
}

impl Host {
    pub fn open() -> Result<Host, String> {
        let mapping = shm::win::Mapping::create()?;
        let reader = shm::Reader::new(mapping.ring);
        Ok(Host {
            _mapping: Some(mapping),
            reader,
            effects: HashMap::new(),
            drivers: HashMap::new(),
            procs: HashMap::new(),
            used: [[false; LAST_INDEX as usize + 1]; SLOTS],
            last_check: Instant::now(),
            buf: Vec::new(),
            lost_reported: 0,
        })
    }

    /// Messages arrivés depuis le dernier appel, traduits par volant. `default_slot` : volant
    /// visé quand le pilote n'a pas pu le reconnaître.
    pub fn poll(&mut self, auto_start: bool, default_slot: usize) -> Vec<(usize, Ffb)> {
        let mut out = Vec::new();
        self.buf.clear();
        let mut buf = std::mem::take(&mut self.buf);
        self.reader.poll(&mut buf);
        for m in &buf {
            self.handle(m, auto_start, default_slot, &mut out);
        }
        self.buf = buf;
        if self.reader.lost != self.lost_reported {
            journal::push(trf!(
                "G920 force feedback: {} game commands lost (application too slow)",
                "Retour de force G920 : {} commandes du jeu perdues (application trop lente)",
                self.reader.lost - self.lost_reported
            ));
            self.lost_reported = self.reader.lost;
        }
        if self.last_check.elapsed() >= Duration::from_secs(1) {
            self.last_check = Instant::now();
            self.drop_dead_processes(&mut out);
        }
        out
    }

    fn slot_of(&self, m: &Msg, default_slot: usize) -> usize {
        self.drivers.get(&(m.pid, m.driver)).copied().unwrap_or(default_slot)
    }

    fn alloc(&mut self, slot: usize) -> Option<u8> {
        let i = (FIRST_INDEX..=LAST_INDEX).find(|&i| !self.used[slot][i as usize])?;
        self.used[slot][i as usize] = true;
        Some(i)
    }

    fn free(&mut self, key: Key, out: &mut Vec<(usize, Ffb)>) {
        if let Some(p) = self.effects.remove(&key) {
            self.used[p.slot][p.index as usize] = false;
            out.push((p.slot, Ffb::Free(p.index)));
        }
    }

    fn free_where(&mut self, f: impl Fn(&Key) -> bool, out: &mut Vec<(usize, Ffb)>) {
        let keys: Vec<Key> = self.effects.keys().filter(|k| f(k)).copied().collect();
        for k in keys {
            self.free(k, out);
        }
    }

    fn handle(&mut self, m: &Msg, auto_start: bool, default_slot: usize, out: &mut Vec<(usize, Ffb)>) {
        let key = (m.pid, m.driver, m.handle);
        match m.kind {
            msg::HELLO => {
                let slot = if (m.value as usize) < SLOTS { m.value as usize } else { default_slot };
                self.drivers.insert((m.pid, m.driver), slot);
                let text = m.text();
                let exe = text.split('|').next().unwrap_or("").to_string();
                if !self.procs.contains_key(&m.pid) {
                    journal::push(trf!(
                        "G920 force feedback opened by {exe} (pid {}) for P{}",
                        "Retour de force G920 ouvert par {exe} (pid {}) pour J{}",
                        m.pid,
                        slot + 1
                    ));
                    if m.value as usize >= SLOTS {
                        journal::push(trf!("  device not recognized: {text}", "  périphérique non reconnu : {text}"));
                    }
                    self.procs.insert(m.pid, Process { exe, downloads: 0, handle: open_process(m.pid) });
                }
            }
            msg::BYE => {
                self.free_where(|k| k.0 == m.pid && k.1 == m.driver, out);
                self.drivers.remove(&(m.pid, m.driver));
            }
            msg::DOWNLOAD => self.download(m, key, auto_start, default_slot, out),
            msg::START => {
                if let Some(p) = self.effects.get_mut(&key) {
                    p.armed = true;
                    let op = if m.value & DIES_SOLO != 0 { vjoy::EFF_SOLO } else { vjoy::EFF_START };
                    out.push((p.slot, Ffb::Op { index: p.index, op }));
                }
            }
            msg::STOP => {
                if let Some(p) = self.effects.get_mut(&key) {
                    p.armed = false;
                    out.push((p.slot, Ffb::Op { index: p.index, op: EFF_STOP }));
                }
            }
            msg::DESTROY => self.free(key, out),
            msg::COMMAND => {
                let slot = self.slot_of(m, default_slot);
                match m.value {
                    DISFFC_RESET => self.free_where(|k| k.0 == m.pid && k.1 == m.driver, out),
                    DISFFC_STOPALL => {
                        for (k, p) in self.effects.iter_mut() {
                            if k.0 == m.pid && k.1 == m.driver {
                                p.armed = false;
                                out.push((p.slot, Ffb::Op { index: p.index, op: EFF_STOP }));
                            }
                        }
                    }
                    DISFFC_PAUSE => out.push((slot, Ffb::Control(vjoy::CTRL_DEVPAUSE))),
                    DISFFC_CONTINUE => out.push((slot, Ffb::Control(vjoy::CTRL_DEVCONT))),
                    DISFFC_SETACTUATORSON => out.push((slot, Ffb::Control(vjoy::CTRL_ENACT))),
                    DISFFC_SETACTUATORSOFF => out.push((slot, Ffb::Control(vjoy::CTRL_DISACT))),
                    _ => {}
                }
            }
            msg::GAIN => {
                let slot = self.slot_of(m, default_slot);
                out.push((slot, Ffb::Gain((m.value.min(10000) * 255 / 10000) as u8)));
            }
            _ => {}
        }
    }

    fn download(&mut self, m: &Msg, key: Key, auto_start: bool, default_slot: usize, out: &mut Vec<(usize, Ffb)>) {
        let slot = self.slot_of(m, default_slot);
        if !self.effects.contains_key(&key) {
            let Some(index) = self.alloc(slot) else {
                journal::push(trf!("G920 force feedback: too many effects, one ignored", "Retour de force G920 : trop d'effets, un ignoré"));
                return;
            };
            self.effects.insert(key, Placed { slot, index, armed: false });
        }
        let downloads = self.procs.get_mut(&m.pid).map(|p| {
            p.downloads += 1;
            p.downloads
        });
        let p = self.effects.get_mut(&key).expect("effet placé");
        let index = p.index;
        let duration_ms = (m.duration_us != shm::INFINITE && m.duration_us != 0).then(|| (m.duration_us / 1000).max(1));
        out.push((slot, Ffb::Effect {
            index,
            kind: m.effect_type,
            gain: (m.gain.min(10000) * 255 / 10000) as u8,
            duration_ms,
            direction_x: m.direction_x,
        }));
        let t = m.effect_type;
        let magnitude = match t {
            kind::CONSTANT => {
                out.push((slot, Ffb::Constant { index, magnitude: m.p[0] }));
                m.p[0]
            }
            kind::RAMP => {
                out.push((slot, Ffb::Ramp { index, start: m.p[0], end: m.p[1] }));
                m.p[0].abs().max(m.p[1].abs())
            }
            k if kind::is_periodic(k) => {
                out.push((slot, Ffb::Period {
                    index,
                    magnitude: m.p[0],
                    offset: m.p[1],
                    period_ms: (m.p[3].max(0) as u32 / 1000).max(1),
                    phase: m.p[2].max(0) as u32,
                }));
                m.p[0].abs().max(m.p[1].abs())
            }
            k if kind::is_condition(k) => {
                out.push((slot, Ffb::Condition {
                    index,
                    is_y: false,
                    center: m.p[0],
                    pos_coeff: m.p[1],
                    neg_coeff: m.p[2],
                    pos_sat: m.p[3],
                    neg_sat: m.p[4],
                    deadband: m.p[5],
                }));
                1
            }
            _ => 0,
        };
        // Sans enveloppe, une enveloppe nulle n'a aucun effet (efface une ancienne).
        let env = if m.has_envelope != 0 { m.env } else { [0; 4] };
        out.push((slot, Ffb::Envelope {
            index,
            attack_level: env[0],
            attack_ms: env[1].max(0) as u32 / 1000,
            fade_level: env[2],
            fade_ms: env[3].max(0) as u32 / 1000,
        }));

        let is_new = m.value != 0;
        let start = if m.flags & DIEP_START != 0 {
            true
        } else if auto_start && !p.armed {
            if kind::is_condition(t) {
                true
            } else {
                magnitude != 0 && (!is_new || downloads.unwrap_or(0) > BOOT_DOWNLOADS)
            }
        } else {
            false
        };
        if start {
            p.armed = true;
            out.push((slot, Ffb::Op { index, op: vjoy::EFF_START }));
        }
    }

    fn drop_dead_processes(&mut self, out: &mut Vec<(usize, Ffb)>) {
        let dead: Vec<u32> = self.procs.iter().filter(|(_, p)| !process_alive(p.handle)).map(|(&pid, _)| pid).collect();
        for pid in dead {
            if let Some(p) = self.procs.remove(&pid) {
                journal::push(trf!("G920 force feedback: {} closed, its effects stopped", "Retour de force G920 : {} fermé, ses effets sont arrêtés", p.exe));
                close_process(p.handle);
            }
            self.free_where(|k| k.0 == pid, out);
            self.drivers.retain(|k, _| k.0 != pid);
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        for p in self.procs.values() {
            close_process(p.handle);
        }
    }
}

/// Arrêt d'un effet (`EFF_STOP` de vJoy).
const EFF_STOP: u32 = 3;

fn open_process(pid: u32) -> Option<isize> {
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE};
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid) };
    (!h.is_null()).then_some(h as isize)
}

/// Processus encore en vie ? Sans poignée (accès refusé), on le suppose vivant : ses effets
/// partiront avec son message de fermeture du pilote.
fn process_alive(h: Option<isize>) -> bool {
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    match h {
        Some(h) => (unsafe { WaitForSingleObject(h as _, 0) }) != WAIT_OBJECT_0,
        None => true,
    }
}

fn close_process(h: Option<isize>) {
    if let Some(h) = h {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(h as _) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hôte sur une zone de test (sans mémoire partagée Windows).
    fn host() -> (Vec<u64>, shm::Ring, Host) {
        let mut v = vec![0u64; shm::size() / 8 + 1];
        let ring = unsafe { shm::Ring::from_raw(v.as_mut_ptr() as *mut u8) };
        ring.init_if_needed();
        (v, ring, Host::on(ring))
    }

    impl Host {
        fn on(ring: shm::Ring) -> Host {
            Host {
                _mapping: None,
                reader: shm::Reader::new(ring),
                effects: HashMap::new(),
                drivers: HashMap::new(),
                procs: HashMap::new(),
                used: [[false; LAST_INDEX as usize + 1]; SLOTS],
                last_check: Instant::now(),
                buf: Vec::new(),
                lost_reported: 0,
            }
        }
    }

    fn download(handle: u32, t: u32, p0: i32, flags: u32, new: bool) -> Msg {
        Msg { kind: msg::DOWNLOAD, pid: 42, driver: 1, handle, effect_type: t, flags, value: new as u32, p: [p0, 0, 0, 0, 0, 0], ..Default::default() }
    }

    fn ops(out: &[(usize, Ffb)]) -> Vec<Ffb> {
        out.iter().map(|(_, f)| *f).filter(|f| matches!(f, Ffb::Op { .. } | Ffb::Free(_))).collect()
    }

    #[test]
    fn download_start_stop_destroy() {
        let (_b, ring, mut h) = host();
        ring.push(&Msg { kind: msg::HELLO, pid: 42, driver: 1, value: 1, ..Default::default() });
        ring.push(&download(7, kind::CONSTANT, -5000, 0x3FF, true));
        let out = h.poll(true, 0);
        assert!(out.iter().all(|(s, _)| *s == 1), "volant J2 d'après le pilote");
        assert!(out.iter().any(|(_, f)| *f == Ffb::Constant { index: 1, magnitude: -5000 }));
        assert!(ops(&out).is_empty(), "première création : pas de démarrage automatique");
        ring.push(&Msg { kind: msg::START, pid: 42, driver: 1, handle: 7, value2: 1, ..Default::default() });
        ring.push(&Msg { kind: msg::STOP, pid: 42, driver: 1, handle: 7, ..Default::default() });
        ring.push(&Msg { kind: msg::DESTROY, pid: 42, driver: 1, handle: 7, ..Default::default() });
        let out = h.poll(true, 0);
        assert_eq!(ops(&out), [Ffb::Op { index: 1, op: vjoy::EFF_START }, Ffb::Op { index: 1, op: EFF_STOP }, Ffb::Free(1)]);
    }

    #[test]
    fn auto_start_rules() {
        let (_b, ring, mut h) = host();
        // Condition : jouée dès la création.
        ring.push(&download(1, kind::SPRING, 0, 0x3FF, true));
        // Constante mise à jour par réglages seuls (NFS Unbound) : démarrée.
        ring.push(&download(2, kind::CONSTANT, 0, 0x3FF, true));
        ring.push(&download(2, kind::CONSTANT, 3000, 0x100, false));
        // Démarrage demandé dans le téléchargement.
        ring.push(&download(3, kind::SINE, 5000, 0x3FF | DIEP_START, true));
        let out = h.poll(true, 0);
        assert_eq!(
            ops(&out),
            [Ffb::Op { index: 1, op: vjoy::EFF_START }, Ffb::Op { index: 2, op: vjoy::EFF_START }, Ffb::Op { index: 3, op: vjoy::EFF_START }]
        );
        // Sans démarrage automatique : seulement le démarrage demandé.
        let (_b, ring, mut h) = host();
        ring.push(&download(1, kind::SPRING, 0, 0x3FF, true));
        ring.push(&download(2, kind::CONSTANT, 3000, 0x100, false));
        ring.push(&download(3, kind::SINE, 5000, 0x3FF | DIEP_START, true));
        let out = h.poll(false, 0);
        assert_eq!(ops(&out), [Ffb::Op { index: 3, op: vjoy::EFF_START }]);
    }

    #[test]
    fn closing_the_driver_frees_its_effects() {
        let (_b, ring, mut h) = host();
        ring.push(&download(1, kind::SPRING, 0, 0x3FF, true));
        ring.push(&download(2, kind::DAMPER, 0, 0x3FF, true));
        ring.push(&Msg { kind: msg::BYE, pid: 42, driver: 1, ..Default::default() });
        let out = h.poll(true, 0);
        let mut freed: Vec<Ffb> = ops(&out).into_iter().filter(|f| matches!(f, Ffb::Free(_))).collect();
        freed.sort_by_key(|f| if let Ffb::Free(i) = f { *i } else { 0 });
        assert_eq!(freed, [Ffb::Free(1), Ffb::Free(2)]);
        // Index rendus : le suivant reprend 1.
        ring.push(&download(9, kind::SPRING, 0, 0x3FF, true));
        let out = h.poll(true, 0);
        assert!(out.iter().any(|(_, f)| matches!(f, Ffb::Effect { index: 1, .. })));
    }

    #[test]
    fn units_are_converted() {
        let (_b, ring, mut h) = host();
        let mut m = download(1, kind::SINE, 6000, 0x3FF | DIEP_START, true);
        m.p = [6000, -1000, 9000, 250_000, 0, 0];
        m.duration_us = 2_000_000;
        m.gain = 5000;
        m.has_envelope = 1;
        m.env = [0, 100_000, 2000, 300_000];
        ring.push(&m);
        let out = h.poll(true, 0);
        let f: Vec<Ffb> = out.into_iter().map(|(_, f)| f).collect();
        assert!(f.contains(&Ffb::Effect { index: 1, kind: kind::SINE, gain: 127, duration_ms: Some(2000), direction_x: 1.0 }));
        assert!(f.contains(&Ffb::Period { index: 1, magnitude: 6000, offset: -1000, period_ms: 250, phase: 9000 }));
        assert!(f.contains(&Ffb::Envelope { index: 1, attack_level: 0, attack_ms: 100, fade_level: 2000, fade_ms: 300 }));
    }
}
