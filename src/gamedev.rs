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
    /// Boutons bruts du volant (protocol::button), pour les périphériques à disposition fixe.
    pub raw_buttons: u16,
    /// Pédales 0 à 1 après zone morte, avant inversion et combinaison.
    pub throttle: f32,
    pub brake: f32,
}

pub trait GameDevice: Send {
    /// Description courte (« recopié sur vJoy 11 »…).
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

/// G920 virtuel : périphérique WinUHid `046D:C262` au descripteur authentique, avec retour
/// de force PID (jeux DirectInput) et HID++ (applications qui pilotent un G920 directement).
struct G920Device {
    dev: crate::winuhid::Device,
    slot: usize,
    last: std::sync::Mutex<[u8; 10]>,
}

impl G920Device {
    fn open(slot: usize, ffb: FfbSink, rotation: u16) -> Result<G920Device, String> {
        let mut pid = crate::pid::PidDevice::default();
        let mut hidpp = crate::g920::Hidpp::new(rotation);
        let mut seen = 0u64;
        let handler: crate::winuhid::Handler = Box::new(move |req| {
            use crate::winuhid::{Reply, Request};
            // Les 40 premières requêtes, puis une sur 2000, dans le journal (diagnostic).
            seen += 1;
            if seen <= 40 || seen % 2000 == 0 {
                let (kind, bytes): (&str, &[u8]) = match &req {
                    Request::Write(d) => ("write", d),
                    Request::SetFeature(d) => ("set feature", d),
                    Request::GetFeature(_) => ("get feature", &[]),
                };
                let head: Vec<String> = bytes.iter().take(12).map(|b| format!("{b:02x}")).collect();
                let id = if let Request::GetFeature(id) = &req { format!(" id {id:02x}") } else { String::new() };
                crate::journal::push(format!("G920 P{} #{seen} {kind}{id} {}", slot + 1, head.join(" ")));
            }
            match req {
                Request::Write(d) => {
                    if let Some((reply, packets)) = hidpp.handle(d) {
                        for p in packets {
                            ffb(p);
                        }
                        return Reply::AckThenInput(reply);
                    }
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
        match crate::g920::register_name() {
            Ok(true) => crate::journal::push(tr!("G920 name registered for DirectInput", "Nom du G920 enregistré pour DirectInput")),
            Ok(false) => {}
            Err(e) => crate::journal::push(trf!("G920 name not registered: {e}", "Nom du G920 non enregistré : {e}")),
        }
        let descriptor = crate::g920::descriptor();
        let dev = crate::winuhid::Device::create(
            &crate::winuhid::Config {
                vendor_id: crate::g920::VENDOR_ID,
                product_id: crate::g920::PRODUCT_ID,
                version: crate::g920::VERSION,
                descriptor: &descriptor,
                instance_id: &instance,
                container_id: crate::g920::container_id(slot),
            },
            handler,
        )?;
        crate::journal::push(trf!("Virtual G920 P{} created", "G920 virtuel J{} créé", slot + 1));
        Ok(G920Device { dev, slot, last: std::sync::Mutex::new([0; 10]) })
    }

    fn report(o: &Output) -> [u8; 10] {
        // Croix 8 directions de la HID : 0 haut, 2 droite, 4 bas, 6 gauche.
        let hat = (o.pov >= 0).then_some((o.pov * 2) as u8);
        // Disposition et inversion des pédales d'un vrai G920 : les réglages d'ordre des
        // boutons et de pédales combinées ne s'appliquent pas à ce périphérique.
        crate::g920::input_report(o.steering, o.throttle, o.brake, 0.0, crate::g920::buttons_from_wheel(o.raw_buttons), hat)
    }
}

impl Drop for G920Device {
    fn drop(&mut self) {
        crate::journal::push(trf!("Virtual G920 P{} removed", "G920 virtuel J{} supprimé", self.slot + 1));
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
pub fn open(kind: Kind, slot: usize, ffb: FfbSink, rotation: u16) -> Result<Box<dyn GameDevice>, String> {
    match kind {
        Kind::Vjoy => {
            let rid = vjoy::device_for_slot(slot);
            let dev = vjoy::get().and_then(|vj| vjoy::Device::acquire(vj, rid))?;
            Ok(Box::new(VjoyDevice(dev)))
        }
        Kind::G920 => Ok(Box::new(G920Device::open(slot, ffb, rotation)?)),
    }
}
