"""Lecture seule du slot 0 : affiche chaque paquet different du precedent, avec l'heure."""
import sys, time, usb.core, usb.util, libusb_package
slot = int(sys.argv[1]) if len(sys.argv) > 1 else 0
secs = float(sys.argv[2]) if len(sys.argv) > 2 else 30
dev = usb.core.find(idVendor=0x045E, idProduct=0x0719, backend=libusb_package.get_libusb1_backend())
usb.util.claim_interface(dev, 2 * slot)
t0 = time.time(); last = None; n = 0
while time.time() - t0 < secs:
    try:
        d = bytes(dev.read(0x81 + 2 * slot, 64, timeout=100))
    except usb.core.USBTimeoutError:
        continue
    n += 1
    if d != last:
        print(f"{time.time()-t0:6.2f}  {d.hex(' ')}", flush=True)
        last = d
print(f"{n} paquets lus")
usb.util.dispose_resources(dev)
