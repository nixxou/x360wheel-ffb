//! Outils Windows : lancer un programme avec les droits administrateur, télécharger un
//! fichier, vérifier sa signature.

use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// Lance `exe` avec les droits administrateur (fenêtre de confirmation de Windows) et attend
/// la fin. Renvoie le code de sortie.
pub fn run_elevated(exe: &Path, args: &str, visible: bool) -> Result<u32, String> {
    let verb = wide("runas");
    let file = wide(&exe.to_string_lossy());
    let params = wide(args);
    // SAFETY: structure initialisée à zéro puis remplie ; les chaînes vivent jusqu'à la fin.
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
        info.nShow = if visible { SW_SHOWNORMAL } else { SW_HIDE } as i32;
        if ShellExecuteExW(&mut info) == 0 {
            let err = std::io::Error::last_os_error();
            return Err(if err.raw_os_error() == Some(1223) {
                crate::tr!("administrator rights refused", "droits administrateur refusés").to_string()
            } else {
                err.to_string()
            });
        }
        if info.hProcess.is_null() {
            return Ok(0);
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 0u32;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        Ok(code)
    }
}

/// Exécute un script PowerShell avec les droits administrateur ; sa sortie est écrite dans
/// un journal renvoyé avec le code de sortie.
pub fn run_elevated_powershell(script: &str) -> Result<(u32, String), String> {
    let dir = work_dir()?;
    let ps1 = dir.join("action.ps1");
    let log = dir.join("action.log");
    let _ = std::fs::remove_file(&log);
    let full = format!(
        "$ErrorActionPreference = 'Stop'\r\nStart-Transcript -Path '{}' -Force | Out-Null\r\ntry {{\r\n{script}\r\n}} catch {{ Write-Output $_; Stop-Transcript | Out-Null; exit 1 }}\r\nStop-Transcript | Out-Null\r\nexit 0\r\n",
        log.display()
    );
    // BOM UTF-8 : PowerShell 5.1 lit ainsi correctement les caractères non ASCII.
    let mut bytes = vec![0xef, 0xbb, 0xbf];
    bytes.extend_from_slice(full.as_bytes());
    std::fs::write(&ps1, bytes).map_err(|e| e.to_string())?;
    let code = run_elevated(
        Path::new("powershell.exe"),
        &format!("-NoProfile -ExecutionPolicy Bypass -File \"{}\"", ps1.display()),
        false,
    )?;
    let out = std::fs::read_to_string(&log).unwrap_or_default();
    Ok((code, out))
}

/// Corps d'un journal Start-Transcript, sans ses blocs d'en-tête et de fin (lignes « *** »).
pub fn transcript_body(log: &str) -> String {
    let parts: Vec<&str> = log.lines().collect();
    let stars: Vec<usize> = parts.iter().enumerate().filter(|(_, l)| l.trim_start().starts_with("****")).map(|(i, _)| i).collect();
    match (stars.get(1), stars.get(2)) {
        (Some(&a), Some(&b)) => parts[a + 1..b].join("\n"),
        (Some(&a), None) => parts[a + 1..].join("\n"),
        _ => log.to_string(),
    }
}

/// Dossier de travail de l'application (téléchargements, scripts).
pub fn work_dir() -> Result<PathBuf, String> {
    let dir = dirs::data_local_dir().ok_or("LOCALAPPDATA ?")?.join("x360wheel-ffb");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Télécharge `url` dans le dossier de travail (curl.exe fourni avec Windows 10).
pub fn download(url: &str, file_name: &str) -> Result<PathBuf, String> {
    let dest = work_dir()?.join(file_name);
    let out = Command::new("curl.exe")
        .args(["-L", "--fail", "--silent", "--show-error", "-o"])
        .arg(&dest)
        .arg(url)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("curl.exe : {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(dest)
}

/// Vérifie la signature Authenticode du fichier et que son signataire contient `signer`.
pub fn verify_signature(path: &Path, signer: &str) -> Result<String, String> {
    let script = format!(
        "$s = Get-AuthenticodeSignature -LiteralPath '{}'; \"$($s.Status)|$($s.SignerCertificate.Subject)\"",
        path.display()
    );
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let (status, subject) = text.split_once('|').unwrap_or((&text, ""));
    if status != "Valid" {
        return Err(crate::trf!("invalid signature ({status})", "signature non valide ({status})"));
    }
    if !subject.contains(signer) {
        return Err(crate::trf!("unexpected signer: {subject}", "signataire inattendu : {subject}"));
    }
    Ok(subject.to_string())
}

/// L'application tourne-t-elle avec les droits administrateur (jeton élevé) ?
pub fn is_elevated() -> bool {
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    // SAFETY: jeton du processus courant, fermé après lecture.
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut _ as *mut _,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        );
        CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

/// Mode test de Windows (signature de test) actif au démarrage en cours ?
pub fn test_signing_on() -> bool {
    let hklm = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
    hklm.open_subkey(r"SYSTEM\CurrentControlSet\Control")
        .and_then(|k| k.get_value::<String, _>("SystemStartOptions"))
        .is_ok_and(|o| o.to_ascii_uppercase().contains("TESTSIGNING"))
}

/// Secure Boot actif ? (il empêche d'activer le mode test).
pub fn secure_boot_on() -> bool {
    let hklm = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
    hklm.open_subkey(r"SYSTEM\CurrentControlSet\Control\SecureBoot\State")
        .and_then(|k| k.get_value::<u32, _>("UEFISecureBootEnabled"))
        .is_ok_and(|v| v != 0)
}

/// Redémarre Windows tout de suite.
pub fn restart_windows() -> Result<(), String> {
    Command::new("shutdown.exe")
        .args(["/r", "/t", "0"])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Relance l'application avec les droits administrateur (sans attendre). L'appelant doit
/// ensuite libérer le récepteur et quitter.
pub fn relaunch_elevated() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let verb = wide("runas");
    let file = wide(&exe.to_string_lossy());
    // SAFETY: structure initialisée à zéro puis remplie ; les chaînes vivent jusqu'au retour.
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOASYNC;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.nShow = SW_SHOWNORMAL as i32;
        if ShellExecuteExW(&mut info) == 0 {
            let err = std::io::Error::last_os_error();
            return Err(if err.raw_os_error() == Some(1223) {
                crate::tr!("administrator rights refused", "droits administrateur refusés").to_string()
            } else {
                err.to_string()
            });
        }
    }
    Ok(())
}

/// Cherche un fichier du dépôt (scripts, binaires compilés) à côté de l'exécutable ou dans
/// les dossiers parents (exécutable lancé depuis target\release).
pub fn find_near_exe(relative: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors().skip(1).take(5).map(|d| d.join(relative)).find(|p| p.exists())
}

/// Lance un programme sans attendre (fenêtre normale).
pub fn launch(path: &Path, args: &[&str]) -> Result<(), String> {
    Command::new(path).args(args).spawn().map(|_| ()).map_err(|e| e.to_string())
}
