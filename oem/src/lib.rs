//! Retour de force du G920 virtuel par un pilote d'effets DirectInput « OEM », comme le fait
//! Logitech pour un vrai G920 (et SteeringWheelEmulator pour son volant virtuel) :
//!
//! - `driver` : la DLL COM (`IDirectInputEffectDriver`) que DirectInput charge **dans le
//!   processus du jeu** pour `VID_046D&PID_C262`. Elle ne calcule rien : elle tient la liste
//!   des effets pour répondre au jeu (état, poignées) et pousse chaque appel dans la file.
//! - `shm` : la file en mémoire partagée entre la DLL (plusieurs processus, sans jamais
//!   attendre) et l'application, qui traduit les effets pour le volant.

pub mod shm;

#[cfg(windows)]
mod driver;

/// CLSID du pilote d'effets, à inscrire dans `OEMForceFeedback\CLSID`.
pub const CLSID_STR: &str = "{7A3B0F11-3C6E-4D52-9F1A-1E5C0B6D4A81}";
pub const CLSID: windows_sys::core::GUID = windows_sys::core::GUID::from_u128(0x7a3b0f11_3c6e_4d52_9f1a_1e5c0b6d4a81);

/// Nom du fichier de la DLL.
pub const DLL_NAME: &str = "x360wheel_ffb_oem.dll";

/// Types d'effets déclarés à DirectInput (`dwEffectId` des attributs d'effet), numérotés comme
/// les effets vJoy de l'application : DirectInput nous redonne ce numéro à chaque téléchargement.
pub mod kind {
    pub const CONSTANT: u32 = 1;
    pub const RAMP: u32 = 2;
    pub const SQUARE: u32 = 3;
    pub const SINE: u32 = 4;
    pub const TRIANGLE: u32 = 5;
    pub const SAW_UP: u32 = 6;
    pub const SAW_DOWN: u32 = 7;
    pub const SPRING: u32 = 8;
    pub const DAMPER: u32 = 9;
    pub const INERTIA: u32 = 10;
    pub const FRICTION: u32 = 11;

    /// Numéro d'effet tel que DirectInput nous le donne : le nôtre (1-11), ou celui qu'il a
    /// inscrit lui-même pour un périphérique HID PID (page 0x0F et usage de l'effet, par ex.
    /// `0x000F0026` pour la force constante), resté dans le registre de l'utilisateur.
    pub fn normalize(id: u32) -> u32 {
        if (1..=FRICTION).contains(&id) {
            return id;
        }
        match id & 0xFFFF {
            0x26 => CONSTANT,
            0x27 => RAMP,
            0x30 => SQUARE,
            0x31 => SINE,
            0x32 => TRIANGLE,
            0x33 => SAW_UP,
            0x34 => SAW_DOWN,
            0x40 => SPRING,
            0x41 => DAMPER,
            0x42 => INERTIA,
            0x43 => FRICTION,
            _ => 0,
        }
    }

    pub fn is_periodic(k: u32) -> bool {
        (SQUARE..=SAW_DOWN).contains(&k)
    }

    pub fn is_condition(k: u32) -> bool {
        (SPRING..=FRICTION).contains(&k)
    }
}
