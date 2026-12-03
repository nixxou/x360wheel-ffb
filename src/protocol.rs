//! Protocole du récepteur sans fil Xbox 360 et du volant (WRW01).
//!
//! Point de départ : notes de rétro-ingénierie du projet X360TrueWireless (docs/protocol.md),
//! sans reprise de son code. Les valeurs marquées « mesuré » ont été établies sur le matériel
//! le 2 et le 3 décembre 2026 (scripts du dossier `experiments/`).

/// Récepteurs connus : officiel, ancien modèle, clones.
pub const RECEIVER_IDS: [(u16, u16); 3] = [(0x045e, 0x0719), (0x045e, 0x0291), (0x045e, 0x02a9)];

pub const SLOTS: usize = 4;
pub const PACKET_LEN: usize = 12;

pub type Packet = [u8; PACKET_LEN];

pub fn ep_in(slot: usize) -> u8 {
    0x81 + 2 * slot as u8
}

pub fn ep_out(slot: usize) -> u8 {
    0x01 + 2 * slot as u8
}

pub fn interface(slot: usize) -> u8 {
    2 * slot as u8
}

fn raw(bytes: &[u8]) -> Packet {
    let mut p = [0u8; PACKET_LEN];
    p[..bytes.len()].copy_from_slice(bytes);
    p
}

/// Voyant joueur J1 à J4 (mesuré : sans lui, le volant ne transmet presque rien).
pub fn led(slot: usize) -> Packet {
    raw(&[0x00, 0x00, 0x08, 0x46 + slot as u8])
}

/// Paquet du canal de retour de force : `00 01 0f c0` + 8 octets.
pub fn ffb(payload: &[u8]) -> Packet {
    let mut p = raw(&[0x00, 0x01, 0x0f, 0xc0]);
    p[4..4 + payload.len()].copy_from_slice(payload);
    p
}

/// Commande « appareil » hors du canal de retour de force : `00 00 0b xx`.
pub fn device(value: u8) -> Packet {
    raw(&[0x00, 0x00, 0x0b, value])
}

/// Autocentrage (mesuré : `00 00 0b 10` le coupe, `00 00 0b 20` le rétablit).
pub const AUTOCENTER_OFF: u8 = 0x10;
pub const AUTOCENTER_ON: u8 = 0x20;
/// Arrête tous les effets du volant (commande globale 3, relevée par X360TrueWireless).
pub const STOP_ALL_EFFECTS: u8 = 0x03;
/// Gain global du volant, de 0x40 à 0x7f.
pub const DEVICE_GAIN_FULL: u8 = 0x7f;

/// Types d'effet du bloc de création.
pub const TYPE_CONSTANT: u8 = 0x01;
pub const TYPE_SPRING: u8 = 0x08;
pub const TYPE_DAMPER: u8 = 0x09;
pub const TYPE_INERTIA: u8 = 0x0a;
pub const TYPE_FRICTION: u8 = 0x0b;

/// Création d'un effet. Durée `ff` : environ 4,5 s (mesuré), relancée par le pont.
pub fn create(index: u8, kind: u8) -> Packet {
    ffb(&[0x02, index, 0x05, kind, 0xff, 0xff, 0x00, 0x01])
}

/// Enveloppe (obligatoire pour la force constante, zéros acceptés).
pub fn envelope_zero(index: u8) -> Packet {
    ffb(&[0x03, index])
}

/// Force constante, -127 (gauche) à 127 (droite).
pub fn constant(index: u8, force: i8) -> Packet {
    ffb(&[0x08, index, force as u8])
}

/// Bloc de conditions (ressort, amortisseur, inertie, friction), valeurs -127..127.
pub fn condition(index: u8, c: &ConditionBytes) -> Packet {
    ffb(&[
        0x04,
        index,
        c.center as u8,
        c.right_coeff as u8,
        c.left_coeff as u8,
        c.right_sat as u8,
        c.left_sat as u8,
        c.deadband as u8,
    ])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ConditionBytes {
    pub center: i8,
    pub right_coeff: i8,
    pub left_coeff: i8,
    pub right_sat: i8,
    pub left_sat: i8,
    pub deadband: i8,
}

/// Démarrer / arrêter un effet. Mesuré : un démarrage pendant la lecture ne relance pas
/// la durée ; il faut arrêter puis démarrer.
pub fn start(index: u8) -> Packet {
    ffb(&[0x0b, 0x08, 0x00, index])
}

/// Démarre `start_index` et arrête `stop_index` dans le même paquet (une action par octet
/// d'index : 2 = démarrer pour le premier, 1 = arrêter pour le second). Mesuré : relance sans
/// coupure ni doublement de la force.
pub fn swap(start_index: u8, stop_index: u8) -> Packet {
    ffb(&[0x0b, 0x18, 0x00, start_index, stop_index])
}

pub fn stop(index: u8) -> Packet {
    ffb(&[0x0b, 0x04, 0x00, index])
}

/// Vibration : premier octet moteur aigu, second moteur grave (mesuré).
pub fn rumble(high: u8, low: u8) -> Packet {
    ffb(&[0x00, high, low])
}

/// État des commandes du volant.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WheelState {
    /// -32768 (gauche) à 32767 (droite).
    pub steering: i16,
    pub brake: u8,
    pub throttle: u8,
    /// Octet 6 : croix, Start, Back, LS, RS. Octet 7 : LB, RB, Guide, A, B, X, Y.
    pub buttons: u16,
}

pub mod button {
    pub const UP: u16 = 0x0001;
    pub const DOWN: u16 = 0x0002;
    pub const LEFT: u16 = 0x0004;
    pub const RIGHT: u16 = 0x0008;
    pub const START: u16 = 0x0010;
    pub const BACK: u16 = 0x0020;
    pub const LS: u16 = 0x0040;
    pub const RS: u16 = 0x0080;
    pub const LB: u16 = 0x0100;
    pub const RB: u16 = 0x0200;
    pub const GUIDE: u16 = 0x0400;
    pub const A: u16 = 0x1000;
    pub const B: u16 = 0x2000;
    pub const X: u16 = 0x4000;
    pub const Y: u16 = 0x8000;

    pub const NAMES: [(u16, &str); 15] = [
        (A, "A"),
        (B, "B"),
        (X, "X"),
        (Y, "Y"),
        (LB, "LB"),
        (RB, "RB"),
        (START, "Start"),
        (BACK, "Back"),
        (GUIDE, "Guide"),
        (LS, "LS"),
        (RS, "RS"),
        (UP, "▲"),
        (DOWN, "▼"),
        (LEFT, "◀"),
        (RIGHT, "▶"),
    ];
}

/// Ce que contient un paquet reçu du récepteur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Incoming {
    /// `08 80` / `08 00`.
    Presence(bool),
    /// Rapport d'état `00 01 00 X0 .. 02` (mesuré : l'octet 3 varie, l'octet 5 vaut 02).
    State(WheelState),
    /// Accusé de réception `00 00 00 9S CC`, S = statut.
    Ack(u8),
    /// Réponse à une commande démarrer/arrêter (`0b`) : `00 00 00 aS CC`, S alterne 0 / 8
    /// (bit de séquence, d'après X360TrueWireless).
    OpAck,
    /// Liaison (re)faite : `00 0f …`.
    Link,
    /// Entrées non transmises : `00 f8 …` (le volant n'a pas de numéro de joueur).
    Unreported,
    /// Paquet de présence périodique `00 00 00 f0`.
    Heartbeat,
    Other,
}

pub fn parse(data: &[u8]) -> Incoming {
    if data.len() == 2 && data[0] == 0x08 {
        return Incoming::Presence(data[1] & 0x80 != 0);
    }
    if data.len() >= 12 && data[0..3] == [0x00, 0x01, 0x00] && data[5] == 0x02 {
        return Incoming::State(WheelState {
            steering: i16::from_le_bytes([data[10], data[11]]),
            brake: data[8],
            throttle: data[9],
            buttons: u16::from_le_bytes([data[6], data[7]]),
        });
    }
    if data.len() >= 4 && data[0..3] == [0x00, 0x00, 0x00] {
        if data[3] == 0xf0 {
            return Incoming::Heartbeat;
        }
        if data[3] & 0xf0 == 0x90 {
            return Incoming::Ack(data[3] & 0x0f);
        }
        if data[3] & 0xf0 == 0xa0 {
            return Incoming::OpAck;
        }
    }
    if data.len() >= 2 && data[0] == 0x00 {
        match data[1] {
            0x0f => return Incoming::Link,
            0xf8 => return Incoming::Unreported,
            _ => {}
        }
    }
    Incoming::Other
}

impl Incoming {
    /// Le paquet prouve qu'un périphérique est présent sur l'emplacement
    /// (on ne lui envoie pas de demande de présence : mesuré, elle efface son numéro de joueur).
    pub fn shows_presence(&self) -> bool {
        !matches!(self, Incoming::Presence(false) | Incoming::Other)
    }
}

pub fn ack_rejected(status: u8) -> bool {
    matches!(status, 0x4 | 0x5 | 0x8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets() {
        assert_eq!(led(0), [0, 0, 8, 0x46, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            create(1, TYPE_CONSTANT),
            [0, 1, 0x0f, 0xc0, 0x02, 0x01, 0x05, 0x01, 0xff, 0xff, 0x00, 0x01]
        );
        assert_eq!(constant(1, -60)[6], 0xc4);
        assert_eq!(rumble(0x80, 0x10)[5..7], [0x80, 0x10]);
        assert_eq!(device(AUTOCENTER_OFF)[..4], [0, 0, 0x0b, 0x10]);
    }

    #[test]
    fn op_ack() {
        assert_eq!(parse(&[0, 0, 0, 0xa0, 0xc0, 0, 0, 0, 0, 0, 0, 0]), Incoming::OpAck);
        assert_eq!(parse(&[0, 0, 0, 0xa8, 0xdf, 0, 0, 0, 0, 0, 0, 0]), Incoming::OpAck);
        assert_eq!(parse(&[0, 0, 0, 0x94, 0x12, 0, 0, 0, 0, 0, 0, 0]), Incoming::Ack(4));
    }

    #[test]
    fn parses_state_reports_with_varying_byte_3() {
        let mut d = [0u8; 29];
        d[..6].copy_from_slice(&[0x00, 0x01, 0x00, 0xa0, 0x00, 0x02]);
        d[7] = 0x10; // A
        d[8] = 12;
        d[9] = 200;
        d[10..12].copy_from_slice(&(-1234i16).to_le_bytes());
        let Incoming::State(s) = parse(&d) else { panic!() };
        assert_eq!(s.steering, -1234);
        assert_eq!((s.brake, s.throttle), (12, 200));
        assert_eq!(s.buttons, button::A);
    }

    #[test]
    fn parses_other_packets() {
        assert_eq!(parse(&[0x08, 0x80]), Incoming::Presence(true));
        assert_eq!(parse(&[0x08, 0x00]), Incoming::Presence(false));
        assert_eq!(parse(&[0, 0, 0, 0x91, 0xca]), Incoming::Ack(1));
        assert_eq!(parse(&[0, 0, 0, 0xf0, 0]), Incoming::Heartbeat);
        assert_eq!(parse(&[0, 0x0f, 0, 0xf0, 0xf0]), Incoming::Link);
        assert_eq!(parse(&[0, 0xf8, 2]), Incoming::Unreported);
    }
}
