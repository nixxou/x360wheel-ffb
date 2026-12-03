"""Essais du changement de sens de la force constante sur le volant (slot 0, force 60)."""
import sys, threading, time, usb.core, usb.util, libusb_package

F = int(sys.argv[1]) if len(sys.argv) > 1 else 60
dev = usb.core.find(idVendor=0x045E, idProduct=0x0719, backend=libusb_package.get_libusb1_backend())
usb.util.claim_interface(dev, 0)
angle = [0]; acks = []; stop = threading.Event()

def reader():
    while not stop.is_set():
        try:
            d = bytes(dev.read(0x81, 64, timeout=100))
        except usb.core.USBTimeoutError:
            continue
        if len(d) >= 12 and d[0:3] == b"\x00\x01\x00" and d[5] == 0x02:
            angle[0] = int.from_bytes(d[10:12], "little", signed=True)
        elif d[0:3] == b"\x00\x00\x00" and d[3] not in (0xF0,):
            acks.append(d[3:5].hex(" "))
threading.Thread(target=reader, daemon=True).start()

def send(*payload):
    p = bytes([0x00, 0x01, 0x0F, 0xC0]) + bytes(payload)
    dev.write(0x01, p + bytes(12 - len(p)), timeout=1000)
    time.sleep(0.02)

def watch(label, secs=2.5):
    acks.clear()
    samples = []
    t0 = time.time()
    while time.time() - t0 < secs:
        samples.append(angle[0]); time.sleep(0.1)
    print(f"{label:55s} angle fin {angle[0]:+6d}  min {min(samples):+6d} max {max(samples):+6d}  accuses {acks}")

def force(v): send(0x08, 0x01, v & 0xFF)
def start(): send(0x0B, 0x08, 0x00, 0x01)
def halt(): send(0x0B, 0x04, 0x00, 0x01)
def create(): send(0x02, 0x01, 0x05, 0x01, 0xFF, 0xFF, 0x00, 0x01); send(0x03, 0x01)
def center():
    force(0); halt(); time.sleep(1.5)

dev.write(0x01, bytes([0, 0, 8, 0x46]) + bytes(8), timeout=1000)   # voyant J1
time.sleep(0.5)
try:
    create()
    print("A : effet en cours, +F puis -F par simple mise a jour")
    force(F); start(); watch("A1 +F")
    force(-F); watch("A2 -F (mise a jour pendant la lecture)")
    center()

    print("B : -F, arret, puis redemarrage")
    force(F); start(); watch("B1 +F")
    halt(); force(-F); start(); watch("B2 arret, -F, demarrage")
    center()

    print("C : -F seul, sans passer par +F")
    force(-F); start(); watch("C1 -F des le depart")
    center()

    print("D : -F apres re-creation de l'effet")
    create(); force(-F); start(); watch("D1 creation, -F, demarrage")
    center()

    print("E : +F, puis enveloppe renvoyee avec -F")
    force(F); start(); watch("E1 +F")
    force(-F); send(0x03, 0x01); watch("E2 -F puis enveloppe")
finally:
    force(0); halt()
    time.sleep(0.3); stop.set(); usb.util.dispose_resources(dev)
