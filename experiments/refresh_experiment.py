"""Facons de relancer une force constante avant la fin de sa duree (slot 0, volant lache).

Autocentrage actif : sous une force constante, la jante se stabilise a une position d'equilibre.
Une coupure de force la fait revenir vers le centre, un doublement l'eloigne. Pour chaque facon
de relancer (toutes les 2 s, pendant 8 s), on mesure l'ecart de position juste apres chaque
relance, et si la force tient jusqu'au bout.

A. arret + demarrage (methode actuelle de l'application)
B. permutation : jumeau deja regle, un seul paquet `0b 18 00 nouveau ancien` (demarre l'index
   de l'octet 3, arrete celui de l'octet 4, d'apres X360TrueWireless)
C. demarrage seul pendant la lecture
D. nouvelle creation de l'effet pendant la lecture
E. aucune relance (duree reelle de l'effet `ff`)
"""
import ctypes, sys, threading, time
import usb.core, usb.util, libusb_package

F = int(sys.argv[1]) if len(sys.argv) > 1 else 60  # sur 127
RUN = 8.0
EVERY = 2.0
ctypes.windll.winmm.timeBeginPeriod(1)

dev = usb.core.find(idVendor=0x045E, idProduct=0x0719, backend=libusb_package.get_libusb1_backend())
usb.util.claim_interface(dev, 0)

lock = threading.Lock()
samples = []  # (t, angle)
acks = []  # (t, octet)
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
            elif len(d) >= 4 and d[0:3] == b"\x00\x00\x00" and d[3] & 0xE0 in (0x80, 0xA0):
                acks.append((t, d[3]))


th = threading.Thread(target=reader, daemon=True)
th.start()


def raw(p):
    dev.write(0x01, p + bytes(12 - len(p)), timeout=500)


def send(*payload):
    raw(bytes([0x00, 0x01, 0x0F, 0xC0]) + bytes(payload))


def device(v):
    raw(bytes([0, 0, 0x0B, v]))


def create(i):
    send(0x02, i, 0x05, 0x01, 0xFF, 0xFF, 0x00, 0x01)
    send(0x03, i)


def force(i, v):
    send(0x08, i, v & 0xFF)


def start(i):
    send(0x0B, 0x08, 0x00, i)


def halt(i):
    send(0x0B, 0x04, 0x00, i)


def at(t):
    """Position tenue a l'instant t (le volant n'envoie sa position que quand elle change)."""
    with lock:
        v = None
        for ts, a in samples:
            if ts > t:
                break
            v = a
    return v if v is not None else 0


def stop_everything():
    device(0x03)
    for i in (1, 6):
        force(i, 0)
        halt(i)


def run(label, refresh):
    stop_everything()
    time.sleep(1.5)  # retour au centre par l'autocentrage
    center = at(time.perf_counter())
    for i in (1, 6):
        create(i)
        force(i, F)
    t0 = time.perf_counter()
    start(1)
    events = []
    state = {"active": 1}
    n = 1
    while True:
        now = time.perf_counter()
        if now - t0 >= RUN:
            break
        if refresh and now - t0 >= n * EVERY:
            events.append(time.perf_counter())
            refresh(state)
            n += 1
        time.sleep(0.005)
    t_end = time.perf_counter()
    stop_everything()

    eq = at(t0 + EVERY - 0.1) - center  # equilibre avant la premiere relance
    worst_dip, worst_jump = 0, 0
    for te in events:
        before = at(te - 0.02) - center
        for k in range(1, 60):  # 300 ms apres la relance
            d = (at(te + k * 0.005) - center) - before
            if eq != 0:
                d = d if eq > 0 else -d  # positif = plus loin du centre
            worst_dip = min(worst_dip, d)
            worst_jump = max(worst_jump, d)
    # Fin de la force : la jante est revenue a moins de 30 % de l'equilibre, et y reste 0,3 s.
    died = None
    if eq != 0:
        t = t0 + EVERY - 0.1
        while t < t_end:
            if abs(at(t) - center) < 0.3 * abs(eq) and abs(at(t + 0.3) - center) < 0.3 * abs(eq):
                died = t - t0
                break
            t += 0.01
    with lock:
        rejected = sum(1 for ts, b in acks if t0 <= ts <= t_end and b & 0xF0 == 0x90 and b & 0x0F in (4, 5, 8))
    print(
        f"{label:44s} equilibre {eq:+7d} | recul max {worst_dip:+6d} | saut max {worst_jump:+6d} | "
        + (f"force perdue a {died:.2f} s" if died is not None else "force tenue 8 s")
        + f" | refus {rejected}"
    )


def refresh_a(_s):
    halt(1)
    start(1)


def refresh_b(s):
    new, old = (6, 1) if s["active"] == 1 else (1, 6)
    force(new, F)
    send(0x0B, 0x18, 0x00, new, old)
    s["active"] = new


def refresh_c(_s):
    start(1)


def refresh_d(_s):
    create(1)
    force(1, F)


raw(bytes([0, 0, 8, 0x46]))  # voyant J1
time.sleep(0.5)
try:
    print("Attente du volant (20 s max)...")
    for _ in range(40):
        if anything[0] > 0:
            break
        raw(bytes([0, 0, 8, 0x46]))
        time.sleep(0.5)
    if not anything[0]:
        print("Volant muet : allume et sur J1 ? Application fermee ?")
        raise SystemExit(1)
    device(0x7F)  # gain global maximal
    device(0x20)  # autocentrage actif : il ramene la jante quand la force tombe
    time.sleep(0.5)
    print(f"Force {F}/127, relance toutes les {EVERY:.0f} s pendant {RUN:.0f} s ; ecarts en unites de position (32767 = butee)\n")
    run("A. arret + demarrage (actuel)", refresh_a)
    run("B. permutation en un paquet", refresh_b)
    run("C. demarrage seul", refresh_c)
    run("D. nouvelle creation", refresh_d)
    run("E. aucune relance", None)
finally:
    stop_everything()
    send(0x00, 0, 0)
    device(0x20)
    time.sleep(0.3)
    stop.set()
    th.join(1)
    usb.util.dispose_resources(dev)
    ctypes.windll.winmm.timeEndPeriod(1)
print("\nfini")
