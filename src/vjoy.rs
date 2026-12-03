//! Accès à vJoy (BrunnerInnovation 2.2.x) par la DLL installée avec le pilote, chargée à
//! l'exécution : l'application démarre même sans vJoy, et le diagnostic le signale.

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use libloading::Library;

pub const HID_X: u32 = 0x30;
pub const HID_Y: u32 = 0x31;
pub const HID_Z: u32 = 0x32;
pub const HID_RZ: u32 = 0x35;
pub const AXIS_MIN: i32 = 0x0001;
pub const AXIS_MAX: i32 = 0x8000;

pub const STAT_BUSY: i32 = 2;
pub const STAT_MISS: i32 = 3;

/// Effets déclarés par vJoyConf (usages HID PID).
/// (usage HID, type d'effet vJoy correspondant).
pub const EFFECT_USAGES: [(u32, u32); 11] = [
    (0x26, 1),
    (0x27, 2),
    (0x30, 3),
    (0x31, 4),
    (0x32, 5),
    (0x33, 6),
    (0x34, 7),
    (0x40, 8),
    (0x41, 9),
    (0x42, 10),
    (0x43, 11),
];

/// Premier périphérique vJoy utilisé (volant J1) ; J2 à J4 suivent (12 à 14). Les numéros
/// bas restent libres pour les autres logiciels, qui prennent presque tous vJoy 1.
pub const FIRST_DEVICE: u32 = 11;

/// Nombre de périphériques vJoy à créer lors de la configuration (au moins 1) ; fixé par
/// l'interface d'après le nombre de volants connectés.
pub static WANTED_DEVICES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);

/// Périphérique vJoy du volant `slot` (0 à 3).
pub fn device_for_slot(slot: usize) -> u32 {
    FIRST_DEVICE + slot as u32
}

/// Volant (0 à 3) d'un périphérique vJoy, s'il en est un des nôtres.
pub fn slot_for_device(rid: u32) -> Option<usize> {
    (FIRST_DEVICE..FIRST_DEVICE + crate::protocol::SLOTS as u32).contains(&rid).then(|| (rid - FIRST_DEVICE) as usize)
}

pub fn dll_path() -> PathBuf {
    // vJoy livré avec l'application en priorité (voir vjoypkg.rs).
    if let Some(p) = crate::vjoypkg::bundled_dll() {
        return p;
    }
    let base = std::env::var_os("ProgramFiles").unwrap_or_else(|| "C:\\Program Files".into());
    PathBuf::from(base).join("vJoy").join("x64").join("vJoyInterface.dll")
}

type FfbGenCb = unsafe extern "system" fn(*const c_void, *mut c_void);

macro_rules! api {
    ($($name:ident : fn($($arg:ty),*) -> $ret:ty;)*) => {
        #[allow(non_snake_case, dead_code)]
        pub struct Api {
            _lib: Library,
            $(pub $name: unsafe extern "C" fn($($arg),*) -> $ret,)*
        }
        impl Api {
            #[allow(non_snake_case)]
            fn load() -> Result<Api, String> {
                let path = dll_path();
                // SAFETY: DLL de vJoy installée par son programme d'installation signé.
                let lib = unsafe { Library::new(&path) }
                    .map_err(|e| format!("{} : {e}", path.display()))?;
                $(
                    // SAFETY: signatures recopiées de vjoyinterface.h (SDK 2.2.2.0).
                    let $name = unsafe {
                        *lib.get::<unsafe extern "C" fn($($arg),*) -> $ret>(
                            concat!(stringify!($name), "\0").as_bytes())
                            .map_err(|e| format!("{} {} : {e}", crate::tr!("missing function", "fonction absente"), stringify!($name)))?
                    };
                )*
                Ok(Api { _lib: lib, $($name,)* })
            }
        }
    };
}

api! {
    vJoyEnabled: fn() -> i32;
    GetvJoyVersion: fn() -> i16;
    DriverMatch: fn(*mut u16, *mut u16) -> i32;
    isVJDExists: fn(u32) -> i32;
    GetVJDStatus: fn(u32) -> i32;
    GetOwnerPid: fn(u32) -> i32;
    AcquireVJD: fn(u32) -> i32;
    RelinquishVJD: fn(u32) -> ();
    ResetVJD: fn(u32) -> i32;
    SetAxis: fn(i32, u32, u32) -> i32;
    SetBtn: fn(i32, u32, u8) -> i32;
    SetDiscPov: fn(i32, u32, u8) -> i32;
    GetVJDButtonNumber: fn(u32) -> i32;
    GetVJDDiscPovNumber: fn(u32) -> i32;
    GetVJDAxisExist: fn(u32, u32) -> i32;
    vJoyFfbCap: fn(*mut i32) -> i32;
    IsDeviceFfb: fn(u32) -> i32;
    IsDeviceFfbEffect: fn(u32, u32) -> i32;
    FfbRegisterGenCB: fn(FfbGenCb, *mut c_void) -> ();
    Ffb_h_Type: fn(*const c_void, *mut u32) -> u32;
    Ffb_h_DeviceID: fn(*const c_void, *mut u32) -> u32;
    Ffb_h_Eff_Report: fn(*const c_void, *mut EffReport) -> u32;
    Ffb_h_Eff_Constant: fn(*const c_void, *mut EffConstant) -> u32;
    Ffb_h_Eff_Ramp: fn(*const c_void, *mut EffRamp) -> u32;
    Ffb_h_Eff_Cond: fn(*const c_void, *mut EffCond) -> u32;
    Ffb_h_Eff_Period: fn(*const c_void, *mut EffPeriod) -> u32;
    Ffb_h_Eff_Envlp: fn(*const c_void, *mut EffEnvelope) -> u32;
    Ffb_h_EffOp: fn(*const c_void, *mut EffOp) -> u32;
    Ffb_h_DevCtrl: fn(*const c_void, *mut u32) -> u32;
    Ffb_h_DevGain: fn(*const c_void, *mut u8) -> u32;
    Ffb_h_EffectBlockIndex: fn(*const c_void, *mut u32) -> u32;
}

// Structures de vjoyinterface.h, alignement naturel.
#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
pub struct EffReport {
    pub index: u8,
    pub effect_type: u32,
    pub duration: u16,
    pub trigger_repeat: u16,
    pub sample_period: u16,
    pub start_delay: u16,
    pub gain: u8,
    pub trigger_button: u8,
    pub axes_enabled_direction: u8,
    pub polar: i32,
    pub direction: u16,
    pub dir_y: u16,
}

#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
pub struct EffConstant {
    pub index: u8,
    pub magnitude: i32,
}

#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
pub struct EffRamp {
    pub index: u8,
    pub start: i32,
    pub end: i32,
}

#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
pub struct EffCond {
    pub index: u8,
    pub is_y: i32,
    pub center: i32,
    pub pos_coeff: i32,
    pub neg_coeff: i32,
    pub pos_satur: u32,
    pub neg_satur: u32,
    pub deadband: i32,
}

#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
pub struct EffPeriod {
    pub index: u8,
    pub magnitude: u32,
    pub offset: i32,
    pub phase: u32,
    pub period: u32,
}

#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
pub struct EffEnvelope {
    pub index: u8,
    pub attack_level: u32,
    pub fade_level: u32,
    pub attack_time: u32,
    pub fade_time: u32,
}

#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
pub struct EffOp {
    pub index: u8,
    pub op: u32,
    pub loop_count: u8,
}

pub const PT_EFFREP: u32 = 0x01;
pub const PT_ENVREP: u32 = 0x02;
pub const PT_CONDREP: u32 = 0x03;
pub const PT_PRIDREP: u32 = 0x04;
pub const PT_CONSTREP: u32 = 0x05;
pub const PT_RAMPREP: u32 = 0x06;
pub const PT_EFOPREP: u32 = 0x0a;
pub const PT_BLKFRREP: u32 = 0x0b;
pub const PT_CTRLREP: u32 = 0x0c;
pub const PT_GAINREP: u32 = 0x0d;

/// vJoy 2.2.2 range des valeurs signées 16 bits dans un LONG sans étendre le signe
/// (mesuré avec LibreCorsa : -2500 arrive en 63036).
pub fn signed16(v: i32) -> i32 {
    (v as u32 & 0xffff) as u16 as i16 as i32
}

/// Paquet de retour de force décodé.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ffb {
    Effect { index: u8, kind: u32, gain: u8, duration_ms: Option<u32>, direction_x: f32 },
    Constant { index: u8, magnitude: i32 },
    Ramp { index: u8, start: i32, end: i32 },
    Condition { index: u8, is_y: bool, center: i32, pos_coeff: i32, neg_coeff: i32, pos_sat: i32, neg_sat: i32, deadband: i32 },
    /// Magnitude 0 à 10000 (signée pour HID++), décalage ±10000, phase en centièmes de degré.
    Period { index: u8, magnitude: i32, offset: i32, period_ms: u32, phase: u32 },
    /// Niveaux 0 à 10000, durées en ms.
    Envelope { index: u8, attack_level: i32, attack_ms: u32, fade_level: i32, fade_ms: u32 },
    Op { index: u8, op: u32 },
    Control(u32),
    Gain(u8),
    Free(u8),
    Other(u32),
}

pub const EFF_START: u32 = 1;
pub const EFF_SOLO: u32 = 2;
#[cfg(test)]
pub const EFF_STOP: u32 = 3;
pub const CTRL_ENACT: u32 = 1;
pub const CTRL_DISACT: u32 = 2;
pub const CTRL_STOPALL: u32 = 3;
pub const CTRL_DEVRST: u32 = 4;
pub const CTRL_DEVPAUSE: u32 = 5;
pub const CTRL_DEVCONT: u32 = 6;

/// Types d'effet vJoy (FFBEType).
pub const ET_CONST: u32 = 1;
pub const ET_RAMP: u32 = 2;
pub const ET_SQUARE: u32 = 3;
pub const ET_SINE: u32 = 4;
pub const ET_TRIANGLE: u32 = 5;
pub const ET_SAW_UP: u32 = 6;
pub const ET_SAW_DOWN: u32 = 7;
pub const ET_SPRING: u32 = 8;
pub const ET_DAMPER: u32 = 9;
pub const ET_INERTIA: u32 = 10;
pub const ET_FRICTION: u32 = 11;
pub fn is_periodic(kind: u32) -> bool {
    (3..=7).contains(&kind)
}
pub fn effect_name(kind: u32) -> &'static str {
    match kind {
        0 => crate::tr!("none", "aucun"),
        1 => crate::tr!("constant", "constante"),
        2 => crate::tr!("ramp", "rampe"),
        3 => crate::tr!("square", "carré"),
        4 => crate::tr!("sine", "sinus"),
        5 => "triangle",
        6 => crate::tr!("sawtooth up", "dent de scie +"),
        7 => crate::tr!("sawtooth down", "dent de scie -"),
        8 => crate::tr!("spring", "ressort"),
        9 => crate::tr!("damper", "amortisseur"),
        10 => crate::tr!("inertia", "inertie"),
        11 => "friction",
        12 => crate::tr!("custom", "personnalisé"),
        _ => "?",
    }
}

/// Composante X d'une direction d'effet, -1 à 1.
fn direction_x(r: &EffReport) -> f32 {
    if r.polar != 0 {
        // 0x0000-0x7FFF = 0-360 degrés.
        (r.direction as f32 / 32768.0 * std::f32::consts::TAU).sin()
    } else {
        let dx = r.direction as i16 as f32;
        let dy = r.dir_y as i16 as f32;
        let n = (dx * dx + dy * dy).sqrt();
        if n > 0.0 { dx / n } else { 1.0 }
    }
}

pub struct VJoy {
    pub api: Api,
}

static VJOY: Mutex<Option<Arc<VJoy>>> = Mutex::new(None);

/// vJoy chargé une fois pour toute l'application ; un échec n'est pas mémorisé, pour que
/// l'installation de vJoy pendant que l'application tourne soit prise en compte.
pub fn get() -> Result<Arc<VJoy>, String> {
    let mut guard = VJOY.lock().unwrap();
    if let Some(v) = guard.as_ref() {
        return Ok(v.clone());
    }
    // Sans pilote, ne pas charger une DLL restée d'une ancienne installation : elle serait
    // verrouillée et l'installateur de vJoy ne pourrait plus la remplacer.
    if !crate::diagnostics::vjoy_driver_in_store() {
        return Err(crate::tr!("vJoy driver not installed", "pilote vJoy non installé").to_string());
    }
    let v = Arc::new(VJoy { api: Api::load()? });
    *guard = Some(v.clone());
    Ok(v)
}

#[derive(Debug, Clone, Default)]
pub struct DeviceCaps {
    pub exists: bool,
    pub status: i32,
    pub owner_pid: i32,
    pub axes: [bool; 4], // X, Y, Z, Rz
    pub buttons: i32,
    pub disc_povs: i32,
    pub ffb: bool,
    pub effects: Vec<(&'static str, bool)>,
}

impl VJoy {
    pub fn enabled(&self) -> bool {
        unsafe { (self.api.vJoyEnabled)() != 0 }
    }

    /// (correspondance, version DLL, version pilote)
    pub fn driver_match(&self) -> (bool, u16, u16) {
        let (mut dll, mut drv) = (0u16, 0u16);
        let ok = unsafe { (self.api.DriverMatch)(&mut dll, &mut drv) } != 0;
        (ok, dll, drv)
    }

    pub fn ffb_capable(&self) -> bool {
        let mut cap = 0i32;
        unsafe { (self.api.vJoyFfbCap)(&mut cap) };
        cap != 0
    }

    pub fn caps(&self, rid: u32) -> DeviceCaps {
        unsafe {
            let a = &self.api;
            if (a.isVJDExists)(rid) == 0 {
                return DeviceCaps { status: STAT_MISS, ..Default::default() };
            }
            DeviceCaps {
                exists: true,
                status: (a.GetVJDStatus)(rid),
                owner_pid: (a.GetOwnerPid)(rid),
                axes: [HID_X, HID_Y, HID_Z, HID_RZ].map(|u| (a.GetVJDAxisExist)(rid, u) == 1),
                buttons: (a.GetVJDButtonNumber)(rid),
                disc_povs: (a.GetVJDDiscPovNumber)(rid),
                ffb: (a.IsDeviceFfb)(rid) != 0,
                effects: EFFECT_USAGES
                    .iter()
                    .map(|&(u, kind)| (effect_name(kind), (a.IsDeviceFfbEffect)(rid, u) != 0))
                    .collect(),
            }
        }
    }

    /// Enregistre la fonction qui recevra les paquets de retour de force (tous périphériques).
    pub fn register_ffb(&self, handler: Arc<dyn Fn(u32, Ffb) + Send + Sync>) {
        let ctx = Box::new(FfbContext { api: self as *const VJoy, handler });
        // Le contexte vit aussi longtemps que l'application : vJoy n'offre pas de désinscription.
        let ptr = Box::into_raw(ctx) as *mut c_void;
        unsafe { (self.api.FfbRegisterGenCB)(ffb_trampoline, ptr) };
    }

    fn parse(&self, p: *const c_void) -> Option<(u32, Ffb)> {
        let a = &self.api;
        unsafe {
            let mut t = 0u32;
            if (a.Ffb_h_Type)(p, &mut t) != 0 {
                return None;
            }
            let mut rid = 0u32;
            (a.Ffb_h_DeviceID)(p, &mut rid);
            let packet = match t {
                PT_EFFREP => {
                    let mut r = EffReport::default();
                    if (a.Ffb_h_Eff_Report)(p, &mut r) != 0 { return None; }
                    Ffb::Effect {
                        index: r.index,
                        kind: r.effect_type,
                        gain: r.gain,
                        duration_ms: (r.duration != 0xffff && r.duration != 0).then_some(r.duration as u32),
                        direction_x: direction_x(&r),
                    }
                }
                PT_CONSTREP => {
                    let mut c = EffConstant::default();
                    if (a.Ffb_h_Eff_Constant)(p, &mut c) != 0 { return None; }
                    Ffb::Constant { index: c.index, magnitude: signed16(c.magnitude) }
                }
                PT_RAMPREP => {
                    let mut c = EffRamp::default();
                    if (a.Ffb_h_Eff_Ramp)(p, &mut c) != 0 { return None; }
                    Ffb::Ramp { index: c.index, start: signed16(c.start), end: signed16(c.end) }
                }
                PT_CONDREP => {
                    let mut c = EffCond::default();
                    if (a.Ffb_h_Eff_Cond)(p, &mut c) != 0 { return None; }
                    Ffb::Condition {
                        index: c.index,
                        is_y: c.is_y != 0,
                        center: signed16(c.center),
                        pos_coeff: signed16(c.pos_coeff),
                        neg_coeff: signed16(c.neg_coeff),
                        pos_sat: (c.pos_satur & 0xffff) as i32,
                        neg_sat: (c.neg_satur & 0xffff) as i32,
                        deadband: signed16(c.deadband).abs(),
                    }
                }
                PT_PRIDREP => {
                    let mut c = EffPeriod::default();
                    if (a.Ffb_h_Eff_Period)(p, &mut c) != 0 { return None; }
                    Ffb::Period {
                        index: c.index,
                        magnitude: (c.magnitude & 0xffff) as i32,
                        offset: signed16(c.offset),
                        period_ms: c.period,
                        phase: c.phase % 36000,
                    }
                }
                PT_ENVREP => {
                    let mut c = EffEnvelope::default();
                    if (a.Ffb_h_Eff_Envlp)(p, &mut c) != 0 { return None; }
                    Ffb::Envelope {
                        index: c.index,
                        attack_level: (c.attack_level & 0xffff) as i32,
                        attack_ms: c.attack_time,
                        fade_level: (c.fade_level & 0xffff) as i32,
                        fade_ms: c.fade_time,
                    }
                }
                PT_EFOPREP => {
                    let mut c = EffOp::default();
                    if (a.Ffb_h_EffOp)(p, &mut c) != 0 { return None; }
                    Ffb::Op { index: c.index, op: c.op }
                }
                PT_CTRLREP => {
                    let mut c = 0u32;
                    (a.Ffb_h_DevCtrl)(p, &mut c);
                    Ffb::Control(c)
                }
                PT_GAINREP => {
                    let mut g = 0u8;
                    (a.Ffb_h_DevGain)(p, &mut g);
                    Ffb::Gain(g)
                }
                PT_BLKFRREP => {
                    let mut i = 0u32;
                    (a.Ffb_h_EffectBlockIndex)(p, &mut i);
                    Ffb::Free(i as u8)
                }
                other => Ffb::Other(other),
            };
            Some((rid, packet))
        }
    }
}

struct FfbContext {
    api: *const VJoy,
    handler: Arc<dyn Fn(u32, Ffb) + Send + Sync>,
}

unsafe extern "system" fn ffb_trampoline(packet: *const c_void, user: *mut c_void) {
    // Une panique ne doit jamais traverser la frontière avec vJoy.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `user` est le contexte créé par register_ffb, jamais libéré.
        let ctx = unsafe { &*(user as *const FfbContext) };
        let vjoy = unsafe { &*ctx.api };
        if let Some((rid, p)) = vjoy.parse(packet) {
            (ctx.handler)(rid, p);
        }
    }));
}

/// Un périphérique vJoy acquis.
pub struct Device {
    vjoy: Arc<VJoy>,
    pub rid: u32,
    pub caps: DeviceCaps,
}

impl Device {
    pub fn acquire(vjoy: Arc<VJoy>, rid: u32) -> Result<Device, String> {
        let caps = vjoy.caps(rid);
        if !caps.exists {
            return Err(crate::trf!("vJoy {rid} does not exist", "vJoy {rid} n'existe pas"));
        }
        if caps.status == STAT_BUSY {
            return Err(crate::trf!("vJoy {rid} is used by another program (process {})", "vJoy {rid} est utilisé par un autre programme (processus {})", caps.owner_pid));
        }
        if unsafe { (vjoy.api.AcquireVJD)(rid) } == 0 {
            return Err(crate::trf!("vJoy {rid}: acquisition refused", "vJoy {rid} : acquisition refusée"));
        }
        unsafe { (vjoy.api.ResetVJD)(rid) };
        Ok(Device { vjoy, rid, caps })
    }

    pub fn axis(&self, usage: u32, value: i32) {
        unsafe { (self.vjoy.api.SetAxis)(value.clamp(AXIS_MIN, AXIS_MAX), self.rid, usage) };
    }

    pub fn button(&self, n: u8, pressed: bool) {
        if (n as i32) <= self.caps.buttons {
            unsafe { (self.vjoy.api.SetBtn)(pressed as i32, self.rid, n) };
        }
    }

    /// -1 neutre, 0 haut, 1 droite, 2 bas, 3 gauche.
    pub fn pov(&self, dir: i32) {
        if self.caps.disc_povs >= 1 {
            unsafe { (self.vjoy.api.SetDiscPov)(dir, self.rid, 1) };
        }
    }

    pub fn reset(&self) {
        unsafe { (self.vjoy.api.ResetVJD)(self.rid) };
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            (self.vjoy.api.ResetVJD)(self.rid);
            (self.vjoy.api.RelinquishVJD)(self.rid);
        }
    }
}

/// Ramène value (lo..hi) à la plage des axes vJoy.
pub fn scale(value: f32, lo: f32, hi: f32) -> i32 {
    let t = ((value - lo) / (hi - lo)).clamp(0.0, 1.0);
    AXIS_MIN + (t * (AXIS_MAX - AXIS_MIN) as f32).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn struct_sizes_match_the_sdk() {
        assert_eq!(std::mem::size_of::<EffReport>(), 28);
        assert_eq!(std::mem::size_of::<EffConstant>(), 8);
        assert_eq!(std::mem::size_of::<EffOp>(), 12);
        assert_eq!(std::mem::size_of::<EffPeriod>(), 20);
    }

    #[test]
    fn sign_extension() {
        assert_eq!(signed16(63036), -2500);
        assert_eq!(signed16(2500), 2500);
        assert_eq!(signed16(-2500), -2500);
    }

    #[test]
    fn polar_direction() {
        let r = EffReport { polar: 1, direction: 0x2000, ..Default::default() };
        assert!((direction_x(&r) - 1.0).abs() < 1e-3);
    }
}
