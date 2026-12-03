//! File de messages en mémoire partagée : les pilotes d'effets (un ou plusieurs par processus de
//! jeu) écrivent, l'application lit.
//!
//! - Écriture sans attente : chaque écrivain réserve une case avec un compteur atomique, la
//!   remplit, puis publie son numéro de séquence. Le jeu n'est jamais bloqué, même si
//!   l'application est absente, lente ou plantée.
//! - Lecture dans l'ordre : l'application lit case par case tant que la séquence attendue est
//!   publiée. Si elle prend plus d'un tour de retard, elle saute ce qui a été écrasé et le compte.
//! - L'application crée la zone (droits ouverts à tous, niveau d'intégrité bas) : le jeu, lancé
//!   sans élévation, peut y écrire alors que l'application tourne en administrateur.

use std::sync::atomic::{AtomicU32, Ordering};

pub const NAME: &str = "Local\\x360wheel-ffb.oem.v1";
pub const MAGIC: u32 = 0x4F45_4D31; // « OEM1 »
pub const VERSION: u32 = 1;
pub const CAPACITY: u32 = 4096;

/// Types de messages.
pub mod msg {
    /// Pilote ouvert par DirectInput (`DeviceID`) : `value` = volant (0-3, 0xFF inconnu),
    /// `text` = nom de l'exécutable, puis `|`, puis la fin du chemin du périphérique.
    pub const HELLO: u32 = 1;
    /// Pilote libéré : tous ses effets disparaissent.
    pub const BYE: u32 = 2;
    /// Effet téléchargé : description complète (paramètres fusionnés), `value` = 1 si nouveau.
    pub const DOWNLOAD: u32 = 3;
    /// `value` = mode (`DIES_SOLO`…), `value2` = nombre de lectures.
    pub const START: u32 = 4;
    pub const STOP: u32 = 5;
    pub const DESTROY: u32 = 6;
    /// Commande globale (`DISFFC_*`) dans `value`.
    pub const COMMAND: u32 = 7;
    /// Gain global 0-10000 dans `value`.
    pub const GAIN: u32 = 8;
}

/// Durée « infinie » de DirectInput.
pub const INFINITE: u32 = u32::MAX;

/// Un message. Unités de DirectInput : forces ±10000, durées en microsecondes.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Msg {
    pub kind: u32,
    pub pid: u32,
    /// Instance du pilote dans le processus (un jeu peut en ouvrir plusieurs).
    pub driver: u32,
    pub handle: u32,
    /// Type d'effet (`crate::kind`).
    pub effect_type: u32,
    /// Drapeaux `DIEP_*` du téléchargement.
    pub flags: u32,
    pub duration_us: u32,
    /// Gain de l'effet, 0-10000.
    pub gain: u32,
    pub start_delay_us: u32,
    /// Part de la force portée par l'axe du volant, -1 à 1.
    pub direction_x: f32,
    pub has_envelope: u32,
    /// Enveloppe : niveau d'attaque, durée d'attaque (µs), niveau d'extinction, durée (µs).
    pub env: [i32; 4],
    /// Paramètres du type :
    /// - constante : `[magnitude]` ;
    /// - rampe : `[début, fin]` ;
    /// - périodique : `[magnitude, décalage, phase (centièmes de degré), période (µs)]` ;
    /// - condition : `[centre, coeff. positif, coeff. négatif, sat. positive, sat. négative, zone morte]`.
    pub p: [i32; 6],
    pub value: u32,
    pub value2: u32,
    pub text: [u8; 96],
}

impl Default for Msg {
    fn default() -> Self {
        Msg {
            kind: 0,
            pid: 0,
            driver: 0,
            handle: 0,
            effect_type: 0,
            flags: 0,
            duration_us: INFINITE,
            gain: 10000,
            start_delay_us: 0,
            direction_x: 1.0,
            has_envelope: 0,
            env: [0; 4],
            p: [0; 6],
            value: 0,
            value2: 0,
            text: [0; 96],
        }
    }
}

impl Msg {
    pub fn set_text(&mut self, s: &str) {
        let b = s.as_bytes();
        let n = b.len().min(self.text.len() - 1);
        self.text = [0; 96];
        self.text[..n].copy_from_slice(&b[..n]);
    }

    pub fn text(&self) -> String {
        let n = self.text.iter().position(|&c| c == 0).unwrap_or(self.text.len());
        String::from_utf8_lossy(&self.text[..n]).into_owned()
    }
}

#[repr(C)]
struct Header {
    magic: u32,
    version: u32,
    capacity: u32,
    msg_size: u32,
    /// Prochain numéro à réserver.
    write: AtomicU32,
    /// Processus de l'application qui lit (change si elle redémarre).
    app_pid: AtomicU32,
    _reserved: [u32; 2],
}

#[repr(C)]
struct Slot {
    /// Numéro du message + 1 une fois la case remplie.
    seq: AtomicU32,
    _pad: u32,
    msg: Msg,
}

pub fn size() -> usize {
    std::mem::size_of::<Header>() + CAPACITY as usize * std::mem::size_of::<Slot>()
}

/// Vue sur une zone (mémoire partagée, ou tampon des tests).
#[derive(Clone, Copy)]
pub struct Ring {
    base: *mut u8,
}

unsafe impl Send for Ring {}
unsafe impl Sync for Ring {}

impl Ring {
    /// # Safety
    /// `base` pointe sur au moins [`size()`] octets alignés sur 8, valides tant que la vue sert.
    pub unsafe fn from_raw(base: *mut u8) -> Ring {
        Ring { base }
    }

    fn header(&self) -> &Header {
        unsafe { &*(self.base as *const Header) }
    }

    fn slot(&self, n: u32) -> *mut Slot {
        let i = (n % CAPACITY) as usize;
        unsafe { (self.base.add(std::mem::size_of::<Header>()) as *mut Slot).add(i) }
    }

    /// Zone neuve (ou d'une autre version) : remise à zéro de l'en-tête et des cases.
    pub fn init_if_needed(&self) {
        let h = self.header();
        if h.magic == MAGIC && h.version == VERSION && h.capacity == CAPACITY && h.msg_size == std::mem::size_of::<Msg>() as u32 {
            return;
        }
        unsafe {
            std::ptr::write_bytes(self.base, 0, size());
            let h = self.base as *mut Header;
            (*h).capacity = CAPACITY;
            (*h).msg_size = std::mem::size_of::<Msg>() as u32;
            (*h).version = VERSION;
            (*h).magic = MAGIC;
        }
    }

    pub fn valid(&self) -> bool {
        let h = self.header();
        h.magic == MAGIC && h.version == VERSION && h.capacity == CAPACITY && h.msg_size == std::mem::size_of::<Msg>() as u32
    }

    pub fn app_pid(&self) -> u32 {
        self.header().app_pid.load(Ordering::Acquire)
    }

    pub fn set_app_pid(&self, pid: u32) {
        self.header().app_pid.store(pid, Ordering::Release);
    }

    pub fn write_index(&self) -> u32 {
        self.header().write.load(Ordering::Acquire)
    }

    /// Écrit un message (jamais bloquant).
    pub fn push(&self, m: &Msg) {
        let n = self.header().write.fetch_add(1, Ordering::AcqRel);
        let s = self.slot(n);
        unsafe {
            // Case en cours de réécriture : la séquence 0 la marque illisible.
            (*s).seq.store(0, Ordering::Release);
            std::ptr::write_volatile(std::ptr::addr_of_mut!((*s).msg), *m);
            (*s).seq.store(n.wrapping_add(1), Ordering::Release);
        }
    }

    /// Lit le message `n` s'il est publié et intact.
    pub fn read(&self, n: u32) -> Option<Msg> {
        let s = self.slot(n);
        unsafe {
            if (*s).seq.load(Ordering::Acquire) != n.wrapping_add(1) {
                return None;
            }
            let m = std::ptr::read_volatile(std::ptr::addr_of!((*s).msg));
            ((*s).seq.load(Ordering::Acquire) == n.wrapping_add(1)).then_some(m)
        }
    }
}

/// Lecteur côté application : suit le compteur d'écriture.
pub struct Reader {
    ring: Ring,
    next: u32,
    /// Messages écrasés avant d'avoir été lus.
    pub lost: u64,
}

impl Reader {
    pub fn new(ring: Ring) -> Reader {
        let next = ring.write_index();
        Reader { ring, next, lost: 0 }
    }

    /// Messages arrivés depuis le dernier appel, dans l'ordre.
    pub fn poll(&mut self, out: &mut Vec<Msg>) {
        let write = self.ring.write_index();
        let behind = write.wrapping_sub(self.next);
        if behind > CAPACITY {
            // Plus d'un tour de retard : les plus anciens sont écrasés.
            let skip = behind - CAPACITY;
            self.lost += skip as u64;
            self.next = self.next.wrapping_add(skip);
        }
        while self.next != write {
            match self.ring.read(self.next) {
                Some(m) => out.push(m),
                None => {
                    // Case réservée mais pas encore remplie : on la relira au prochain appel,
                    // sauf si elle a déjà été réécrite par un tour suivant.
                    let s = self.ring.slot(self.next);
                    let seq = unsafe { (*s).seq.load(Ordering::Acquire) };
                    if seq.wrapping_sub(self.next.wrapping_add(1)) as i32 > 0 {
                        self.lost += 1;
                    } else {
                        return;
                    }
                }
            }
            self.next = self.next.wrapping_add(1);
        }
    }
}

#[cfg(windows)]
pub mod win {
    //! Ouverture de la zone sous Windows.

    use super::*;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, LocalFree, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, MapViewOfFile, OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
        MEMORY_MAPPED_VIEW_ADDRESS,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub struct Mapping {
        handle: HANDLE,
        view: MEMORY_MAPPED_VIEW_ADDRESS,
        pub ring: Ring,
    }

    unsafe impl Send for Mapping {}
    unsafe impl Sync for Mapping {}

    impl Drop for Mapping {
        fn drop(&mut self) {
            unsafe {
                UnmapViewOfFile(self.view);
                CloseHandle(self.handle);
            }
        }
    }

    impl Mapping {
        fn map(handle: HANDLE) -> Result<Mapping, String> {
            let view = unsafe { MapViewOfFile(handle, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, size()) };
            if view.Value.is_null() {
                let e = unsafe { GetLastError() };
                unsafe { CloseHandle(handle) };
                return Err(format!("MapViewOfFile: {e}"));
            }
            Ok(Mapping { handle, view, ring: unsafe { Ring::from_raw(view.Value as *mut u8) } })
        }

        /// Côté application : crée la zone (ou reprend celle qu'un jeu garde ouverte).
        pub fn create() -> Result<Mapping, String> {
            // Tout le monde (y compris les applications en conteneur) peut lire et écrire,
            // niveau d'intégrité bas : un jeu non élevé écrit dans la zone d'un processus élevé.
            let sddl = wide("D:(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NW;;;LW)");
            let mut sd = std::ptr::null_mut();
            if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), 1, &mut sd, std::ptr::null_mut()) } == 0 {
                return Err(format!("descripteur de sécurité : {}", unsafe { GetLastError() }));
            }
            let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 };
            let name = wide(NAME);
            let handle = unsafe { CreateFileMappingW(std::ptr::null_mut(), &sa, PAGE_READWRITE, 0, size() as u32, name.as_ptr()) };
            let err = unsafe { GetLastError() };
            unsafe { LocalFree(sd) };
            if handle.is_null() {
                return Err(format!("CreateFileMapping: {err}"));
            }
            let existed = err == ERROR_ALREADY_EXISTS;
            let m = Self::map(handle)?;
            if !existed || !m.ring.valid() {
                m.ring.init_if_needed();
            }
            m.ring.set_app_pid(std::process::id());
            Ok(m)
        }

        /// Côté pilote : ouvre la zone de l'application, si elle existe.
        pub fn open() -> Option<Mapping> {
            let name = wide(NAME);
            let handle = unsafe { OpenFileMappingW(FILE_MAP_READ | FILE_MAP_WRITE, 0, name.as_ptr()) };
            if handle.is_null() {
                return None;
            }
            let m = Self::map(handle).ok()?;
            m.ring.valid().then_some(m)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buffer() -> (Vec<u64>, Ring) {
        let mut v = vec![0u64; size() / 8 + 1];
        let r = unsafe { Ring::from_raw(v.as_mut_ptr() as *mut u8) };
        r.init_if_needed();
        (v, r)
    }

    fn m(handle: u32) -> Msg {
        Msg { kind: msg::START, handle, ..Default::default() }
    }

    #[test]
    fn messages_come_out_in_order() {
        let (_b, r) = buffer();
        let mut rd = Reader::new(r);
        for h in 0..10 {
            r.push(&m(h));
        }
        let mut out = Vec::new();
        rd.poll(&mut out);
        assert_eq!(out.iter().map(|m| m.handle).collect::<Vec<_>>(), (0..10).collect::<Vec<_>>());
        out.clear();
        rd.poll(&mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn a_reader_more_than_a_lap_behind_skips_and_counts() {
        let (_b, r) = buffer();
        let mut rd = Reader::new(r);
        for h in 0..CAPACITY + 10 {
            r.push(&m(h));
        }
        let mut out = Vec::new();
        rd.poll(&mut out);
        assert_eq!(rd.lost, 10);
        assert_eq!(out.len(), CAPACITY as usize);
        assert_eq!(out[0].handle, 10);
        assert_eq!(out.last().unwrap().handle, CAPACITY + 9);
    }

    #[test]
    fn a_reserved_but_unwritten_slot_waits() {
        let (_b, r) = buffer();
        let mut rd = Reader::new(r);
        r.push(&m(1));
        // Réservation sans écriture (écrivain interrompu au milieu).
        r.header().write.fetch_add(1, Ordering::AcqRel);
        let mut out = Vec::new();
        rd.poll(&mut out);
        assert_eq!(out.len(), 1);
        // L'écrivain termine : la case est lue au tour suivant.
        let s = r.slot(1);
        unsafe {
            std::ptr::write_volatile(std::ptr::addr_of_mut!((*s).msg), m(2));
            (*s).seq.store(2, Ordering::Release);
        }
        out.clear();
        rd.poll(&mut out);
        assert_eq!(out.iter().map(|m| m.handle).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn writers_from_several_threads() {
        let (_b, r) = buffer();
        let mut rd = Reader::new(r);
        let threads: Vec<_> = (0..4)
            .map(|t| std::thread::spawn(move || (0..500).for_each(|i| r.push(&Msg { pid: t, handle: i, ..Default::default() }))))
            .collect();
        let mut out = Vec::new();
        for th in threads {
            th.join().unwrap();
        }
        rd.poll(&mut out);
        assert_eq!(out.len(), 2000);
        for t in 0..4 {
            let h: Vec<u32> = out.iter().filter(|m| m.pid == t).map(|m| m.handle).collect();
            assert_eq!(h, (0..500).collect::<Vec<_>>());
        }
    }

    #[test]
    fn text_round_trip() {
        let mut x = Msg::default();
        x.set_text("game.exe|HID#VID_046D&PID_C262");
        assert_eq!(x.text(), "game.exe|HID#VID_046D&PID_C262");
    }
}
