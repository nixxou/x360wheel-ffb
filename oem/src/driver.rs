//! DLL COM `IDirectInputEffectDriver`, chargée par DirectInput dans le processus du jeu.
//!
//! Règles, parce que ce code tourne dans le jeu :
//! - ne jamais attendre l'application (la file est écrite sans attente, voir `shm`) ;
//! - ne jamais laisser une panique remonter : chaque méthode renvoie `E_FAIL` à la place ;
//! - répondre au jeu à partir de notre propre liste d'effets (poignées, état), sans aller-retour.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    DICONDITION, DICONSTANTFORCE, DIDEVICESTATE, DIDRIVERVERSIONS, DIEFFECT, DIEFFESCAPE, DIENVELOPE, DIHIDFFINITINFO, DIPERIODIC,
    DIRAMPFORCE,
};
use windows_sys::core::{GUID, HRESULT};

use crate::kind;
use crate::shm::{self, Msg, msg};

const S_OK: HRESULT = 0;
const S_FALSE: HRESULT = 1;
const E_NOTIMPL: HRESULT = 0x8000_4001_u32 as i32;
const E_NOINTERFACE: HRESULT = 0x8000_4002_u32 as i32;
const E_POINTER: HRESULT = 0x8000_4003_u32 as i32;
const E_FAIL: HRESULT = 0x8000_4005_u32 as i32;
const E_HANDLE: HRESULT = 0x8007_0006_u32 as i32;
const E_INVALIDARG: HRESULT = 0x8007_0057_u32 as i32;
const CLASS_E_NOAGGREGATION: HRESULT = 0x8004_0110_u32 as i32;
const CLASS_E_CLASSNOTAVAILABLE: HRESULT = 0x8004_0111_u32 as i32;

const IID_IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);
const IID_ICLASSFACTORY: GUID = GUID::from_u128(0x00000001_0000_0000_c000_000000000046);
const IID_IDIRECTINPUTEFFECTDRIVER: GUID = GUID::from_u128(0x02538130_898f_11d0_9ad0_00a0c9a06e35);

// Drapeaux DirectInput utilisés.
const DIEP_DURATION: u32 = 0x1;
const DIEP_GAIN: u32 = 0x4;
const DIEP_DIRECTION: u32 = 0x40;
const DIEP_ENVELOPE: u32 = 0x80;
const DIEP_TYPESPECIFICPARAMS: u32 = 0x100;
const DIEP_STARTDELAY: u32 = 0x200;
const DIEP_START: u32 = 0x2000_0000;
const DIEP_NODOWNLOAD: u32 = 0x8000_0000;
const DIEFF_CARTESIAN: u32 = 0x10;
const DIEFF_POLAR: u32 = 0x20;
const DIEFF_SPHERICAL: u32 = 0x40;
const DIES_SOLO: u32 = 0x1;
const DIEGES_PLAYING: u32 = 0x1;
const DISFFC_RESET: u32 = 0x1;
const DISFFC_STOPALL: u32 = 0x2;
const DISFFC_PAUSE: u32 = 0x4;
const DISFFC_CONTINUE: u32 = 0x8;
const DISFFC_SETACTUATORSON: u32 = 0x10;
const DISFFC_SETACTUATORSOFF: u32 = 0x20;
const DIGFFS_EMPTY: u32 = 0x1;
const DIGFFS_STOPPED: u32 = 0x2;
const DIGFFS_PAUSED: u32 = 0x4;
const DIGFFS_ACTUATORSON: u32 = 0x10;
const DIGFFS_ACTUATORSOFF: u32 = 0x20;
const DIGFFS_POWERON: u32 = 0x40;
const DIGFFS_SAFETYSWITCHON: u32 = 0x100;
const DIGFFS_USERFFSWITCHON: u32 = 0x400;

fn guid_eq(a: &GUID, b: &GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}

/// Exécute `f` sans laisser une panique traverser la frontière COM.
fn guard(f: impl FnOnce() -> HRESULT) -> HRESULT {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(E_FAIL)
}

// ---------------------------------------------------------------- file vers l'application

struct Writer {
    mapping: Option<shm::win::Mapping>,
    last_try: Option<Instant>,
}

fn writer() -> &'static Mutex<Writer> {
    static W: OnceLock<Mutex<Writer>> = OnceLock::new();
    W.get_or_init(|| Mutex::new(Writer { mapping: None, last_try: None }))
}

/// File de l'application, ouverte au besoin (nouvel essai au plus une fois par seconde).
fn ring() -> Option<shm::Ring> {
    if cfg!(test) {
        return None; // les tests n'écrivent pas dans la file de l'application qui tourne
    }
    let mut w = writer().lock().unwrap_or_else(|e| e.into_inner());
    if w.mapping.as_ref().is_some_and(|m| !m.ring.valid()) {
        w.mapping = None;
    }
    if w.mapping.is_none() && w.last_try.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
        w.last_try = Some(Instant::now());
        w.mapping = shm::win::Mapping::open();
    }
    w.mapping.as_ref().map(|m| m.ring)
}

// ---------------------------------------------------------------- pilote

struct Effect {
    handle: u32,
    /// Description complète, telle qu'envoyée à l'application.
    desc: Msg,
    playing: bool,
    started: Instant,
    count: u32,
}

impl Effect {
    fn is_playing(&self) -> bool {
        if !self.playing {
            return false;
        }
        let d = self.desc.duration_us;
        if d == shm::INFINITE || d == 0 || self.count == u32::MAX || self.count == 0 {
            return true;
        }
        let total = Duration::from_micros(d as u64 * self.count as u64);
        self.started.elapsed() < total
    }
}

struct State {
    effects: Vec<Effect>,
    next_handle: u32,
    stopped: bool,
    paused: bool,
    actuators: bool,
    /// Volant visé (0-3) d'après le chemin du périphérique, 0xFF inconnu.
    slot: u32,
    label: String,
    /// Application pour laquelle notre état a été envoyé (rejoué si elle change).
    synced_app: u32,
}

#[repr(C)]
struct Driver {
    vtbl: *const DriverVtbl,
    refs: AtomicU32,
    id: u32,
    state: Mutex<State>,
}

impl Driver {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn base(&self, kind_: u32) -> Msg {
        Msg { kind: kind_, pid: std::process::id(), driver: self.id, ..Default::default() }
    }

    fn hello(&self, st: &State) -> Msg {
        let mut m = self.base(msg::HELLO);
        m.value = st.slot;
        m.set_text(&st.label);
        m
    }

    /// Envoie `m` ; si l'application a changé (ou vient d'apparaître), rejoue d'abord notre état.
    fn send(&self, st: &mut State, m: Msg) {
        let Some(r) = ring() else { return };
        let app = r.app_pid();
        if st.synced_app != app {
            st.synced_app = app;
            if m.kind != msg::HELLO {
                r.push(&self.hello(st));
            }
            for e in &st.effects {
                r.push(&e.desc);
                if e.is_playing() && e.handle != m.handle {
                    let mut s = self.base(msg::START);
                    s.handle = e.handle;
                    s.value2 = e.count;
                    r.push(&s);
                }
            }
            if m.kind == msg::DOWNLOAD {
                return; // déjà rejoué avec les autres
            }
        }
        r.push(&m);
    }
}

#[repr(C)]
struct DriverVtbl {
    query_interface: unsafe extern "system" fn(*mut Driver, *const GUID, *mut *mut core::ffi::c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut Driver) -> u32,
    release: unsafe extern "system" fn(*mut Driver) -> u32,
    device_id: unsafe extern "system" fn(*mut Driver, u32, u32, u32, u32, *mut core::ffi::c_void) -> HRESULT,
    get_versions: unsafe extern "system" fn(*mut Driver, *mut DIDRIVERVERSIONS) -> HRESULT,
    escape: unsafe extern "system" fn(*mut Driver, u32, u32, *mut DIEFFESCAPE) -> HRESULT,
    set_gain: unsafe extern "system" fn(*mut Driver, u32, u32) -> HRESULT,
    send_command: unsafe extern "system" fn(*mut Driver, u32, u32) -> HRESULT,
    get_state: unsafe extern "system" fn(*mut Driver, u32, *mut DIDEVICESTATE) -> HRESULT,
    download: unsafe extern "system" fn(*mut Driver, u32, u32, *mut u32, *const DIEFFECT, u32) -> HRESULT,
    destroy: unsafe extern "system" fn(*mut Driver, u32, u32) -> HRESULT,
    start: unsafe extern "system" fn(*mut Driver, u32, u32, u32, u32) -> HRESULT,
    stop: unsafe extern "system" fn(*mut Driver, u32, u32) -> HRESULT,
    get_status: unsafe extern "system" fn(*mut Driver, u32, u32, *mut u32) -> HRESULT,
}

static DRIVER_VTBL: DriverVtbl = DriverVtbl {
    query_interface: drv_query_interface,
    add_ref: drv_add_ref,
    release: drv_release,
    device_id: drv_device_id,
    get_versions: drv_get_versions,
    escape: drv_escape,
    set_gain: drv_set_gain,
    send_command: drv_send_command,
    get_state: drv_get_state,
    download: drv_download,
    destroy: drv_destroy,
    start: drv_start,
    stop: drv_stop,
    get_status: drv_get_status,
};

static NEXT_DRIVER: AtomicU32 = AtomicU32::new(1);

fn new_driver() -> *mut Driver {
    Box::into_raw(Box::new(Driver {
        vtbl: &DRIVER_VTBL,
        refs: AtomicU32::new(1),
        id: NEXT_DRIVER.fetch_add(1, Ordering::Relaxed),
        state: Mutex::new(State {
            effects: Vec::new(),
            next_handle: 1,
            stopped: true,
            paused: false,
            actuators: true,
            slot: 0xFF,
            label: String::new(),
            synced_app: 0,
        }),
    }))
}

unsafe extern "system" fn drv_query_interface(this: *mut Driver, iid: *const GUID, out: *mut *mut core::ffi::c_void) -> HRESULT {
    if out.is_null() || iid.is_null() {
        return E_POINTER;
    }
    let iid = unsafe { &*iid };
    if guid_eq(iid, &IID_IUNKNOWN) || guid_eq(iid, &IID_IDIRECTINPUTEFFECTDRIVER) {
        unsafe { drv_add_ref(this) };
        unsafe { *out = this as *mut _ };
        S_OK
    } else {
        unsafe { *out = std::ptr::null_mut() };
        E_NOINTERFACE
    }
}

unsafe extern "system" fn drv_add_ref(this: *mut Driver) -> u32 {
    unsafe { (*this).refs.fetch_add(1, Ordering::AcqRel) + 1 }
}

unsafe extern "system" fn drv_release(this: *mut Driver) -> u32 {
    let left = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) - 1 };
    if left == 0 {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let d = unsafe { &*this };
            let mut st = d.state();
            let bye = d.base(msg::BYE);
            d.send(&mut st, bye);
        }));
        drop(unsafe { Box::from_raw(this) });
    }
    left
}

/// Volant (0-3) d'après un texte qui contient le nom d'instance WinUHid `x360wheel-ffb-P1` à `-P4`.
fn slot_in(text: &str) -> Option<u32> {
    let up = text.to_uppercase();
    up.find("X360WHEEL-FFB-P")
        .and_then(|i| up[i + 15..].chars().next())
        .and_then(|c| c.to_digit(10))
        .filter(|d| (1..=4).contains(d))
        .map(|d| d - 1)
}

/// Identifiant d'instance d'après un chemin d'interface :
/// `\\?\HID#X&Col01#2&abc&0&0000#{guid}` donne `HID\X&Col01\2&abc&0&0000`.
fn instance_from_path(path: &str) -> Option<String> {
    let p = path.strip_prefix(r"\\?\").or_else(|| path.strip_prefix(r"\\.\")).unwrap_or(path);
    let p = match p.rfind("#{") {
        Some(i) => &p[..i],
        None => p,
    };
    (!p.is_empty()).then(|| p.replace('#', r"\"))
}

/// Volant visé : le chemin donné par DirectInput désigne une collection HID du G920 virtuel
/// (mesuré : `HID\HID_DEVICE_SYSTEM_VHF&COL01\…`), dont le parent porte le nom d'instance
/// WinUHid (`VHF\HID_DEVICE_SYSTEM_VHF\…&X360WHEEL-FFB-P1`). 0xFF si introuvable.
fn slot_from_path(path: &str) -> u32 {
    if let Some(s) = slot_in(path) {
        return s;
    }
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_Device_IDW, CM_Get_Parent, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CR_SUCCESS,
    };
    let Some(instance) = instance_from_path(path) else { return 0xFF };
    let wide: Vec<u16> = instance.encode_utf16().chain(Some(0)).collect();
    let mut node = 0u32;
    unsafe {
        if CM_Locate_DevNodeW(&mut node, wide.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS {
            return 0xFF;
        }
        // Le nœud lui-même, puis ses parents (au plus trois niveaux).
        for _ in 0..4 {
            let mut buf = [0u16; 512];
            if CM_Get_Device_IDW(node, buf.as_mut_ptr(), buf.len() as u32, 0) == CR_SUCCESS {
                let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                if let Some(s) = slot_in(&String::from_utf16_lossy(&buf[..n])) {
                    return s;
                }
            }
            let mut parent = 0u32;
            if CM_Get_Parent(&mut parent, node, 0) != CR_SUCCESS {
                break;
            }
            node = parent;
        }
    }
    0xFF
}

fn exe_name() -> String {
    std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default()
}

unsafe extern "system" fn drv_device_id(this: *mut Driver, _ver: u32, _external: u32, begin: u32, _internal: u32, info: *mut core::ffi::c_void) -> HRESULT {
    guard(|| {
        let d = unsafe { &*this };
        let mut path = String::new();
        if !info.is_null() {
            let hid = unsafe { &*(info as *const DIHIDFFINITINFO) };
            if hid.dwSize as usize >= std::mem::size_of::<DIHIDFFINITINFO>() && !hid.pwszDeviceInterface.is_null() {
                let mut n = 0;
                while n < 1024 && unsafe { *hid.pwszDeviceInterface.add(n) } != 0 {
                    n += 1;
                }
                path = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(hid.pwszDeviceInterface, n) });
            }
        }
        let mut st = d.state();
        if !path.is_empty() {
            st.slot = slot_from_path(&path);
        }
        // Nom de l'exécutable, puis la fin du chemin (diagnostic).
        let tail: String = path.chars().rev().take(60).collect::<Vec<_>>().into_iter().rev().collect();
        st.label = format!("{}|{}", exe_name(), tail);
        let m = if begin != 0 { d.hello(&st) } else { d.base(msg::BYE) };
        d.send(&mut st, m);
        S_OK
    })
}

unsafe extern "system" fn drv_get_versions(_this: *mut Driver, v: *mut DIDRIVERVERSIONS) -> HRESULT {
    if v.is_null() {
        return E_POINTER;
    }
    let v = unsafe { &mut *v };
    if v.dwSize as usize != std::mem::size_of::<DIDRIVERVERSIONS>() {
        return E_INVALIDARG;
    }
    v.dwFirmwareRevision = 1;
    v.dwHardwareRevision = 1;
    v.dwFFDriverVersion = 1;
    S_OK
}

unsafe extern "system" fn drv_escape(_this: *mut Driver, _id: u32, _effect: u32, _esc: *mut DIEFFESCAPE) -> HRESULT {
    E_NOTIMPL
}

unsafe extern "system" fn drv_set_gain(this: *mut Driver, _id: u32, gain: u32) -> HRESULT {
    guard(|| {
        let d = unsafe { &*this };
        let mut st = d.state();
        let mut m = d.base(msg::GAIN);
        m.value = gain.min(10000);
        d.send(&mut st, m);
        S_OK
    })
}

unsafe extern "system" fn drv_send_command(this: *mut Driver, _id: u32, cmd: u32) -> HRESULT {
    guard(|| {
        let d = unsafe { &*this };
        let mut st = d.state();
        match cmd {
            DISFFC_RESET => {
                st.effects.clear();
                st.stopped = true;
                st.paused = false;
            }
            DISFFC_STOPALL => {
                st.effects.iter_mut().for_each(|e| e.playing = false);
                st.stopped = true;
                st.paused = false;
            }
            DISFFC_PAUSE => st.paused = true,
            DISFFC_CONTINUE => st.paused = false,
            DISFFC_SETACTUATORSON => st.actuators = true,
            DISFFC_SETACTUATORSOFF => st.actuators = false,
            _ => return E_NOTIMPL,
        }
        let mut m = d.base(msg::COMMAND);
        m.value = cmd;
        d.send(&mut st, m);
        S_OK
    })
}

unsafe extern "system" fn drv_get_state(this: *mut Driver, _id: u32, ds: *mut DIDEVICESTATE) -> HRESULT {
    guard(|| {
        if ds.is_null() {
            return E_POINTER;
        }
        let ds = unsafe { &mut *ds };
        if ds.dwSize as usize != std::mem::size_of::<DIDEVICESTATE>() {
            return E_INVALIDARG;
        }
        let d = unsafe { &*this };
        let st = d.state();
        // Interrupteur de sécurité « activé » : sinon certains jeux ne lancent jamais leurs effets.
        let mut s = DIGFFS_POWERON | DIGFFS_SAFETYSWITCHON | DIGFFS_USERFFSWITCHON;
        s |= if st.actuators { DIGFFS_ACTUATORSON } else { DIGFFS_ACTUATORSOFF };
        if st.effects.is_empty() {
            s |= DIGFFS_EMPTY;
        }
        if st.stopped || !st.effects.iter().any(Effect::is_playing) {
            s |= DIGFFS_STOPPED;
        }
        if st.paused {
            s |= DIGFFS_PAUSED;
        }
        ds.dwState = s;
        ds.dwLoad = (st.effects.len() * 100 / 64).min(100) as u32;
        S_OK
    })
}

/// Part de la force portée par l'axe du volant.
fn direction_x(e: &DIEFFECT) -> f32 {
    if e.cAxes == 0 || e.rglDirection.is_null() {
        return 1.0;
    }
    let dir = unsafe { std::slice::from_raw_parts(e.rglDirection, e.cAxes.min(4) as usize) };
    if e.cAxes == 1 {
        return if dir[0] < 0 { -1.0 } else { 1.0 };
    }
    if e.dwFlags & DIEFF_CARTESIAN != 0 {
        let n = dir.iter().map(|&v| (v as f32).powi(2)).sum::<f32>().sqrt();
        return if n > 0.0 { dir[0] as f32 / n } else { 1.0 };
    }
    let deg = dir[0] as f32 / 100.0;
    if e.dwFlags & DIEFF_POLAR != 0 {
        // Polaire : 0 = nord (-Y), 90° = est (+X).
        deg.to_radians().sin()
    } else if e.dwFlags & DIEFF_SPHERICAL != 0 {
        // Sphérique : angle depuis +X.
        deg.to_radians().cos()
    } else {
        1.0
    }
}

/// Lit les paramètres du type, s'ils sont fournis et assez grands.
fn type_params(effect_type: u32, e: &DIEFFECT, p: &mut [i32; 6]) -> bool {
    let ptr = e.lpvTypeSpecificParams;
    let cb = e.cbTypeSpecificParams as usize;
    if ptr.is_null() {
        return false;
    }
    unsafe {
        match effect_type {
            kind::CONSTANT if cb >= std::mem::size_of::<DICONSTANTFORCE>() => {
                p[0] = (*(ptr as *const DICONSTANTFORCE)).lMagnitude;
            }
            kind::RAMP if cb >= std::mem::size_of::<DIRAMPFORCE>() => {
                let r = &*(ptr as *const DIRAMPFORCE);
                p[0] = r.lStart;
                p[1] = r.lEnd;
            }
            k if kind::is_periodic(k) && cb >= std::mem::size_of::<DIPERIODIC>() => {
                let r = &*(ptr as *const DIPERIODIC);
                p[0] = r.dwMagnitude.min(10000) as i32;
                p[1] = r.lOffset;
                p[2] = (r.dwPhase % 36000) as i32;
                p[3] = r.dwPeriod.min(i32::MAX as u32) as i32;
            }
            k if kind::is_condition(k) && cb >= std::mem::size_of::<DICONDITION>() => {
                // Une condition par axe : on prend l'axe du volant (le premier), ou à défaut
                // le plus fort, pour qu'un premier axe à zéro ne coupe pas l'effet.
                let n = cb / std::mem::size_of::<DICONDITION>();
                let all = std::slice::from_raw_parts(ptr as *const DICONDITION, n);
                let score = |c: &DICONDITION| (c.lPositiveCoefficient as i64).abs() + (c.lNegativeCoefficient as i64).abs();
                let c = if score(&all[0]) > 0 { &all[0] } else { all.iter().max_by_key(|c| score(c)).unwrap_or(&all[0]) };
                *p = [
                    c.lOffset,
                    c.lPositiveCoefficient,
                    c.lNegativeCoefficient,
                    c.dwPositiveSaturation.min(10000) as i32,
                    c.dwNegativeSaturation.min(10000) as i32,
                    c.lDeadBand,
                ];
            }
            _ => return false,
        }
    }
    true
}

unsafe extern "system" fn drv_download(this: *mut Driver, _id: u32, effect_type: u32, handle: *mut u32, eff: *const DIEFFECT, flags: u32) -> HRESULT {
    guard(|| {
        if flags & DIEP_NODOWNLOAD != 0 {
            return S_OK; // DirectInput vérifie seulement les paramètres
        }
        if handle.is_null() || eff.is_null() {
            return E_POINTER;
        }
        let e = unsafe { &*eff };
        let d = unsafe { &*this };
        let effect_type = kind::normalize(effect_type);
        let mut st = d.state();
        let requested = unsafe { *handle };
        let is_new = requested == 0;
        let idx = if is_new {
            let h = st.next_handle;
            st.next_handle = st.next_handle.wrapping_add(1).max(1);
            let mut desc = d.base(msg::DOWNLOAD);
            desc.handle = h;
            st.effects.push(Effect { handle: h, desc, playing: false, started: Instant::now(), count: 1 });
            unsafe { *handle = h };
            st.effects.len() - 1
        } else {
            match st.effects.iter().position(|x| x.handle == requested) {
                Some(i) => i,
                None => return E_HANDLE,
            }
        };
        // DIEFFECT_DX5 n'a pas de délai de démarrage.
        let full = e.dwSize as usize >= std::mem::size_of::<DIEFFECT>();
        {
            let x = &mut st.effects[idx];
            let m = &mut x.desc;
            m.effect_type = effect_type;
            m.flags = flags;
            m.value = is_new as u32;
            if flags & DIEP_DURATION != 0 || is_new {
                m.duration_us = e.dwDuration;
            }
            if flags & DIEP_GAIN != 0 || is_new {
                m.gain = e.dwGain.min(10000);
            }
            if (flags & DIEP_STARTDELAY != 0 || is_new) && full {
                m.start_delay_us = e.dwStartDelay;
            }
            if flags & DIEP_DIRECTION != 0 {
                m.direction_x = direction_x(e);
            }
            if flags & DIEP_ENVELOPE != 0 {
                m.has_envelope = 0;
                if !e.lpEnvelope.is_null() {
                    let env = unsafe { &*(e.lpEnvelope as *const DIENVELOPE) };
                    m.has_envelope = 1;
                    m.env = [
                        env.dwAttackLevel.min(10000) as i32,
                        env.dwAttackTime.min(i32::MAX as u32) as i32,
                        env.dwFadeLevel.min(10000) as i32,
                        env.dwFadeTime.min(i32::MAX as u32) as i32,
                    ];
                }
            }
            if flags & DIEP_TYPESPECIFICPARAMS != 0 {
                let mut p = m.p;
                if type_params(effect_type, e, &mut p) {
                    m.p = p;
                }
            }
            if flags & DIEP_START != 0 {
                x.playing = true;
                x.started = Instant::now();
                x.count = 1;
            }
        }
        if flags & DIEP_START != 0 {
            st.stopped = false;
        }
        let m = st.effects[idx].desc;
        d.send(&mut st, m);
        S_OK
    })
}

unsafe extern "system" fn drv_destroy(this: *mut Driver, _id: u32, handle: u32) -> HRESULT {
    guard(|| {
        let d = unsafe { &*this };
        let mut st = d.state();
        st.effects.retain(|e| e.handle != handle);
        let mut m = d.base(msg::DESTROY);
        m.handle = handle;
        d.send(&mut st, m);
        S_OK
    })
}

unsafe extern "system" fn drv_start(this: *mut Driver, _id: u32, handle: u32, mode: u32, count: u32) -> HRESULT {
    guard(|| {
        let d = unsafe { &*this };
        let mut st = d.state();
        if !st.effects.iter().any(|e| e.handle == handle) {
            return E_HANDLE;
        }
        for e in st.effects.iter_mut() {
            if e.handle == handle {
                e.playing = true;
                e.started = Instant::now();
                e.count = count;
            } else if mode & DIES_SOLO != 0 {
                e.playing = false;
            }
        }
        st.stopped = false;
        let mut m = d.base(msg::START);
        m.handle = handle;
        m.value = mode;
        m.value2 = count;
        d.send(&mut st, m);
        S_OK
    })
}

unsafe extern "system" fn drv_stop(this: *mut Driver, _id: u32, handle: u32) -> HRESULT {
    guard(|| {
        let d = unsafe { &*this };
        let mut st = d.state();
        st.effects.iter_mut().filter(|e| e.handle == handle).for_each(|e| e.playing = false);
        let mut m = d.base(msg::STOP);
        m.handle = handle;
        d.send(&mut st, m);
        S_OK
    })
}

unsafe extern "system" fn drv_get_status(this: *mut Driver, _id: u32, handle: u32, status: *mut u32) -> HRESULT {
    guard(|| {
        if status.is_null() {
            return E_POINTER;
        }
        let d = unsafe { &*this };
        let st = d.state();
        let playing = st.effects.iter().find(|e| e.handle == handle).is_some_and(Effect::is_playing);
        unsafe { *status = if playing && !st.paused { DIEGES_PLAYING } else { 0 } };
        S_OK
    })
}

// ---------------------------------------------------------------- fabrique de classe

#[repr(C)]
struct Factory {
    vtbl: *const FactoryVtbl,
}

#[repr(C)]
struct FactoryVtbl {
    query_interface: unsafe extern "system" fn(*mut Factory, *const GUID, *mut *mut core::ffi::c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut Factory) -> u32,
    release: unsafe extern "system" fn(*mut Factory) -> u32,
    create_instance: unsafe extern "system" fn(*mut Factory, *mut core::ffi::c_void, *const GUID, *mut *mut core::ffi::c_void) -> HRESULT,
    lock_server: unsafe extern "system" fn(*mut Factory, i32) -> HRESULT,
}

static FACTORY_VTBL: FactoryVtbl = FactoryVtbl {
    query_interface: cf_query_interface,
    add_ref: cf_add_ref,
    release: cf_release,
    create_instance: cf_create_instance,
    lock_server: cf_lock_server,
};

/// La fabrique est un objet statique : compter les références est inutile.
struct FactoryCell(Factory);
unsafe impl Sync for FactoryCell {}
static FACTORY: FactoryCell = FactoryCell(Factory { vtbl: &FACTORY_VTBL });

unsafe extern "system" fn cf_query_interface(this: *mut Factory, iid: *const GUID, out: *mut *mut core::ffi::c_void) -> HRESULT {
    if out.is_null() || iid.is_null() {
        return E_POINTER;
    }
    let iid = unsafe { &*iid };
    if guid_eq(iid, &IID_IUNKNOWN) || guid_eq(iid, &IID_ICLASSFACTORY) {
        unsafe { *out = this as *mut _ };
        S_OK
    } else {
        unsafe { *out = std::ptr::null_mut() };
        E_NOINTERFACE
    }
}

unsafe extern "system" fn cf_add_ref(_this: *mut Factory) -> u32 {
    2
}

unsafe extern "system" fn cf_release(_this: *mut Factory) -> u32 {
    1
}

unsafe extern "system" fn cf_create_instance(_this: *mut Factory, outer: *mut core::ffi::c_void, iid: *const GUID, out: *mut *mut core::ffi::c_void) -> HRESULT {
    guard(|| {
        if out.is_null() {
            return E_POINTER;
        }
        unsafe { *out = std::ptr::null_mut() };
        if !outer.is_null() {
            return CLASS_E_NOAGGREGATION;
        }
        let d = new_driver();
        let hr = unsafe { drv_query_interface(d, iid, out) };
        unsafe { drv_release(d) };
        hr
    })
}

unsafe extern "system" fn cf_lock_server(_this: *mut Factory, _lock: i32) -> HRESULT {
    S_OK
}

/// Point d'entrée COM.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(clsid: *const GUID, iid: *const GUID, out: *mut *mut core::ffi::c_void) -> HRESULT {
    if clsid.is_null() || iid.is_null() || out.is_null() {
        return E_POINTER;
    }
    unsafe { *out = std::ptr::null_mut() };
    if !guid_eq(unsafe { &*clsid }, &crate::CLSID) {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    unsafe { cf_query_interface(&FACTORY.0 as *const Factory as *mut Factory, iid, out) }
}

/// Jamais déchargée : plus simple et sûr (DirectInput peut garder des pointeurs).
#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pid_style_effect_ids_are_understood() {
        assert_eq!(kind::normalize(983078), kind::CONSTANT);
        assert_eq!(kind::normalize(0x000F_0043), kind::FRICTION);
        assert_eq!(kind::normalize(kind::SINE), kind::SINE);
        assert_eq!(kind::normalize(0x1234), 0);
    }

    #[test]
    fn instance_id_from_interface_path() {
        assert_eq!(
            instance_from_path(r"\\?\HID#HID_DEVICE_SYSTEM_VHF&Col01#2&20d52ef3&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}").as_deref(),
            Some(r"HID\HID_DEVICE_SYSTEM_VHF&Col01\2&20d52ef3&0&0000")
        );
    }

    #[test]
    fn slot_from_device_path() {
        assert_eq!(slot_from_path(r"\\?\hid#x360wheel-ffb-p2#1&2#{4d1e55b2}"), 1);
        assert_eq!(slot_from_path(r"\\?\HID#VID_046D&PID_C262#X360WHEEL-FFB-P1"), 0);
        assert_eq!(slot_from_path(r"\\?\HID#VID_046D&PID_C262&REV_9601#7&abc"), 0xFF);
    }

    /// Pilote créé par la fabrique, utilisé comme le ferait DirectInput (sans application :
    /// rien n'est envoyé, mais les réponses au jeu doivent être justes).
    #[test]
    fn driver_answers_the_game() {
        unsafe {
            let mut f: *mut core::ffi::c_void = std::ptr::null_mut();
            assert_eq!(DllGetClassObject(&crate::CLSID, &IID_ICLASSFACTORY, &mut f), S_OK);
            let f = f as *mut Factory;
            let mut drv: *mut core::ffi::c_void = std::ptr::null_mut();
            assert_eq!(((*(*f).vtbl).create_instance)(f, std::ptr::null_mut(), &IID_IDIRECTINPUTEFFECTDRIVER, &mut drv), S_OK);
            let d = drv as *mut Driver;
            let v = &*(*d).vtbl;
            assert_eq!((v.device_id)(d, 0x800, 0, 1, 0, std::ptr::null_mut()), S_OK);

            let mut cf = DICONSTANTFORCE { lMagnitude: -5000 };
            let mut axes = [0u32];
            let mut dir = [1i32];
            let e = DIEFFECT {
                dwSize: std::mem::size_of::<DIEFFECT>() as u32,
                dwFlags: DIEFF_CARTESIAN,
                dwDuration: shm::INFINITE,
                dwGain: 10000,
                cAxes: 1,
                rgdwAxes: axes.as_mut_ptr(),
                rglDirection: dir.as_mut_ptr(),
                cbTypeSpecificParams: std::mem::size_of::<DICONSTANTFORCE>() as u32,
                lpvTypeSpecificParams: &mut cf as *mut _ as *mut _,
                ..Default::default()
            };
            let mut h = 0u32;
            assert_eq!((v.download)(d, 0, kind::CONSTANT, &mut h, &e, 0x3FF), S_OK);
            assert_ne!(h, 0);
            let mut status = 9;
            assert_eq!((v.get_status)(d, 0, h, &mut status), S_OK);
            assert_eq!(status, 0);
            assert_eq!((v.start)(d, 0, h, 0, 1), S_OK);
            assert_eq!((v.get_status)(d, 0, h, &mut status), S_OK);
            assert_eq!(status, DIEGES_PLAYING);
            let mut ds = DIDEVICESTATE { dwSize: std::mem::size_of::<DIDEVICESTATE>() as u32, ..Default::default() };
            assert_eq!((v.get_state)(d, 0, &mut ds), S_OK);
            assert_eq!(ds.dwState & DIGFFS_STOPPED, 0);
            assert_eq!((v.stop)(d, 0, h), S_OK);
            assert_eq!((v.get_status)(d, 0, h, &mut status), S_OK);
            assert_eq!(status, 0);
            assert_eq!((v.start)(d, 0, 999, 0, 1), E_HANDLE);
            assert_eq!((v.destroy)(d, 0, h), S_OK);
            assert_eq!((v.release)(d), 0);
        }
    }
}
