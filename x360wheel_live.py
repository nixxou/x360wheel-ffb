#!/usr/bin/env python3
"""
Affichage en direct des entrees des volants Xbox 360 sans fil (jusqu'a 4).

Lecture seule : aucune force n'est envoyee. Seul le voyant joueur (J1 a J4,
selon l'emplacement) est envoye a chaque volant qui se connecte.

Utilisation :  python x360wheel_live.py          (Ctrl+C pour quitter)
               python x360wheel_live.py --log    (ecrit aussi les paquets inconnus)
"""

import argparse
import os
import shutil
import sys
import threading
import time

try:
    import usb.core
    import usb.util
except ImportError:
    sys.exit("pyusb manquant. Lancez :  pip install pyusb libusb-package")
try:
    import libusb_package
except ImportError:
    libusb_package = None

RECEIVER_IDS = [(0x045E, 0x0719), (0x045E, 0x0291), (0x045E, 0x02A9)]
PRESENCE_INQUIRY = bytes([0x08, 0x00, 0x0F, 0xC0]) + bytes(8)

BUTTONS_6 = [("Haut", 0x01), ("Bas", 0x02), ("Gauche", 0x04), ("Droite", 0x08),
             ("Start", 0x10), ("Back", 0x20), ("LS", 0x40), ("RS", 0x80)]
BUTTONS_7 = [("LB", 0x01), ("RB", 0x02), ("Guide", 0x04),
             ("A", 0x10), ("B", 0x20), ("X", 0x40), ("Y", 0x80)]


HISTORY = []                                   # derniers evenements boutons, pour l'ecran
EVENTS_LOG = os.path.join(os.path.dirname(os.path.abspath(__file__)), "x360wheel_events.log")


def led_command(slot):
    return bytes([0x00, 0x00, 0x08, 0x46 + slot]) + bytes(8)   # 46 = J1 ... 49 = J4


class Slot:
    def __init__(self, dev, n, log):
        self.dev = dev
        self.n = n
        self.log = log
        self.connected = False
        self.steering = 0
        self.brake = 0
        self.throttle = 0
        self.b6 = 0
        self.b7 = 0
        self.reports = 0
        self.last_unknown = ""
        self.error = ""
        self.last_led = 0.0
        self.on_report = None           # fonction(slot) appelee a chaque rapport d'etat (pont vJoy)
        self.on_disconnect = None       # fonction(slot) appelee quand l'emplacement se vide
        self.on_packet = None           # fonction(slot, data) pour les autres paquets (accuses, liaison)
        self.brake_max = 0
        self.throttle_max = 0
        self.lock = threading.Lock()

    def log_button_change(self, b6, b7):
        """Note chaque bouton enfonce ou relache (ecran + x360wheel_events.log)."""
        events = []
        for byte, old, table in ((6, self.b6, BUTTONS_6), (7, self.b7, BUTTONS_7)):
            new = b6 if byte == 6 else b7
            for name, bit in table:
                if (new ^ old) & bit:
                    events.append(f"{name} {'enfonce' if new & bit else 'relache'}")
            unknown = (new ^ old) & ~sum(bit for _, bit in table) & 0xFF
            if unknown:
                events.append(f"bit inconnu {unknown:02x} (octet {byte})")
        line = f"{time.strftime('%H:%M:%S')}  J{self.n + 1}  " + ", ".join(events) + f"   [{b6:02x} {b7:02x}]"
        HISTORY.append(line)
        del HISTORY[:-8]
        with open(EVENTS_LOG, "a", encoding="utf-8") as f:
            f.write(line + "\n")

    def write(self, data):
        try:
            self.dev.write(0x01 + 2 * self.n, data, timeout=500)
        except usb.core.USBError as exc:
            self.error = f"ecriture : {exc}"

    def on_connect(self):
        if not self.connected:
            self.connected = True
            self.write(led_command(self.n))

    def run(self, stop):
        # Pas de demande de presence : elle fait refaire la liaison au volant (00 0f),
        # ce qui efface son numero de joueur. On le detecte a son trafic.
        self.packets = 0
        self.last_packet = 0.0
        while not stop.is_set():
            try:
                data = bytes(self.dev.read(0x81 + 2 * self.n, 64, timeout=200))
            except usb.core.USBTimeoutError:
                continue
            except usb.core.USBError as exc:
                self.error = f"lecture : {exc}"
                time.sleep(0.5)
                continue
            self.packets += 1
            self.last_packet = time.time()
            try:
                self.handle(data)
            except Exception as exc:        # ne jamais laisser mourir le fil de lecture
                self.error = f"{type(exc).__name__} : {exc}"
                with open(EVENTS_LOG, "a", encoding="utf-8") as f:
                    import traceback
                    f.write(f"{time.strftime('%H:%M:%S')} ERREUR slot {self.n}\n{traceback.format_exc()}\n")

    def handle(self, data):
        if True:
            if len(data) == 2 and data[0] == 0x08:
                if data[1] & 0x80:
                    self.connected = False      # force le renvoi du voyant
                    self.on_connect()
                else:
                    self.connected = False
                    if self.on_disconnect:
                        self.on_disconnect(self)
                return
            # Rapport d'etat : 00 01 00 X0 .. 02 ; l'octet 3 varie (f0 au repos, 80 / a0
            # constates pendant le retour de force), seul l'octet 5 = 02 est stable.
            if len(data) >= 12 and data[0:3] == b"\x00\x01\x00" and data[5] == 0x02:
                self.on_connect()
                with self.lock:
                    if (data[6], data[7]) != (self.b6, self.b7):
                        self.log_button_change(data[6], data[7])
                    self.b6, self.b7 = data[6], data[7]
                    self.brake, self.throttle = data[8], data[9]
                    self.brake_max = max(self.brake_max, data[8])
                    self.throttle_max = max(self.throttle_max, data[9])
                    self.steering = int.from_bytes(data[10:12], "little", signed=True)
                    self.reports += 1
                if self.on_report:
                    self.on_report(self)
                return
            if self.on_packet:
                self.on_packet(self, data)
            if len(data) >= 4 and data[0] == 0x00 and data[3] in (0xF0, 0x80):
                self.on_connect()
            # 00 0f = liaison (re)etablie ; 00 f8 = entrees non transmises : le volant
            # n'a pas (ou plus) de numero de joueur, on renvoie le voyant (1 fois/s max).
            if len(data) >= 2 and data[0] == 0x00 and data[1] in (0x0F, 0xF8):
                if time.time() - self.last_led > 1.0:
                    self.last_led = time.time()
                    self.write(led_command(self.n))
            if data[:4] != b"\x00\x00\x00\xf0":
                self.last_unknown = data[:12].hex(" ")
                if self.log:
                    with open("x360wheel_unknown.log", "a") as f:
                        f.write(f"{time.time():.3f} slot {self.n} {data.hex(' ')}\n")


def bar(value, lo, hi, width=41):
    pos = round((value - lo) / (hi - lo) * (width - 1))
    return "".join("|" if i == pos else ("+" if i == width // 2 else "-") for i in range(width))


def gauge(value, width=20):
    n = round(value / 255 * width)
    return "#" * n + "." * (width - n)


def render(slots):
    lines = ["Volants Xbox 360 sans fil - entrees en direct (Ctrl+C pour quitter)", ""]
    for s in slots:
        if not s.connected:
            lines.append(f"J{s.n + 1} (slot {s.n}) : aucun peripherique" + (f"   [{s.error}]" if s.error else ""))
            lines.append("")
            continue
        with s.lock:
            steer, brake, thr, b6, b7, rep = s.steering, s.brake, s.throttle, s.b6, s.b7, s.reports
        pressed = [name for name, bit in BUTTONS_6 if b6 & bit] + [name for name, bit in BUTTONS_7 if b7 & bit]
        age = time.time() - getattr(s, "last_packet", 0)
        lines.append(f"J{s.n + 1} (slot {s.n}) : connecte, {rep} rapports, {getattr(s, 'packets', 0)} paquets"
                     f", dernier il y a {age:.0f} s" + (f"   [ERREUR {s.error}]" if s.error else ""))
        lines.append(f"  Volant {steer:+7d} G[{bar(steer, -32768, 32767, 31)}]D")
        lines.append(f"  Frein  {brake:4d} [{gauge(brake)}] max {s.brake_max}")
        lines.append(f"  Accel. {thr:4d} [{gauge(thr)}] max {s.throttle_max}")
        lines.append(f"  Boutons  {' '.join(pressed) if pressed else '-'}   (octets 6-7 : {b6:02x} {b7:02x})")
        lines.append(f"  Dernier paquet inconnu : {s.last_unknown or '-'}")
        lines.append("")
    lines.append("Derniers boutons :")
    lines.extend("  " + h for h in HISTORY[-8:])
    lines.extend([""] * (8 - len(HISTORY[-8:])))
    # Coupe a la largeur de la console et efface la fin de chaque ligne (\x1b[K) :
    # evite les retours a la ligne parasites quand la fenetre est etroite.
    width = max(20, shutil.get_terminal_size().columns - 1)
    return "\n".join(line[:width] + "\x1b[K" for line in lines)


def main():
    parser = argparse.ArgumentParser(description="Entrees en direct des volants Xbox 360 sans fil")
    parser.add_argument("--log", action="store_true", help="ecrire les paquets inconnus dans x360wheel_unknown.log")
    args = parser.parse_args()

    backend = libusb_package.get_libusb1_backend() if libusb_package else None
    dev = None
    for vid, pid in RECEIVER_IDS:
        dev = usb.core.find(idVendor=vid, idProduct=pid, backend=backend)
        if dev is not None:
            break
    if dev is None:
        sys.exit("Recepteur introuvable. Est-il branche, avec le pilote WinUSB (Zadig) ?")

    for n in range(4):
        try:
            usb.util.claim_interface(dev, 2 * n)
        except (usb.core.USBError, NotImplementedError):
            pass

    stop = threading.Event()
    slots = [Slot(dev, n, args.log) for n in range(4)]
    threads = [threading.Thread(target=s.run, args=(stop,), daemon=True) for s in slots]
    for t in threads:
        t.start()

    os.system("")                       # active les sequences ANSI de la console Windows
    sys.stdout.write("\x1b[2J\x1b[?25l")
    try:
        while True:
            sys.stdout.write("\x1b[H" + render(slots))
            sys.stdout.flush()
            time.sleep(0.05)
    except KeyboardInterrupt:
        pass
    finally:
        stop.set()
        for t in threads:
            t.join(timeout=1.0)
        usb.util.dispose_resources(dev)
        sys.stdout.write("\x1b[?25h\n")


if __name__ == "__main__":
    main()
