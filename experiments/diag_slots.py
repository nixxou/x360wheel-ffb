import time, usb.core, usb.util, libusb_package
be = libusb_package.get_libusb1_backend()
dev = usb.core.find(idVendor=0x045E, idProduct=0x0719, backend=be)
cfg = dev.get_active_configuration()
for intf in cfg:
    eps = [(hex(e.bEndpointAddress), e.wMaxPacketSize) for e in intf]
    print("interface", intf.bInterfaceNumber, "alt", intf.bAlternateSetting, eps)
for slot in range(4):
    try:
        usb.util.claim_interface(dev, 2 * slot)
    except Exception as e:
        print("claim", slot, e)
for slot in range(4):
    try:
        dev.write(0x01 + 2 * slot, bytes([8, 0, 0x0F, 0xC0]) + bytes(8), timeout=500)
    except Exception as e:
        print("write", slot, e)
end = time.time() + 3
while time.time() < end:
    for slot in range(4):
        try:
            d = dev.read(0x81 + 2 * slot, 64, timeout=50)
            print(f"slot {slot} <- {' '.join(f'{b:02x}' for b in d)}")
        except usb.core.USBTimeoutError:
            pass
        except Exception as e:
            print("read", slot, e)
usb.util.dispose_resources(dev)
