#!/usr/bin/env python3
"""
Premier test du retour de force du Xbox 360 Wireless Racing Wheel sous Windows.

Ce script parle directement au recepteur sans fil Xbox 360 (pilote WinUSB requis,
voir les instructions fournies avec ce fichier), puis :
  1. cherche sur quel emplacement (slot 0 a 3) le volant est connecte ;
  2. pousse le volant a droite, puis a gauche, avec une force constante ;
  3. affiche les accuses de reception du volant et le deplacement mesure.

Protocole : notes de retro-ingenierie du projet X360TrueWireless (docs/protocol.md).

Installation :  pip install pyusb libusb-package
Utilisation  :  python x360wheel_probe.py            (force moderee par defaut)
                python x360wheel_probe.py --force 90 (plus fort, 1 a 127)
                python x360wheel_probe.py --slot 1   (forcer un emplacement)
                python x360wheel_probe.py --raw      (afficher tous les paquets)
"""

import argparse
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

# Recepteurs connus : officiel, ancien modele, clones.
RECEIVER_IDS = [(0x045E, 0x0719), (0x045E, 0x0291), (0x045E, 0x02A9)]

HEADER = bytes([0x00, 0x01, 0x0F, 0xC0])
PRESENCE_INQUIRY = bytes([0x08, 0x00, 0x0F, 0xC0]) + bytes(8)

ACK_STATUS = {
    0x0: "accepte",
    0x1: "bloc de parametres accepte",
    0x2: "reponse apres commande 0c",
    0x4: "REJETE",
    0x5: "bloc de parametres REJETE",
    0x8: "memoire d'effets PLEINE",
}


def hexs(data):
    return " ".join(f"{b:02x}" for b in data)


def ep_in(slot):
    return 0x81 + 2 * slot


def ep_out(slot):
    return 0x01 + 2 * slot


def find_receiver():
    backend = libusb_package.get_libusb1_backend() if libusb_package else None
    for vid, pid in RECEIVER_IDS:
        dev = usb.core.find(idVendor=vid, idProduct=pid, backend=backend)
        if dev is not None:
            return dev
    return None


def is_input_report(data):
    """Rapport d'etat manette/volant : 00 01 00 f0 ... (constate : octet 5 = 02, pas 13)."""
    return len(data) >= 12 and bytes(data[0:4]) == b"\x00\x01\x00\xf0"


def steering_of(data):
    """Position du volant : entier signe 16 bits (axe X du stick gauche)."""
    return int.from_bytes(bytes(data[10:12]), "little", signed=True)


def is_ack(data):
    return (len(data) >= 5 and data[0] == 0 and data[1] == 0 and data[2] == 0
            and (data[3] & 0xF0) == 0x90)


class Wheel:
    def __init__(self, dev, slot, raw=False):
        self.dev = dev
        self.slot = slot
        self.raw = raw
        self.position = None
        self.acks = 0
        self.rejects = 0
        self._stop = threading.Event()
        self._thread = threading.Thread(target=self._reader, daemon=True)

    def start(self):
        self._thread.start()

    def close(self):
        self._stop.set()
        self._thread.join(timeout=1.0)

    def _reader(self):
        while not self._stop.is_set():
            try:
                data = self.dev.read(ep_in(self.slot), 64, timeout=200)
            except usb.core.USBTimeoutError:
                continue
            except usb.core.USBError as exc:
                print(f"  [lecture interrompue : {exc}]")
                return
            if is_input_report(data):
                self.position = steering_of(data)
                if self.raw:
                    print(f"  <- {hexs(data)}")
            elif is_ack(data):
                status = data[3] & 0x0F
                self.acks += 1
                if status in (0x4, 0x5, 0x8):
                    self.rejects += 1
                label = ACK_STATUS.get(status, f"statut inconnu {status:x}")
                print(f"  <- accuse : {hexs(data[:5])}  ({label})")
            elif self.raw:
                print(f"  <- {hexs(data)}")

    def send(self, payload, label):
        packet = HEADER + bytes(payload)
        packet = packet + bytes(12 - len(packet))
        print(f"  -> {hexs(packet)}  {label}")
        self.dev.write(ep_out(self.slot), packet, timeout=1000)
        time.sleep(0.05)

    def push(self, force, seconds):
        """force : -127 (gauche) a +127 (droite)."""
        before = self.position
        # Duree 0xff ~ 2,5 s : l'effet s'arrete seul meme si le script plante.
        self.send([0x02, 0x01, 0x05, 0x01, 0xFF, 0xFF, 0x00, 0x01], "creer force constante (index 1)")
        self.send([0x08, 0x01, force & 0xFF], f"force = {force:+d}")
        self.send([0x03, 0x01], "enveloppe (zeros)")
        self.send([0x0B, 0x08, 0x00, 0x01], "demarrer l'effet 1")
        time.sleep(seconds)
        after = self.position
        self.stop()
        if before is not None and after is not None:
            print(f"  position : {before:+d} -> {after:+d}  (deplacement {after - before:+d})")
        else:
            print("  position : aucun rapport d'etat recu (tournez un peu le volant pour verifier)")

    def stop(self):
        self.send([0x08, 0x01, 0x00], "force = 0")
        self.send([0x0B, 0x04, 0x00, 0x01], "arreter l'effet 1")


def detect_slots(dev, slots):
    """Renvoie les emplacements ou un peripherique repond."""
    active = []
    for slot in slots:
        try:
            dev.write(ep_out(slot), PRESENCE_INQUIRY, timeout=500)
        except usb.core.USBError as exc:
            print(f"  slot {slot} : ecriture impossible ({exc})")
            continue
        deadline = time.time() + 0.8
        found = False
        while time.time() < deadline:
            try:
                data = dev.read(ep_in(slot), 64, timeout=200)
            except usb.core.USBTimeoutError:
                continue
            except usb.core.USBError as exc:
                print(f"  slot {slot} : lecture impossible ({exc})")
                break
            if len(data) == 2 and data[0] == 0x08:
                found = bool(data[1] & 0x80)
                print(f"  slot {slot} : presence {hexs(data)} -> {'connecte' if found else 'vide'}")
                break
            if is_input_report(data) or (len(data) >= 4 and data[0] == 0x00 and data[3] == 0xF0):
                # Le volant ne repond pas toujours "08 80" : tout paquet 00 xx 00 f0 prouve sa presence.
                found = True
                print(f"  slot {slot} : trafic recu {hexs(data[:8])} -> connecte")
                break
        else:
            print(f"  slot {slot} : pas de reponse")
        if found:
            active.append(slot)
    return active


def main():
    parser = argparse.ArgumentParser(description="Test du retour de force du volant Xbox 360 sans fil")
    parser.add_argument("--force", type=int, default=64, help="force de 1 a 127 (defaut 64)")
    parser.add_argument("--seconds", type=float, default=1.5, help="duree de chaque poussee (max 2.5)")
    parser.add_argument("--slot", type=int, choices=range(4), help="emplacement du volant (0 a 3)")
    parser.add_argument("--raw", action="store_true", help="afficher tous les paquets recus")
    args = parser.parse_args()
    force = max(1, min(127, args.force))
    seconds = max(0.2, min(2.5, args.seconds))

    dev = find_receiver()
    if dev is None:
        sys.exit("Recepteur introuvable. Est-il branche, et son pilote remplace par WinUSB (Zadig) ?")
    print(f"Recepteur trouve : {dev.idVendor:04x}:{dev.idProduct:04x}")

    try:
        dev.set_configuration()
    except (usb.core.USBError, NotImplementedError):
        pass  # souvent inutile ou refuse sous Windows

    slots = [args.slot] if args.slot is not None else [0, 1, 2, 3]
    for slot in slots:
        try:
            usb.util.claim_interface(dev, 2 * slot)
        except (usb.core.USBError, NotImplementedError) as exc:
            print(f"  (interface {2 * slot} non reservee : {exc})")

    print("Recherche du volant (il doit etre allume et associe au recepteur)...")
    active = detect_slots(dev, slots)
    if not active:
        sys.exit("Aucun peripherique detecte. Allumez le volant (bouton Guide) puis relancez.")
    if len(active) > 1:
        sys.exit(f"Plusieurs peripheriques connectes (slots {active}). "
                 "Eteignez les manettes ou precisez --slot N.")
    slot = active[0]
    print(f"Volant suppose sur le slot {slot}.")

    # Voyant joueur (slot 0 -> J1 ... slot 3 -> J4) : arrete le clignotement de l'anneau.
    dev.write(ep_out(slot), bytes([0x00, 0x00, 0x08, 0x46 + slot]) + bytes(8), timeout=1000)
    print(f"Voyant J{slot + 1} envoye.")

    wheel = Wheel(dev, slot, raw=args.raw)
    wheel.start()
    time.sleep(0.3)
    try:
        print(f"\nPoussee a DROITE (force {force}, {seconds} s)")
        wheel.push(+force, seconds)
        time.sleep(1.0)
        print(f"\nPoussee a GAUCHE (force {force}, {seconds} s)")
        wheel.push(-force, seconds)
        time.sleep(0.5)
    except KeyboardInterrupt:
        print("\nInterrompu : arret de l'effet.")
        wheel.stop()
    finally:
        wheel.close()
        usb.util.dispose_resources(dev)

    print(f"\nBilan : {wheel.acks} accuses recus, dont {wheel.rejects} rejets.")
    if wheel.acks == 0:
        print("Aucun accuse : le volant n'a pas reconnu les commandes "
              "(mauvais slot, ou bloc secteur non branche ?).")


if __name__ == "__main__":
    main()
