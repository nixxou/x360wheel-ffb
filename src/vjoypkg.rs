//! vJoy intégré : on fait ce que fait l'installateur officiel de vJoy 2.2.2, sans fenêtre.
//! Les fichiers signés de BrunnerInnovation (licence MIT, voir NOTICE.md) sont livrés avec
//! l'application dans le dossier `vjoy` :
//!
//! - `vjoy/driver/` : paquet de pilote signé (vjoy.inf, vjoy.cat, vjoy.sys…), installé tel quel ;
//! - `vjoy/x64/` : vJoyInterface.dll et vJoyConfig.exe, utilisés depuis ce dossier.
//!
//! Installation : périphérique racine créé avec l'identifiant matériel du pilote, puis pilote
//! installé dessus ; désinstallation : périphériques retirés et paquet supprimé du magasin
//! de pilotes. Nécessite les droits administrateur.

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;

use crate::{tr, trf};

/// Identifiant matériel du périphérique vJoy avec retour de force (vjoy.inf de la 2.2.2).
pub const HARDWARE_ID: &str = r"root\VID_1234&PID_BEAD&REV_0222";
/// Début commun à tous les identifiants vJoy (avec ou sans retour de force).
const HARDWARE_PREFIX: &str = r"ROOT\VID_1234&PID_";

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn wide_path(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn last_error(what: &str) -> String {
    format!("{what} : {}", std::io::Error::last_os_error())
}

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

struct DevInfo(HDEVINFO);

impl Drop for DevInfo {
    fn drop(&mut self) {
        unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}

fn hardware_ids(set: HDEVINFO, dev: &SP_DEVINFO_DATA) -> Vec<String> {
    let mut buf = vec![0u16; 1024];
    let ok = unsafe {
        SetupDiGetDeviceRegistryPropertyW(set, dev, SPDRP_HARDWAREID, std::ptr::null_mut(), buf.as_mut_ptr() as *mut u8, (buf.len() * 2) as u32, std::ptr::null_mut())
    };
    if ok == 0 {
        return Vec::new();
    }
    buf.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}

/// Parcourt les périphériques vJoy (présents ou non) ; `f` renvoie vrai pour arrêter.
fn for_each_vjoy_device(present_only: bool, mut f: impl FnMut(HDEVINFO, &mut SP_DEVINFO_DATA) -> bool) -> Result<(), String> {
    unsafe {
        let enumerator = wide("ROOT");
        let flags = DIGCF_ALLCLASSES | if present_only { DIGCF_PRESENT } else { 0 };
        let set = SetupDiGetClassDevsW(std::ptr::null(), enumerator.as_ptr(), std::ptr::null_mut(), flags);
        if set == -1 {
            return Err(last_error("SetupDiGetClassDevs"));
        }
        let set = DevInfo(set);
        let mut dev = SP_DEVINFO_DATA { cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
        let mut i = 0;
        while SetupDiEnumDeviceInfo(set.0, i, &mut dev) != 0 {
            if hardware_ids(set.0, &dev).iter().any(|id| id.to_ascii_uppercase().starts_with(HARDWARE_PREFIX)) && f(set.0, &mut dev) {
                break;
            }
            i += 1;
        }
    }
    Ok(())
}

/// Crée le périphérique racine vJoy (comme `devcon install`).
fn create_root_device(inf: &Path) -> Result<(), String> {
    unsafe {
        let inf_w = wide_path(inf);
        let mut class = windows_sys::core::GUID::from_u128(0);
        let mut name = [0u16; 64];
        if SetupDiGetINFClassW(inf_w.as_ptr(), &mut class, name.as_mut_ptr(), name.len() as u32, std::ptr::null_mut()) == 0 {
            return Err(last_error("SetupDiGetINFClass"));
        }
        let set = SetupDiCreateDeviceInfoList(&class, std::ptr::null_mut());
        if set == -1 {
            return Err(last_error("SetupDiCreateDeviceInfoList"));
        }
        let set = DevInfo(set);
        let mut dev = SP_DEVINFO_DATA { cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
        if SetupDiCreateDeviceInfoW(set.0, name.as_ptr(), &class, std::ptr::null(), std::ptr::null_mut(), DICD_GENERATE_ID, &mut dev) == 0 {
            return Err(last_error("SetupDiCreateDeviceInfo"));
        }
        // Liste multi-chaîne : identifiant, puis deux zéros.
        let mut ids: Vec<u16> = HARDWARE_ID.encode_utf16().collect();
        ids.extend([0, 0]);
        if SetupDiSetDeviceRegistryPropertyW(set.0, &mut dev, SPDRP_HARDWAREID, ids.as_ptr() as *const u8, (ids.len() * 2) as u32) == 0 {
            return Err(last_error("SetupDiSetDeviceRegistryProperty"));
        }
        if SetupDiCallClassInstaller(DIF_REGISTERDEVICE, set.0, &dev) == 0 {
            return Err(last_error("DIF_REGISTERDEVICE"));
        }
    }
    Ok(())
}

/// Installe le pilote vJoy livré et crée le périphérique, s'il n'existe pas déjà.
pub fn install() -> Result<String, String> {
    let dir = bundle_dir().ok_or_else(|| tr!("bundled vJoy files not found (vjoy folder)", "fichiers vJoy livrés introuvables (dossier vjoy)").to_string())?;
    let inf = dir.join("driver").join("vjoy.inf");
    let mut log = vec![format!("{}", inf.display())];
    let mut exists = false;
    for_each_vjoy_device(false, |_, _| {
        exists = true;
        true
    })?;
    if exists {
        log.push(tr!("vJoy device already registered", "périphérique vJoy déjà enregistré").to_string());
    } else {
        create_root_device(&inf)?;
        log.push(tr!("vJoy device created", "périphérique vJoy créé").to_string());
    }
    let hwid = wide(HARDWARE_ID);
    let inf_w = wide_path(&inf);
    let mut reboot = 0;
    if unsafe { UpdateDriverForPlugAndPlayDevicesW(std::ptr::null_mut(), hwid.as_ptr(), inf_w.as_ptr(), INSTALLFLAG_FORCE, &mut reboot) } == 0 {
        return Err(format!("{}\n{}", last_error("UpdateDriverForPlugAndPlayDevices"), log.join("\n")));
    }
    log.push(if reboot != 0 {
        tr!("vJoy driver installed. Windows asks for a restart.", "Pilote vJoy installé. Windows demande un redémarrage.")
    } else {
        tr!("vJoy driver installed.", "Pilote vJoy installé.")
    }
    .to_string());
    Ok(log.join("\n"))
}

/// Paquets vJoy présents dans le magasin de pilotes (oemNN.inf dont le catalogue est vjoy.cat).
fn store_packages() -> Vec<String> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let Ok(it) = std::fs::read_dir(Path::new(&windir).join("INF")) else { return Vec::new() };
    it.flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let lower = name.to_ascii_lowercase();
            if !(lower.starts_with("oem") && lower.ends_with(".inf")) {
                return None;
            }
            let bytes = std::fs::read(e.path()).ok()?;
            // INF en UTF-16 (avec BOM) ou en ANSI.
            let text = if bytes.starts_with(&[0xff, 0xfe]) {
                let units: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                String::from_utf16_lossy(&units)
            } else {
                String::from_utf8_lossy(&bytes).to_string()
            };
            text.to_ascii_lowercase().contains("vjoy.sys").then_some(name)
        })
        .collect()
}

/// Retire les périphériques vJoy et supprime le pilote du magasin de pilotes.
pub fn uninstall() -> Result<String, String> {
    let mut log = Vec::new();
    let mut removed = 0;
    let mut failure = None;
    for_each_vjoy_device(false, |set, dev| {
        if unsafe { SetupDiCallClassInstaller(DIF_REMOVE, set, dev) } != 0 {
            removed += 1;
        } else {
            failure = Some(last_error("DIF_REMOVE"));
        }
        false
    })?;
    if let Some(e) = failure {
        return Err(e);
    }
    log.push(trf!("{removed} vJoy device(s) removed", "{removed} périphérique(s) vJoy retiré(s)"));
    for name in store_packages() {
        let w = wide(&name);
        if unsafe { SetupUninstallOEMInfW(w.as_ptr(), SUOI_FORCEDELETE, std::ptr::null()) } == 0 {
            return Err(format!("{}\n{}", last_error(&name), log.join("\n")));
        }
        log.push(trf!("driver package {name} deleted", "paquet de pilote {name} supprimé"));
    }
    log.push(tr!("vJoy uninstalled.", "vJoy désinstallé.").to_string());
    Ok(log.join("\n"))
}
