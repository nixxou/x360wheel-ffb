//! Actions d'installation proposées par la page d'accueil. Elles s'exécutent dans un fil à
//! part ; celles qui touchent au système demandent les droits administrateur à Windows.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;

use crate::system;
use crate::{tr, trf};

pub const ZADIG_URL: &str = "https://github.com/pbatard/libwdi/releases/download/v1.5.1/zadig-2.9.exe";
pub const ZADIG_FILE: &str = "zadig-2.9.exe";
pub const ZADIG_SIGNER: &str = "Akeo Consulting";
pub const ZADIG_SIZE: &str = "5.1 MB";

pub const VJOY_URL: &str =
    "https://github.com/BrunnerInnovation/vJoy/releases/download/v2.2.2.0/vJoySetup_v2.2.2.0_Win10_Win11.exe";
pub const VJOY_FILE: &str = "vJoySetup_v2.2.2.0_Win10_Win11.exe";
pub const VJOY_SIGNER: &str = "Brunner Elektronik AG";
pub const VJOY_SIZE: &str = "5.1 MB";
/// Version attendue de la DLL et du pilote vJoy (2.2.2).
pub const VJOY_VERSION: u16 = 0x222;

/// Configuration d'un périphérique vJoy de volant : axes X Y Z, 16 boutons, 1 POV discret,
/// tous les effets.
pub fn vjoy_args(rid: u32) -> String {
    format!("{rid} -f -a x y z -b 16 -s 1 -e all")
}

/// Périphériques vJoy à créer : 11, puis un par volant supplémentaire connecté.
/// Ceux qui existent déjà avec la bonne configuration ne sont pas recréés : recréer un
/// périphérique redémarre vJoy, et un jeu ouvert perdrait le volant.
fn wanted_devices() -> Vec<u32> {
    let n = crate::vjoy::WANTED_DEVICES.load(std::sync::atomic::Ordering::Relaxed).clamp(1, crate::protocol::SLOTS);
    let vj = crate::vjoy::get().ok();
    (0..n)
        .map(crate::vjoy::device_for_slot)
        .filter(|rid| !vj.as_ref().is_some_and(|vj| crate::diagnostics::vjoy1_problems(&vj.caps(*rid)).is_empty()))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    InstallWinUsb,
    /// Solution de secours : Zadig, si l'installation directe échoue.
    OpenZadig,
    RestoreMicrosoftDriver,
    InstallVjoy,
    UninstallVjoy,
    /// vJoy retiré entièrement, même si d'autres périphériques vJoy existent (confirmé).
    UninstallVjoyAll,
    ConfigureVjoy1,
    InstallWinUhid,
    EnableTestMode,
    DisableTestMode,
    UninstallWinUhid,
    InstallVigem,
    UninstallVigem,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Action::InstallWinUsb => tr!("Install the WinUSB driver", "Installer le pilote WinUSB"),
            Action::OpenZadig => tr!("Use Zadig instead", "Passer plutôt par Zadig"),
            Action::RestoreMicrosoftDriver => tr!("Restore the Microsoft driver", "Revenir au pilote Microsoft"),
            Action::InstallVjoy => tr!("Install vJoy 2.2.2", "Installer vJoy 2.2.2"),
            Action::UninstallVjoy => tr!("Uninstall vJoy", "Désinstaller vJoy"),
            Action::UninstallVjoyAll => tr!("Uninstall vJoy completely", "Désinstaller vJoy entièrement"),
            Action::ConfigureVjoy1 => tr!("Configure vJoy 11 automatically", "Configurer vJoy 11 automatiquement"),
            Action::InstallWinUhid => tr!("Install the WinUHid driver", "Installer le pilote WinUHid"),
            Action::EnableTestMode => tr!("Turn on Windows test mode", "Activer le mode test de Windows"),
            Action::DisableTestMode => tr!("Turn off Windows test mode", "Désactiver le mode test de Windows"),
            Action::UninstallWinUhid => tr!("Uninstall WinUHid", "Désinstaller WinUHid"),
            Action::InstallVigem => tr!("Install ViGEmBus", "Installer ViGEmBus"),
            Action::UninstallVigem => tr!("Uninstall ViGEmBus", "Désinstaller ViGEmBus"),
        }
    }

    /// Texte de confirmation montré avant de lancer l'action.
    pub fn confirmation(self) -> String {
        match self {
            Action::InstallWinUsb => tr!(
                "Put the receiver on Windows' own WinUSB driver (C:\\Windows\\INF\\winusb.inf, from Microsoft): nothing is downloaded, signed or added to trusted certificates. Xbox 360 wireless controllers will stop working through XInput until you restore the Microsoft driver. Requires administrator rights.",
                "Passer le récepteur sur le pilote WinUSB fourni avec Windows (C:\\Windows\\INF\\winusb.inf, de Microsoft) : rien n'est téléchargé, signé ni ajouté aux certificats de confiance. Les manettes 360 sans fil ne marcheront plus en XInput tant que vous ne remettez pas le pilote Microsoft. Demande les droits administrateur."
            )
            .to_string(),
            Action::OpenZadig => trf!(
                "Download Zadig 2.9 ({ZADIG_SIZE}) from github.com/pbatard/libwdi, check its signature and open it. Zadig asks for administrator rights; follow the steps shown here.",
                "Télécharger Zadig 2.9 ({ZADIG_SIZE}) depuis github.com/pbatard/libwdi, vérifier sa signature et l'ouvrir. Zadig demande les droits administrateur ; suivez les étapes affichées ici."
            ),
            Action::RestoreMicrosoftDriver => tr!(
                "Remove the WinUSB driver from the receiver so that Windows puts back its own driver. Xbox 360 wireless controllers will work again through XInput, but this application will no longer see the wheel. Requires administrator rights.",
                "Retirer le pilote WinUSB du récepteur pour que Windows remette son propre pilote. Les manettes 360 sans fil remarcheront avec XInput, mais cette application ne verra plus le volant. Demande les droits administrateur."
            )
            .to_string(),
            Action::InstallVjoy if crate::vjoypkg::bundle_dir().is_some() => tr!(
                "Install the vJoy 2.2.2 driver shipped with this application (signed by its authors, unchanged), then create vJoy 11 with steering, two pedals, 16 buttons, a D-pad and every force feedback effect. Nothing is downloaded. Requires administrator rights.",
                "Installer le pilote vJoy 2.2.2 livré avec l'application (signé par ses auteurs, non modifié), puis créer vJoy 11 avec la direction, deux pédales, 16 boutons, une croix et tous les effets de retour de force. Rien n'est téléchargé. Demande les droits administrateur."
            )
            .to_string(),
            Action::InstallVjoy => trf!(
                "Download the official vJoy 2.2.2 installer ({VJOY_SIZE}) from github.com/BrunnerInnovation/vJoy, check its signature, install it without its wizard, then configure vJoy 11. Requires administrator rights.",
                "Télécharger l'installateur officiel de vJoy 2.2.2 ({VJOY_SIZE}) depuis github.com/BrunnerInnovation/vJoy, vérifier sa signature, l'installer sans son assistant, puis configurer vJoy 11. Demande les droits administrateur."
            ),
            Action::UninstallVjoyAll => tr!(
                "Remove the vJoy driver and every vJoy device, including those used by other software.",
                "Retirer le pilote vJoy et tous les périphériques vJoy, y compris ceux utilisés par d'autres logiciels."
            )
            .to_string(),
            Action::UninstallVjoy => tr!(
                "Remove this application's vJoy devices (11 to 14). The vJoy driver itself is removed only if no other vJoy device exists, so devices created by other software or by you (vJoy 1…) are left alone. Requires administrator rights.",
                "Retirer les périphériques vJoy de l'application (11 à 14). Le pilote vJoy lui-même n'est retiré que s'il n'existe aucun autre périphérique vJoy : ceux créés par d'autres logiciels ou par vous (vJoy 1…) ne sont pas touchés. Demande les droits administrateur."
            )
            .to_string(),
            Action::ConfigureVjoy1 => tr!(
                "Recreate vJoy device 11 with steering, two pedal axes, 16 buttons, a D-pad and every force feedback effect. The bridge stops during the change. Requires administrator rights.",
                "Recréer le périphérique vJoy 11 avec la direction, deux axes de pédales, 16 boutons, une croix et tous les effets de retour de force. Le pont s'arrête pendant la modification. Demande les droits administrateur."
            )
            .to_string(),
            Action::InstallWinUhid => tr!(
                "Install the WinUHid virtual device driver built from third_party/WinUHid: its test certificate is added to the machine's trusted authorities. Windows test signing must be on (otherwise nothing is changed). Requires administrator rights.",
                "Installer le pilote de périphérique virtuel WinUHid compilé depuis third_party/WinUHid : son certificat de test est ajouté aux autorités de confiance de la machine. Le mode test de Windows doit être actif (sinon rien n'est modifié). Demande les droits administrateur."
            )
            .to_string(),
            Action::EnableTestMode => tr!(
                "Allow Windows to load test-signed drivers such as WinUHid (bcdedit /set testsigning on). Windows then shows « Test Mode » in a corner of the desktop. Takes effect after a restart; you will be asked before restarting. Requires administrator rights.",
                "Autoriser Windows à charger les pilotes signés en mode test, comme WinUHid (bcdedit /set testsigning on). Windows affiche alors « Mode test » dans un coin du bureau. Prend effet après un redémarrage ; on vous demandera avant de redémarrer. Demande les droits administrateur."
            )
            .to_string(),
            Action::DisableTestMode => tr!(
                "Go back to normal Windows mode (bcdedit /set testsigning off). Takes effect after a restart; you will be asked before restarting. If the virtual G920 no longer works afterwards, turn test mode back on. Requires administrator rights.",
                "Revenir au mode normal de Windows (bcdedit /set testsigning off). Prend effet après un redémarrage ; on vous demandera avant de redémarrer. Si le G920 virtuel ne marche plus ensuite, réactivez le mode test. Demande les droits administrateur."
            )
            .to_string(),
            Action::UninstallWinUhid => tr!(
                "Remove the WinUHid device, its driver and its test certificate. Test signing is not changed. Requires administrator rights.",
                "Retirer le périphérique WinUHid, son pilote et son certificat de test. Le mode test n'est pas modifié. Demande les droits administrateur."
            )
            .to_string(),
            Action::InstallVigem => tr!(
                "Install the ViGEmBus driver shipped with this application (Nefarius, signed by Microsoft, unchanged). It creates the virtual Xbox 360 controllers. Nothing is downloaded. Requires administrator rights.",
                "Installer le pilote ViGEmBus livré avec l'application (Nefarius, signé par Microsoft, non modifié). C'est lui qui crée les manettes Xbox 360 virtuelles. Rien n'est téléchargé. Demande les droits administrateur."
            )
            .to_string(),
            Action::UninstallVigem => tr!(
                "Remove the ViGEmBus driver. Other software may use it too (DS4Windows, BetterJoy, Steam Input tools, emulators…): they will no longer be able to create virtual controllers. Requires administrator rights.",
                "Retirer le pilote ViGEmBus. D'autres logiciels l'utilisent peut-être aussi (DS4Windows, BetterJoy, outils de manettes, émulateurs…) : ils ne pourront plus créer de manettes virtuelles. Demande les droits administrateur."
            )
            .to_string(),
        }
    }

    /// L'action a besoin que le pont soit arrêté (récepteur ou vJoy libérés).
    pub fn needs_bridge_stopped(self) -> bool {
        !matches!(self, Action::InstallWinUsb | Action::OpenZadig | Action::InstallVjoy | Action::InstallWinUhid | Action::EnableTestMode | Action::DisableTestMode | Action::InstallVigem)
    }

    pub fn run(self) -> Result<String, String> {
        match self {
            Action::InstallWinUsb => install_winusb_direct(),
            Action::OpenZadig => install_winusb(),
            Action::RestoreMicrosoftDriver => restore_microsoft_driver(),
            Action::InstallVjoy => install_vjoy(),
            Action::UninstallVjoy => uninstall_vjoy(false),
            Action::UninstallVjoyAll => uninstall_vjoy(true),
            Action::ConfigureVjoy1 => configure_vjoy1(),
            Action::InstallWinUhid => winuhid_script("tools/install-winuhid.ps1"),
            Action::UninstallWinUhid => winuhid_script("tools/uninstall-winuhid.ps1"),
            Action::EnableTestMode => test_mode(true),
            Action::DisableTestMode => test_mode(false),
            Action::InstallVigem => run_self_elevated("--install-vigem"),
            Action::UninstallVigem => run_self_elevated("--uninstall-vigem"),
        }
    }
}

/// Relance l'application en administrateur avec `arg` (voir main.rs) et rend son compte rendu.
fn run_self_elevated(arg: &str) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let result = system::work_dir()?.join(crate::CLI_RESULT_FILE);
    let _ = std::fs::remove_file(&result);
    let code = system::run_elevated(&exe, arg, false)?;
    let text = std::fs::read_to_string(&result).unwrap_or_default();
    if code != 0 {
        return Err(text);
    }
    Ok(text)
}

fn winuhid_script(relative: &str) -> Result<String, String> {
    let script = system::find_near_exe(relative).ok_or_else(|| trf!("{relative} not found", "{relative} introuvable"))?;
    let (code, out) = system::run_elevated_powershell(&format!("& '{}'\r\nif ($LASTEXITCODE) {{ exit $LASTEXITCODE }}", script.display()))?;
    match code {
        0 => Ok(system::transcript_body(&out).lines().filter(|l| !l.trim().is_empty()).last().unwrap_or("ok").to_string()),
        2 => Err(tr!(
            "Windows test signing is off: nothing was changed. Turn it on (bcdedit /set testsigning on, Secure Boot off), restart, then try again.",
            "Le mode test de Windows est inactif : rien n'a été modifié. Activez-le (bcdedit /set testsigning on, Secure Boot désactivé), redémarrez, puis réessayez."
        )
        .to_string()),
        c => Err(trf!("failed (code {c}):\n{out}", "échec (code {c}) :\n{out}")),
    }
}

/// L'action change un réglage qui ne prend effet qu'au redémarrage de Windows.
impl Action {
    pub fn needs_restart(self) -> bool {
        matches!(self, Action::EnableTestMode | Action::DisableTestMode)
    }
}

fn test_mode(on: bool) -> Result<String, String> {
    if on && system::secure_boot_on() {
        return Err(tr!(
            "Secure Boot is on: Windows refuses test mode. Turn Secure Boot off in the PC's UEFI/BIOS settings, then try again.",
            "Secure Boot est actif : Windows refuse le mode test. Désactivez Secure Boot dans les réglages UEFI/BIOS du PC, puis réessayez."
        )
        .to_string());
    }
    let value = if on { "on" } else { "off" };
    let (code, out) = system::run_elevated_powershell(&format!("bcdedit.exe /set '{{current}}' testsigning {value}\r\nif ($LASTEXITCODE) {{ exit $LASTEXITCODE }}"))?;
    if code != 0 {
        return Err(trf!("bcdedit failed (code {code}):\n{out}", "échec de bcdedit (code {code}) :\n{out}"));
    }
    Ok(if on {
        tr!("Test mode will be on after the restart.", "Le mode test sera actif après le redémarrage.")
    } else {
        tr!("Test mode will be off after the restart.", "Le mode test sera désactivé après le redémarrage.")
    }
    .to_string())
}

fn fetch(url: &str, file: &str, signer: &str) -> Result<PathBuf, String> {
    let path = system::work_dir()?.join(file);
    if !path.exists() || system::verify_signature(&path, signer).is_err() {
        system::download(url, file).map_err(|e| trf!("download failed: {e}", "téléchargement impossible : {e}"))?;
    }
    system::verify_signature(&path, signer).map_err(|e| {
        let _ = std::fs::remove_file(&path);
        trf!("{file}: {e} — file deleted", "{file} : {e} — fichier supprimé")
    })?;
    Ok(path)
}

/// Relance l'application en administrateur avec `--install-winusb` (voir winusb.rs).
fn install_winusb_direct() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let result = system::work_dir()?.join(crate::CLI_RESULT_FILE);
    let _ = std::fs::remove_file(&result);
    let code = system::run_elevated(&exe, "--install-winusb", false)?;
    let text = std::fs::read_to_string(&result).unwrap_or_default();
    if code != 0 {
        return Err(text);
    }
    Ok(text.lines().last().unwrap_or("ok").to_string())
}

fn install_winusb() -> Result<String, String> {
    let zadig = fetch(ZADIG_URL, ZADIG_FILE, ZADIG_SIGNER)?;
    // Réglages lus par Zadig au démarrage : lister tous les périphériques, WinUSB par défaut.
    let ini = "[general]\r\nadvanced_mode = false\r\nexit_on_success = true\r\n\r\n[device]\r\nlist_all = true\r\ninclude_hubs = false\r\ntrim_whitespaces = true\r\n\r\n[driver]\r\ndefault_driver = 0\r\n";
    std::fs::write(zadig.with_file_name("zadig.ini"), ini).map_err(|e| e.to_string())?;
    system::launch(&zadig, &[])?;
    Ok(tr!(
        "Zadig is open. Follow the steps below, then click « Check again ».",
        "Zadig est ouvert. Suivez les étapes ci-dessous, puis cliquez sur « Vérifier à nouveau »."
    )
    .to_string())
}

fn restore_microsoft_driver() -> Result<String, String> {
    let script = r#"
$dev = Get-PnpDevice -PresentOnly | Where-Object { $_.InstanceId -match '^USB\\VID_045E&PID_(0719|0291|02A9)\\' } | Select-Object -First 1
if (-not $dev) { throw 'receiver not found / récepteur introuvable' }
Write-Output "device: $($dev.InstanceId) $($dev.FriendlyName)"
$inf = (Get-PnpDeviceProperty -InstanceId $dev.InstanceId -KeyName DEVPKEY_Device_DriverInfPath).Data
Write-Output "driver: $inf"
if ($inf -like 'oem*.inf') {
    pnputil.exe /delete-driver $inf /uninstall /force
} else {
    pnputil.exe /remove-device "$($dev.InstanceId)"
}
pnputil.exe /scan-devices
"#;
    let (code, out) = system::run_elevated_powershell(script)?;
    if code != 0 {
        return Err(trf!("failed (code {code}):\n{out}", "échec (code {code}) :\n{out}"));
    }
    Ok(tr!(
        "Microsoft driver restored. Unplug and plug the receiver back in if Windows does not pick it up.",
        "Pilote Microsoft rétabli. Débranchez et rebranchez le récepteur si Windows ne le reprend pas."
    )
    .to_string())
}

/// Exécuté par l'application relancée en administrateur (`--install-vjoy`) : pilote livré,
/// puis vJoy activé et vJoy 11 créé avec notre configuration, comme le ferait l'installateur.
pub fn install_vjoy_bundled_elevated() -> Result<String, String> {
    let mut log = crate::vjoypkg::install()?;
    let exe = crate::vjoy::dll_path().with_file_name("vJoyConfig.exe");
    if !exe.exists() {
        return Err(trf!("{} not found", "{} introuvable", exe.display()));
    }
    // Laisser Windows démarrer le périphérique avant de le configurer.
    std::thread::sleep(std::time::Duration::from_secs(2));
    let mut runs: Vec<Vec<String>> = vec![vec!["enable".into(), "on".into()]];
    runs.extend(wanted_devices().into_iter().map(|rid| vjoy_args(rid).split_whitespace().map(String::from).collect()));
    for a in runs {
        let out = std::process::Command::new(&exe)
            .args(&a)
            .creation_flags(0x0800_0000)
            .output()
            .map_err(|e| format!("vJoyConfig : {e}"))?;
        log.push_str(&format!("\nvJoyConfig {} → {}", a.join(" "), out.status.code().unwrap_or(-1)));
    }
    Ok(log)
}

/// vJoy livré avec l'application : une seule demande de droits, aucune fenêtre.
fn install_vjoy_bundled() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let result = system::work_dir()?.join(crate::CLI_RESULT_FILE);
    let _ = std::fs::remove_file(&result);
    let n = crate::vjoy::WANTED_DEVICES.load(std::sync::atomic::Ordering::Relaxed);
    let code = system::run_elevated(&exe, &format!("--install-vjoy {n}"), false)?;
    let text = std::fs::read_to_string(&result).unwrap_or_default();
    if code != 0 {
        return Err(text);
    }
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let ok = crate::vjoy::get().map(|vj| crate::diagnostics::vjoy1_problems(&vj.caps(crate::vjoy::FIRST_DEVICE)).is_empty()).unwrap_or(false);
    if !ok {
        return Ok(trf!(
            "vJoy installed, but vJoy 11 does not have the expected configuration yet. Restart Windows if asked, then click « Configure vJoy 11 ».\n{text}",
            "vJoy installé, mais vJoy 11 n'a pas encore la configuration attendue. Redémarrez Windows si demandé, puis cliquez sur « Configurer vJoy 11 ».\n{text}"
        ));
    }
    Ok(tr!("vJoy installed and vJoy 11 configured.", "vJoy installé et vJoy 11 configuré.").to_string())
}

fn install_vjoy() -> Result<String, String> {
    if crate::vjoypkg::bundle_dir().is_some() {
        return install_vjoy_bundled();
    }
    let setup = fetch(VJOY_URL, VJOY_FILE, VJOY_SIGNER)?;
    // Installateur Inno Setup officiel, sans ses fenêtres.
    let code = system::run_elevated(&setup, "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART", false)?;
    if code != 0 {
        return Err(trf!("the installer ended with code {code}", "l'installateur s'est terminé avec le code {code}"));
    }
    // Puis vJoy 11 configuré dans la foulée.
    std::thread::sleep(std::time::Duration::from_secs(2));
    match configure_vjoy1() {
        Ok(_) => Ok(tr!("vJoy installed and vJoy 11 configured.", "vJoy installé et vJoy 11 configuré.").to_string()),
        Err(e) => Ok(trf!(
            "vJoy installed, but vJoy 11 is not configured yet ({e}). Restart Windows if asked, then click « Configure vJoy 11 ».",
            "vJoy installé, mais vJoy 11 n'est pas encore configuré ({e}). Redémarrez Windows si demandé, puis cliquez sur « Configurer vJoy 11 »."
        )),
    }
}

/// Désinstalleur de vJoy, d'après la liste « Programmes et fonctionnalités » de Windows.
pub fn vjoy_uninstaller() -> Option<PathBuf> {
    let hklm = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
    for root in [
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
    ] {
        let Ok(list) = hklm.open_subkey(root) else { continue };
        for name in list.enum_keys().flatten() {
            let Ok(k) = list.open_subkey(&name) else { continue };
            let display: String = k.get_value("DisplayName").unwrap_or_default();
            if !display.to_ascii_lowercase().contains("vjoy") {
                continue;
            }
            let cmd: String = k.get_value("UninstallString").unwrap_or_default();
            let exe = cmd.trim().trim_start_matches('"').split('"').next().unwrap_or("").trim().to_string();
            let path = PathBuf::from(exe);
            if path.exists() {
                return Some(path);
            }
        }
    }
    let base = std::env::var_os("ProgramFiles").map(PathBuf::from).unwrap_or_else(|| r"C:\Program Files".into());
    Some(base.join("vJoy").join("unins000.exe")).filter(|p| p.exists())
}

/// Périphériques vJoy configurés dans le registre (numéros des clés DeviceNN).
pub fn vjoy_configured_devices() -> Vec<u32> {
    let hklm = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
    let Ok(params) = hklm.open_subkey(r"SYSTEM\CurrentControlSet\Services\vjoy\Parameters") else { return Vec::new() };
    params
        .enum_keys()
        .flatten()
        .filter_map(|k| k.strip_prefix("Device").and_then(|n| n.parse().ok()))
        .collect()
}

fn vjoy_hidden_file() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("x360wheel-ffb").join("vjoy-hidden.txt")
}

/// Une seule opération vJoyConfig à la fois (retrait et remise peuvent se suivre de près).
static VJOY_SESSION: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn run_vjoy_config(args: &[String]) -> i32 {
    let exe = crate::vjoy::dll_path().with_file_name("vJoyConfig.exe");
    std::process::Command::new(&exe)
        .args(args)
        .creation_flags(0x0800_0000)
        .output()
        .map(|o| o.status.code().unwrap_or(-1))
        .unwrap_or(-1)
}

/// Sortie vJoy désactivée (application en administrateur) : le périphérique vJoy est désactivé,
/// pour qu'un jeu ne choisisse pas un « volant vJoy » immobile, ni ne lui envoie ses effets. La
/// configuration de vJoy 11 à 14 n'est pas touchée (la supprimer relance le pilote vJoy).
/// Désactivation polie : si vJoy est ouvert par un programme, rien ne change et on réessaie plus
/// tard ([`hide_our_vjoy`] est rappelé régulièrement). Si d'autres logiciels ont leurs propres
/// vJoy (1 à 10), on n'y touche pas.
pub fn hide_our_vjoy() {
    std::thread::spawn(hide_our_vjoy_now);
}

/// Refus déjà signalé (vJoy ouvert, ou utilisé par d'autres logiciels) : pas de répétition.
static VJOY_HIDE_REPORTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// [`hide_our_vjoy`] en attendant la fin.
pub fn hide_our_vjoy_now() {
    use crate::rootdrv::Toggle;
    use std::sync::atomic::Ordering;
    let _g = VJOY_SESSION.lock().unwrap_or_else(|e| e.into_inner());
    let f = vjoy_hidden_file();
    let note = std::fs::read_to_string(&f).unwrap_or_default();
    match crate::vjoypkg::is_disabled() {
        None => return, // pas de vJoy
        Some(true) => {
            // Déjà désactivé (par nous ou avant) : noté pour le réactiver avec la sortie vJoy.
            if !note.split_whitespace().any(|w| w == "disabled") {
                let _ = std::fs::write(&f, format!("{note} disabled").trim());
            }
            return;
        }
        Some(false) => {}
    }
    let others: Vec<u32> = vjoy_configured_devices().into_iter().filter(|r| crate::vjoy::slot_for_device(*r).is_none()).collect();
    if !others.is_empty() {
        if !VJOY_HIDE_REPORTED.swap(true, Ordering::Relaxed) {
            let list = others.iter().map(u32::to_string).collect::<Vec<_>>().join(", ");
            crate::journal::push(trf!(
                "vJoy left visible: vJoy {list} belongs to other software",
                "vJoy laissé visible : vJoy {list} sert à d'autres logiciels"
            ));
        }
        return;
    }
    match crate::vjoypkg::set_enabled(false) {
        Toggle::Done(n) if n > 0 => {
            let _ = std::fs::create_dir_all(f.parent().unwrap_or(std::path::Path::new(".")));
            let _ = std::fs::write(&f, format!("{note} disabled").trim());
            VJOY_HIDE_REPORTED.store(false, Ordering::Relaxed);
            crate::journal::push(trf!("vJoy output off: vJoy device disabled", "Sortie vJoy désactivée : périphérique vJoy désactivé"));
        }
        Toggle::Done(_) => {}
        Toggle::InUse => {
            if !VJOY_HIDE_REPORTED.swap(true, Ordering::Relaxed) {
                // Qui l'a ouvert ? (parcours des poignées ouvertes, au plus 10 s)
                let who = match crate::vjoypkg::holders() {
                    Some(v) if !v.is_empty() => {
                        let mut v = v;
                        v.sort();
                        v.dedup();
                        v.join(", ")
                    }
                    Some(_) => tr!("no program found (Windows may need a restart)", "aucun programme trouvé (Windows doit peut-être être redémarré)").to_string(),
                    None => tr!("search too long, abandoned", "recherche trop longue, abandonnée").to_string(),
                };
                crate::journal::push(trf!(
                    "vJoy is open ({who}): left as is, retried every 15 s",
                    "vJoy est ouvert ({who}) : laissé tel quel, nouvel essai toutes les 15 s"
                ));
            }
        }
        Toggle::Failed(e) => {
            if !VJOY_HIDE_REPORTED.swap(true, Ordering::Relaxed) {
                crate::journal::push(trf!("vJoy device not disabled: {e}", "Périphérique vJoy non désactivé : {e}"));
            }
        }
    }
}

/// vJoy désactivé ou retiré par nous et pas encore remis.
pub fn vjoy_hidden() -> bool {
    vjoy_hidden_file().exists()
}

/// Sortie vJoy réactivée : périphérique vJoy réactivé (jamais de redémarrage), et vJoy 11 à 14
/// recréés s'ils avaient été supprimés par une ancienne version. Application en administrateur ;
/// attend la fin.
pub fn restore_our_vjoy_now() -> Result<String, String> {
    use crate::rootdrv::Toggle;
    let _g = VJOY_SESSION.lock().unwrap_or_else(|e| e.into_inner());
    let f = vjoy_hidden_file();
    let Ok(text) = std::fs::read_to_string(&f) else { return Ok(String::new()) };
    let mut log = Vec::new();
    if text.split_whitespace().any(|w| w == "disabled") || crate::vjoypkg::is_disabled() == Some(true) {
        match crate::vjoypkg::set_enabled(true) {
            Toggle::Done(_) => log.push(tr!("vJoy device enabled again", "Périphérique vJoy réactivé").to_string()),
            Toggle::InUse => {}
            Toggle::Failed(e) => return Err(trf!("vJoy device not enabled again: {e}", "Périphérique vJoy non réactivé : {e}")),
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
    let ids: Vec<u32> = text.split_whitespace().filter_map(|n| n.parse().ok()).collect();
    let configured = vjoy_configured_devices();
    let missing: Vec<u32> = ids.iter().copied().filter(|r| !configured.contains(r)).collect();
    for rid in &missing {
        let args: Vec<String> = vjoy_args(*rid).split_whitespace().map(String::from).collect();
        run_vjoy_config(&args);
    }
    let configured = vjoy_configured_devices();
    if ids.iter().all(|r| configured.contains(r)) {
        let _ = std::fs::remove_file(&f);
        if !missing.is_empty() {
            let list = missing.iter().map(u32::to_string).collect::<Vec<_>>().join(", ");
            log.push(trf!("vJoy {list} recreated", "vJoy {list} recréé"));
        }
        Ok(log.join("\n"))
    } else {
        Err(tr!("vJoy devices not all recreated", "périphériques vJoy pas tous recréés").to_string())
    }
}

/// [`restore_our_vjoy_now`] sans bloquer l'interface.
pub fn restore_our_vjoy() {
    std::thread::spawn(|| match restore_our_vjoy_now() {
        Ok(m) if !m.is_empty() => crate::journal::push(m),
        Ok(_) => {}
        Err(e) => crate::journal::push(e),
    });
}

/// Mode vJoy sans droits administrateur : remise de vJoy par l'application relancée en
/// administrateur (une demande de droits).
pub fn restore_our_vjoy_elevated() -> Result<String, String> {
    run_self_elevated("--restore-vjoy")
}

/// Désinstallation de vJoy (application en administrateur, `--uninstall-vjoy`) : on retire
/// nos périphériques (11 à 14) ; le pilote n'est retiré que si aucun autre périphérique vJoy
/// n'existe, pour ne pas casser ceux qu'un autre logiciel ou l'utilisateur a créés.
pub fn uninstall_vjoy_elevated(all: bool) -> Result<String, String> {
    let mut log = Vec::new();
    // Désinstallation complète : toutes les configurations, sinon elles restent dans le
    // registre et réapparaissent à la prochaine installation de vJoy.
    let ours: Vec<u32> = vjoy_configured_devices().into_iter().filter(|rid| all || crate::vjoy::slot_for_device(*rid).is_some()).collect();
    if !ours.is_empty() {
        let exe = crate::vjoy::dll_path().with_file_name("vJoyConfig.exe");
        let mut args = vec!["-d".to_string()];
        args.extend(ours.iter().map(u32::to_string));
        let out = std::process::Command::new(&exe)
            .args(&args)
            .creation_flags(0x0800_0000)
            .output()
            .map_err(|e| format!("vJoyConfig : {e}"))?;
        let list = ours.iter().map(u32::to_string).collect::<Vec<_>>().join(", ");
        log.push(trf!("vJoy devices {list} removed (code {})", "périphériques vJoy {list} retirés (code {})", out.status.code().unwrap_or(-1)));
    }
    let others: Vec<u32> = vjoy_configured_devices().into_iter().filter(|rid| crate::vjoy::slot_for_device(*rid).is_none()).collect();
    if !others.is_empty() && !all {
        let list = others.iter().map(u32::to_string).collect::<Vec<_>>().join(", ");
        log.push(trf!(
            "vJoy driver kept: vJoy {list} may be used by other software. Remove them with « Configure vJoy » if you don't need them, then uninstall again.",
            "Pilote vJoy conservé : vJoy {list} peut servir à d'autres logiciels. Supprimez-les avec « Configure vJoy » si vous n'en avez pas besoin, puis désinstallez à nouveau."
        ));
        return Ok(log.join("\n"));
    }
    // Plus aucun périphérique : on retire vJoy entièrement.
    if let Some(uninstaller) = vjoy_uninstaller() {
        let status = std::process::Command::new(&uninstaller)
            .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(trf!("the vJoy uninstaller ended with code {}", "le désinstalleur de vJoy s'est terminé avec le code {}", status.code().unwrap_or(-1)));
        }
        log.push(tr!("vJoy uninstalled (official uninstaller).", "vJoy désinstallé (désinstalleur officiel).").to_string());
    } else {
        log.push(crate::vjoypkg::uninstall()?);
    }
    Ok(log.join("\n"))
}

/// Autres périphériques vJoy que les nôtres (vJoy 1…), à signaler avant une désinstallation.
pub fn other_vjoy_devices() -> Vec<u32> {
    vjoy_configured_devices().into_iter().filter(|rid| crate::vjoy::slot_for_device(*rid).is_none()).collect()
}

fn uninstall_vjoy(all: bool) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let result = system::work_dir()?.join(crate::CLI_RESULT_FILE);
    let _ = std::fs::remove_file(&result);
    let code = system::run_elevated(&exe, if all { "--uninstall-vjoy-all" } else { "--uninstall-vjoy" }, false)?;
    let text = std::fs::read_to_string(&result).unwrap_or_default();
    if code == 0 { Ok(text) } else { Err(text) }
}

fn configure_vjoy1() -> Result<String, String> {
    let exe = crate::vjoy::dll_path().with_file_name("vJoyConfig.exe");
    if !exe.exists() {
        return Err(trf!("{} not found: install vJoy first", "{} introuvable : installez d'abord vJoy", exe.display()));
    }
    // Une seule demande de droits pour activer vJoy et créer les périphériques des volants.
    let mut script = format!("& '{}' enable on", exe.display());
    for rid in wanted_devices() {
        script.push_str(&format!("\r\n& '{}' {}", exe.display(), vjoy_args(rid)));
    }
    let (code, _log) = system::run_elevated_powershell(&script)?;
    // Le code de sortie de vJoyConfig n'est pas documenté : on vérifie le résultat.
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let ok = crate::vjoy::get().map(|vj| crate::diagnostics::vjoy1_problems(&vj.caps(crate::vjoy::FIRST_DEVICE)).is_empty()).unwrap_or(false);
    if !ok {
        return Err(trf!(
            "vJoy 11 is still not configured as expected (vJoyConfig code {code})",
            "vJoy 11 n'a toujours pas la configuration attendue (code de vJoyConfig {code})"
        ));
    }
    Ok(tr!("vJoy 11 configured.", "vJoy 11 configuré.").to_string())
}
