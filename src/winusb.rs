//! Installation du pilote WinUSB sur le récepteur sans outil tiers : on impose au récepteur
//! le fichier d'installation WinUSB fourni et signé par Microsoft (C:\Windows\INF\winusb.inf),
//! comme « Mettre à jour le pilote → Choisir parmi une liste → WinUsb Device » dans le
//! Gestionnaire de périphériques. Rien n'est signé ni ajouté aux certificats de confiance.
//!
//! Nécessite les droits administrateur (sauf `dry_run`, qui ne modifie rien).

use std::os::windows::ffi::OsStrExt;

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;

use crate::{tr, trf};

/// Classe « Périphériques USB » (USBDevice) du fichier winusb.inf.
const USBDEVICE_CLASS: &str = "{88BAE032-5A81-49F0-BC3D-A4FF138216D6}";
const USBDEVICE_GUID: windows_sys::core::GUID = windows_sys::core::GUID {
    data1: 0x88BAE032,
    data2: 0x5A81,
    data3: 0x49F0,
    data4: [0xBC, 0x3D, 0xA4, 0xFF, 0x13, 0x82, 0x16, 0xD6],
};

/// Récepteurs reconnus : officiel Microsoft, puis variantes déjà vues.
const RECEIVER_IDS: [&str; 3] = ["USB\\VID_045E&PID_0719", "USB\\VID_045E&PID_0291", "USB\\VID_045E&PID_02A9"];

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn last_error(what: &str) -> String {
    format!("{what} : {}", std::io::Error::last_os_error())
}

/// Liste de périphériques SetupAPI, libérée à la fin.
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

/// Installe WinUSB sur le récepteur. Avec `dry_run`, cherche seulement le récepteur et le
/// pilote WinUSB de Windows, sans rien modifier.
pub fn install(dry_run: bool) -> Result<String, String> {
    let inf = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()) + "\\INF\\winusb.inf";
    if !std::path::Path::new(&inf).exists() {
        return Err(trf!("{inf} not found", "{inf} introuvable"));
    }
    let mut log = Vec::new();
    unsafe {
        let enumerator = wide("USB");
        let set = SetupDiGetClassDevsW(std::ptr::null(), enumerator.as_ptr(), std::ptr::null_mut(), DIGCF_ALLCLASSES | DIGCF_PRESENT);
        if set == -1 {
            return Err(last_error("SetupDiGetClassDevs"));
        }
        let set = DevInfo(set);

        // 1. Trouver le récepteur.
        let mut dev = SP_DEVINFO_DATA { cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
        let mut found = None;
        let mut i = 0;
        while SetupDiEnumDeviceInfo(set.0, i, &mut dev) != 0 {
            let ids = hardware_ids(set.0, &dev);
            if let Some(id) = ids.iter().find(|id| {
                let up = id.to_ascii_uppercase();
                RECEIVER_IDS.iter().any(|r| up.starts_with(r)) && !up.contains("&MI_")
            }) {
                found = Some(id.clone());
                break;
            }
            i += 1;
        }
        let Some(id) = found else {
            return Err(tr!("receiver not found: plug it in", "récepteur introuvable : branchez-le").to_string());
        };
        log.push(trf!("receiver: {id}", "récepteur : {id}"));

        // 2. Passer le récepteur dans la classe « Périphériques USB » de winusb.inf, sinon
        //    Windows ne propose pas ce pilote (le pilote Xbox le range dans une autre classe).
        let current = dev.ClassGuid;
        let same_class = current.data1 == USBDEVICE_GUID.data1 && current.data2 == USBDEVICE_GUID.data2 && current.data3 == USBDEVICE_GUID.data3 && current.data4 == USBDEVICE_GUID.data4;
        if !same_class {
            if dry_run {
                log.push(tr!("(test) the device class would be changed to USB devices", "(test) la classe du périphérique serait passée en périphériques USB").to_string());
            } else {
                let class = wide(USBDEVICE_CLASS);
                if SetupDiSetDeviceRegistryPropertyW(set.0, &mut dev, SPDRP_CLASSGUID, class.as_ptr() as *const u8, (class.len() * 2) as u32) == 0 {
                    return Err(last_error("SetupDiSetDeviceRegistryProperty"));
                }
                dev.ClassGuid = USBDEVICE_GUID;
            }
        }

        // 3. Lister les pilotes du seul fichier winusb.inf de Windows.
        let mut params = SP_DEVINSTALL_PARAMS_W { cbSize: std::mem::size_of::<SP_DEVINSTALL_PARAMS_W>() as u32, ..Default::default() };
        if SetupDiGetDeviceInstallParamsW(set.0, &dev, &mut params) == 0 {
            return Err(last_error("SetupDiGetDeviceInstallParams"));
        }
        let path = wide(&inf);
        params.DriverPath[..path.len()].copy_from_slice(&path);
        params.Flags |= DI_ENUMSINGLEINF;
        params.FlagsEx |= DI_FLAGSEX_ALLOWEXCLUDEDDRVS;
        if SetupDiSetDeviceInstallParamsW(set.0, &dev, &params) == 0 {
            return Err(last_error("SetupDiSetDeviceInstallParams"));
        }
        if SetupDiBuildDriverInfoList(set.0, &mut dev, SPDIT_CLASSDRIVER) == 0 {
            return Err(last_error("SetupDiBuildDriverInfoList"));
        }
        let mut drv = SP_DRVINFO_DATA_V2_W { cbSize: std::mem::size_of::<SP_DRVINFO_DATA_V2_W>() as u32, ..Default::default() };
        let mut chosen = None;
        let mut j = 0;
        while SetupDiEnumDriverInfoW(set.0, &dev, SPDIT_CLASSDRIVER, j, &mut drv) != 0 {
            let name = from_wide(&drv.Description);
            log.push(trf!("driver offered: {name} ({})", "pilote proposé : {name} ({})", from_wide(&drv.ProviderName)));
            if chosen.is_none() && name.to_ascii_lowercase().contains("winusb") {
                chosen = Some(drv);
            }
            j += 1;
        }
        let Some(mut drv) = chosen else {
            return Err(trf!("WinUSB not offered by {inf}\n{}", "WinUSB non proposé par {inf}\n{}", log.join("\n")));
        };
        if dry_run {
            log.push(tr!("(test) nothing changed", "(test) rien n'a été modifié").to_string());
            return Ok(log.join("\n"));
        }

        // 4. Choisir ce pilote et l'installer.
        if SetupDiSetSelectedDriverW(set.0, &mut dev, &mut drv) == 0 {
            return Err(last_error("SetupDiSetSelectedDriver"));
        }
        let mut reboot = 0;
        if DiInstallDevice(std::ptr::null_mut(), set.0, &dev, &drv, DIIDFLAG_NOFINISHINSTALLUI, &mut reboot) == 0 {
            return Err(format!("{}\n{}", last_error("DiInstallDevice"), log.join("\n")));
        }
        // L'ancien pilote Xbox reste chargé tant que le récepteur n'a pas redémarré : on le
        // redémarre (comme « devcon restart ») pour éviter un débranchement ou un redémarrage.
        if reboot != 0 {
            let params = SP_PROPCHANGE_PARAMS {
                ClassInstallHeader: SP_CLASSINSTALL_HEADER {
                    cbSize: std::mem::size_of::<SP_CLASSINSTALL_HEADER>() as u32,
                    InstallFunction: DIF_PROPERTYCHANGE,
                },
                StateChange: DICS_PROPCHANGE,
                Scope: DICS_FLAG_GLOBAL,
                HwProfile: 0,
            };
            let restarted = SetupDiSetClassInstallParamsW(set.0, &dev, &params.ClassInstallHeader, std::mem::size_of::<SP_PROPCHANGE_PARAMS>() as u32) != 0
                && SetupDiCallClassInstaller(DIF_PROPERTYCHANGE, set.0, &dev) != 0;
            if restarted {
                log.push(tr!("receiver restarted", "récepteur redémarré").to_string());
                reboot = 0;
            } else {
                log.push(trf!(
                    "receiver not restarted ({}): unplug it and plug it back in",
                    "récepteur non redémarré ({}) : débranchez-le puis rebranchez-le",
                    std::io::Error::last_os_error()
                ));
            }
        }
        log.push(if reboot != 0 {
            tr!("WinUSB installed. Windows asks for a restart.", "WinUSB installé. Windows demande un redémarrage.")
        } else {
            tr!("WinUSB installed.", "WinUSB installé.")
        }
        .to_string());
    }
    Ok(log.join("\n"))
}
