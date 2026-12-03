"""Duree reelle de l'effet et effet des relances (slot 0)."""
import sys, threading, time, usb.core, usb.util, libusb_package

F = int(sys.argv[1]) if len(sys.argv) > 1 else 60
dev = usb.core.find(idVendor=0x045E, idProduct=0x0719, backend=libusb_package.get_libusb1_backend())
usb.util.claim_interface(dev, 0)
angle = [0]; stop = threading.Event()

def reader():
    while not stop.is_set():
        try:
            d = bytes(dev.read(0x81, 64, timeout=100))
        except Exception:
            continue
        if len(d) >= 12 and d[0:3] == b"\x00\x01\x00" and d[5] == 0x02:
            angle[0] = int.from_bytes(d[10:12], "little", signed=True)
th = threading.Thread(target=reader, daemon=True); th.start()

def send(*payload):
    p = bytes([0x00, 0x01, 0x0F, 0xC0]) + bytes(payload)
    dev.write(0x01, p + bytes(12 - len(p)), timeout=1000)
    time.sleep(0.02)
def force(v): send(0x08, 0x01, v & 0xFF)
def start(): send(0x0B, 0x08, 0x00, 0x01)
def halt(): send(0x0B, 0x04, 0x00, 0x01)

def trace(label, secs, refresh=None, sign=1):
    """Releve l'angle toutes les 0.5 s ; refresh = fonction appelee chaque seconde."""
    t0 = time.time(); next_r = t0 + 1; pts = []
    while time.time() - t0 < secs:
        if refresh and time.time() >= next_r:
            refresh(); next_r += 1
        pts.append(f"{angle[0] // 1000:+3d}")
        time.sleep(0.5)
    print(f"{label:42s} angle/1000 toutes les 0,5 s : {' '.join(pts)}")

def center():
    force(0); halt(); time.sleep(1.5)

dev.write(0x01, bytes([0, 0, 8, 0x46]) + bytes(8), timeout=1000)
time.sleep(0.5)
try:
    send(0x02, 0x01, 0x05, 0x01, 0xFF, 0xFF, 0x00, 0x01); send(0x03, 0x01)
    force(F); start(); trace("F : +F, aucune relance", 5)
    center()
    force(F); start(); trace("G : +F, relance 0b 08 chaque seconde", 5, refresh=start)
    center()
    force(F); start(); time.sleep(1.5)
    force(-F); start(); trace("I : +F puis -F suivi d'un 0b 08 immediat", 4, refresh=start)
    center()
    force(F); start(); time.sleep(1.5)
    halt(); force(-F); start()
    trace("H : +F puis arret/-F/demarrage, relances", 5, refresh=start)
finally:
    force(0); halt()
    time.sleep(0.3); stop.set(); th.join(1); usb.util.dispose_resources(dev)
