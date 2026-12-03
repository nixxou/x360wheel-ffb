"""Envoie le voyant joueur N au volant puis capture ses paquets (aucune force)."""
import sys, time, usb.core, usb.util, libusb_package
slot = int(sys.argv[1]) if len(sys.argv) > 1 else 0
player = int(sys.argv[2]) if len(sys.argv) > 2 else 1
secs = float(sys.argv[3]) if len(sys.argv) > 3 else 25
dev = usb.core.find(idVendor=0x045E, idProduct=0x0719, backend=libusb_package.get_libusb1_backend())
usb.util.claim_interface(dev, 2 * slot)
led = bytes([0x00, 0x00, 0x08, 0x40 + 5 + player]) + bytes(8)   # 46 = joueur 1 ... 49 = joueur 4
print("->", led.hex(" "), f"(voyant joueur {player})", flush=True)
dev.write(0x01 + 2 * slot, led, timeout=1000)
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
