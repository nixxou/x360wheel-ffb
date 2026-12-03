//! vJoy intégré : on fait ce que fait l'installateur officiel de vJoy 2.2.2, sans fenêtre.
//! Les fichiers signés de BrunnerInnovation (licence MIT, voir NOTICE.md) sont livrés avec
//! l'application dans le dossier `vjoy` :
//!
//! - `vjoy/driver/` : paquet de pilote signé (vjoy.inf, vjoy.cat, vjoy.sys…), installé tel quel ;
//! - `vjoy/x64/` : vJoyInterface.dll et vJoyConfig.exe, utilisés depuis ce dossier.

use std::path::{Path, PathBuf};

use crate::rootdrv::RootDriver;
use crate::tr;

/// Pilote vJoy avec retour de force (vjoy.inf de la 2.2.2) ; les identifiants commencent tous
/// par `ROOT\VID_1234&PID_`, avec ou sans retour de force.
const DRIVER: RootDriver = RootDriver {
    name: "vJoy",
    hardware_id: r"root\VID_1234&PID_BEAD&REV_0222",
    prefixes: &[r"ROOT\VID_1234&PID_"],
    sys: "vjoy.sys",
};

/// Dossier `vjoy` livré avec l'application (à côté de l'exécutable, ou third_party/vjoy du dépôt).
pub fn bundle_dir() -> Option<PathBuf> {
    crate::system::find_near_exe("vjoy/driver/vjoy.inf")
        .or_else(|| crate::system::find_near_exe("third_party/vjoy/driver/vjoy.inf"))
        .and_then(|inf| inf.parent()?.parent().map(Path::to_path_buf))
}

/// vJoyInterface.dll livrée, si présente.
pub fn bundled_dll() -> Option<PathBuf> {
    bundle_dir().map(|d| d.join("x64").join("vJoyInterface.dll")).filter(|p| p.exists())
}

/// Installe le pilote vJoy livré et crée le périphérique, s'il n'existe pas déjà.
pub fn install() -> Result<String, String> {
    let dir = bundle_dir().ok_or_else(|| tr!("bundled vJoy files not found (vjoy folder)", "fichiers vJoy livrés introuvables (dossier vjoy)").to_string())?;
    DRIVER.install(&dir.join("driver").join("vjoy.inf"))
}

/// Active ou désactive le périphérique vJoy (tous les vJoy disparaissent tant qu'il est désactivé).
pub fn set_enabled(enable: bool) -> crate::rootdrv::Toggle {
    DRIVER.set_enabled(enable)
}

/// Programmes qui ont vJoy ouvert (nom de l'exécutable), recherchés au plus 10 s.
pub fn holders() -> Option<Vec<String>> {
    let names = crate::rootdrv::pdo_names("VID_1234&PID_BEAD");
    if names.is_empty() {
        return Some(Vec::new());
    }
    crate::handles::holders(names, std::time::Duration::from_secs(10)).map(|v| v.into_iter().map(|(_, n)| n).collect())
}

/// Le périphérique vJoy est désactivé (None : absent).
pub fn is_disabled() -> Option<bool> {
    DRIVER.is_disabled()
}

/// Retire les périphériques vJoy et supprime le pilote du magasin de pilotes.
pub fn uninstall() -> Result<String, String> {
    DRIVER.uninstall()
}
