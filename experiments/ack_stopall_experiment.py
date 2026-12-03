"""Reponses du volant aux commandes, et commande globale `00 00 0b 03` (slot 0, volant lache,
autocentrage actif, sur secteur).

1. Pour chaque commande (creation, enveloppe, force, demarrer, arreter, permutation), toutes les
   reponses `00 00 00 xx yy` recues dans les 300 ms : quel octet de reponse pour `0b` ?
2. Force constante en cours (deux effets : 1 puis permutation vers 6), puis `00 00 0b 03` seul :
   la jante revient-elle au centre (force coupee) ?
"""
import time, threading
import usb.core, usb.util, libusb_package

F = 60
dev = usb.core.find(idVendor=0x045E, idProduct=0x0719, backend=libusb_package.get_libusb1_backend())
usb.util.claim_interface(dev, 0)

lock = threading.Lock()
samples = []
replies = []  # (t, octets 3 et 4)
anything = [0]
stop = threading.Event()


def reader():
    while not stop.is_set():
        try:
            d = bytes(dev.read(0x81, 64, timeout=100))
        except Exception:
            continue
        t = time.perf_counter()
        anything[0] += 1
        with lock:
            if len(d) >= 12 and d[0:3] == b"\x00\x01\x00" and d[5] == 0x02:
                samples.append((t, int.from_bytes(d[10:12], "little", signed=True)))
            elif len(d) >= 5 and d[0:3] == b"\x00\x00\x00" and d[3] != 0xF0:
                replies.append((t, d[3], d[4]))


th = threading.Thread(target=reader, daemon=True)
th.start()


def raw(p):
    dev.write(0x01, p + bytes(12 - len(p)), timeout=500)


def at(t):
    with lock:
        v = None
        for ts, a in samples:
            if ts > t:
                break
            v = a
    return v if v is not None else 0


def cmd(label, p, wait=0.3):
    t = time.perf_counter()
    raw(p)
    time.sleep(wait)
    with lock:
        got = [f"{b3:02x} {b4:02x}" for ts, b3, b4 in replies if t <= ts <= t + wait]
    print(f"  {label:38s} {p[:9].hex(' ')} -> {', '.join(got) if got else 'aucune reponse'}")


def ff(*payload):
    return bytes([0x00, 0x01, 0x0F, 0xC0]) + bytes(payload)


def device(v):
    return bytes([0, 0, 0x0B, v])


raw(bytes([0, 0, 8, 0x46]))
time.sleep(0.5)
try:
    for _ in range(40):
        if anything[0] > 0:
            break
        raw(bytes([0, 0, 8, 0x46]))
        time.sleep(0.5)
    if not anything[0]:
        print("Volant muet : allume et sur J1 ? Application fermee ?")
        raise SystemExit(1)
    raw(device(0x7F))
    raw(device(0x20))  # autocentrage actif
    time.sleep(1.0)
    center = at(time.perf_counter())

    print("== 1. Reponses du volant ==")
    cmd("creation constante (1)", ff(0x02, 0x01, 0x05, 0x01, 0xFF, 0xFF, 0x00, 0x01))
    cmd("enveloppe (1)", ff(0x03, 0x01))
    cmd("force (1)", ff(0x08, 0x01, F))
    cmd("creation constante (6)", ff(0x02, 0x06, 0x05, 0x01, 0xFF, 0xFF, 0x00, 0x01))
    cmd("enveloppe (6)", ff(0x03, 0x06))
    cmd("force (6)", ff(0x08, 0x06, F))
    cmd("demarrer 1", ff(0x0B, 0x08, 0x00, 0x01), 1.0)
    pushed = at(time.perf_counter()) - center
    cmd("arreter 1", ff(0x0B, 0x04, 0x00, 0x01), 1.0)
    cmd("demarrer 1", ff(0x0B, 0x08, 0x00, 0x01), 1.0)
    cmd("permutation (demarrer 6, arreter 1)", ff(0x0B, 0x18, 0x00, 0x06, 0x01), 1.0)
    cmd("permutation (demarrer 1, arreter 6)", ff(0x0B, 0x18, 0x00, 0x01, 0x06), 1.0)
    print(f"  ecart sous la force : {pushed:+d} (0 = la force n'a pas pousse)")

    print("\n== 2. Tout arreter (00 00 0b 03) ==")
    before = at(time.perf_counter()) - center
    cmd("tout arreter", device(0x03), 1.5)
    after = at(time.perf_counter()) - center
    print(f"  ecart avant {before:+d}, 1,5 s apres {after:+d}")
    if abs(before) > 3000:
        print("  -> " + ("force coupee : la jante est revenue au centre" if abs(after) < 0.3 * abs(before) else "la force semble toujours active"))
    else:
        print("  -> force trop faible avant l'arret pour conclure")
finally:
    for i in (1, 6):
        raw(ff(0x08, i, 0))
        raw(ff(0x0B, 0x04, 0x00, i))
    raw(device(0x20))
    time.sleep(0.3)
    stop.set()
    th.join(1)
    usb.util.dispose_resources(dev)
print("\nfini")
