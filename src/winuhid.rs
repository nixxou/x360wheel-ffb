//! Liaison vers WinUHid.dll (https://github.com/cgutman/WinUHid, licence MIT), chargée à
//! l'exécution : périphérique HID virtuel avec réception des écritures et lectures du système.
//! L'accès au pilote est réservé aux administrateurs (voir docs/virtual-g920.md).

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use libloading::Library;

use crate::{tr, trf};

pub const EVENT_GET_FEATURE: i32 = 0x1;
pub const EVENT_SET_FEATURE: i32 = 0x2;
pub const EVENT_WRITE_REPORT: i32 = 0x4;

#[repr(C, packed)]
struct DeviceConfig {
    supported_events: i32,
    vendor_id: u16,
    product_id: u16,
    version_number: u16,
    report_descriptor_length: u16,
    report_descriptor: *const c_void,
    container_id: [u8; 16],
    instance_id: *const u16,
    hardware_ids: *const u16,
    read_report_period_us: u32,
}

/// En-tête de WINUHID_EVENT (pshpack1) : type, identifiant de requête, identifiant de rapport,
/// longueur, puis les données pour une écriture.
#[repr(C, packed)]
struct EventHeader {
    kind: i32,
    request_id: u32,
    report_id: u8,
    data_length: u32,
}

type Callback = unsafe extern "system" fn(*mut c_void, *mut c_void, *const EventHeader);

struct Api {
    _lib: Library,
    version: unsafe extern "system" fn() -> u32,
    create: unsafe extern "system" fn(*const DeviceConfig) -> *mut c_void,
    submit: unsafe extern "system" fn(*mut c_void, *const c_void, u32) -> i32,
    start: unsafe extern "system" fn(*mut c_void, Option<Callback>, *mut c_void) -> i32,
    complete_write: unsafe extern "system" fn(*mut c_void, *const EventHeader, i32),
    complete_read: unsafe extern "system" fn(*mut c_void, *const EventHeader, *const c_void, u32),
    stop: unsafe extern "system" fn(*mut c_void),
    destroy: unsafe extern "system" fn(*mut c_void),
}

/// Emplacements où chercher WinUHid.dll : à côté de l'exécutable, puis le dossier de
/// compilation du dépôt (tools/build-winuhid.ps1).
pub fn dll_candidates() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            v.push(dir.join("WinUHid.dll"));
            for up in dir.ancestors().take(4) {
                v.push(up.join("build").join("winuhid").join("WinUHid.dll"));
            }
        }
    }
    v
}

static API: Mutex<Option<Arc<Api>>> = Mutex::new(None);

fn api() -> Result<Arc<Api>, String> {
    let mut guard = API.lock().unwrap();
    if let Some(a) = guard.as_ref() {
        return Ok(a.clone());
    }
    let path = dll_candidates()
        .into_iter()
        .find(|p| p.exists())
        .ok_or_else(|| tr!("WinUHid.dll not found", "WinUHid.dll introuvable").to_string())?;
    // SAFETY: DLL compilée depuis le sous-module third_party/WinUHid ; signatures de WinUHid.h.
    let a = unsafe {
        let lib = Library::new(&path).map_err(|e| format!("{} : {e}", path.display()))?;
        macro_rules! f {
            ($n:literal) => {
                *lib.get(concat!($n, "\0").as_bytes()).map_err(|e| format!("{} : {e}", $n))?
            };
        }
        Api {
            version: f!("WinUHidGetDriverInterfaceVersion"),
            create: f!("WinUHidCreateDevice"),
            submit: f!("WinUHidSubmitInputReport"),
            start: f!("WinUHidStartDevice"),
            complete_write: f!("WinUHidCompleteWriteEvent"),
            complete_read: f!("WinUHidCompleteReadEvent"),
            stop: f!("WinUHidStopDevice"),
            destroy: f!("WinUHidDestroyDevice"),
            _lib: lib,
        }
    };
    let a = Arc::new(a);
    *guard = Some(a.clone());
    Ok(a)
}

/// Version de l'interface du pilote, ou l'erreur (pilote absent, accès refusé…).
pub fn driver_version() -> Result<u32, String> {
    let a = api()?;
    let v = unsafe { (a.version)() };
    if v == 0 {
        Err(describe(std::io::Error::last_os_error()))
    } else {
        Ok(v)
    }
}

fn describe(e: std::io::Error) -> String {
    match e.raw_os_error() {
        Some(5) => tr!(
            "access denied: run the application as administrator",
            "accès refusé : lancez l'application en administrateur"
        )
        .to_string(),
        Some(2) => tr!("WinUHid driver not installed", "pilote WinUHid non installé").to_string(),
        _ => e.to_string(),
    }
}

/// Ce que le système demande au périphérique virtuel.
pub enum Request<'a> {
    /// Rapport de sortie (identifiant en tête).
    Write(&'a [u8]),
    /// « Set feature » (identifiant en tête) ; renvoyer vrai si accepté.
    SetFeature(&'a [u8]),
    /// « Get feature » : renvoyer le rapport complet, identifiant en tête.
    GetFeature(u8),
}

pub enum Reply {
    Ack(bool),
    /// Réponse à une lecture de « feature » (aucune aujourd'hui).
    #[allow(dead_code)]
    Data(Vec<u8>),
    /// Écriture acceptée, et rapport d'entrée à envoyer en réponse (HID++).
    AckThenInput(Vec<u8>),
}

pub type Handler = Box<dyn FnMut(Request) -> Reply + Send>;

struct Context {
    api: Arc<Api>,
    handler: Mutex<Handler>,
}

pub struct Device {
    api: Arc<Api>,
    handle: *mut c_void,
    context: *mut Context,
}

// SAFETY: les fonctions de WinUHid peuvent être appelées depuis n'importe quel fil.
unsafe impl Send for Device {}

pub struct Config<'a> {
    pub vendor_id: u16,
    pub product_id: u16,
    pub version: u16,
    pub descriptor: &'a [u8],
    pub instance_id: &'a str,
    /// Identifiant de conteneur (appareil physique), au format mémoire d'un GUID Windows.
    /// Indispensable : avec un identifiant vide, Chrome (WebHID) fusionne le périphérique
    /// avec les autres périphériques virtuels (vJoy…) en une seule entrée.
    pub container_id: [u8; 16],
    /// Identifiants matériels donnés à PnP (vide : ceux du framework, `HID_DEVICE_SYSTEM_VHF`).
    pub hardware_ids: &'a [&'a str],
}

unsafe extern "system" fn trampoline(ctx: *mut c_void, device: *mut c_void, event: *const EventHeader) {
    let ctx = unsafe { &*(ctx as *const Context) };
    let ev = unsafe { &*event };
    let kind = ev.kind;
    let len = ev.data_length as usize;
    let data_ptr = unsafe { (event as *const u8).add(std::mem::size_of::<EventHeader>()) };
    // Le jeu attend la fin de chaque requête : elle est toujours terminée, même si son
    // traitement panique (sinon le jeu reste bloqué). Une panique ne traverse pas la frontière.
    let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut handler = ctx.handler.lock().unwrap_or_else(|e| e.into_inner());
        match kind {
            EVENT_WRITE_REPORT => Some(handler(Request::Write(unsafe { std::slice::from_raw_parts(data_ptr, len) }))),
            EVENT_SET_FEATURE => Some(handler(Request::SetFeature(unsafe { std::slice::from_raw_parts(data_ptr, len) }))),
            EVENT_GET_FEATURE => Some(handler(Request::GetFeature(ev.report_id))),
            _ => None,
        }
    }));
    let reply = match reply {
        Ok(r) => r,
        Err(e) => {
            let msg = e.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| e.downcast_ref::<String>().cloned()).unwrap_or_default();
            crate::journal::push(format!("[ERR] virtual device request failed (type {kind}): {msg}"));
            Some(Reply::Ack(false))
        }
    };
    unsafe {
        match (kind, reply) {
            (EVENT_WRITE_REPORT | EVENT_SET_FEATURE, Some(Reply::AckThenInput(input))) => {
                (ctx.api.complete_write)(device, event, 1);
                (ctx.api.submit)(device, input.as_ptr() as *const c_void, input.len() as u32);
            }
            (EVENT_WRITE_REPORT | EVENT_SET_FEATURE, r) => {
                let ok = matches!(r, Some(Reply::Ack(true) | Reply::Data(_)));
                (ctx.api.complete_write)(device, event, ok as i32);
            }
            (_, Some(Reply::Data(d))) => (ctx.api.complete_read)(device, event, d.as_ptr() as *const c_void, d.len() as u32),
            _ => (ctx.api.complete_read)(device, event, std::ptr::null(), 0),
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

impl Device {
    pub fn create(cfg: &Config, handler: Handler) -> Result<Device, String> {
        let api = api()?;
        let instance = wide(cfg.instance_id);
        // REG_MULTI_SZ : chaînes terminées par un zéro, plus un zéro final.
        let hardware_ids: Vec<u16> = cfg.hardware_ids.iter().flat_map(|h| h.encode_utf16().chain(Some(0))).chain(Some(0)).collect();
        let raw = DeviceConfig {
            supported_events: EVENT_GET_FEATURE | EVENT_SET_FEATURE | EVENT_WRITE_REPORT,
            vendor_id: cfg.vendor_id,
            product_id: cfg.product_id,
            version_number: cfg.version,
            report_descriptor_length: cfg.descriptor.len() as u16,
            report_descriptor: cfg.descriptor.as_ptr() as *const c_void,
            container_id: cfg.container_id,
            instance_id: instance.as_ptr(),
            hardware_ids: if cfg.hardware_ids.is_empty() { std::ptr::null() } else { hardware_ids.as_ptr() },
            read_report_period_us: 0,
        };
        let handle = unsafe { (api.create)(&raw) };
        if handle.is_null() {
            return Err(trf!("virtual device not created: {}", "périphérique virtuel non créé : {}", describe(std::io::Error::last_os_error())));
        }
        let context = Box::into_raw(Box::new(Context { api: api.clone(), handler: Mutex::new(handler) }));
        let ok = unsafe { (api.start)(handle, Some(trampoline), context as *mut c_void) };
        if ok == 0 {
            let e = std::io::Error::last_os_error();
            unsafe {
                (api.destroy)(handle);
                drop(Box::from_raw(context));
            }
            return Err(trf!("virtual device not started: {}", "périphérique virtuel non démarré : {}", describe(e)));
        }
        Ok(Device { api, handle, context })
    }

    /// Envoie un rapport d'entrée (identifiant en tête).
    pub fn submit(&self, report: &[u8]) -> bool {
        unsafe { (self.api.submit)(self.handle, report.as_ptr() as *const c_void, report.len() as u32) != 0 }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            (self.api.stop)(self.handle);
            (self.api.destroy)(self.handle);
            drop(Box::from_raw(self.context));
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn layouts_match_winuhid_h() {
        // WINUHID_DEVICE_CONFIG (pshpack1, x64) : 4+2+2+2+2+8+16+8+8+4.
        assert_eq!(std::mem::size_of::<super::DeviceConfig>(), 56);
        // WINUHID_EVENT : type, id de requête, id de rapport, longueur → données à l'octet 13.
        assert_eq!(std::mem::size_of::<super::EventHeader>(), 13);
    }
}
