//! Inscription dans Windows du pilote d'effets OEM du G920 virtuel, le temps d'une session.
//!
//! Ces clés valent pour tout le système (un vrai G920 et G HUB s'en servent aussi) : au
//! démarrage du pont en mode G920, l'existant est sauvegardé dans un fichier, puis :
//! - `…\Joystick\OEM\VID_046D&PID_C262` : nom, axes, boutons, effets, et `OEMForceFeedback\CLSID`
//!   vers notre pilote (valeurs d'un G920 installé par Logitech, relevées par
//!   SteeringWheelEmulator) ;
//! - `SOFTWARE\Classes\CLSID\{notre CLSID}` : notre DLL, en 64 bits et en 32 bits (copiée dans
//!   ProgramData : un jeu qui la garde chargée ne bloque pas une mise à jour de l'application) ;
//! - si l'utilisateur a fourni le kit Logitech (`LogitechSteeringWheel.dll`), sa déclaration
//!   `ServerBinary`, pour que les jeux qui l'utilisent reconnaissent le volant sans G HUB.
//!
//! À l'arrêt du pont, tout est restauré. Après un plantage, le fichier de sauvegarde encore
//! présent déclenche la restauration au prochain lancement.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use winreg::RegKey;
use winreg::enums::*;

use crate::{journal, trf};

const OEM_KEY: &str = r"SYSTEM\CurrentControlSet\Control\MediaProperties\PrivateProperties\Joystick\OEM\VID_046D&PID_C262";
const OEM_KEY_USER: &str = r"System\CurrentControlSet\Control\MediaProperties\PrivateProperties\Joystick\OEM\VID_046D&PID_C262";
/// Kit Logitech (Steering Wheel SDK) : les jeux le chargent d'après cette clé.
const SDK_CLSID: &str = "{63BD165D-1584-4E75-AB56-08330350545F}";
const SDK_DLL: &str = "LogitechSteeringWheel.dll";
const DISPLAY_NAME: &str = "Logitech G920 Driving Force Racing Wheel USB";

fn clsid_key() -> String {
    format!(r"SOFTWARE\Classes\CLSID\{}", x360wheel_ffb_oem::CLSID_STR)
}

fn sdk_key() -> String {
    format!(r"SOFTWARE\Classes\CLSID\{SDK_CLSID}\ServerBinary")
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
enum Hive {
    Lm,
    Cu,
}

#[derive(Serialize, Deserialize, Debug)]
struct Value {
    /// Sous-clé relative à l'arbre sauvegardé ("" = racine).
    sub: String,
    name: String,
    kind: u32,
    data: Vec<u8>,
}

#[derive(Serialize, Deserialize, Debug)]
struct Tree {
    hive: Hive,
    path: String,
    wow32: bool,
    existed: bool,
    #[serde(default)]
    values: Vec<Value>,
    /// Sous-clés vides (pour les recréer telles quelles).
    #[serde(default)]
    keys: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Default)]
struct Backup {
    trees: Vec<Tree>,
}

fn backup_path() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("x360wheel-ffb").join("oem-registry-backup.toml")
}

fn root(h: Hive) -> RegKey {
    RegKey::predef(match h {
        Hive::Lm => HKEY_LOCAL_MACHINE,
        Hive::Cu => HKEY_CURRENT_USER,
    })
}

fn view(wow32: bool) -> u32 {
    if wow32 { KEY_WOW64_32KEY } else { KEY_WOW64_64KEY }
}

fn reg_type(k: u32) -> RegType {
    match k {
        1 => REG_SZ,
        2 => REG_EXPAND_SZ,
        3 => REG_BINARY,
        4 => REG_DWORD,
        5 => REG_DWORD_BIG_ENDIAN,
        6 => REG_LINK,
        7 => REG_MULTI_SZ,
        8 => REG_RESOURCE_LIST,
        9 => REG_FULL_RESOURCE_DESCRIPTOR,
        10 => REG_RESOURCE_REQUIREMENTS_LIST,
        11 => REG_QWORD,
        _ => REG_NONE,
    }
}

fn snapshot(hive: Hive, path: &str, wow32: bool) -> Tree {
    let mut t = Tree { hive, path: path.into(), wow32, existed: false, values: Vec::new(), keys: Vec::new() };
    let Ok(key) = root(hive).open_subkey_with_flags(path, KEY_READ | view(wow32)) else { return t };
    t.existed = true;
    fn walk(k: &RegKey, sub: &str, t: &mut Tree) {
        t.keys.push(sub.to_string());
        for (name, v) in k.enum_values().flatten() {
            t.values.push(Value { sub: sub.to_string(), name, kind: v.vtype as u32, data: v.bytes.into_owned() });
        }
        for child in k.enum_keys().flatten() {
            if let Ok(ck) = k.open_subkey_with_flags(&child, KEY_READ) {
                let s = if sub.is_empty() { child } else { format!(r"{sub}\{child}") };
                walk(&ck, &s, t);
            }
        }
    }
    walk(&key, "", &mut t);
    t
}

fn delete_tree(hive: Hive, path: &str, wow32: bool) {
    let (parent, leaf) = path.rsplit_once('\\').unwrap_or(("", path));
    if let Ok(p) = root(hive).open_subkey_with_flags(parent, KEY_READ | KEY_WRITE | view(wow32)) {
        let _ = p.delete_subkey_all(leaf);
    }
}

fn restore_tree(t: &Tree) -> Result<(), String> {
    delete_tree(t.hive, &t.path, t.wow32);
    let r = root(t.hive);
    let flags = KEY_READ | KEY_WRITE | view(t.wow32);
    // Clé non supprimable (côté utilisateur, DirectInput n'accorde pas toujours le droit de
    // suppression) : on remet au moins les valeurs, et on retire celles qu'on avait ajoutées.
    if let Ok(k) = r.open_subkey_with_flags(&t.path, flags) {
        fn clear(k: &RegKey, sub: &str, t: &Tree) {
            let names: Vec<String> = k.enum_values().flatten().map(|(n, _)| n).collect();
            for n in names {
                if !t.values.iter().any(|v| v.sub == sub && v.name == n) {
                    let _ = k.delete_value(&n);
                }
            }
            for child in k.enum_keys().flatten().collect::<Vec<_>>() {
                if let Ok(ck) = k.open_subkey_with_flags(&child, KEY_READ | KEY_WRITE) {
                    let s = if sub.is_empty() { child } else { format!(r"{sub}\{child}") };
                    clear(&ck, &s, t);
                }
            }
        }
        clear(&k, "", t);
    }
    if !t.existed {
        return Ok(());
    }
    for sub in &t.keys {
        let p = if sub.is_empty() { t.path.clone() } else { format!(r"{}\{sub}", t.path) };
        r.create_subkey_with_flags(&p, flags).map_err(|e| format!("{p}: {e}"))?;
    }
    for v in &t.values {
        let p = if v.sub.is_empty() { t.path.clone() } else { format!(r"{}\{}", t.path, v.sub) };
        let (k, _) = r.create_subkey_with_flags(&p, flags).map_err(|e| format!("{p}: {e}"))?;
        let rv = winreg::RegValue { bytes: std::borrow::Cow::Borrowed(&v.data), vtype: reg_type(v.kind) };
        k.set_raw_value(&v.name, &rv).map_err(|e| format!("{p}\\{}: {e}", v.name))?;
    }
    Ok(())
}

/// Ce qui a été inscrit, pour l'interface.
#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub struct Session {
    pub dll64: Option<PathBuf>,
    pub dll32: Option<PathBuf>,
    pub sdk: bool,
}

/// DLL du pilote livrée (64 ou 32 bits), près de l'exécutable ou dans `target` (développement).
fn bundled_dll(x64: bool) -> Option<PathBuf> {
    let name = x360wheel_ffb_oem::DLL_NAME;
    if x64 {
        crate::system::find_near_exe(name).or_else(|| crate::system::find_near_exe(&format!("oem/x64/{name}")))
    } else {
        crate::system::find_near_exe(&format!("oem/x86/{name}"))
            .or_else(|| crate::system::find_near_exe(&format!("i686-pc-windows-msvc/release/{name}")))
            .or_else(|| crate::system::find_near_exe(&format!("i686-pc-windows-msvc/debug/{name}")))
    }
}

fn program_data() -> PathBuf {
    std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\ProgramData")).join("x360wheel-ffb")
}

/// Copie `src` dans ProgramData (même contenu : rien à faire ; DLL chargée par un jeu : on garde
/// la copie en place).
fn cache(src: &Path, arch: &str) -> Option<PathBuf> {
    let dst = program_data().join("oem").join(arch).join(src.file_name()?);
    let same = std::fs::read(src).ok().zip(std::fs::read(&dst).ok()).is_some_and(|(a, b)| a == b);
    if !same {
        let _ = std::fs::create_dir_all(dst.parent()?);
        if let Err(e) = std::fs::copy(src, &dst) {
            if dst.exists() {
                journal::push(trf!("G920 driver ({arch}) not updated, in use: {e}", "Pilote G920 ({arch}) non mis à jour, en cours d'utilisation : {e}"));
            } else {
                journal::push(trf!("G920 driver ({arch}) not copied: {e}", "Pilote G920 ({arch}) non copié : {e}"));
                return None;
            }
        }
    }
    Some(dst)
}

/// Dossier où l'utilisateur dépose le kit Logitech (`x64\` et `x86\`).
pub fn sdk_folder() -> PathBuf {
    program_data().join("logisdk")
}

/// Kit Logitech livré avec l'application (release : `logisdk\`, développement :
/// `third_party\logisdk\`), recopié dans le dossier ProgramData où il est déclaré.
fn install_bundled_sdk(x64: bool) {
    let arch = if x64 { "x64" } else { "x86" };
    let Some(src) = crate::system::find_near_exe(&format!("logisdk/{arch}/{SDK_DLL}"))
        .or_else(|| crate::system::find_near_exe(&format!("third_party/logisdk/{arch}/{SDK_DLL}")))
    else {
        return;
    };
    let dst = sdk_folder().join(arch).join(SDK_DLL);
    let same = std::fs::read(&src).ok().zip(std::fs::read(&dst).ok()).is_some_and(|(a, b)| a == b);
    if !same {
        let _ = std::fs::create_dir_all(sdk_folder().join(arch));
        if let Err(e) = std::fs::copy(&src, &dst) {
            if !dst.exists() {
                journal::push(trf!("Logitech SDK ({arch}) not copied: {e}", "Kit Logitech ({arch}) non copié : {e}"));
            }
        }
    }
}

/// Kit Logitech : celui de l'application ou déposé par l'utilisateur (dossier ProgramData), ou
/// une installation de Logitech Gaming Software.
pub fn find_sdk(x64: bool) -> Option<PathBuf> {
    let arch = if x64 { "x64" } else { "x86" };
    let pf = std::env::var_os("ProgramFiles").map(PathBuf::from).unwrap_or_default();
    let pf86 = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from).unwrap_or_default();
    let mut c = vec![sdk_folder().join(arch).join(SDK_DLL)];
    if x64 {
        c.push(pf.join(r"Logitech\Gaming Software\SDKs").join(SDK_DLL));
    } else {
        c.push(pf.join(r"Logitech\Gaming Software\SDKs\32").join(SDK_DLL));
        c.push(pf86.join(r"Logitech\Gaming Software\SDKs").join(SDK_DLL));
    }
    c.into_iter().find(|p| p.exists())
}

fn write_oem(hive: Hive, path: &str) -> std::io::Result<()> {
    let (k, _) = root(hive).create_subkey_with_flags(path, KEY_READ | KEY_WRITE)?;
    k.set_value("OEMName", &DISPLAY_NAME)?;
    let bin = |b: &[u8]| winreg::RegValue { bytes: std::borrow::Cow::Owned(b.to_vec()), vtype: REG_BINARY };
    k.set_raw_value("OEMData", &bin(&[0x43, 0x00, 0x08, 0x10, 0x12, 0x00, 0x00, 0x00]))?;
    k.set_value("Version", &1u32)?;
    let axis = |i: &str, name: &str, attr: &[u8], ff: Option<&[u8]>| -> std::io::Result<()> {
        let (a, _) = k.create_subkey(format!(r"Axes\{i}"))?;
        a.set_value("", &name)?;
        a.set_raw_value("Attributes", &bin(attr))?;
        if let Some(ff) = ff {
            a.set_raw_value("FFAttributes", &bin(ff))?;
        }
        Ok(())
    };
    axis("0", "Wheel", &[0x01, 0x81, 0x00, 0x00], Some(&[0x0A, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00]))?;
    axis("2", "Accelerator", &[0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x31, 0x00], None)?;
    axis("5", "Brake", &[0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x32, 0x00], None)?;
    axis("6", "Clutch", &[0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x35, 0x00], None)?;
    for i in 0..=17 {
        let (b, _) = k.create_subkey(format!(r"Buttons\{i}"))?;
        b.set_raw_value("Attributes", &bin(&[0x02, 0x80, 0x00, 0x00]))?;
    }
    let (ff, _) = k.create_subkey("OEMForceFeedback")?;
    // Attributs du périphérique : drapeaux 0, période d'échantillonnage et résolution 1000 µs.
    ff.set_raw_value("Attributes", &bin(&[0, 0, 0, 0, 0xE8, 0x03, 0, 0, 0xE8, 0x03, 0, 0]))?;
    ff.set_value("CLSID", &x360wheel_ffb_oem::CLSID_STR)?;
    // Effets : DIEFFECTATTRIBUTES (numéro qu'on nous redonnera, type, paramètres statiques et
    // dynamiques, coordonnées), numérotés comme les effets de l'application.
    use x360wheel_ffb_oem::kind as k_;
    let effects: [(&str, &str, u32, u32, u32); 11] = [
        ("{13541C20-8E33-11D0-9AD0-00A0C9A06E35}", "Constant Force", k_::CONSTANT, 0x8601, 0x3ED),
        ("{13541C21-8E33-11D0-9AD0-00A0C9A06E35}", "Ramp Force", k_::RAMP, 0x8602, 0x3EF),
        ("{13541C22-8E33-11D0-9AD0-00A0C9A06E35}", "Square Wave", k_::SQUARE, 0x8603, 0x3EF),
        ("{13541C23-8E33-11D0-9AD0-00A0C9A06E35}", "Sine Wave", k_::SINE, 0x8603, 0x3EF),
        ("{13541C24-8E33-11D0-9AD0-00A0C9A06E35}", "Triangle Wave", k_::TRIANGLE, 0x8603, 0x3EF),
        ("{13541C25-8E33-11D0-9AD0-00A0C9A06E35}", "Sawtooth Up Wave", k_::SAW_UP, 0x8603, 0x3EF),
        ("{13541C26-8E33-11D0-9AD0-00A0C9A06E35}", "Sawtooth Down Wave", k_::SAW_DOWN, 0x8603, 0x3EF),
        ("{13541C27-8E33-11D0-9AD0-00A0C9A06E35}", "Spring Force", k_::SPRING, 0xD804, 0x36D),
        ("{13541C28-8E33-11D0-9AD0-00A0C9A06E35}", "Damper Force", k_::DAMPER, 0xD804, 0x36D),
        ("{13541C29-8E33-11D0-9AD0-00A0C9A06E35}", "Inertia Force", k_::INERTIA, 0xD804, 0x36D),
        ("{13541C2A-8E33-11D0-9AD0-00A0C9A06E35}", "Friction Force", k_::FRICTION, 0xD804, 0x36D),
    ];
    for (guid, name, id, etype, params) in effects {
        let (e, _) = ff.create_subkey(format!(r"Effects\{guid}"))?;
        e.set_value("", &name)?;
        let mut a = Vec::with_capacity(20);
        for v in [id, etype, params, params, 0x30] {
            a.extend_from_slice(&v.to_le_bytes());
        }
        e.set_raw_value("Attributes", &bin(&a))?;
    }
    Ok(())
}

/// Pilote d'effets du G920 : le nôtre, côté machine et côté utilisateur. Le côté utilisateur
/// passe avant ; DirectInput, G HUB ou un ancien périphérique avec retour de force générique
/// peuvent y avoir laissé un autre pilote (mesuré : `{EEC6993A-…}`, le pilote HID PID de
/// Windows). Renvoie vrai si une valeur a dû être corrigée.
pub fn pin_clsid() -> bool {
    let mut fixed = false;
    for (hive, path) in [(Hive::Cu, OEM_KEY_USER), (Hive::Lm, OEM_KEY)] {
        let ours = x360wheel_ffb_oem::CLSID_STR;
        let current = root(hive)
            .open_subkey(format!(r"{path}\OEMForceFeedback"))
            .and_then(|k| k.get_value::<String, _>("CLSID"))
            .unwrap_or_default();
        if !current.eq_ignore_ascii_case(ours) {
            match root(hive).create_subkey(format!(r"{path}\OEMForceFeedback")).and_then(|(k, _)| k.set_value("CLSID", &ours)) {
                Ok(()) => fixed = true,
                Err(e) => journal::push(trf!("G920 driver not pinned ({hive:?}): {e}", "Pilote G920 non fixé ({hive:?}) : {e}")),
            }
        }
    }
    fixed
}

fn write_clsid(dll: &Path, wow32: bool) -> std::io::Result<()> {
    let (k, _) = RegKey::predef(HKEY_LOCAL_MACHINE).create_subkey_with_flags(clsid_key(), KEY_READ | KEY_WRITE | view(wow32))?;
    k.set_value("", &"x360wheel-ffb G920 force feedback driver")?;
    let (s, _) = k.create_subkey_with_flags("InprocServer32", KEY_READ | KEY_WRITE | view(wow32))?;
    s.set_value("", &dll.to_string_lossy().as_ref())?;
    s.set_value("ThreadingModel", &"Both")?;
    Ok(())
}

fn write_sdk(dll: &Path, wow32: bool) -> std::io::Result<()> {
    let (k, _) = RegKey::predef(HKEY_LOCAL_MACHINE).create_subkey_with_flags(sdk_key(), KEY_READ | KEY_WRITE | view(wow32))?;
    k.set_value("", &dll.to_string_lossy().as_ref())
}

/// Restaure ce qu'une session précédente avait modifié (arrêt, ou plantage).
pub fn end() {
    let path = backup_path();
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    let backup: Backup = match toml::from_str(&text) {
        Ok(b) => b,
        Err(e) => {
            journal::push(trf!("G920 registry backup unreadable ({e}), kept: {}", "Sauvegarde du registre G920 illisible ({e}), conservée : {}", path.display()));
            return;
        }
    };
    let mut errors = Vec::new();
    for t in &backup.trees {
        if let Err(e) = restore_tree(t) {
            errors.push(e);
        }
    }
    if errors.is_empty() {
        let _ = std::fs::remove_file(&path);
        journal::push(trf!("G920 force feedback driver unregistered, previous settings restored", "Pilote de retour de force G920 retiré, réglages précédents restaurés"));
    } else {
        journal::push(trf!("G920 registry not fully restored: {}", "Registre G920 incomplètement restauré : {}", errors.join("; ")));
    }
}

/// Inscrit le pilote pour la session (restaure d'abord une session précédente restée en place).
pub fn begin() -> Result<Session, String> {
    end();
    // Restauration incomplète : la sauvegarde d'origine est gardée telle quelle (jamais
    // remplacée par un état déjà modifié).
    let keep_backup = backup_path().exists();
    let dll64 = bundled_dll(true).and_then(|p| cache(&p, "x64"));
    let dll32 = bundled_dll(false).and_then(|p| cache(&p, "x86"));
    if dll64.is_none() {
        return Err(trf!("G920 force feedback driver not found ({})", "pilote de retour de force G920 introuvable ({})", x360wheel_ffb_oem::DLL_NAME));
    }
    install_bundled_sdk(true);
    install_bundled_sdk(false);
    let sdk64 = find_sdk(true);
    let sdk32 = find_sdk(false);

    let backup = Backup {
        trees: vec![
            snapshot(Hive::Lm, OEM_KEY, false),
            snapshot(Hive::Cu, OEM_KEY_USER, false),
            snapshot(Hive::Lm, &clsid_key(), false),
            snapshot(Hive::Lm, &clsid_key(), true),
            snapshot(Hive::Lm, &sdk_key(), false),
            snapshot(Hive::Lm, &sdk_key(), true),
        ],
    };
    let path = backup_path();
    if !keep_backup {
        let _ = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
        std::fs::write(&path, toml::to_string(&backup).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    }

    let res = (|| -> std::io::Result<()> {
        write_oem(Hive::Lm, OEM_KEY)?;
        // Côté utilisateur, DirectInput a pu inscrire lui-même un arbre (pilote générique et
        // numérotation HID PID des effets) : remplacé entièrement par le nôtre.
        delete_tree(Hive::Cu, OEM_KEY_USER, false);
        if let Err(e) = write_oem(Hive::Cu, OEM_KEY_USER) {
            journal::push(trf!("G920 user-side registration incomplete: {e}", "Inscription G920 côté utilisateur incomplète : {e}"));
        }
        write_clsid(dll64.as_deref().unwrap_or(Path::new("")), false)?;
        if let Some(d) = &dll32 {
            write_clsid(d, true)?;
        }
        if let Some(d) = &sdk64 {
            write_sdk(d, false)?;
        }
        if let Some(d) = &sdk32 {
            write_sdk(d, true)?;
        }
        pin_clsid();
        Ok(())
    })();
    if let Err(e) = res {
        end();
        return Err(trf!("G920 force feedback driver not registered: {e}", "pilote de retour de force G920 non inscrit : {e}"));
    }
    let s = Session { dll64, dll32, sdk: sdk64.is_some() || sdk32.is_some() };
    journal::push(trf!(
        "G920 force feedback driver registered (64-bit{}){}",
        "Pilote de retour de force G920 inscrit (64 bits{}){}",
        if s.dll32.is_some() { " + 32-bit" } else { "" },
        if s.sdk { " ; Logitech SDK declared" } else { "" }
    ));
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sauvegarde puis restauration d'un arbre de test sous HKCU.
    #[test]
    fn snapshot_and_restore_round_trip() {
        let path = r"Software\x360wheel-ffb-test\oemreg";
        delete_tree(Hive::Cu, r"Software\x360wheel-ffb-test", false);
        let (k, _) = root(Hive::Cu).create_subkey(path).unwrap();
        k.set_value("Name", &"before").unwrap();
        let (c, _) = k.create_subkey(r"Child\Empty").unwrap();
        drop(c);
        k.create_subkey("Child").unwrap().0.set_value("N", &5u32).unwrap();
        let t = snapshot(Hive::Cu, path, false);
        assert!(t.existed);

        k.set_value("Name", &"after").unwrap();
        k.create_subkey("Extra").unwrap();
        restore_tree(&t).unwrap();
        let k = root(Hive::Cu).open_subkey(path).unwrap();
        assert_eq!(k.get_value::<String, _>("Name").unwrap(), "before");
        assert_eq!(k.open_subkey("Child").unwrap().get_value::<u32, _>("N").unwrap(), 5);
        assert!(k.open_subkey(r"Child\Empty").is_ok());
        assert!(k.open_subkey("Extra").is_err());

        // Arbre absent avant : supprimé à la restauration.
        let t2 = snapshot(Hive::Cu, r"Software\x360wheel-ffb-test\absent", false);
        root(Hive::Cu).create_subkey(r"Software\x360wheel-ffb-test\absent").unwrap();
        restore_tree(&t2).unwrap();
        assert!(root(Hive::Cu).open_subkey(r"Software\x360wheel-ffb-test\absent").is_err());
        delete_tree(Hive::Cu, r"Software\x360wheel-ffb-test", false);
    }
}
