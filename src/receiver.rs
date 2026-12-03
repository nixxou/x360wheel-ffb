//! Accès USB au récepteur sans fil (pilote WinUSB installé avec Zadig).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use nusb::transfer::{Buffer, In, Interrupt, Out};
use nusb::{Interface, MaybeFuture};

use crate::protocol::{self, Packet, SLOTS};

/// Description du récepteur trouvé, pour le diagnostic.
#[derive(Debug, Clone)]
pub struct ReceiverInfo {
    pub vendor_id: u16,
    pub product_id: u16,
    pub driver: Option<String>,
}

pub fn find() -> Option<(nusb::DeviceInfo, ReceiverInfo)> {
    let devices = nusb::list_devices().wait().ok()?;
    for d in devices {
        if protocol::RECEIVER_IDS.contains(&(d.vendor_id(), d.product_id())) {
            let info = ReceiverInfo {
                vendor_id: d.vendor_id(),
                product_id: d.product_id(),
                driver: d.driver().map(str::to_owned),
            };
            return Some((d, info));
        }
    }
    None
}

/// Fonction appelée pour chaque paquet reçu : (emplacement, octets).
pub type Handler = Arc<dyn Fn(usize, &[u8]) + Send + Sync>;

pub struct Receiver {
    pub info: ReceiverInfo,
    writers: Vec<Mutex<Option<nusb::Endpoint<Interrupt, Out>>>>,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
    /// Emplacements dont l'interface n'a pas pu être réservée.
    pub unavailable: Vec<(usize, String)>,
    _interfaces: Vec<Interface>,
}

impl Receiver {
    pub fn open(handler: Handler) -> Result<Receiver, String> {
        let (dev_info, info) = find().ok_or_else(|| crate::tr!("receiver not found", "récepteur introuvable").to_string())?;
        let device = dev_info
            .open()
            .wait()
            .map_err(|e| crate::trf!("cannot open the receiver ({e}): is the WinUSB driver installed?", "ouverture du récepteur impossible ({e}) : pilote WinUSB installé ?"))?;

        let stop = Arc::new(AtomicBool::new(false));
        let mut writers = Vec::new();
        let mut threads = Vec::new();
        let mut unavailable = Vec::new();
        let mut interfaces = Vec::new();

        for slot in 0..SLOTS {
            let claimed = device
                .claim_interface(protocol::interface(slot))
                .wait()
                .map_err(|e| e.to_string())
                .and_then(|intf| {
                    let out = intf
                        .endpoint::<Interrupt, Out>(protocol::ep_out(slot))
                        .map_err(|e| e.to_string())?;
                    let inp = intf
                        .endpoint::<Interrupt, In>(protocol::ep_in(slot))
                        .map_err(|e| e.to_string())?;
                    Ok((intf, out, inp))
                });
            match claimed {
                Ok((intf, out, inp)) => {
                    writers.push(Mutex::new(Some(out)));
                    let stop = stop.clone();
                    let handler = handler.clone();
                    threads.push(
                        std::thread::Builder::new()
                            .name(format!("lecture-slot-{slot}"))
                            .spawn(move || read_loop(slot, inp, handler, stop))
                            .expect("thread de lecture"),
                    );
                    interfaces.push(intf);
                }
                Err(e) => {
                    writers.push(Mutex::new(None));
                    unavailable.push((slot, e));
                }
            }
        }
        if interfaces.is_empty() {
            return Err(crate::trf!("no receiver interface could be claimed: {unavailable:?}", "aucune interface du récepteur n'a pu être réservée : {unavailable:?}"));
        }
        Ok(Receiver {
            info,
            writers,
            stop,
            threads,
            unavailable,
            _interfaces: interfaces,
        })
    }

    /// Envoie un paquet de 12 octets à l'emplacement.
    pub fn write(&self, slot: usize, packet: &Packet) -> Result<(), String> {
        let mut guard = self.writers[slot].lock().unwrap();
        let ep = guard.as_mut().ok_or("emplacement indisponible")?;
        let done = ep.transfer_blocking(Buffer::from(&packet[..]), Duration::from_millis(500));
        done.status.map_err(|e| e.to_string())
    }

    pub fn close(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let me = std::thread::current().id();
        for t in self.threads.drain(..) {
            // Le dernier détenteur peut être un fil de lecture lui-même : ne pas s'attendre soi-même.
            if t.thread().id() != me {
                let _ = t.join();
            }
        }
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.close();
    }
}

fn read_loop(slot: usize, mut ep: nusb::Endpoint<Interrupt, In>, handler: Handler, stop: Arc<AtomicBool>) {
    let size = ep.max_packet_size().max(32);
    for _ in 0..4 {
        ep.submit(Buffer::new(size));
    }
    let mut errors = 0u32;
    while !stop.load(Ordering::SeqCst) {
        let Some(done) = ep.wait_next_complete(Duration::from_millis(100)) else {
            continue;
        };
        match done.status {
            Ok(()) => {
                errors = 0;
                let data = &done.buffer[..done.actual_len];
                if !data.is_empty() {
                    handler(slot, data);
                }
            }
            Err(e) => {
                errors += 1;
                if errors == 1 || errors % 100 == 0 {
                    log::warn!("slot {slot} : lecture en erreur ({e})");
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let mut buf = done.buffer;
        buf.clear();
        buf.set_requested_len(size);
        ep.submit(buf);
    }
    ep.cancel_all();
    while ep.pending() > 0 {
        if ep.wait_next_complete(Duration::from_millis(500)).is_none() {
            break;
        }
    }
}
