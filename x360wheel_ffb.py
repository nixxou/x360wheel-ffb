"""
Traduction du retour de force vJoy -> volant Xbox 360 sans fil (force constante).

Principe (voir docs/protocol.md de X360TrueWireless) :
  - un seul effet "force constante" (index 1) est cree sur le volant, puis on ne
    fait que renvoyer son bloc de parametres 08 pour changer la force ;
  - l'effet est cree avec la duree ff (mesuree : environ 4,5 s) et relance toutes
    les 3 s par arret + demarrage (un simple demarrage pendant la lecture ne remet
    pas le compteur a zero, mesure le 2 decembre 2026) : si ce programme plante,
    le volant s'arrete seul en 4,5 s au plus ;
  - la force envoyee est plafonnee (--max-force).

Effets traduits : constante, rampe (approchee par une constante), gain de l'effet,
gain global, direction, demarrer / arreter / tout arreter / reinitialiser /
moteurs coupes / pause. Les autres effets sont seulement comptes et affiches.
"""

import math
import threading
import time

import vjoy

HEADER = bytes([0x00, 0x01, 0x0F, 0xC0])
CREATE_CONSTANT = [0x02, 0x01, 0x05, 0x01, 0xFF, 0xFF, 0x00, 0x01]   # effet 1, constante, duree ~4,5 s
ENVELOPE_ZERO = [0x03, 0x01]
START = [0x0B, 0x08, 0x00, 0x01]
STOP = [0x0B, 0x04, 0x00, 0x01]

# Autocentrage du volant (actif par defaut sur secteur). Commande hors du canal de
# retour de force : 00 00 0b 10 le coupe, 00 00 0b 20 le retablit. Mesure le
# 3 decembre 2026 : force 25 -> +1691 avec autocentrage, butee (+32767) sans.
AUTOCENTER_OFF = bytes([0x00, 0x00, 0x0B, 0x10]) + bytes(8)
AUTOCENTER_ON = bytes([0x00, 0x00, 0x0B, 0x20]) + bytes(8)
# Gain global du volant (00 00 0b 40 a 7f) : au maximum, le gain du jeu est applique
# aux effets eux-memes (meme choix que le pilote Linux X360TrueWireless).
DEVICE_GAIN_FULL = bytes([0x00, 0x00, 0x0B, 0x7F]) + bytes(8)

REFRESH_START = 3.0     # s entre deux relances arret + demarrage (l'effet expire vers 4,5 s)
UPDATE_PERIOD = 0.01    # s entre deux mises a jour de la force (100 Hz)


def signed16(value):
    """vJoy 2.2.2 range les valeurs signees 16 bits dans un LONG sans etendre le signe :
    -2500 arrive en 63036 (constate avec LibreCorsa le 3 decembre 2026)."""
    value &= 0xFFFF
    return value - 0x10000 if value & 0x8000 else value


def packet(payload):
    p = HEADER + bytes(payload)
    return p + bytes(12 - len(p))


class Effect:
    def __init__(self):
        self.type = 0
        self.gain = 255
        self.direction = 1.0        # composante X de la direction, -1 a 1
        self.magnitude = 0          # -10000 a 10000
        self.playing = False
        self.period_ms = 0          # effets periodiques : periode en ms (0 = inconnue)


class WheelFFB:
    """Etat des effets demandes par le jeu pour un volant, et envoi au volant."""

    def __init__(self, slot, max_force=127, invert=False, log_path=None, keep_autocenter=False,
                 slew=1000, periodic_rumble=False, shock_rumble=False, rumble_gain=1.0,
                 rumble_split_hz=25.0):
        self.slot = slot
        # Vibration (moteurs aigu et grave du volant), toutes options desactivees par defaut.
        self.periodic_rumble = periodic_rumble      # effets periodiques -> vibration
        self.shock_rumble = shock_rumble            # saut brusque de force -> impulsion grave
        self.rumble_gain = max(0.0, min(1.0, rumble_gain))
        self.rumble_split_hz = rumble_split_hz      # au-dessus : moteur aigu, en dessous : grave
        self.rumble_sent = (0, 0)                   # (aigu, grave) dernier envoye
        self.shock_until = 0.0
        self.shock_level = 0.0
        self.last_wanted = 0
        self.slew = slew                # variation maximale de la force, en unites par seconde (0 : aucune limite)
        self.smoothed = 0.0
        self.keep_autocenter = keep_autocenter
        self.game_active = False        # un jeu a envoye au moins un effet
        self.autocenter_off = False     # commande de coupure deja envoyee a ce volant
        self.gain_sent = False          # gain global du volant mis au maximum
        self.log_path = log_path        # journal de tous les paquets vJoy recus (diagnostic)
        self.t0 = time.time()
        self.max_force = max(1, min(127, max_force))
        self.invert = invert
        self.effects = {}           # index de bloc vJoy -> Effect
        self.device_gain = 255
        self.enabled = True         # moteurs actifs (CTRL_ENACT / DISACT)
        self.paused = False
        self.lock = threading.Lock()
        self.counts = {}            # nom d'effet -> nombre de paquets recus
        self.output = 0             # derniere force envoyee (-127..127)
        self.created = False
        self.playing = False
        self.last_start = 0.0
        self.last_nonzero = 0.0
        self.rejects = 0
        self.stop_event = threading.Event()
        self.thread = threading.Thread(target=self._run, daemon=True)
        self.thread.start()

    # --- reception des paquets vJoy (thread de vJoy) ---

    def log_packet(self, ptype, data):
        if not self.log_path:
            return
        if isinstance(data, int) or data is None:
            detail = str(data)
        else:
            detail = " ".join(f"{name}={getattr(data, name)}" for name, _ in data._fields_)
        with open(self.log_path, "a", encoding="utf-8") as f:
            f.write(f"{time.time() - self.t0:8.3f}  type {ptype:#04x}  {detail}   -> sortie {self.output}\n")

    def handle(self, ptype, data):
        self.log_packet(ptype, data)
        self.game_active = True
        with self.lock:
            if ptype == vjoy.PT_EFFREP:
                eff = self.effects.setdefault(data.EffectBlockIndex, Effect())
                eff.type = data.EffectType
                eff.gain = data.Gain
                eff.direction = self._direction_x(data)
                name = vjoy.EFFECT_NAMES[eff.type] if eff.type < len(vjoy.EFFECT_NAMES) else str(eff.type)
                self.counts[name] = self.counts.get(name, 0) + 1
            elif ptype == vjoy.PT_CONSTREP:
                eff = self.effects.setdefault(data.EffectBlockIndex, Effect())
                if eff.type == 0:
                    # Effet cree avant le demarrage du pont (jeu deja lance) : le jeu
                    # met a jour une force constante qu'on ne connait pas, on la suit.
                    eff.type, eff.playing = vjoy.ET_CONST, True
                eff.magnitude = signed16(data.Magnitude)
            elif ptype == vjoy.PT_PRIDREP:
                eff = self.effects.setdefault(data.EffectBlockIndex, Effect())
                eff.magnitude = data.Magnitude & 0xFFFF       # 0 a 10000
                eff.period_ms = data.Period
            elif ptype == vjoy.PT_RAMPREP:
                self.effects.setdefault(data.EffectBlockIndex, Effect()).magnitude = \
                    (signed16(data.Start) + signed16(data.End)) // 2
            elif ptype == vjoy.PT_EFOPREP:
                eff = self.effects.setdefault(data.EffectBlockIndex, Effect())
                if data.EffectOp == vjoy.EFF_SOLO:
                    for other in self.effects.values():
                        other.playing = False
                eff.playing = data.EffectOp in (vjoy.EFF_START, vjoy.EFF_SOLO)
            elif ptype == vjoy.PT_BLKFRREP:
                self.effects.pop(data, None)
            elif ptype == vjoy.PT_GAINREP:
                self.device_gain = data
            elif ptype == vjoy.PT_CTRLREP:
                if data == vjoy.CTRL_STOPALL:
                    for eff in self.effects.values():
                        eff.playing = False
                elif data == vjoy.CTRL_DEVRST:
                    self.effects.clear()
                    self.enabled, self.paused = True, False
                elif data == vjoy.CTRL_DISACT:
                    self.enabled = False
                elif data == vjoy.CTRL_ENACT:
                    self.enabled = True
                elif data == vjoy.CTRL_DEVPAUSE:
                    self.paused = True
                elif data == vjoy.CTRL_DEVCONT:
                    self.paused = False

    @staticmethod
    def _direction_x(rep):
        if rep.Polar:
            angle = rep.Direction / 0x8000 * 2 * math.pi       # 0x0000-0x7FFF = 0-360 degres
            return math.sin(angle)
        dx = rep.Direction - 0x10000 if rep.Direction & 0x8000 else rep.Direction
        dy = rep.DirY - 0x10000 if rep.DirY & 0x8000 else rep.DirY
        norm = math.hypot(dx, dy)
        return dx / norm if norm else 1.0

    def target(self):
        """Force a envoyer, de -max_force a +max_force."""
        with self.lock:
            if not self.enabled or self.paused:
                return 0
            total = 0.0
            for eff in self.effects.values():
                if eff.playing and eff.type in (vjoy.ET_CONST, vjoy.ET_RAMP):
                    total += eff.magnitude / 10000 * eff.direction * eff.gain / 255
            total *= self.device_gain / 255
        # Convention DirectInput : une force constante negative sur l'axe X tire vers la
        # droite (test de sens de LibreCorsa : -2500 = "tire a droite"), alors que pour
        # le volant une valeur positive = droite. D'ou le changement de signe.
        total = -total
        if self.invert:
            total = -total
        total = max(-1.0, min(1.0, total))
        return round(total * self.max_force)

    def rumble_target(self, wanted, now):
        """(aigu, grave) de 0 a 255, d'apres les options de vibration."""
        small = big = 0.0
        if self.periodic_rumble:
            with self.lock:
                if self.enabled and not self.paused:
                    for eff in self.effects.values():
                        if eff.playing and eff.type in vjoy.ET_PERIODIC:
                            amp = eff.magnitude / 10000 * eff.gain / 255 * self.device_gain / 255
                            freq = 1000 / eff.period_ms if eff.period_ms else 0
                            if freq >= self.rumble_split_hz:
                                small += amp
                            else:
                                big += amp
        if self.shock_rumble:
            jump = abs(wanted - self.last_wanted) / self.max_force
            rising = abs(wanted) > abs(self.last_wanted) or wanted * self.last_wanted < 0
            if rising and jump >= 0.3:          # hausse ou inversion d'au moins 30 % en 10 ms
                self.shock_until = now + 0.12
                self.shock_level = min(1.0, jump)
            if now < self.shock_until:
                big = max(big, self.shock_level)
        self.last_wanted = wanted
        g = self.rumble_gain * 255
        return min(255, round(small * g)), min(255, round(big * g))

    def _send_rumble(self, small, big):
        # Octets inverses par rapport a une manette : le premier commande le moteur aigu
        # (constate sur le volant le 3 decembre 2026, comme dans le pilote Linux).
        self._send([0x00, small, big])
        self.rumble_sent = (small, big)

    # --- envoi au volant (thread propre) ---

    def on_ack(self, status):
        if status in (0x4, 0x5, 0x8):
            self.rejects += 1
            self.created = False        # effet perdu (volant reinitialise ?) : on le recree

    def reset_link(self):
        """Le volant a refait sa liaison : sa memoire d'effets est vide."""
        self.created = False
        self.playing = False
        self.autocenter_off = False     # le volant a retrouve son autocentrage par defaut
        self.gain_sent = False
        self.rumble_sent = (0, 0)

    def _send(self, payload):
        self.slot.write(packet(payload))

    def _run(self):
        while not self.stop_event.is_set():
            now = time.time()
            step = UPDATE_PERIOD if not hasattr(self, "_last_tick") else now - self._last_tick
            self._last_tick = now
            if self.slot.connected and not self.gain_sent:
                self.slot.write(DEVICE_GAIN_FULL)
                self.gain_sent = True
            # Autocentrage coupe seulement tant que le jeu a des effets charges : quand il
            # les efface tous (fermeture, reinitialisation), le volant se recentre seul.
            with self.lock:
                has_effects = bool(self.effects)
            want_off = self.game_active and has_effects and not self.keep_autocenter
            if self.slot.connected and want_off != self.autocenter_off:
                self.slot.write(AUTOCENTER_OFF if want_off else AUTOCENTER_ON)
                self.autocenter_off = want_off
            wanted = self.target() if self.slot.connected else 0
            if self.periodic_rumble or self.shock_rumble:
                rumble = self.rumble_target(wanted, now) if self.slot.connected else (0, 0)
                if rumble != self.rumble_sent:
                    self._send_rumble(*rumble)
            if self.slew and wanted != 0:
                # Lissage des a-coups : la force rejoint la valeur demandee a vitesse limitee.
                limit = self.slew * step
                self.smoothed += max(-limit, min(limit, wanted - self.smoothed))
            else:
                self.smoothed = wanted          # retour a zero immediat : la securite d'abord
            force = round(self.smoothed)
            if force != 0:
                self.last_nonzero = now
            if force != 0 or self.playing:
                if not self.created:
                    self._send(CREATE_CONSTANT)
                    time.sleep(0.01)
                    self._send(ENVELOPE_ZERO)
                    time.sleep(0.01)
                    self.created, self.playing, self.output = True, False, None
                if force != self.output:
                    self._send([0x08, 0x01, force & 0xFF])
                    self.output = force
                if force != 0 and not self.playing:
                    self._send(START)
                    self.playing, self.last_start = True, now
                elif self.playing and now - self.last_start > REFRESH_START:
                    self._send(STOP)        # arret + demarrage : remet la duree a zero
                    self._send(START)
                    self.last_start = now
                if force == 0 and self.playing and now - self.last_nonzero > 0.5:
                    self._send(STOP)
                    self.playing = False
            time.sleep(UPDATE_PERIOD)

    def close(self):
        self.stop_event.set()
        self.thread.join(timeout=1.0)
        if self.created:
            self._send([0x08, 0x01, 0x00])
            self._send(STOP)
        if self.rumble_sent != (0, 0):
            self._send_rumble(0, 0)
        if self.autocenter_off:
            self.slot.write(AUTOCENTER_ON)
            self.autocenter_off = False
        self.output = 0
