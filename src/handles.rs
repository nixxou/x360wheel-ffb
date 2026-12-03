//! Quels programmes ont un périphérique ouvert ? (comme Process Explorer : on parcourt les
//! poignées ouvertes de tous les processus et on garde celles qui désignent le périphérique.)
//!
//! Sert quand Windows refuse de désactiver vJoy parce qu'il est ouvert : le journal nomme le
//! programme. Droits administrateur nécessaires pour voir les autres processus.
//!
//! Précautions : seules les poignées de fichiers sont examinées, les tubes (pipes) sont écartés
//! (demander leur nom peut bloquer), et toute la recherche tourne dans un fil limité dans le temps.

use std::collections::HashMap;
use std::ffi::c_void;
use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, DuplicateHandle, DUPLICATE_SAME_ACCESS, HANDLE};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, GetFileType, FILE_TYPE_PIPE, OPEN_EXISTING};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, QueryFullProcessImageNameW, PROCESS_DUP_HANDLE, PROCESS_QUERY_LIMITED_INFORMATION,
};

const SYSTEM_EXTENDED_HANDLE_INFORMATION: u32 = 64;
const OBJECT_NAME_INFORMATION: u32 = 1;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(class: u32, info: *mut c_void, len: u32, ret: *mut u32) -> i32;
    fn NtQueryObject(handle: HANDLE, class: u32, info: *mut c_void, len: u32, ret: *mut u32) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct HandleEntry {
    object: *mut c_void,
    pid: usize,
    handle: usize,
    access: u32,
    backtrace: u16,
    type_index: u16,
    attributes: u32,
    reserved: u32,
}

/// Toutes les poignées du système.
fn all_handles() -> Vec<HandleEntry> {
    let mut size = 1 << 20;
    loop {
        let mut buf = vec![0u8; size];
        let mut ret = 0u32;
        let st = unsafe { NtQuerySystemInformation(SYSTEM_EXTENDED_HANDLE_INFORMATION, buf.as_mut_ptr() as *mut c_void, size as u32, &mut ret) };
        if st == STATUS_INFO_LENGTH_MISMATCH {
            size = (ret as usize).max(size * 2) + (1 << 16);
            if size > 512 << 20 {
                return Vec::new();
            }
            continue;
        }
        if st < 0 {
            return Vec::new();
        }
        let count = unsafe { *(buf.as_ptr() as *const usize) };
        let first = unsafe { buf.as_ptr().add(2 * std::mem::size_of::<usize>()) as *const HandleEntry };
        return (0..count).map(|i| unsafe { std::ptr::read_unaligned(first.add(i)) }).collect();
    }
}

/// Nom d'objet d'une poignée de notre processus (`\Device\…`).
fn object_name(h: HANDLE) -> Option<String> {
    let mut buf = vec![0u8; 4096];
    let mut ret = 0u32;
    let st = unsafe { NtQueryObject(h, OBJECT_NAME_INFORMATION, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut ret) };
    if st < 0 {
        return None;
    }
    // UNICODE_STRING { Length: u16, MaximumLength: u16, (alignement), Buffer: *u16 }
    let len = unsafe { *(buf.as_ptr() as *const u16) } as usize / 2;
    let ptr = unsafe { *(buf.as_ptr().add(std::mem::size_of::<usize>()) as *const *const u16) };
    if ptr.is_null() || len == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(ptr, len) }))
}

fn process_name(pid: u32) -> String {
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h.is_null() {
        return format!("pid {pid}");
    }
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) } != 0;
    unsafe { CloseHandle(h) };
    if !ok {
        return format!("pid {pid}");
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    path.rsplit('\\').next().unwrap_or(&path).to_string()
}

/// Demande de nom d'objet faite par un fil à part : si elle bloque, le fil est abandonné et un
/// autre prend la suite.
struct Namer {
    tx: std::sync::mpsc::Sender<usize>,
    rx: std::sync::mpsc::Receiver<Option<String>>,
}

impl Namer {
    fn new() -> Namer {
        let (tx, worker_rx) = std::sync::mpsc::channel::<usize>();
        let (worker_tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(h) = worker_rx.recv() {
                if worker_tx.send(object_name(h as HANDLE)).is_err() {
                    break;
                }
            }
        });
        Namer { tx, rx }
    }

    fn ask(&mut self, h: HANDLE) -> Result<Option<String>, ()> {
        if self.tx.send(h as usize).is_err() {
            *self = Namer::new();
            return Err(());
        }
        match self.rx.recv_timeout(Duration::from_millis(100)) {
            Ok(n) => Ok(n),
            Err(_) => {
                *self = Namer::new();
                Err(())
            }
        }
    }
}

fn scan(device_names: &[String]) -> Vec<(u32, String)> {
    let names: Vec<String> = device_names.iter().map(|n| n.to_lowercase()).collect();
    // Notre propre poignée de fichier (sur NUL) donne l'index du type « fichier ».
    let nul_name: Vec<u16> = "NUL".encode_utf16().chain(Some(0)).collect();
    let nul = unsafe { CreateFileW(nul_name.as_ptr(), 0, 0, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut()) };
    if nul.is_null() || nul as isize == -1 {
        return Vec::new();
    }
    let handles = all_handles();
    let me_pid = std::process::id() as usize;
    let file_type = handles.iter().find(|e| e.pid == me_pid && e.handle == nul as usize).map(|e| e.type_index);
    unsafe { CloseHandle(nul) };
    let Some(file_type) = file_type else { return Vec::new() };
    let me = std::process::id();
    let mut procs: HashMap<u32, HANDLE> = HashMap::new();
    let mut found: Vec<(u32, String)> = Vec::new();
    let mut namer = Namer::new();
    // Droits d'accès des poignées qui bloquent la demande de nom (tubes synchrones…), connus.
    const HANGING: [u32; 4] = [0x0012_019F, 0x001A_019F, 0x0012_0189, 0x0010_0000];
    for e in handles.iter().filter(|e| e.type_index == file_type && e.pid > 4 && !HANGING.contains(&e.access)) {
        let pid = e.pid as u32;
        if found.iter().any(|(p, _)| *p == pid) {
            continue;
        }
        let src = *procs.entry(pid).or_insert_with(|| unsafe { OpenProcess(PROCESS_DUP_HANDLE, 0, pid) });
        if src.is_null() {
            continue;
        }
        let mut dup: HANDLE = std::ptr::null_mut();
        let ok = unsafe { DuplicateHandle(src, e.handle as HANDLE, GetCurrentProcess(), &mut dup, 0, 0, DUPLICATE_SAME_ACCESS) } != 0;
        if !ok || dup.is_null() {
            continue;
        }
        // Les tubes peuvent bloquer la demande de nom : écartés ; et chaque demande est faite par
        // un fil à part, abandonné au-delà de 100 ms.
        let name = if unsafe { GetFileType(dup) } == FILE_TYPE_PIPE {
            None
        } else {
            match namer.ask(dup) {
                Ok(n) => n,
                Err(()) => continue, // poignée laissée au fil bloqué
            }
        };
        unsafe { CloseHandle(dup) };
        if let Some(n) = name {
            let n = n.to_lowercase();
            if names.iter().any(|d| n == *d || n.starts_with(&format!("{d}\\"))) {
                found.push((pid, if pid == me { process_name(pid) + " (x360wheel-ffb)" } else { process_name(pid) }));
            }
        }
    }
    for (_, h) in procs {
        if !h.is_null() {
            unsafe { CloseHandle(h) };
        }
    }
    found
}

/// Programmes qui ont ouvert l'un des périphériques `device_names` (`\Device\…`). Au plus
/// `timeout` : au-delà, la recherche est abandonnée (None).
pub fn holders(device_names: Vec<String>, timeout: Duration) -> Option<Vec<(u32, String)>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("recherche-poignees".into())
        .spawn(move || {
            let _ = tx.send(scan(&device_names));
        })
        .ok()?;
    rx.recv_timeout(timeout).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un fichier ouvert par ce processus est retrouvé par son nom d'objet.
    #[test]
    fn finds_our_own_open_file() {
        let path = std::env::temp_dir().join("x360wheel-handles-test.tmp");
        let f = std::fs::File::create(&path).unwrap();
        use std::os::windows::io::AsRawHandle;
        let name = object_name(f.as_raw_handle() as HANDLE).expect("nom");
        assert!(name.starts_with("\\Device\\"), "{name}");
        let found = holders(vec![name], Duration::from_secs(20)).expect("dans les temps");
        assert!(found.iter().any(|(p, _)| *p == std::process::id()), "{found:?}");
        drop(f);
        let _ = std::fs::remove_file(path);
    }
}
