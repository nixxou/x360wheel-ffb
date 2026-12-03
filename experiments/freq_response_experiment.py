"""Capacites du volant pour des effets calcules par le pont (slot 0, volant libre, mains a cote).

1. cadence : force constante qui change a chaque envoi, a 50 / 100 / 200 Hz et au maximum ;
   envois reussis, accuses recus, refus.
2. reponse en frequence : sinusoide sur la force constante de 1 a 20 Hz, amplitude d'oscillation
   mesuree sur la position du volant (ajustement par moindres carres) et dephasage.
3. delai : echelon de force, temps avant le premier mouvement.
4. cohabitation : sinusoide + ressort + vibration, puis arret et verification de l'immobilite.

Force plafonnee a A (35 % par defaut), recentrage par ressort avant chaque mesure. Les effets du
volant ont une duree d'environ 4,5 s : si le script plante, le volant s'arrete seul.
"""
import ctypes, math, sys, threading, time
import numpy as np, usb.core, usb.util, libusb_package

A = int(sys.argv[1]) if len(sys.argv) > 1 else 45  # sur 127
ctypes.windll.winmm.timeBeginPeriod(1)

dev = usb.core.find(idVendor=0x045E, idProduct=0x0719, backend=libusb_package.get_libusb1_backend())
usb.util.claim_interface(dev, 0)

lock = threading.Lock()
samples = []  # (t, angle)
acks = []  # (t, status)
stop = threading.Event()
anything = [0]  # paquets recus, tous types (le volant ne donne sa position que quand il bouge)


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
            elif len(d) >= 4 and d[0:3] == b"\x00\x00\x00" and d[3] & 0xF0 == 0x90:
                acks.append((t, d[3] & 0x0F))


th = threading.Thread(target=reader, daemon=True)
th.start()

write_errors = [0]


def raw(p):
    try:
        dev.write(0x01, p + bytes(12 - len(p)), timeout=500)
        return True
    except Exception:
        write_errors[0] += 1
        return False


def send(*payload):
    return raw(bytes([0x00, 0x01, 0x0F, 0xC0]) + bytes(payload))


def force(v):
    return send(0x08, 0x01, max(-127, min(127, int(round(v)))) & 0xFF)


def start(i):
    send(0x0B, 0x08, 0x00, i)


def halt(i):
    send(0x0B, 0x04, 0x00, i)


def spring(coeff):
    c = coeff & 0xFF
    send(0x04, 0x02, 0x00, c, c, 0x7F, 0x7F, 0x00)


def rumble(hi, lo):
    send(0x00, hi, lo)


def angle():
    with lock:
        return samples[-1][1] if samples else 0


def window(t0, t1):
    with lock:
        return [(t, a) for t, a in samples if t0 <= t <= t1], [(t, s) for t, s in acks if t0 <= t <= t1]


def wait_until(t):
    while True:
        r = t - time.perf_counter()
        if r <= 0:
            return
        time.sleep(r - 0.002 if r > 0.003 else 0)


def recenter():
    force(0)
    halt(1)
    spring(70)
    start(2)
    time.sleep(1.5)
    halt(2)
    time.sleep(0.2)


def drive(fn, secs, rate):
    """Envoie fn(t) a `rate` Hz pendant `secs` ; renvoie (debut, fin, envois, duree d'envoi max)."""
    force(fn(0))
    start(1)
    t0 = time.perf_counter()
    n = 0
    worst = 0.0
    last_restart = t0
    while True:
        now = time.perf_counter()
        if now - t0 >= secs:
            break
        if now - last_restart > 3.0:  # duree de l'effet : arret + demarrage
            halt(1)
            start(1)
            last_restart = now
        w0 = time.perf_counter()
        force(fn(now - t0))
        worst = max(worst, time.perf_counter() - w0)
        n += 1
        if rate:
            wait_until(t0 + n / rate)
    force(0)
    return t0, time.perf_counter(), n, worst


def fit(pts, f, t0):
    """Amplitude et phase de la composante a f Hz (avec decalage et derive lineaire)."""
    t = np.array([p[0] - t0 for p in pts])
    y = np.array([p[1] for p in pts], dtype=float)
    M = np.column_stack([np.sin(2 * math.pi * f * t), np.cos(2 * math.pi * f * t), np.ones_like(t), t])
    c, *_ = np.linalg.lstsq(M, y, rcond=None)
    amp = math.hypot(c[0], c[1])
    lag = -math.atan2(c[1], c[0])  # retard de la position sur la force (sin)
    resid = y - M @ c
    return amp, lag, float(np.std(resid))


raw(bytes([0, 0, 8, 0x46]))  # voyant J1
time.sleep(0.5)
try:
    print("Attente du volant (20 s max) : allume-le / bouge-le un peu puis lache-le...")
    for _ in range(40):
        if anything[0] > 0:
            break
        raw(bytes([0, 0, 8, 0x46]))
        time.sleep(0.5)
    time.sleep(2.0)  # le temps de lacher le volant
    if not anything[0]:
        print("Aucun rapport de position : volant allume et sur J1 ? Bridge arrete ?")
        raise SystemExit(1)
    raw(bytes([0, 0, 0x0B, 0x7F]))  # gain global maximal
    raw(bytes([0, 0, 0x0B, 0x10]))  # autocentrage coupe
    send(0x02, 0x01, 0x05, 0x01, 0xFF, 0xFF, 0x00, 0x01)
    send(0x03, 0x01)
    send(0x02, 0x02, 0x05, 0x08, 0xFF, 0xFF, 0x00, 0x01)
    time.sleep(0.3)

    print(f"Paquets recus avant l'essai : {anything[0]}, positions : {len(samples)}")

    print("\n== 1. Cadence (force +-8 alternee, le volant bouge a peine) ==")
    for rate in (50, 100, 200, None):
        recenter()
        k = [0]

        def alt(_t):
            k[0] += 1
            return 8 if k[0] % 2 else -8

        e0 = write_errors[0]
        t0, t1, n, worst = drive(alt, 2.0, rate)
        time.sleep(0.2)
        pts, ak = window(t0, t1 + 0.2)
        rej = sum(1 for _, s in ak if s in (4, 5, 8))
        pos_rate = len(pts) / (t1 - t0)
        print(f"  cible {str(rate or 'max'):>4} Hz : {n / (t1 - t0):6.1f} envois/s, erreurs {write_errors[0] - e0}, "
              f"accuses {len(ak)} ({len(ak) / max(n, 1) * 100:.0f} %), refus {rej}, envoi le plus long {worst * 1000:.1f} ms, "
              f"positions recues {pos_rate:.0f}/s")

    print(f"\n== 2. Reponse en frequence (sinusoide +-{A}/127, 100 Hz) ==")
    print("   f Hz | amplitude position | amplitude en degres* | retard ms | bruit")
    results = []
    for f in (0.5, 1, 2, 3, 5, 8, 10, 15, 20):
        recenter()
        secs = max(3.0, 4 / f)
        t0, t1, n, _ = drive(lambda t: A * math.sin(2 * math.pi * f * t), secs, 100)
        pts, _ = window(t0 + 0.5, t1)  # on laisse 0,5 s d'etablissement
        if len(pts) < 10:
            print(f"  {f:5} | pas assez de positions ({len(pts)})")
            continue
        amp, lag, noise = fit(pts, f, t0)
        lag_ms = (lag % (2 * math.pi)) / (2 * math.pi * f) * 1000
        results.append((f, amp))
        print(f"  {f:5} | {amp:8.0f} | {amp / 32768 * 135:6.2f} | {lag_ms:6.0f} | {noise:6.0f}")
    print("  * en supposant 270 degres de rotation totale")

    print(f"\n== 3. Delai (echelon a {A}/127) ==")
    for sign in (1, -1, 1, -1):
        recenter()
        base = angle()
        tf = time.perf_counter()
        force(sign * A)
        start(1)
        moved = None
        while time.perf_counter() - tf < 1.0:
            with lock:
                for t, a in samples:
                    if t > tf and abs(a - base) > 300:
                        moved = t - tf
                        break
            if moved is not None:
                break
            time.sleep(0.002)
        force(0)
        halt(1)
        print(f"  {'droite' if sign > 0 else 'gauche'} : " + (f"{moved * 1000:.0f} ms" if moved is not None else "pas de mouvement en 1 s"))
        time.sleep(0.3)

    print("\n== 4. Cohabitation (sinusoide 5 Hz + ressort + vibration), puis arret ==")
    recenter()
    spring(40)
    start(2)
    rumble(0x40, 0x40)
    e0 = write_errors[0]
    t0, t1, n, worst = drive(lambda t: A * math.sin(2 * math.pi * 5 * t), 4.0, 100)
    rumble(0, 0)
    halt(2)
    halt(1)
    ts = time.perf_counter()
    time.sleep(1.0)
    _, ak = window(t0, t1)
    rej = sum(1 for _, s in ak if s in (4, 5, 8))
    after, _ = window(ts + 0.3, ts + 1.0)
    span = (max(a for _, a in after) - min(a for _, a in after)) if after else -1
    print(f"  envois {n}, erreurs {write_errors[0] - e0}, refus {rej}, envoi le plus long {worst * 1000:.1f} ms")
    print(f"  apres l'arret : ecart de position {span} (0 a quelques centaines = immobile)")
finally:
    force(0)
    halt(1)
    halt(2)
    rumble(0, 0)
    raw(bytes([0, 0, 0x0B, 0x20]))  # autocentrage retabli
    time.sleep(0.3)
    stop.set()
    th.join(1)
    usb.util.dispose_resources(dev)
    ctypes.windll.winmm.timeEndPeriod(1)
print("\nfini")
