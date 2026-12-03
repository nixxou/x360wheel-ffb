//! Vérification des pilotes et de la configuration nécessaires.

use crate::receiver;
use crate::vjoy;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Ok,
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone)]
pub struct Check {
    pub level: Level,
    pub title: String,
    pub detail: String,
    /// Que faire si ça ne va pas.
    pub hint: String,
}

fn check(level: Level, title: &str, detail: impl Into<String>, hint: &str) -> Check {
    Check { level, title: title.to_string(), detail: detail.into(), hint: hint.to_string() }
}

fn service_installed(name: &str) -> Option<String> {
    let hklm = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
    let key = hklm.open_subkey(format!("SYSTEM\\CurrentControlSet\\Services\\{name}")).ok()?;
    let path: String = key.get_value("ImagePath").unwrap_or_default();
    Some(path)
}

/// `receiver_in_use` : le pont tient déjà le récepteur (on ne le rouvre pas).
pub fn run(receiver_in_use: bool) -> Vec<Check> {
    let mut checks = Vec::new();

    // --- Récepteur ---
    match receiver::find() {
        None => checks.push(check(
            Level::Error,
            "Récepteur sans fil",
            "aucun récepteur Xbox 360 (045e:0719, 0291 ou 02a9) trouvé",
            "Branchez le récepteur. S'il est branché, son pilote n'est peut-être pas lisible : réinstallez WinUSB avec Zadig.",
        )),
        Some((_, info)) => {
            let ids = format!("{:04x}:{:04x}", info.vendor_id, info.product_id);
            match info.driver.as_deref() {
                Some(d) if d.eq_ignore_ascii_case("winusb") => checks.push(check(
                    Level::Ok,
                    "Récepteur sans fil",
                    format!("{ids}, pilote WinUSB"),
                    "",
                )),
                other => checks.push(check(
                    Level::Error,
                    "Récepteur sans fil",
                    format!("{ids}, pilote {}", other.unwrap_or("inconnu")),
                    "Installez WinUSB sur le récepteur avec Zadig (Options > List All Devices). \
                     Les manettes 360 sans fil ne passeront alors plus par XInput.",
                )),
            }
            if receiver_in_use {
                checks.push(check(Level::Ok, "Accès au récepteur", "ouvert par le pont", ""));
            }
        }
    }

    // --- vJoy ---
    let vj = match vjoy::get() {
        Ok(v) => {
            checks.push(check(Level::Ok, "vJoy installé", vjoy::dll_path().display().to_string(), ""));
            Some(v)
        }
        Err(e) => {
            checks.push(check(
                Level::Error,
                "vJoy installé",
                e,
                "Installez vJoy 2.2.2.0 (BrunnerInnovation, version signée) : \
                 github.com/BrunnerInnovation/vJoy/releases",
            ));
            None
        }
    };
    if let Some(vj) = vj {
        if vj.enabled() {
            checks.push(check(Level::Ok, "vJoy activé", "", ""));
        } else {
            checks.push(check(Level::Error, "vJoy activé", "vJoy est désactivé", "Cochez « Enable vJoy » dans Configure vJoy."));
        }
        let (ok, dll, drv) = vj.driver_match();
        checks.push(if ok {
            check(Level::Ok, "Versions DLL / pilote vJoy", format!("{dll:x} / {drv:x}"), "")
        } else {
            check(
                Level::Error,
                "Versions DLL / pilote vJoy",
                format!("DLL {dll:x}, pilote {drv:x} : différentes"),
                "Réinstallez vJoy pour que la DLL et le pilote viennent de la même version.",
            )
        });
        if !vj.ffb_capable() {
            checks.push(check(Level::Error, "Retour de force vJoy", "le pilote vJoy ne gère pas le retour de force", "Installez vJoy 2.2.x."));
        }

        let caps = vj.caps(1);
        if !caps.exists {
            checks.push(check(
                Level::Error,
                "Périphérique vJoy 1",
                "absent",
                "Dans Configure vJoy, créez le périphérique 1 avec les axes X, Y, Z, 16 boutons, 1 POV « 4 Directions » et tous les effets.",
            ));
        } else {
            let missing: Vec<&str> = ["X", "Y", "Z"]
                .iter()
                .zip(caps.axes.iter())
                .filter(|(_, ok)| !**ok)
                .map(|(n, _)| *n)
                .collect();
            checks.push(if missing.is_empty() {
                check(Level::Ok, "vJoy 1 : axes", "X (volant), Y, Z (pédales)", "")
            } else {
                check(Level::Error, "vJoy 1 : axes", format!("manquants : {}", missing.join(", ")), "Cochez X, Y et Z dans Configure vJoy.")
            });
            checks.push(if caps.buttons >= 11 {
                check(Level::Ok, "vJoy 1 : boutons", format!("{}", caps.buttons), "")
            } else {
                check(Level::Warning, "vJoy 1 : boutons", format!("{} (11 nécessaires)", caps.buttons), "Mettez au moins 11 boutons (16 conseillés).")
            });
            checks.push(if caps.disc_povs >= 1 {
                check(Level::Ok, "vJoy 1 : croix directionnelle", "POV discret", "")
            } else {
                check(Level::Warning, "vJoy 1 : croix directionnelle", "aucun POV discret", "Choisissez 1 POV en mode « 4 Directions ».")
            });
            let missing: Vec<&str> = caps.effects.iter().filter(|(_, ok)| !ok).map(|(n, _)| *n).collect();
            checks.push(if !caps.ffb {
                check(Level::Error, "vJoy 1 : effets", "retour de force désactivé", "Cochez « Enable Effects » et tous les effets.")
            } else if missing.is_empty() {
                check(Level::Ok, "vJoy 1 : effets", "tous déclarés", "")
            } else {
                let level = if missing.contains(&"constante") { Level::Error } else { Level::Warning };
                check(level, "vJoy 1 : effets", format!("non déclarés : {}", missing.join(", ")), "Cochez tous les effets dans Configure vJoy.")
            });
            if caps.status == vjoy::STAT_BUSY {
                let mine = caps.owner_pid as u32 == std::process::id();
                if !mine {
                    checks.push(check(
                        Level::Error,
                        "vJoy 1 : disponibilité",
                        format!("utilisé par un autre programme (processus {})", caps.owner_pid),
                        "Fermez l'autre programme qui alimente vJoy (ancien pont Python, feeder…).",
                    ));
                }
            }
        }
        for rid in 2..=4u32 {
            if vj.caps(rid).exists {
                checks.push(check(Level::Info, &format!("Périphérique vJoy {rid}"), format!("présent : volant J{rid} possible"), ""));
            }
        }
    }

    // --- Pilotes complémentaires ---
    checks.push(match service_installed("HidHide") {
        Some(_) => check(Level::Ok, "HidHide", "installé : peut cacher des périphériques aux jeux", ""),
        None => check(
            Level::Info,
            "HidHide",
            "absent (facultatif)",
            "Utile si un jeu voit des contrôleurs en double : github.com/nefarius/HidHide",
        ),
    });
    checks.push(match service_installed("ViGEmBus") {
        Some(_) => check(Level::Info, "ViGEmBus", "installé (prévu pour la vibration XInput)", ""),
        None => check(Level::Info, "ViGEmBus", "absent (facultatif)", ""),
    });
    checks
}
