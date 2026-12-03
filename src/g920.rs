//! Logitech G920 virtuel : descripteur HID authentique, rapport d'entrée au format réel et
//! imitation minimale de HID++ 2.0 (retour de force, plage de rotation).
//!
//! Le descripteur authentique, la disposition du rapport d'entrée et la logique HID++ sont
//! repris de SteeringWheelEmulator (© 2026 Obert Kong, licence non commerciale, voir
//! NOTICE.md), portés de C# vers Rust et adaptés : les effets HID++ sont traduits en paquets
//! [`Ffb`] pour la même traduction vers le volant que vJoy et PID, et la plage annoncée est
//! celle du volant réel (270° par défaut).

use crate::vjoy::{self, Ffb};

pub const VENDOR_ID: u16 = 0x046D;
pub const PRODUCT_ID: u16 = 0xC262;
/// bcdDevice d'un vrai G920 (96.01). Avec cette révision dans l'identifiant matériel, l'INF
/// du filtre G HUB (logi_joy_hid) ne s'attache pas au périphérique virtuel.
pub const VERSION: u16 = 0x9601;

/// Identifiant matériel donné au G920 virtuel. Avec la révision, ses collections deviennent
/// `HID\VID_046D&PID_C262&REV_9601&Col01`… Sans lui, le framework de Microsoft annonce aussi
/// `HID\VID_046D&PID_C262&Col01`, exactement ce que reconnaît le pilote de G HUB (logi_joy_hid) :
/// son filtre s'attacherait au G920 virtuel et avalerait le retour de force HID++
/// (constaté par SteeringWheelEmulator).
pub const HARDWARE_ID: &str = r"HID\VID_046D&PID_C262&REV_9601";

/// Nom montré pour les collections du G920 virtuel.
pub const DISPLAY_NAME: &str = "Logitech G920 Driving Force Racing Wheel USB";

/// Le nom de produit HID est donné par le framework de Microsoft (« Microsoft HID VHF Driver »)
/// et ne peut pas être changé. On donne au moins aux collections du G920 virtuel le nom d'un
/// vrai G920 (FriendlyName, DeviceDesc), lu par le Gestionnaire de périphériques et les API qui
/// lisent la description du périphérique. Les collections apparaissent un peu après la création
/// du périphérique : essais pendant 10 s, dans un fil à part.
pub fn name_nodes_later() {
    std::thread::spawn(|| {
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(500));
            if crate::rootdrv::set_names("VID_046D&PID_C262&REV_9601&COL01", DISPLAY_NAME) > 0 {
                return;
            }
        }
    });
}

/// Descripteur HID authentique d'un G920 (168 octets) : collection joystick (rapport 1),
/// puis deux collections HID++ (rapports 0x11 et 0x12, page vendeur 0xFF43).
#[rustfmt::skip]
const REAL_DESCRIPTOR: [u8; 168] = [
    0x05, 0x01, 0x09, 0x04, 0xA1, 0x01, 0xA1, 0x02, 0x85, 0x01, 0x15, 0x00, 0x25, 0x07, 0x35, 0x00,
    0x46, 0x3B, 0x01, 0x65, 0x14, 0x09, 0x39, 0x75, 0x04, 0x95, 0x01, 0x81, 0x42, 0x65, 0x00, 0x25,
    0x01, 0x45, 0x01, 0x05, 0x09, 0x19, 0x01, 0x29, 0x13, 0x75, 0x01, 0x95, 0x13, 0x81, 0x02, 0x95,
    0x01, 0x81, 0x01, 0x27, 0xFF, 0xFF, 0x00, 0x00, 0x47, 0xFF, 0xFF, 0x00, 0x00, 0x05, 0x01, 0x09,
    0x30, 0x75, 0x10, 0x95, 0x01, 0x81, 0x02, 0x26, 0xFF, 0x00, 0x46, 0xFF, 0x00, 0x09, 0x31, 0x09,
    0x32, 0x09, 0x35, 0x75, 0x08, 0x95, 0x03, 0x81, 0x02, 0x25, 0x01, 0x45, 0x01, 0x06, 0x09, 0xFF,
    0x19, 0x01, 0x29, 0x03, 0x75, 0x01, 0x95, 0x03, 0x81, 0x02, 0x95, 0x05, 0x81, 0x01, 0xC0, 0xC0,
    0x06, 0x43, 0xFF, 0x0A, 0x02, 0x06, 0xA1, 0x01, 0x85, 0x11, 0x75, 0x08, 0x95, 0x13, 0x15, 0x00,
    0x26, 0xFF, 0x00, 0x09, 0x02, 0x81, 0x00, 0x09, 0x02, 0x91, 0x00, 0xC0, 0x06, 0x43, 0xFF, 0x0A,
    0x04, 0x06, 0xA1, 0x01, 0x85, 0x12, 0x75, 0x08, 0x95, 0x3F, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x09,
    0x04, 0x81, 0x00, 0x09, 0x04, 0x91, 0x00, 0xC0,
];

/// Descripteur du G920 virtuel : celui d'un vrai G920, tel quel. Le retour de force des jeux
/// DirectInput passe par notre pilote d'effets OEM (DLL `x360wheel_ffb_oem`, inscrite pour
/// `VID_046D&PID_C262`), comme chez Logitech ; HID++ reste disponible pour les applications
/// qui pilotent le volant directement.
pub fn descriptor() -> Vec<u8> {
    REAL_DESCRIPTOR.to_vec()
}

/// Identifiant de conteneur propre à chaque G920 virtuel (un par joueur), au format mémoire
/// d'un GUID : {7A3E2C10-0920-46D0-C262-0000000000NN}, NN = joueur.
pub fn container_id(slot: usize) -> [u8; 16] {
    let mut g = [0u8; 16];
    g[0..4].copy_from_slice(&0x7A3E_2C10u32.to_le_bytes());
    g[4..6].copy_from_slice(&0x0920u16.to_le_bytes());
    g[6..8].copy_from_slice(&0x46D0u16.to_le_bytes());
    g[8..10].copy_from_slice(&[0xC2, 0x62]);
    g[15] = slot as u8 + 1;
    g
}


/// Rapport d'entrée 1 d'un vrai G920 (10 octets, identifiant compris) : croix (4 bits) + 19
/// boutons, X 16 bits (0-65535, centre 32768), pédales 8 bits inversées (0xFF relâchée).
pub fn input_report(steering: f32, throttle: f32, brake: f32, clutch: f32, buttons: u32, hat: Option<u8>) -> [u8; 10] {
    let mut r = [0u8; 10];
    r[0] = 0x01;
    let hat = hat.map(|h| h & 0x07).unwrap_or(0x0F) as u32;
    let packed = hat | ((buttons & 0x7FFFF) << 4);
    r[1..4].copy_from_slice(&packed.to_le_bytes()[..3]);
    let x = ((steering.clamp(-1.0, 1.0) + 1.0) * 0.5 * 65535.0).round() as u16;
    r[4..6].copy_from_slice(&x.to_le_bytes());
    let pedal = |v: f32| 255 - (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    r[6] = pedal(throttle);
    r[7] = pedal(brake);
    r[8] = pedal(clutch);
    r[9] = 0x07;
    r
}

/// Boutons d'un vrai G920 (bit = numéro DirectInput - 1) : A, B, X, Y, RB, LB, View, Menu,
/// LS, RS, puis Xbox en bouton 11.
pub fn buttons_from_wheel(b: u16) -> u32 {
    use crate::protocol::button as w;
    let map: [(u16, u32); 11] = [
        (w::A, 0),
        (w::B, 1),
        (w::X, 2),
        (w::Y, 3),
        (w::RB, 4),
        (w::LB, 5),
        (w::BACK, 6),
        (w::START, 7),
        (w::LS, 8),
        (w::RS, 9),
        (w::GUIDE, 10),
    ];
    map.iter().filter(|(bit, _)| b & bit != 0).fold(0, |acc, (_, n)| acc | 1 << n)
}

// ------------------------------------------------------------------------------- HID++ 2.0

pub const REPORT_LONG: u8 = 0x11;
pub const REPORT_VERY_LONG: u8 = 0x12;
const LONG_LEN: usize = 20;
const VERY_LONG_LEN: usize = 64;

const FEATURE_ROOT: u16 = 0x0000;
const FEATURE_SET: u16 = 0x0001;
const FEATURE_FFB: u16 = 0x8123;
const INDEX_ROOT: u8 = 0;
const INDEX_SET: u8 = 1;
const INDEX_FFB: u8 = 2;

const FN_GET_INFO: u8 = 0x00;
const FN_RESET_ALL: u8 = 0x01;
const FN_DOWNLOAD: u8 = 0x02;
const FN_SET_STATE: u8 = 0x03;
const FN_DESTROY: u8 = 0x04;
const FN_GET_APERTURE: u8 = 0x05;
const FN_SET_APERTURE: u8 = 0x06;
const FN_GET_GAIN: u8 = 0x07;
const FN_SET_GAIN: u8 = 0x08;

const HPP_CONSTANT: u8 = 0x00;
const HPP_SPRING: u8 = 0x06;
const HPP_DAMPER: u8 = 0x07;
const HPP_FRICTION: u8 = 0x08;
const HPP_INERTIA: u8 = 0x09;
const HPP_SINE: u8 = 0x01;
const HPP_SQUARE: u8 = 0x02;
const HPP_TRIANGLE: u8 = 0x03;
const HPP_SAW_UP: u8 = 0x04;
const HPP_SAW_DOWN: u8 = 0x05;
const HPP_RAMP: u8 = 0x0A;
const STATE_PLAY: u8 = 0x02;

const SLOTS: u8 = 8; // dont 1 réservé
/// Index des effets HID++ dans l'état de jeu, séparés de ceux de PID (1 à 40).
const INDEX_BASE: u8 = 100;

pub struct Hidpp {
    /// Plage de rotation annoncée, en degrés (celle du vrai volant).
    aperture: u16,
    /// Type de chaque emplacement utilisé (1 à 7).
    slots: [Option<u8>; SLOTS as usize],
    gain: u16,
}

fn be16(p: &[u8], i: usize) -> i32 {
    p.get(i..i + 2).map(|b| i16::from_be_bytes([b[0], b[1]]) as i32).unwrap_or(0)
}

fn ube16(p: &[u8], i: usize) -> u16 {
    p.get(i..i + 2).map(|b| u16::from_be_bytes([b[0], b[1]])).unwrap_or(0)
}

/// ±32767 HID++ vers l'échelle vJoy (±10000) de la traduction des effets.
fn scale(v: i32) -> i32 {
    (v as i64 * 10000 / 32767) as i32
}

impl Hidpp {
    pub fn new(aperture: u16) -> Hidpp {
        Hidpp { aperture, slots: [None; SLOTS as usize], gain: 0xFFFF }
    }

    /// Requête HID++ reçue (identifiant 0x11 ou 0x12 en tête). Renvoie la réponse à envoyer
    /// en rapport d'entrée, et les paquets de retour de force qui en découlent.
    pub fn handle(&mut self, data: &[u8]) -> Option<(Vec<u8>, Vec<Ffb>)> {
        let report_id = *data.first()?;
        if report_id != REPORT_LONG && report_id != REPORT_VERY_LONG {
            return None;
        }
        let p = &data[1..];
        if p.len() < 3 {
            return None;
        }
        let (device, feature, func_sw) = (p[0], p[1], p[2]);
        let function = func_sw >> 4;
        let params = &p[3..];
        let mut ffb = Vec::new();
        let mut reply_id = REPORT_LONG;
        let reply: Vec<u8> = match feature {
            INDEX_ROOT if function == 0 => match ube16(params, 0) {
                FEATURE_ROOT => vec![INDEX_ROOT, 0x00, 0x02],
                FEATURE_SET => vec![INDEX_SET, 0x00, 0x01],
                FEATURE_FFB => vec![INDEX_FFB, 0x00, 0x01],
                _ => vec![0, 0, 0],
            },
            // getProtocolVersion : HID++ 4.2, renvoie l'octet de ping.
            INDEX_ROOT => vec![0x04, 0x02, params.get(2).copied().unwrap_or(0)],
            INDEX_SET if function == 0 => vec![3],
            INDEX_SET if function == 1 => match params.first().copied().unwrap_or(0) {
                0 => vec![0x00, 0x00, 0x00, 0x02],
                1 => vec![0x00, 0x01, 0x00, 0x01],
                2 => vec![0x81, 0x23, 0x00, 0x01],
                _ => vec![0, 0, 0, 0],
            },
            INDEX_FFB => match function {
                FN_GET_INFO => vec![SLOTS, 0x00, 0x01],
                FN_RESET_ALL => {
                    self.slots = [None; SLOTS as usize];
                    ffb.push(Ffb::Control(vjoy::CTRL_DEVRST));
                    vec![]
                }
                FN_DOWNLOAD => {
                    if params.len() > LONG_LEN - 4 {
                        reply_id = REPORT_VERY_LONG;
                    }
                    let slot = self.download(params, &mut ffb);
                    vec![slot]
                }
                FN_SET_STATE => {
                    let slot = params.first().copied().unwrap_or(0);
                    let op = if params.get(1).copied() == Some(STATE_PLAY) { vjoy::EFF_START } else { 3 };
                    let targets: Vec<u8> = if slot == 0 {
                        (1..SLOTS).filter(|&s| self.slots[s as usize].is_some()).collect()
                    } else {
                        vec![slot]
                    };
                    for s in targets {
                        ffb.push(Ffb::Op { index: INDEX_BASE + s, op });
                    }
                    vec![]
                }
                FN_DESTROY => {
                    let slot = params.first().copied().unwrap_or(0);
                    if (1..SLOTS).contains(&slot) {
                        self.slots[slot as usize] = None;
                        ffb.push(Ffb::Free(INDEX_BASE + slot));
                    }
                    vec![]
                }
                // La plage annoncée est toujours celle du vrai volant : une demande de 900°
                // ne peut pas être tenue, le jeu relit 270° et s'y adapte s'il en tient compte.
                FN_GET_APERTURE | FN_SET_APERTURE => self.aperture.to_be_bytes().to_vec(),
                FN_GET_GAIN => {
                    let g = self.gain.to_be_bytes();
                    vec![g[0], g[1], 0, 0]
                }
                FN_SET_GAIN => {
                    self.gain = ube16(params, 0);
                    ffb.push(Ffb::Gain((self.gain >> 8) as u8));
                    vec![]
                }
                _ => vec![],
            },
            // Fonction inconnue : réponse vide, mieux tolérée qu'une erreur par certains hôtes.
            _ => vec![],
        };
        let len = if reply_id == REPORT_VERY_LONG { VERY_LONG_LEN } else { LONG_LEN };
        let mut out = vec![0u8; len];
        out[0] = reply_id;
        out[1] = device;
        out[2] = feature;
        out[3] = func_sw;
        let n = reply.len().min(len - 4);
        out[4..4 + n].copy_from_slice(&reply[..n]);
        Some((out, ffb))
    }

    /// Téléchargement d'un effet (format du pilote Linux hid-logitech-hidpp) : emplacement,
    /// type | démarrage auto (0x80), durée, délai, puis paramètres selon le type (gros-boutiste).
    fn download(&mut self, p: &[u8], ffb: &mut Vec<Ffb>) -> u8 {
        let requested = p.first().copied().unwrap_or(0);
        let kind = p.get(1).map(|t| t & 0x7F).unwrap_or(HPP_CONSTANT);
        let autostart = p.get(1).is_some_and(|t| t & 0x80 != 0);
        let mut slot = if (1..SLOTS).contains(&requested) {
            requested
        } else {
            // Mise à jour en direct : un effet du même type déjà chargé est réutilisé.
            (1..SLOTS)
                .find(|&s| self.slots[s as usize] == Some(kind))
                .or_else(|| (1..SLOTS).find(|&s| self.slots[s as usize].is_none()))
                .unwrap_or(1)
        };
        if slot == 0 {
            slot = 1;
        }
        let was_loaded = self.slots[slot as usize].is_some();
        self.slots[slot as usize] = Some(kind);
        let index = INDEX_BASE + slot;
        let duration = ube16(p, 2);
        let duration_ms = (duration != 0 && duration != 0xFFFF).then_some(duration as u32);
        // Enveloppe HID++ : niveau sur 8 bits (niveau Linux >> 7), durée en ms sur 16 bits.
        let envelope = |at: usize| Ffb::Envelope {
            index,
            attack_level: p.get(at).copied().unwrap_or(0) as i32 * 10000 / 255,
            attack_ms: ube16(p, at + 1) as u32,
            fade_level: p.get(at + 3).copied().unwrap_or(0) as i32 * 10000 / 255,
            fade_ms: ube16(p, at + 4) as u32,
        };
        // Saturation et zone morte : valeur Linux 16 bits non signée >> 1.
        let half = |at: usize| (ube16(p, at) as i64 * 10000 / 32767) as i32;
        let play = match kind {
            HPP_CONSTANT => {
                let force = be16(p, 6);
                ffb.push(Ffb::Effect { index, kind: vjoy::ET_CONST, gain: 255, duration_ms, direction_x: 1.0 });
                ffb.push(Ffb::Constant { index, magnitude: scale(force) });
                ffb.push(envelope(8));
                // Beaucoup de jeux chargent une force sans jamais envoyer « jouer ».
                autostart || was_loaded || force != 0
            }
            HPP_RAMP => {
                ffb.push(Ffb::Effect { index, kind: vjoy::ET_RAMP, gain: 255, duration_ms, direction_x: 1.0 });
                ffb.push(Ffb::Ramp { index, start: scale(be16(p, 6)), end: scale(be16(p, 8)) });
                ffb.push(envelope(10));
                autostart || was_loaded
            }
            HPP_SINE..=HPP_SAW_DOWN => {
                let k = match kind {
                    HPP_SINE => vjoy::ET_SINE,
                    HPP_SQUARE => vjoy::ET_SQUARE,
                    HPP_TRIANGLE => vjoy::ET_TRIANGLE,
                    HPP_SAW_UP => vjoy::ET_SAW_UP,
                    _ => vjoy::ET_SAW_DOWN,
                };
                ffb.push(Ffb::Effect { index, kind: k, gain: 255, duration_ms, direction_x: 1.0 });
                ffb.push(Ffb::Period {
                    index,
                    magnitude: scale(be16(p, 6)),
                    offset: scale(be16(p, 8)),
                    period_ms: ube16(p, 10) as u32,
                    // Phase Linux : 0 à 0xFFFF pour une période.
                    phase: ube16(p, 12) as u32 * 36000 / 65536,
                });
                ffb.push(envelope(14));
                autostart || was_loaded
            }
            HPP_SPRING | HPP_DAMPER | HPP_FRICTION | HPP_INERTIA => {
                let k = match kind {
                    HPP_SPRING => vjoy::ET_SPRING,
                    HPP_DAMPER => vjoy::ET_DAMPER,
                    HPP_FRICTION => vjoy::ET_FRICTION,
                    _ => vjoy::ET_INERTIA,
                };
                ffb.push(Ffb::Effect { index, kind: k, gain: 255, duration_ms, direction_x: 1.0 });
                // Gauche = côté négatif, droite = côté positif.
                ffb.push(Ffb::Condition {
                    index,
                    is_y: false,
                    center: scale(be16(p, 12)),
                    pos_coeff: scale(be16(p, 14)),
                    neg_coeff: scale(be16(p, 8)),
                    pos_sat: half(16),
                    neg_sat: half(6),
                    deadband: half(10),
                });
                // Les conditions sont actives dès leur chargement.
                true
            }
            _ => return slot,
        };
        if play {
            ffb.push(Ffb::Op { index, op: vjoy::EFF_START });
        }
        slot
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_is_the_real_one() {
        assert_well_formed(&REAL_DESCRIPTOR);
        assert_eq!(descriptor(), REAL_DESCRIPTOR);
    }

    #[test]
    fn input_report_layout() {
        let r = input_report(0.0, 1.0, 0.0, 0.0, buttons_from_wheel(crate::protocol::button::A), None);
        assert_eq!(r[1] & 0x0F, 0x0F); // croix au neutre
        assert_eq!(r[1] >> 4, 0x01); // bouton 1
        assert_eq!(u16::from_le_bytes([r[4], r[5]]), 32768);
        assert_eq!((r[6], r[7]), (0x00, 0xFF)); // accélérateur à fond, frein relâché
    }

    pub fn assert_well_formed(desc: &[u8]) {
        let mut i = 0;
        let mut depth = 0i32;
        while i < desc.len() {
            let prefix = desc[i];
            let size = match prefix & 0x03 {
                3 => 4,
                n => n as usize,
            };
            match prefix & 0xFC {
                0xA0 => depth += 1,
                0xC0 => depth -= 1,
                _ => {}
            }
            assert!(depth >= 0, "fin de collection en trop à l'octet {i}");
            i += 1 + size;
        }
        assert_eq!(i, desc.len(), "dernier élément tronqué");
        assert_eq!(depth, 0, "collection non fermée");
    }

    #[test]
    fn hidpp_handshake_and_aperture() {
        let mut h = Hidpp::new(270);
        // Root.getFeature(0x8123) → index 2.
        let (r, _) = h.handle(&[0x11, 0xFF, 0x00, 0x0A, 0x81, 0x23]).unwrap();
        assert_eq!(r[4], INDEX_FFB);
        // FFB.setAperture(900) puis réponse 270.
        let (r, _) = h.handle(&[0x11, 0xFF, INDEX_FFB, 0x6A, 0x03, 0x84]).unwrap();
        assert_eq!(u16::from_be_bytes([r[4], r[5]]), 270);
    }

    #[test]
    fn hidpp_constant_force() {
        let mut h = Hidpp::new(270);
        let mut req = vec![0x12, 0xFF, INDEX_FFB, 0x2A, 0x00, 0x80 | HPP_CONSTANT, 0, 0, 0, 0];
        req.extend_from_slice(&(-16384i16).to_be_bytes());
        req.resize(64, 0);
        let (r, ffb) = h.handle(&req).unwrap();
        assert_eq!(r[0], REPORT_VERY_LONG);
        assert_eq!(r[4], 1); // emplacement 1
        assert!(ffb.contains(&Ffb::Constant { index: INDEX_BASE + 1, magnitude: -5000 }));
        assert!(ffb.contains(&Ffb::Op { index: INDEX_BASE + 1, op: vjoy::EFF_START }));
    }

    /// Paramètres d'un téléchargement HID++ (après emplacement, type, durée, délai).
    fn download(kind: u8, duration: u16, params: &[u8]) -> Vec<Ffb> {
        let mut h = Hidpp::new(270);
        let mut req = vec![0x12, 0xFF, INDEX_FFB, 0x2A, 0x00, 0x80 | kind];
        req.extend_from_slice(&duration.to_be_bytes());
        req.extend_from_slice(&[0, 0]);
        req.extend_from_slice(params);
        req.resize(64, 0);
        h.handle(&req).unwrap().1
    }

    #[test]
    fn hidpp_periodic_is_fully_decoded() {
        // Sinus : magnitude 16384, décalage -3277, période 250 ms, phase 1/4, attaque 50 % en 100 ms.
        let mut p = Vec::new();
        p.extend_from_slice(&16384i16.to_be_bytes());
        p.extend_from_slice(&(-3277i16).to_be_bytes());
        p.extend_from_slice(&250u16.to_be_bytes());
        p.extend_from_slice(&0x4000u16.to_be_bytes());
        p.extend_from_slice(&[0x80, 0x00, 0x64, 0x00, 0x00, 0x00]);
        let ffb = download(HPP_SINE, 2000, &p);
        let i = INDEX_BASE + 1;
        assert!(ffb.contains(&Ffb::Effect { index: i, kind: vjoy::ET_SINE, gain: 255, duration_ms: Some(2000), direction_x: 1.0 }));
        assert!(ffb.contains(&Ffb::Period { index: i, magnitude: 5000, offset: -1000, period_ms: 250, phase: 9000 }));
        assert!(ffb.contains(&Ffb::Envelope { index: i, attack_level: 5019, attack_ms: 100, fade_level: 0, fade_ms: 0 }));
        assert!(ffb.contains(&Ffb::Op { index: i, op: vjoy::EFF_START }));
    }

    #[test]
    fn hidpp_ramp_and_condition_limits() {
        let mut p = Vec::new();
        p.extend_from_slice(&(-32767i16).to_be_bytes());
        p.extend_from_slice(&32767i16.to_be_bytes());
        let ffb = download(HPP_RAMP, 1000, &p);
        assert!(ffb.contains(&Ffb::Ramp { index: INDEX_BASE + 1, start: -10000, end: 10000 }));

        // Ressort : saturation gauche 50 %, coefficient gauche 100 %, zone morte 10 %, centre 0,
        // coefficient droit 50 %, saturation droite 100 %.
        let mut p = Vec::new();
        for v in [16384u16, 32767, 3277, 0, 16384, 32767] {
            p.extend_from_slice(&v.to_be_bytes());
        }
        let ffb = download(HPP_SPRING, 0xFFFF, &p);
        assert!(ffb.contains(&Ffb::Condition {
            index: INDEX_BASE + 1,
            is_y: false,
            center: 0,
            pos_coeff: 5000,
            neg_coeff: 10000,
            pos_sat: 10000,
            neg_sat: 5000,
            deadband: 1000,
        }));
    }
}
