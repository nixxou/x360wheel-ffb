#!/usr/bin/env python3
"""
Pont volant Xbox 360 sans fil -> vJoy (etape 1 : entrees seulement).

Chaque volant connecte sur le slot N est recopie sur le peripherique vJoy N+1,
s'il existe :
    X = volant, Y = accelerateur, Z = frein, POV 1 = croix directionnelle,
    boutons dans l'ordre d'un Logitech G920 (profils de jeux connus) :
    1 A, 2 B, 3 X, 4 Y, 5 RB, 6 LB, 7 Start, 8 Back, 9 RS, 10 LS, 11 Guide.

Retour de force : les effets que les jeux envoient a vJoy N+1 sont traduits pour
le volant du slot N (force constante pour l'instant, voir x360wheel_ffb.py).

Utilisation : python x360wheel_bridge.py                 (Ctrl+C pour quitter)
              python x360wheel_bridge.py --max-force 90  (plafond, 1 a 127, defaut 127)
              python x360wheel_bridge.py --invert        (inverser le sens de la force)
              python x360wheel_bridge.py --game-rotation 900  (jeu regle pour un volant de 900 degres)
              python x360wheel_bridge.py --test          (effet de test : droite 6 s, gauche 6 s)
"""

import argparse
import os
import sys
import threading
import time

import usb.core
import usb.util

import vjoy
from x360wheel_ffb import WheelFFB
from x360wheel_live import RECEIVER_IDS, Slot, render, libusb_package

# (octet, bit) du rapport -> numero de bouton vJoy
BUTTON_MAP = [
    (7, 0x10, 1),   # A
    (7, 0x20, 2),   # B
    (7, 0x40, 3),   # X
    (7, 0x80, 4),   # Y
    (7, 0x02, 5),   # RB (palette droite)
    (7, 0x01, 6),   # LB (palette gauche)
    (6, 0x10, 7),   # Start
    (6, 0x20, 8),   # Back
    (6, 0x80, 9),   # RS
    (6, 0x40, 10),  # LS
    (7, 0x04, 11),  # Guide
]


def dpad_to_pov(b6):
    if b6 & 0x01:
        return 0        # haut
    if b6 & 0x08:
        return 1        # droite
    if b6 & 0x02:
        return 2        # bas
    if b6 & 0x04:
        return 3        # gauche
    return -1


class Bridge:
    def __init__(self, vj, steer_scale=1.0):
        self.vj = vj
        # Rapport rotation du volant / rotation supposee par le jeu : 270/900 fait voir au
        # jeu un volant de 900 degres qui ne tournerait que de 270 degres.
        self.steer_scale = steer_scale
        self.devices = {}       # slot -> vjoy.Device
        self.status = {}        # slot -> texte affiche
        self.lock = threading.Lock()

    def device_for(self, slot):
        with self.lock:
            if slot.n in self.devices:
                return self.devices[slot.n]
            if slot.n in self.status:          # deja essaye et echoue
                return None
            try:
                dev = vjoy.Device(self.vj, slot.n + 1)
                self.devices[slot.n] = dev
                self.status[slot.n] = f"recopie sur vJoy {slot.n + 1}"
                return dev
            except vjoy.VJoyError as exc:
                self.status[slot.n] = f"pas de recopie : {exc}"
                return None

    def on_report(self, slot):
        dev = self.device_for(slot)
        if dev is None:
            return
        with slot.lock:
            steer, brake, thr, b6, b7 = slot.steering, slot.brake, slot.throttle, slot.b6, slot.b7
        steer = max(-32768, min(32767, round(steer * self.steer_scale)))
        dev.axis(vjoy.HID_X, vjoy.scale(steer, -32768, 32767))
        dev.axis(vjoy.HID_Y, vjoy.scale(thr, 0, 255))
        dev.axis(vjoy.HID_Z, vjoy.scale(brake, 0, 255))
        for byte, bit, number in BUTTON_MAP:
            dev.button(number, (b6 if byte == 6 else b7) & bit)
        dev.pov(dpad_to_pov(b6))

    def on_disconnect(self, slot):
        dev = self.devices.get(slot.n)
        if dev is not None:
            self.vj.ResetVJD(dev.rid)       # volant eteint : tout au neutre

    def close(self):
        for dev in self.devices.values():
            dev.close()


def on_packet(ffbs):
    def handler(slot, data):
        ffb = ffbs[slot.n]
        if len(data) >= 5 and data[0:3] == b"\x00\x00\x00" and data[3] & 0xF0 == 0x90:
            ffb.on_ack(data[3] & 0x0F)
        elif data[0:2] == b"\x00\x0f":
            ffb.reset_link()
    return handler


def run_test(ffb):
    """Simule un jeu : force constante a droite 6 s, puis a gauche 6 s, puis arret.
    6 s > duree de l'effet (~4,5 s) : verifie que la relance tient."""
    rep = vjoy.FFB_EFF_REPORT(EffectBlockIndex=1, EffectType=vjoy.ET_CONST, Gain=255,
                              Polar=1, Direction=0x2000)        # 90 degres : axe X
    ffb.handle(vjoy.PT_EFFREP, rep)
    # 50 % de la force maximale ; convention DirectInput : negatif = droite, encode comme vJoy
    for magnitude in (-5000 & 0xFFFF, 5000):
        ffb.handle(vjoy.PT_CONSTREP, vjoy.FFB_EFF_CONSTANT(EffectBlockIndex=1, Magnitude=magnitude))
        ffb.handle(vjoy.PT_EFOPREP, vjoy.FFB_EFF_OP(EffectBlockIndex=1, EffectOp=vjoy.EFF_START))
        time.sleep(6)
    ffb.handle(vjoy.PT_EFOPREP, vjoy.FFB_EFF_OP(EffectBlockIndex=1, EffectOp=vjoy.EFF_STOP))


def run_test_rumble(ffb):
    """Simule un jeu : sinus rapide 2 s (aigu), sinus lent 2 s (grave), puis un choc."""
    rep = vjoy.FFB_EFF_REPORT(EffectBlockIndex=2, EffectType=4, Gain=255, Polar=1, Direction=0x2000)
    ffb.handle(vjoy.PT_EFFREP, rep)
    for period_ms in (16, 100):                     # 62 Hz puis 10 Hz
        ffb.handle(vjoy.PT_PRIDREP, vjoy.FFB_EFF_PERIOD(EffectBlockIndex=2, Magnitude=5000, Period=period_ms))
        ffb.handle(vjoy.PT_EFOPREP, vjoy.FFB_EFF_OP(EffectBlockIndex=2, EffectOp=vjoy.EFF_START))
        time.sleep(2)
        ffb.handle(vjoy.PT_EFOPREP, vjoy.FFB_EFF_OP(EffectBlockIndex=2, EffectOp=vjoy.EFF_STOP))
        time.sleep(0.7)
    # Choc : la force passe d'un coup a 40 % pendant 0,3 s (le volant bouge un peu).
    ffb.handle(vjoy.PT_EFFREP, vjoy.FFB_EFF_REPORT(EffectBlockIndex=1, EffectType=vjoy.ET_CONST,
                                                   Gain=255, Polar=1, Direction=0x2000))
    ffb.handle(vjoy.PT_CONSTREP, vjoy.FFB_EFF_CONSTANT(EffectBlockIndex=1, Magnitude=(-4000) & 0xFFFF))
    ffb.handle(vjoy.PT_EFOPREP, vjoy.FFB_EFF_OP(EffectBlockIndex=1, EffectOp=vjoy.EFF_START))
    time.sleep(0.3)
    ffb.handle(vjoy.PT_EFOPREP, vjoy.FFB_EFF_OP(EffectBlockIndex=1, EffectOp=vjoy.EFF_STOP))


def ffb_lines(ffbs, slots):
    lines = []
    for s, f in zip(slots, ffbs):
        if not s.connected:
            continue
        out = f.output or 0
        effects = ", ".join(f"{k} x{v}" for k, v in f.counts.items()) or "aucun"
        lines.append(f"J{s.n + 1} force {out:+4d} / {f.max_force}  {'G' if out < 0 else ' '}"
                     f"[{'#' * round(abs(out) / 127 * 20):<20}]{'D' if out > 0 else ' '}  rejets {f.rejects}")
        lines.append(f"   effets recus : {effects}   autocentrage : {'coupe' if f.autocenter_off else 'actif'}")
        if f.periodic_rumble or f.shock_rumble:
            small, big = f.rumble_sent
            lines.append(f"   vibration : aigu {small:3d}  grave {big:3d}")
    return lines


def main():
    parser = argparse.ArgumentParser(description="Pont volant Xbox 360 sans fil -> vJoy")
    parser.add_argument("--max-force", type=int, default=127,
                        help="force du volant pour 100 %% demande par le jeu, 1 a 127 (defaut 127, comme le pilote Linux)")
    parser.add_argument("--invert", action="store_true", help="inverser le sens de la force")
    parser.add_argument("--test", action="store_true", help="effet de test sur J1 au demarrage")
    parser.add_argument("--slew", type=float, default=1000,
                        help="variation max de la force par seconde (defaut 1000, 0 = sans lissage)")
    parser.add_argument("--periodic-rumble", action="store_true",
                        help="effets periodiques du jeu (sinus, carre...) envoyes a la vibration")
    parser.add_argument("--shock-rumble", action="store_true",
                        help="impulsion de vibration grave sur les sauts brusques de force (chocs)")
    parser.add_argument("--rumble-gain", type=float, default=100,
                        help="intensite de la vibration en %% (defaut 100)")
    parser.add_argument("--rumble-split-hz", type=float, default=25,
                        help="frequence qui separe le moteur grave (en dessous) de l'aigu (defaut 25 Hz)")
    parser.add_argument("--test-rumble", action="store_true",
                        help="essai de vibration sur J1 : sinus rapide, sinus lent, puis un choc")
    parser.add_argument("--rotation", type=float, default=270,
                        help="rotation du volant de butee a butee, en degres (defaut 270)")
    parser.add_argument("--game-rotation", type=float,
                        help="rotation que le jeu suppose (ex. 900) ; par defaut egale a --rotation")
    parser.add_argument("--keep-autocenter", action="store_true",
                        help="garder l'autocentrage du volant (par defaut coupe des qu'un jeu envoie un effet)")
    parser.add_argument("--ffb-log", action="store_true",
                        help="journal des paquets de retour de force de J1 dans x360wheel_ffb.log")
    args = parser.parse_args()

    try:
        vj = vjoy.load()
    except vjoy.VJoyError as exc:
        sys.exit(str(exc))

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

    game_rotation = args.game_rotation or args.rotation
    bridge = Bridge(vj, steer_scale=min(1.0, args.rotation / game_rotation))
    stop = threading.Event()
    slots = [Slot(dev, n, log=False) for n in range(4)]
    log_path = None
    if args.ffb_log:
        log_path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "x360wheel_ffb.log")
        open(log_path, "w").close()
    ffbs = [WheelFFB(s, max_force=args.max_force, invert=args.invert,
                     log_path=log_path if s.n == 0 else None,
                     keep_autocenter=args.keep_autocenter, slew=args.slew,
                     periodic_rumble=args.periodic_rumble or args.test_rumble,
                     shock_rumble=args.shock_rumble or args.test_rumble,
                     rumble_gain=args.rumble_gain / 100, rumble_split_hz=args.rumble_split_hz)
            for s in slots]

    def on_disconnect(slot):
        bridge.on_disconnect(slot)
        ffbs[slot.n].reset_link()

    for s in slots:
        s.on_report = bridge.on_report
        s.on_disconnect = on_disconnect
        s.on_packet = on_packet(ffbs)

    def on_ffb(rid, ptype, data):
        if 1 <= rid <= 4:
            ffbs[rid - 1].handle(ptype, data)
    ffb_callback = vjoy.register_ffb(vj, on_ffb)     # garder la reference : sinon le rappel est detruit

    threads = [threading.Thread(target=s.run, args=(stop,), daemon=True) for s in slots]
    for t in threads:
        t.start()
    if args.test:
        def delayed_test():
            while not slots[0].connected and not stop.is_set():
                time.sleep(0.1)
            time.sleep(1.0)
            # Enregistre force envoyee et angle mesure toutes les 50 ms pendant l'essai.
            path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "x360wheel_test.log")
            done = threading.Event()

            def record():
                t0 = time.time()
                with open(path, "w", encoding="utf-8") as f:
                    f.write("temps_s force angle\n")
                    while not done.is_set() or time.time() - t0 < 14:
                        f.write(f"{time.time() - t0:5.2f} {ffbs[0].output or 0:+4d} {slots[0].steering:+6d}\n")
                        time.sleep(0.05)
            threading.Thread(target=record, daemon=True).start()
            run_test(ffbs[0])
            done.set()
        threading.Thread(target=delayed_test, daemon=True).start()
    if args.test_rumble:
        def delayed_rumble_test():
            while not slots[0].connected and not stop.is_set():
                time.sleep(0.1)
            time.sleep(1.0)
            run_test_rumble(ffbs[0])
        threading.Thread(target=delayed_rumble_test, daemon=True).start()

    os.system("")
    sys.stdout.write("\x1b[2J\x1b[?25l")
    try:
        while True:
            screen = render(slots).replace("entrees en direct", "pont vJoy", 1)
            extra = [f"J{n + 1} -> {txt}" for n, txt in sorted(bridge.status.items())] + ffb_lines(ffbs, slots)
            extra.append(f"Rotation : volant {args.rotation:.0f} deg, jeu {game_rotation:.0f} deg"
                         f" (direction x{bridge.steer_scale:.2f})")
            sys.stdout.write("\x1b[H" + screen + "\n" + "\n".join(l + "\x1b[K" for l in extra) + "\x1b[J")
            sys.stdout.flush()
            time.sleep(0.05)
    except KeyboardInterrupt:
        pass
    finally:
        for f in ffbs:
            f.close()               # force 0 et arret de l'effet, avant de lacher le recepteur
        stop.set()
        for t in threads:
            t.join(timeout=1.0)
        bridge.close()
        del ffb_callback
        usb.util.dispose_resources(dev)
        sys.stdout.write("\x1b[?25h\n")


if __name__ == "__main__":
    main()
