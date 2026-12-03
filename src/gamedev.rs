//! Périphérique que voient les jeux : interface commune à vJoy et au futur G920 virtuel
//! (voir docs/virtual-g920.md). Le côté récepteur et la traduction des effets ne dépendent
//! pas de ce choix.

use serde::{Deserialize, Serialize};

use crate::vjoy;
use crate::{tr, trf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Kind {
    /// Volant DirectInput générique fourni par vJoy (identifiant vJoy).
    #[default]
    Vjoy,
    /// Périphérique virtuel WinUHid qui se présente comme un Logitech G920 (en préparation).
    G920,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Vjoy => "vJoy",
            Kind::G920 => tr!("Virtual Logitech G920", "Logitech G920 virtuel"),
        }
    }

    pub fn available(self) -> bool {
        true
    }
}

/// État des commandes à présenter au jeu, déjà transformé par les réglages.
#[derive(Debug, Clone, Copy, Default)]
pub struct Output {
    /// -1 (gauche) à 1 (droite).
    pub steering: f32,
    /// 0 à 1.
    pub axis_y: f32,
    /// 0 à 1.
    pub axis_z: f32,
    /// Boutons 1 à 11, dans l'ordre choisi par les réglages.
    pub buttons: [bool; 11],
    /// -1 neutre, 0 haut, 1 droite, 2 bas, 3 gauche.
    pub pov: i32,
}

pub trait GameDevice: Send {
    /// Description courte (« recopié sur vJoy 1 »…).
    fn description(&self) -> String;
    fn send(&self, o: &Output);
    /// Tout au neutre (volant déconnecté).
    fn reset(&self);
}

struct VjoyDevice(vjoy::Device);

impl GameDevice for VjoyDevice {
    fn description(&self) -> String {
        trf!("mirrored to vJoy {}", "recopié sur vJoy {}", self.0.rid)
    }

    fn send(&self, o: &Output) {
        let d = &self.0;
        d.axis(vjoy::HID_X, vjoy::scale(o.steering, -1.0, 1.0));
        d.axis(vjoy::HID_Y, vjoy::scale(o.axis_y, 0.0, 1.0));
        d.axis(vjoy::HID_Z, vjoy::scale(o.axis_z, 0.0, 1.0));
        for (i, pressed) in o.buttons.iter().enumerate() {
            d.button(i as u8 + 1, *pressed);
        }
        d.pov(o.pov);
    }

    fn reset(&self) {
        self.0.reset();
    }
}

/// G920 virtuel : périphérique WinUHid `046D:C262` avec retour de force PID.
struct G920Device {
    dev: crate::winuhid::Device,
    slot: usize,
    last: std::sync::Mutex<[u8; 12]>,
}

/// Révision matérielle annoncée (comme le projet SteeringWheelEmulator, une révision qui ne
/// correspond à aucun G920 réel, pour que le filtre de G HUB ne s'attache pas au périphérique).
const G920_VERSION: u16 = 0x9601;

impl G920Device {
    fn open(slot: usize, ffb: FfbSink) -> Result<G920Device, String> {
        let mut pid = crate::pid::PidDevice::default();
        let handler: crate::winuhid::Handler = Box::new(move |req| {
            use crate::winuhid::{Reply, Request};
            match req {
                Request::Write(d) => {
                    for p in pid.output(d) {
                        ffb(p);
                    }
                    Reply::Ack(true)
                }
                Request::SetFeature(d) => Reply::Ack(pid.set_feature(d)),
                Request::GetFeature(id) => match pid.get_feature(id) {
                    Some(d) => Reply::Data(d),
                    None => Reply::Ack(false),
                },
            }
        });
        let instance = format!("x360wheel-ffb-P{}", slot + 1);
        let dev = crate::winuhid::Device::create(
            &crate::winuhid::Config {
                vendor_id: 0x046D,
                product_id: 0xC262,
                version: G920_VERSION,
                descriptor: crate::pid::DESCRIPTOR,
                instance_id: &instance,
            },
            handler,
        )?;
        Ok(G920Device { dev, slot, last: std::sync::Mutex::new([0; 12]) })
    }

    fn report(o: &Output) -> [u8; 12] {
        let mut buttons = 0u16;
        for (i, pressed) in o.buttons.iter().enumerate() {
            if *pressed {
                buttons |= 1 << i;
            }
        }
        // Croix 8 directions de la HID : 0 haut, 2 droite, 4 bas, 6 gauche.
        let hat = (o.pov >= 0).then_some((o.pov * 2) as u8);
        let signed = |v: f32| (v.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        let pedal = |v: f32| signed(v.clamp(0.0, 1.0) * 2.0 - 1.0);
        crate::pid::input_report(buttons, hat, signed(o.steering), pedal(o.axis_y), pedal(o.axis_z), -32767)
    }
}

impl GameDevice for G920Device {
    fn description(&self) -> String {
        trf!("mirrored to virtual G920 P{}", "recopié sur le G920 virtuel J{}", self.slot + 1)
    }

    fn send(&self, o: &Output) {
        let r = Self::report(o);
        let mut last = self.last.lock().unwrap();
        if *last != r && self.dev.submit(&r) {
            *last = r;
        }
    }

    fn reset(&self) {
        self.send(&Output { pov: -1, ..Default::default() });
    }
}

/// Reçoit les paquets de retour de force envoyés par le jeu au périphérique.
pub type FfbSink = std::sync::Arc<dyn Fn(vjoy::Ffb) + Send + Sync>;

/// Ouvre le périphérique de jeu du volant `slot` (0 à 3). Pour vJoy, les effets arrivent par
/// la fonction de rappel globale de vJoy ; pour le G920 virtuel, par `ffb`.
pub fn open(kind: Kind, slot: usize, ffb: FfbSink) -> Result<Box<dyn GameDevice>, String> {
    match kind {
        Kind::Vjoy => {
            let rid = slot as u32 + 1;
            let dev = vjoy::get().and_then(|vj| vjoy::Device::acquire(vj, rid))?;
            Ok(Box::new(VjoyDevice(dev)))
        }
        Kind::G920 => Ok(Box::new(G920Device::open(slot, ffb)?)),
    }
}
