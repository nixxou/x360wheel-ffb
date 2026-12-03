//! Pilotes « racine » livrés avec l'application (vJoy, ViGEmBus) : ce que font leurs
//! installateurs officiels, sans fenêtre. Le paquet de pilote signé est installé tel quel sur
//! un périphérique racine créé avec son identifiant matériel ; la désinstallation retire les
//! périphériques puis supprime le paquet du magasin de pilotes. Droits administrateur requis.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;

use crate::trf;

pub struct RootDriver {
    /// Nom montré dans les messages.
    pub name: &'static str,
    /// Identifiant matériel donné au périphérique créé (celui de l'INF).
    pub hardware_id: &'static str,
    /// Débuts d'identifiants (en majuscules) qui reconnaissent les périphériques du pilote,
    /// anciennes versions comprises.
    pub prefixes: &'static [&'static str],
    /// Fichier .sys (en minuscules) qui reconnaît les paquets du pilote dans C:\Windows\INF.
    pub sys: &'static str,
}

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn wide_path(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn last_error(what: &str) -> String {
    format!("{what} : {}", std::io::Error::last_os_error())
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

/// État d'un nœud de périphérique : (drapeaux, problème).
fn node_state(id: &str) -> Option<(u32, u32)> {
    let w = wide(id);
    let mut node = 0u32;
    unsafe {
        if CM_Locate_DevNodeW(&mut node, w.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS {
            return None;
        }
        let (mut status, mut problem) = (0u32, 0u32);
        (CM_Get_DevNode_Status(&mut status, &mut problem, node, 0) == CR_SUCCESS).then_some((status, problem))
    }
}

/// Noms d'objet (`\Device\…`) des périphériques présents dont un identifiant matériel contient
/// `fragment` (le périphérique racine et ses collections HID) : ce que désignent les poignées
/// ouvertes sur eux.
pub fn pdo_names(fragment: &str) -> Vec<String> {
    let frag = fragment.to_ascii_uppercase();
    let mut out = Vec::new();
    unsafe {
        let set = SetupDiGetClassDevsW(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), DIGCF_ALLCLASSES | DIGCF_PRESENT);
        if set == -1 {
            return out;
        }
        let set = DevInfo(set);
        let mut dev = SP_DEVINFO_DATA { cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
        let mut i = 0;
        while SetupDiEnumDeviceInfo(set.0, i, &mut dev) != 0 {
            i += 1;
            if !hardware_ids(set.0, &dev).iter().any(|id| id.to_ascii_uppercase().contains(&frag)) {
                continue;
            }
            let mut buf = vec![0u16; 256];
            if SetupDiGetDeviceRegistryPropertyW(set.0, &dev, SPDRP_PHYSICAL_DEVICE_OBJECT_NAME, std::ptr::null_mut(), buf.as_mut_ptr() as *mut u8, (buf.len() * 2) as u32, std::ptr::null_mut()) != 0 {
                let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                out.push(String::from_utf16_lossy(&buf[..n]));
            }
        }
    }
    out
}

/// Donne `name` (FriendlyName et DeviceDesc) aux périphériques présents dont un identifiant
/// matériel contient `fragment`. Renvoie le nombre de périphériques nommés (déjà nommés compris).
pub fn set_names(fragment: &str, name: &str) -> usize {
    let frag = fragment.to_ascii_uppercase();
    let value: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    let bytes = (value.len() * 2) as u32;
    let mut n = 0;
    unsafe {
        let set = SetupDiGetClassDevsW(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), DIGCF_ALLCLASSES | DIGCF_PRESENT);
        if set == -1 {
            return 0;
        }
        let set = DevInfo(set);
        let mut dev = SP_DEVINFO_DATA { cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
        let mut i = 0;
        while SetupDiEnumDeviceInfo(set.0, i, &mut dev) != 0 {
            i += 1;
            if !hardware_ids(set.0, &dev).iter().any(|id| id.to_ascii_uppercase().contains(&frag)) {
                continue;
            }
            let ok1 = SetupDiSetDeviceRegistryPropertyW(set.0, &mut dev, SPDRP_FRIENDLYNAME, value.as_ptr() as *const u8, bytes) != 0;
            let ok2 = SetupDiSetDeviceRegistryPropertyW(set.0, &mut dev, SPDRP_DEVICEDESC, value.as_ptr() as *const u8, bytes) != 0;
            if ok1 || ok2 {
                n += 1;
            }
        }
    }
    n
}

/// Résultat d'une activation ou d'une désactivation.
#[derive(Debug, PartialEq)]
pub enum Toggle {
    Done(usize),
    /// Ouvert par un programme : refusé, rien n'a changé.
    InUse,
    Failed(String),
}

impl RootDriver {
    fn matches(&self, id: &str) -> bool {
        let up = id.to_ascii_uppercase();
        self.prefixes.iter().any(|p| up.starts_with(p))
    }

    /// Parcourt les périphériques du pilote (présents ou non) ; `f` renvoie vrai pour arrêter.
    fn for_each_device(&self, present_only: bool, mut f: impl FnMut(HDEVINFO, &mut SP_DEVINFO_DATA) -> bool) -> Result<(), String> {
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
                if hardware_ids(set.0, &dev).iter().any(|id| self.matches(id)) && f(set.0, &mut dev) {
                    break;
                }
                i += 1;
            }
        }
        Ok(())
    }

    /// Identifiants d'instance des périphériques présents du pilote (`ROOT\HIDCLASS\0000`…).
    fn instance_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        let _ = self.for_each_device(true, |set, dev| {
            let mut buf = vec![0u16; 512];
            if unsafe { SetupDiGetDeviceInstanceIdW(set, dev, buf.as_mut_ptr(), buf.len() as u32, std::ptr::null_mut()) } != 0 {
                let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                ids.push(String::from_utf16_lossy(&buf[..n]));
            }
            false
        });
        ids
    }

    /// Active ou désactive poliment les périphériques présents du pilote. Désactiver demande
    /// d'abord à Windows si le périphérique peut s'arrêter : s'il est ouvert par un programme,
    /// rien ne change ([`Toggle::InUse`]), sans redémarrage en attente (mesuré : la
    /// désactivation forcée de pnputil ou de DIF_PROPERTYCHANGE laisse alors un redémarrage à
    /// faire). Réactiver ne demande jamais de redémarrage.
    pub fn set_enabled(&self, enable: bool) -> Toggle {
        let ids = self.instance_ids();
        if ids.is_empty() {
            return Toggle::Done(0);
        }
        let mut changed = 0;
        for id in &ids {
            let w = wide(id);
            let mut node = 0u32;
            let r = unsafe {
                if CM_Locate_DevNodeW(&mut node, w.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS {
                    continue;
                }
                if enable {
                    CM_Enable_DevNode(node, 0)
                } else {
                    CM_Disable_DevNode(node, CM_DISABLE_POLITE | CM_DISABLE_UI_NOT_OK | CM_DISABLE_PERSIST)
                }
            };
            match r {
                CR_SUCCESS => changed += 1,
                CR_REMOVE_VETOED => return Toggle::InUse,
                other => return Toggle::Failed(trf!("{id}: error {other}", "{id} : erreur {other}")),
            }
        }
        Toggle::Done(changed)
    }

    /// Le périphérique du pilote est désactivé (None : aucun périphérique présent).
    pub fn is_disabled(&self) -> Option<bool> {
        let id = self.instance_ids().into_iter().next()?;
        node_state(&id).map(|(_, problem)| problem == CM_PROB_DISABLED)
    }

    /// Un périphérique du pilote est enregistré (même absent).
    pub fn device_exists(&self) -> bool {
        let mut exists = false;
        let _ = self.for_each_device(false, |_, _| {
            exists = true;
            true
        });
        exists
    }

    /// Crée le périphérique racine (comme `devcon install`).
    fn create_root_device(&self, inf: &Path) -> Result<(), String> {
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
            let mut ids: Vec<u16> = self.hardware_id.encode_utf16().collect();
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

    /// Installe le paquet `inf` et crée le périphérique, s'il n'existe pas déjà.
    pub fn install(&self, inf: &Path) -> Result<String, String> {
        let name = self.name;
        let mut log = vec![format!("{}", inf.display())];
        if self.device_exists() {
            log.push(trf!("{name} device already registered", "périphérique {name} déjà enregistré"));
        } else {
            self.create_root_device(inf)?;
            log.push(trf!("{name} device created", "périphérique {name} créé"));
        }
        let hwid = wide(self.hardware_id);
        let inf_w = wide_path(inf);
        let mut reboot = 0;
        if unsafe { UpdateDriverForPlugAndPlayDevicesW(std::ptr::null_mut(), hwid.as_ptr(), inf_w.as_ptr(), INSTALLFLAG_FORCE, &mut reboot) } == 0 {
            return Err(format!("{}\n{}", last_error("UpdateDriverForPlugAndPlayDevices"), log.join("\n")));
        }
        log.push(if reboot != 0 {
            trf!("{name} driver installed. Windows asks for a restart.", "Pilote {name} installé. Windows demande un redémarrage.")
        } else {
            trf!("{name} driver installed.", "Pilote {name} installé.")
        });
        Ok(log.join("\n"))
    }

    /// Paquets du pilote présents dans le magasin de pilotes (oemNN.inf qui citent le .sys).
    fn store_packages(&self) -> Vec<String> {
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
                text.to_ascii_lowercase().contains(self.sys).then_some(name)
            })
            .collect()
    }

    /// Retire les périphériques du pilote et supprime ses paquets du magasin de pilotes.
    pub fn uninstall(&self) -> Result<String, String> {
        let name = self.name;
        let mut log = Vec::new();
        let mut removed = 0;
        let mut failure = None;
        self.for_each_device(false, |set, dev| {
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
        log.push(trf!("{removed} {name} device(s) removed", "{removed} périphérique(s) {name} retiré(s)"));
        for pkg in self.store_packages() {
            let w = wide(&pkg);
            if unsafe { SetupUninstallOEMInfW(w.as_ptr(), SUOI_FORCEDELETE, std::ptr::null()) } == 0 {
                return Err(format!("{}\n{}", last_error(&pkg), log.join("\n")));
            }
            log.push(trf!("driver package {pkg} deleted", "paquet de pilote {pkg} supprimé"));
        }
        log.push(trf!("{name} uninstalled.", "{name} désinstallé."));
        Ok(log.join("\n"))
    }
}
