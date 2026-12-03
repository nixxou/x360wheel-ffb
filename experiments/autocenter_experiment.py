"""Force faible (25) avec et sans autocentrage, deux formes de commande possibles."""
import threading, time, usb.core, usb.util, libusb_package

dev = usb.core.find(idVendor=0x045E, idProduct=0x0719, backend=libusb_package.get_libusb1_backend())
usb.util.claim_interface(dev, 0)
angle = [0]; acks = []; stop = threading.Event()

def reader():
    while not stop.is_set():
        try:
            d = bytes(dev.read(0x81, 64, timeout=100))
        except Exception:
            continue
        if len(d) >= 12 and d[0:3] == b"\x00\x01\x00" and d[5] == 0x02:
            angle[0] = int.from_bytes(d[10:12], "little", signed=True)
        elif d[0:3] == b"\x00\x00\x00" and d[3] != 0xF0:
            acks.append(d[3:5].hex(" "))
th = threading.Thread(target=reader, daemon=True); th.start()

def raw(*b):
    dev.write(0x01, bytes(b) + bytes(12 - len(b)), timeout=1000); time.sleep(0.03)
def ffb(*payload): raw(0x00, 0x01, 0x0F, 0xC0, *payload)
def force(v): ffb(0x08, 0x01, v & 0xFF)

def push(label, f=25, secs=2.0):
    acks.clear()
    force(f); ffb(0x0B, 0x08, 0x00, 0x01)
    time.sleep(secs)
    print(f"{label:48s} angle apres {secs} s : {angle[0]:+6d}   accuses {acks}")
    force(0); ffb(0x0B, 0x04, 0x00, 0x01); time.sleep(1.5)

raw(0, 0, 8, 0x46); time.sleep(0.5)
try:
    ffb(0x02, 0x01, 0x05, 0x01, 0xFF, 0xFF, 0x00, 0x01); ffb(0x03, 0x01)
    push("1. autocentrage par defaut")
    acks.clear(); ffb(0x0B, 0x10); time.sleep(0.2); print("   envoi 00 01 0f c0 0b 10 ->", acks)
    push("2. apres 00 01 0f c0 0b 10")
    acks.clear(); ffb(0x0B, 0x20); time.sleep(0.2); print("   envoi 00 01 0f c0 0b 20 ->", acks)
    acks.clear(); raw(0x00, 0x00, 0x0B, 0x10); time.sleep(0.2); print("   envoi 00 00 0b 10 ->", acks)
    push("3. apres 00 00 0b 10")
finally:
    force(0); ffb(0x0B, 0x04, 0x00, 0x01)
    ffb(0x0B, 0x20); raw(0x00, 0x00, 0x0B, 0x20)     # autocentrage retabli
    time.sleep(0.3); stop.set(); th.join(1); usb.util.dispose_resources(dev)
