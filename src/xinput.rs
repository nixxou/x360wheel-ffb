//! Sortie XInput facultative : en plus du périphérique de jeu (vJoy ou G920 virtuel), le volant
//! apparaît comme une manette Xbox 360 filaire, créée par le pilote ViGEmBus (Nefarius,
//! licence BSD-3, signé, à installer à part).
//!
//! Disposition d'origine du volant en XInput : direction sur le stick gauche (X), accélérateur
//! sur la gâchette droite, frein sur la gâchette gauche, boutons et croix identiques (le volant
//! utilise déjà les bits XInput). ViGEmBus ne présente que le sous-type « manette » : un jeu
//! qui reconnaît le sous-type « volant » ne le verra pas comme tel. La vibration demandée par le
//! jeu à cette manette est relevée (`rumble`) ; le moteur la rend au volant si l'option est active.

use std::sync::{Arc, Mutex};

use vigem_client::{Client, TargetId, XButtons, XGamepad, Xbox360Wired};

use crate::gamedev::Output;
use crate::{tr, trf};

pub struct Pad {
    target: Mutex<Xbox360Wired<Client>>,
    last: Mutex<Option<XGamepad>>,
    /// Dernière vibration demandée : (moteur grave, moteur aigu), 0-255.
    rumble: Arc<Mutex<(u8, u8)>>,
    listener: Option<std::thread::JoinHandle<()>>,
    slot: usize,
}

impl Pad {
    pub fn open(slot: usize) -> Result<Pad, String> {
        let client = Client::connect().map_err(|e| {
            trf!("ViGEmBus not available ({e:?}): install ViGEmBus", "ViGEmBus indisponible ({e:?}) : installez ViGEmBus")
        })?;
        let mut target = Xbox360Wired::new(client, TargetId::XBOX360_WIRED);
        target.plugin().map_err(|e| trf!("XInput controller not created: {e:?}", "manette XInput non créée : {e:?}"))?;
        target.wait_ready().map_err(|e| trf!("XInput controller not ready: {e:?}", "manette XInput pas prête : {e:?}"))?;
        let rumble = Arc::new(Mutex::new((0, 0)));
        let listener = match target.request_notification() {
            Ok(req) => {
                let r = rumble.clone();
                Some(req.spawn_thread(move |_, n| *r.lock().unwrap() = (n.large_motor, n.small_motor)))
            }
            Err(e) => {
                crate::journal::push(trf!("P{}: XInput vibration not received ({e:?})", "J{} : vibration XInput non reçue ({e:?})", slot + 1));
                None
            }
        };
        crate::journal::push(trf!("P{}: XInput controller created", "J{} : manette XInput créée", slot + 1));
        Ok(Pad { target: Mutex::new(target), last: Mutex::new(None), rumble, listener, slot })
    }

    /// Vibration demandée par le jeu : (moteur grave, moteur aigu), 0-1.
    pub fn rumble(&self) -> (f32, f32) {
        let (large, small) = *self.rumble.lock().unwrap();
        (large as f32 / 255.0, small as f32 / 255.0)
    }

    pub fn description(&self) -> String {
        tr!("XInput controller", "manette XInput").to_string()
    }

    pub fn send(&self, o: &Output) {
        let pad = XGamepad {
            buttons: XButtons(o.raw_buttons),
            left_trigger: (o.brake.clamp(0.0, 1.0) * 255.0).round() as u8,
            right_trigger: (o.throttle.clamp(0.0, 1.0) * 255.0).round() as u8,
            thumb_lx: (o.steering.clamp(-1.0, 1.0) * 32767.0).round() as i16,
            ..Default::default()
        };
        let mut last = self.last.lock().unwrap();
        if last.as_ref() == Some(&pad) {
            return;
        }
        if self.target.lock().unwrap().update(&pad).is_ok() {
            *last = Some(pad);
        }
    }

    pub fn reset(&self) {
        self.send(&Output { pov: -1, ..Default::default() });
    }
}

impl Drop for Pad {
    fn drop(&mut self) {
        // Débrancher la manette interrompt l'attente du fil de vibration, qui se termine.
        let _ = self.target.lock().unwrap().unplug();
        if let Some(t) = self.listener.take() {
            let _ = t.join();
        }
        crate::journal::push(trf!("P{}: XInput controller removed", "J{} : manette XInput supprimée", self.slot + 1));
    }
}

/// ViGEmBus installé (le bus répond). Vérifié au plus toutes les 2 s (appelé par l'interface).
pub fn available() -> bool {
    static CACHE: Mutex<Option<(std::time::Instant, bool)>> = Mutex::new(None);
    let mut c = CACHE.lock().unwrap();
    match *c {
        Some((t, v)) if t.elapsed() < std::time::Duration::from_secs(2) => v,
        _ => {
            let v = Client::connect().is_ok();
            *c = Some((std::time::Instant::now(), v));
            v
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::Input::XboxController::{XInputGetState, XInputSetState, XINPUT_STATE, XINPUT_VIBRATION};

    /// Crée une vraie manette virtuelle (ViGEmBus requis) et la relit par XInput, comme un jeu.
    /// `cargo test -- --ignored xinput`
    #[test]
    #[ignore]
    fn pad_is_seen_by_xinput() {
        let pad = Pad::open(0).expect("ViGEmBus");
        let index = pad.target.lock().unwrap().get_user_index().expect("index");
        pad.send(&Output { steering: 0.5, throttle: 1.0, brake: 0.25, raw_buttons: crate::protocol::button::A | crate::protocol::button::UP, pov: -1, ..Default::default() });
        std::thread::sleep(std::time::Duration::from_millis(200));
        let mut st: XINPUT_STATE = unsafe { std::mem::zeroed() };
        assert_eq!(unsafe { XInputGetState(index, &mut st) }, 0);
        let g = st.Gamepad;
        println!("index {index}: lx {} rt {} lt {} buttons {:04x}", g.sThumbLX, g.bRightTrigger, g.bLeftTrigger, g.wButtons);
        assert_eq!(g.sThumbLX, 16384);
        assert_eq!(g.bRightTrigger, 255);
        assert_eq!(g.bLeftTrigger, 64);
        assert_eq!(g.wButtons, 0x1001);
        assert_eq!(pad.rumble(), (0.0, 0.0));
        // Vibration demandée comme par un jeu : grave 100 %, aigu 50 %.
        let vib = XINPUT_VIBRATION { wLeftMotorSpeed: 65535, wRightMotorSpeed: 32896 };
        assert_eq!(unsafe { XInputSetState(index, &vib) }, 0);
        std::thread::sleep(std::time::Duration::from_millis(200));
        println!("rumble {:?}", pad.rumble());
        assert_eq!(pad.rumble(), (1.0, 128.0 / 255.0));
        drop(pad);
    }
}
