//! ViGEmBus intégré (manette XInput facultative) : le paquet de pilote signé de Nefarius
//! (licence BSD 3-Clause, voir NOTICE.md) est livré dans le dossier `vigembus/driver` et
//! installé comme le fait son installateur (périphérique racine `Nefarius\ViGEmBus\Gen1`).

use std::path::PathBuf;

use crate::rootdrv::RootDriver;
use crate::tr;

const DRIVER: RootDriver = RootDriver {
    name: "ViGEmBus",
    hardware_id: r"Nefarius\ViGEmBus\Gen1",
    // Ancien identifiant (avant la 1.17) compris.
    prefixes: &[r"NEFARIUS\VIGEMBUS\", r"ROOT\VIGEMBUS"],
    sys: "vigembus.sys",
};

/// ViGEmBus.inf livré (à côté de l'exécutable, ou third_party/vigembus du dépôt).
pub fn bundled_inf() -> Option<PathBuf> {
    crate::system::find_near_exe("vigembus/driver/ViGEmBus.inf").or_else(|| crate::system::find_near_exe("third_party/vigembus/driver/ViGEmBus.inf"))
}

pub fn install() -> Result<String, String> {
    let inf = bundled_inf().ok_or_else(|| tr!("bundled ViGEmBus files not found (vigembus folder)", "fichiers ViGEmBus livrés introuvables (dossier vigembus)").to_string())?;
    DRIVER.install(&inf)
}

pub fn uninstall() -> Result<String, String> {
    DRIVER.uninstall()
}
