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
        self == Kind::Vjoy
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

/// Ouvre le périphérique de jeu du volant `slot` (0 à 3).
pub fn open(kind: Kind, slot: usize) -> Result<Box<dyn GameDevice>, String> {
    match kind {
        Kind::Vjoy => {
            let rid = slot as u32 + 1;
            let dev = vjoy::get().and_then(|vj| vjoy::Device::acquire(vj, rid))?;
            Ok(Box::new(VjoyDevice(dev)))
        }
        Kind::G920 => Err(tr!(
            "the virtual G920 is not available yet: choose vJoy in the settings",
            "le G920 virtuel n'est pas encore disponible : choisissez vJoy dans les réglages"
        )
        .to_string()),
    }
}
