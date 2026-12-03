//! Vérification des pilotes : résumé pour la page d'accueil et liste détaillée.

use crate::receiver;
use crate::setup::VJOY_VERSION;
use crate::vjoy::{self, DeviceCaps};
use crate::{tr, trf};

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
    pub hint: String,
}

fn check(level: Level, title: &str, detail: impl Into<String>, hint: &str) -> Check {
    Check { level, title: title.to_string(), detail: detail.into(), hint: hint.to_string() }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiverState {
    Missing,
    WrongDriver,
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VjoyState {
    NotInstalled,
    Disabled,
    /// Installé mais pas la version 2.2.2 (ou DLL et pilote différents).
    WrongVersion,
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Vjoy1State {
    Unknown,
    Missing,
    Misconfigured,
    Busy,
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum G920State {
    /// WinUHid.dll absente (pas compilée : tools/build-winuhid.ps1).
    NotBuilt,
    /// Pilote WinUHid non installé.
    NotInstalled,
    /// Pilote installé, mais l'application n'a pas les droits administrateur.
    NeedsAdmin,
    Ready,
}

/// Résumé de l'installation, pour la page d'accueil.
#[derive(Debug, Clone)]
pub struct Overview {
    /// Sorties activées.
    pub outputs: crate::config::Outputs,
    /// Pilote ViGEmBus installé (manette XInput).
    pub vigem: bool,
    pub g920: G920State,
    pub g920_text: String,
    /// Le pilote WinUHid livré est plus récent que celui installé (réinstallation conseillée).
    pub winuhid_update: bool,
    /// Prérequis du G920 virtuel, vérifiés un par un pour l'affichage.
    pub winuhid_built: bool,
    pub winuhid_installed: bool,
    pub admin: bool,
    pub test_signing: bool,
    pub secure_boot: bool,
    /// Désinstalleur de vJoy trouvé (bouton « Désinstaller vJoy »).
    pub vjoy_uninstaller: bool,
    /// Périphériques vJoy des volants (11 à 14) qui existent.
    pub vjoy_existing: Vec<u32>,
    pub receiver: ReceiverState,
    pub receiver_text: String,
    pub vjoy: VjoyState,
    pub vjoy_text: String,
    pub vjoy1: Vjoy1State,
    pub vjoy1_text: String,
    pub details: Vec<Check>,
}

impl Overview {
    pub fn ready(&self) -> bool {
        self.receiver == ReceiverState::Ready && self.outputs.any() && self.vjoy_ready_if_on() && self.g920_ready_if_on() && self.xinput_ready_if_on()
    }

    pub fn vjoy_ready(&self) -> bool {
        self.vjoy == VjoyState::Ready && self.vjoy1 == Vjoy1State::Ready
    }

    fn vjoy_ready_if_on(&self) -> bool {
        !self.outputs.vjoy || self.vjoy_ready()
    }

    fn g920_ready_if_on(&self) -> bool {
        !self.outputs.g920 || self.g920 == G920State::Ready
    }

    fn xinput_ready_if_on(&self) -> bool {
        !self.outputs.xinput || self.vigem
    }
}

fn service_installed(name: &str) -> bool {
    let hklm = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
    hklm.open_subkey(format!("SYSTEM\\CurrentControlSet\\Services\\{name}")).is_ok()
}

/// Écarts entre vJoy 11 et la configuration attendue (vide si tout va bien).
pub fn vjoy1_problems(caps: &DeviceCaps) -> Vec<String> {
    let mut p = Vec::new();
    if !caps.exists {
        p.push(tr!("device does not exist", "le périphérique n'existe pas").to_string());
        return p;
    }
    let missing: Vec<&str> = ["X", "Y", "Z"].iter().zip(caps.axes.iter()).filter(|(_, ok)| !**ok).map(|(n, _)| *n).collect();
    if !missing.is_empty() {
        p.push(trf!("missing axes: {}", "axes manquants : {}", missing.join(", ")));
    }
    if caps.buttons < 11 {
        p.push(trf!("{} buttons (11 needed)", "{} boutons (11 nécessaires)", caps.buttons));
    }
    if caps.disc_povs < 1 {
        p.push(tr!("no 4-direction POV for the D-pad", "pas de POV 4 directions pour la croix").to_string());
    }
    if !caps.ffb {
        p.push(tr!("force feedback disabled", "retour de force désactivé").to_string());
    } else {
        let missing: Vec<&str> = caps.effects.iter().filter(|(_, ok)| !ok).map(|(n, _)| *n).collect();
        if !missing.is_empty() {
            p.push(trf!("effects not declared: {}", "effets non déclarés : {}", missing.join(", ")));
        }
    }
    p
}

/// Paquet de pilote vJoy présent dans le magasin de pilotes (DriverStore) ?
pub fn vjoy_driver_in_store() -> bool {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let store = std::path::Path::new(&windir).join("System32").join("DriverStore").join("FileRepository");
    std::fs::read_dir(store)
        .map(|it| it.flatten().any(|e| e.file_name().to_string_lossy().to_ascii_lowercase().starts_with("vjoy.inf_")))
        .unwrap_or(false)
}

fn winuhid_installed() -> bool {
    // Périphérique racine Root\WinUHid présent dans l'énumération des périphériques.
    let hklm = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
    let Ok(root) = hklm.open_subkey("SYSTEM\\CurrentControlSet\\Enum\\ROOT\\SYSTEM") else { return false };
    root.enum_keys().flatten().any(|k| {
        root.open_subkey(&k)
            .and_then(|d| d.get_value::<Vec<String>, _>("HardwareID"))
            .is_ok_and(|ids| ids.iter().any(|i| i.eq_ignore_ascii_case("Root\\WinUHid")))
    })
}

/// Pilote WinUHid installé différent de celui livré avec l'application (une nouvelle version
/// est disponible). On retrouve le paquet installé par le registre : périphérique Root\WinUHid,
/// sa clé de classe (InfPath : oemNN.inf), puis son dossier dans le magasin de pilotes ; et on
/// compare sa DLL à celle livrée. Faux si l'un des deux est introuvable.
pub fn winuhid_update_available() -> bool {
    let hklm = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
    let Some(bundled) = crate::system::find_near_exe("build/winuhid/WinUHidDriver.dll") else { return false };
    let Ok(root) = hklm.open_subkey(r"SYSTEM\CurrentControlSet\Enum\ROOT\SYSTEM") else { return false };
    let driver = root.enum_keys().flatten().find_map(|k| {
        let d = root.open_subkey(&k).ok()?;
        let ids: Vec<String> = d.get_value("HardwareID").ok()?;
        ids.iter().any(|i| i.eq_ignore_ascii_case(r"Root\WinUHid")).then(|| d.get_value::<String, _>("Driver").ok()).flatten()
    });
    let Some(driver) = driver else { return false };
    let Ok(inf) = hklm.open_subkey(format!(r"SYSTEM\CurrentControlSet\Control\Class\{driver}")).and_then(|k| k.get_value::<String, _>("InfPath")) else { return false };
    let Ok(pkgs) = hklm.open_subkey(format!(r"SYSTEM\DriverDatabase\DriverInfFiles\{inf}")).and_then(|k| k.get_value::<Vec<String>, _>("")) else { return false };
    let Some(pkg) = pkgs.first() else { return false };
    let windir = std::env::var_os("SystemRoot").map(std::path::PathBuf::from).unwrap_or_else(|| r"C:\Windows".into());
    let installed = windir.join(r"System32\DriverStore\FileRepository").join(pkg).join("WinUHidDriver.dll");
    match (std::fs::read(&installed), std::fs::read(&bundled)) {
        (Ok(a), Ok(b)) => a != b,
        _ => false,
    }
}

fn g920_status() -> (G920State, String) {
    if crate::winuhid::dll_candidates().iter().all(|p| !p.exists()) {
        return (
            G920State::NotBuilt,
            tr!("WinUHid.dll not found: build it with tools/build-winuhid.ps1.", "WinUHid.dll introuvable : compilez-la avec tools/build-winuhid.ps1.").to_string(),
        );
    }
    if winuhid_installed() && !crate::system::is_elevated() {
        return (
            G920State::NeedsAdmin,
            tr!(
                "WinUHid is installed, but the application is not running as administrator: restart it as administrator.",
                "WinUHid est installé, mais l'application ne tourne pas en administrateur : relancez-la en administrateur."
            )
            .to_string(),
        );
    }
    match crate::winuhid::driver_version() {
        Ok(v) => (G920State::Ready, trf!("WinUHid driver ready (interface {v}).", "Pilote WinUHid prêt (interface {v}).")),
        Err(_) if !winuhid_installed() => (G920State::NotInstalled, tr!("WinUHid driver not installed.", "Pilote WinUHid non installé.").to_string()),
        Err(_) => (
            G920State::NeedsAdmin,
            tr!(
                "WinUHid is installed, but only administrators can use it: restart the application as administrator.",
                "WinUHid est installé, mais seuls les administrateurs peuvent l'utiliser : relancez l'application en administrateur."
            )
            .to_string(),
        ),
    }
}

/// `receiver_in_use` : le pont tient déjà le récepteur. `outputs` : sorties activées.
pub fn run(receiver_in_use: bool, outputs: crate::config::Outputs) -> Overview {
    let mut details = Vec::new();

    // --- Récepteur ---
    let (receiver, receiver_text) = match receiver::find() {
        None => {
            details.push(check(
                Level::Error,
                tr!("Wireless receiver", "Récepteur sans fil"),
                tr!("no Xbox 360 wireless receiver found", "aucun récepteur Xbox 360 sans fil trouvé"),
                tr!(
                    "Plug in the receiver. If it is plugged in, its driver may hide it: install WinUSB.",
                    "Branchez le récepteur. S'il est branché, son pilote le cache peut-être : installez WinUSB."
                ),
            ));
            (ReceiverState::Missing, tr!("Not found. Plug in the wireless receiver.", "Introuvable. Branchez le récepteur sans fil.").to_string())
        }
        Some((_, info)) => {
            let ids = format!("{:04x}:{:04x}", info.vendor_id, info.product_id);
            let driver = info.driver.clone().unwrap_or_else(|| tr!("unknown", "inconnu").to_string());
            if driver.eq_ignore_ascii_case("winusb") {
                details.push(check(Level::Ok, tr!("Wireless receiver", "Récepteur sans fil"), trf!("{ids}, WinUSB driver", "{ids}, pilote WinUSB"), ""));
                if receiver_in_use {
                    details.push(check(Level::Ok, tr!("Receiver access", "Accès au récepteur"), tr!("opened by the bridge", "ouvert par le pont"), ""));
                }
                (ReceiverState::Ready, trf!("Found ({ids}) with the WinUSB driver.", "Trouvé ({ids}) avec le pilote WinUSB."))
            } else {
                details.push(check(
                    Level::Error,
                    tr!("Wireless receiver", "Récepteur sans fil"),
                    trf!("{ids}, driver {driver}", "{ids}, pilote {driver}"),
                    tr!(
                        "The receiver needs the WinUSB driver. Xbox 360 wireless controllers will then no longer use XInput.",
                        "Le récepteur a besoin du pilote WinUSB. Les manettes 360 sans fil ne passeront alors plus par XInput."
                    ),
                ));
                (
                    ReceiverState::WrongDriver,
                    trf!("Found ({ids}), but with the « {driver} » driver: WinUSB is needed.", "Trouvé ({ids}), mais avec le pilote « {driver} » : il faut WinUSB."),
                )
            }
        }
    };

    // --- vJoy ---
    let mut vjoy_existing = Vec::new();
    let mut vjoy1 = Vjoy1State::Unknown;
    let mut vjoy1_text = tr!("Install vJoy first.", "Installez d'abord vJoy.").to_string();
    // Le pilote doit être dans le magasin de pilotes de Windows : une DLL vJoyInterface.dll
    // seule est un reste de désinstallation (fichier verrouillé à ce moment-là).
    let driver_present = vjoy_driver_in_store();
    let vjoy_dll = if driver_present {
        vjoy::get()
    } else {
        Err(if vjoy::dll_path().exists() {
            tr!(
                "only leftovers of a previous vJoy installation remain (vJoyInterface.dll); install vJoy again",
                "il ne reste que des restes d'une ancienne installation de vJoy (vJoyInterface.dll) ; réinstallez vJoy"
            )
            .to_string()
        } else {
            tr!("vJoy driver not installed", "pilote vJoy non installé").to_string()
        })
    };
    let (vjoy, vjoy_text) = match vjoy_dll {
        Err(e) => {
            details.push(check(
                Level::Error,
                tr!("vJoy installed", "vJoy installé"),
                e,
                tr!("Install vJoy 2.2.2 (BrunnerInnovation, signed).", "Installez vJoy 2.2.2 (BrunnerInnovation, signé)."),
            ));
            (VjoyState::NotInstalled, tr!("Not installed.", "Non installé.").to_string())
        }
        Ok(vj) => {
            details.push(check(Level::Ok, tr!("vJoy installed", "vJoy installé"), vjoy::dll_path().display().to_string(), ""));
            let (same, dll, drv) = vj.driver_match();
            let enabled = vj.enabled();
            let state = if !enabled {
                details.push(check(
                    Level::Error,
                    tr!("vJoy enabled", "vJoy activé"),
                    tr!("vJoy is disabled", "vJoy est désactivé"),
                    tr!("Configure vJoy 11 automatically, or tick « Enable vJoy » in Configure vJoy.", "Configurez vJoy 11 automatiquement, ou cochez « Enable vJoy » dans Configure vJoy."),
                ));
                VjoyState::Disabled
            } else if !same || drv != VJOY_VERSION {
                details.push(check(
                    Level::Warning,
                    tr!("vJoy version", "Version de vJoy"),
                    trf!("DLL {dll:x}, driver {drv:x} (expected 222)", "DLL {dll:x}, pilote {drv:x} (222 attendu)"),
                    tr!("Uninstall vJoy, then install vJoy 2.2.2.", "Désinstallez vJoy, puis installez vJoy 2.2.2."),
                ));
                VjoyState::WrongVersion
            } else {
                details.push(check(Level::Ok, tr!("vJoy version", "Version de vJoy"), "2.2.2", ""));
                VjoyState::Ready
            };
            if !vj.ffb_capable() {
                details.push(check(Level::Error, tr!("vJoy force feedback", "Retour de force vJoy"), tr!("not supported by this driver", "non géré par ce pilote"), ""));
            }

            let caps = vj.caps(vjoy::FIRST_DEVICE);
            let problems = vjoy1_problems(&caps);
            let busy_elsewhere = caps.status == vjoy::STAT_BUSY && caps.owner_pid as u32 != std::process::id();
            (vjoy1, vjoy1_text) = if !caps.exists {
                (Vjoy1State::Missing, tr!("Device 11 does not exist yet.", "Le périphérique 11 n'existe pas encore.").to_string())
            } else if !problems.is_empty() {
                (Vjoy1State::Misconfigured, problems.join(" ; "))
            } else if busy_elsewhere {
                (Vjoy1State::Busy, trf!("Used by another program (process {}).", "Utilisé par un autre programme (processus {}).", caps.owner_pid))
            } else {
                (Vjoy1State::Ready, tr!("Steering, pedals, 16 buttons, D-pad, all effects.", "Direction, pédales, 16 boutons, croix, tous les effets.").to_string())
            };
            details.push(match vjoy1 {
                Vjoy1State::Ready => check(Level::Ok, tr!("vJoy device 11", "Périphérique vJoy 11"), vjoy1_text.clone(), ""),
                Vjoy1State::Busy => check(
                    Level::Error,
                    tr!("vJoy device 11", "Périphérique vJoy 11"),
                    vjoy1_text.clone(),
                    tr!("Close the other program that feeds vJoy (old Python bridge, feeder…).", "Fermez l'autre programme qui alimente vJoy (ancien pont Python, feeder…)."),
                ),
                _ => check(
                    Level::Error,
                    tr!("vJoy device 11", "Périphérique vJoy 11"),
                    vjoy1_text.clone(),
                    tr!("Use « Configure vJoy 11 automatically ».", "Utilisez « Configurer vJoy 11 automatiquement »."),
                ),
            });
            vjoy_existing = (0..crate::protocol::SLOTS).map(vjoy::device_for_slot).filter(|rid| vj.caps(*rid).exists).collect();
            for slot in 1..crate::protocol::SLOTS {
                let rid = vjoy::device_for_slot(slot);
                if vj.caps(rid).exists {
                    let n = slot + 1;
                    details.push(check(
                        Level::Info,
                        &trf!("vJoy device {rid}", "Périphérique vJoy {rid}"),
                        trf!("present: wheel P{n} possible", "présent : volant J{n} possible"),
                        "",
                    ));
                }
            }
            let text = match state {
                VjoyState::Ready => tr!("Version 2.2.2 installed and enabled.", "Version 2.2.2 installée et activée.").to_string(),
                VjoyState::Disabled => tr!("Installed but disabled.", "Installé mais désactivé.").to_string(),
                VjoyState::WrongVersion => trf!("Installed, version {drv:x} instead of 222.", "Installé, version {drv:x} au lieu de 222."),
                VjoyState::NotInstalled => unreachable!(),
            };
            (state, text)
        }
    };

    // --- Pilotes complémentaires ---
    let hidhide = service_installed("HidHide");
    let vigem = service_installed("ViGEmBus");
    details.push(if hidhide {
        check(Level::Ok, "HidHide", tr!("installed: can hide devices from games", "installé : peut cacher des périphériques aux jeux"), "")
    } else {
        check(
            Level::Info,
            "HidHide",
            tr!("not installed (optional)", "absent (facultatif)"),
            tr!("Useful if a game sees duplicate controllers: github.com/nefarius/HidHide", "Utile si un jeu voit des contrôleurs en double : github.com/nefarius/HidHide"),
        )
    });
    details.push(check(
        Level::Info,
        "ViGEmBus",
        if vigem { tr!("installed", "installé") } else { tr!("not installed (optional)", "absent (facultatif)") },
        "",
    ));

    let (g920, g920_text) = g920_status();
    details.push(check(
        match (outputs.g920, g920) {
            (_, G920State::Ready) => Level::Ok,
            (true, _) => Level::Error,
            _ => Level::Info,
        },
        tr!("Virtual G920 (WinUHid)", "G920 virtuel (WinUHid)"),
        g920_text.clone(),
        "",
    ));

    // vJoy désactivé : ses vérifications deviennent de simples informations.
    if !outputs.vjoy {
        for c in details.iter_mut().filter(|c| c.title.contains("vJoy") && c.level != Level::Ok) {
            c.level = Level::Info;
        }
    }

    let winuhid_update = winuhid_update_available();
    if winuhid_update {
        details.push(check(
            Level::Warning,
            tr!("WinUHid driver version", "Version du pilote WinUHid"),
            tr!("a newer driver comes with the application", "un pilote plus récent est livré avec l'application"),
            tr!("Uninstall WinUHid, then install it again.", "Désinstallez WinUHid, puis réinstallez-le."),
        ));
    }

    Overview {
        outputs,
        vigem,
        winuhid_update,
        g920,
        g920_text,
        winuhid_built: crate::winuhid::dll_candidates().iter().any(|p| p.exists()),
        winuhid_installed: winuhid_installed(),
        admin: crate::system::is_elevated(),
        test_signing: crate::system::test_signing_on(),
        secure_boot: crate::system::secure_boot_on(),
        vjoy_uninstaller: crate::setup::vjoy_uninstaller().is_some() || vjoy_driver_in_store(),
        vjoy_existing,
        receiver, receiver_text, vjoy, vjoy_text, vjoy1, vjoy1_text, details }
}
