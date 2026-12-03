"""Vibration : premier octet seul, puis second octet seul (50 %, 1,5 s chacun)."""
import time, usb.core, usb.util, libusb_package

dev = usb.core.find(idVendor=0x045E, idProduct=0x0719, backend=libusb_package.get_libusb1_backend())
usb.util.claim_interface(dev, 0)

def rumble(a, b):
    p = bytes([0x00, 0x01, 0x0F, 0xC0, 0x00, a, b])
    dev.write(0x01, p + bytes(12 - len(p)), timeout=1000)

dev.write(0x01, bytes([0, 0, 8, 0x46]) + bytes(8), timeout=1000)
time.sleep(0.5)
try:
    print("1. premier octet a 50 %"); rumble(0x80, 0x00); time.sleep(1.5)
    rumble(0, 0); time.sleep(1.0)
    print("2. second octet a 50 %"); rumble(0x00, 0x80); time.sleep(1.5)
finally:
    rumble(0, 0)
    usb.util.dispose_resources(dev)
print("fini")
