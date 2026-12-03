"""
Acces minimal a vJoy (BrunnerInnovation 2.2.x) via la DLL installee avec le pilote.

On charge la DLL de C:\\Program Files\\vJoy pour qu'elle corresponde toujours au
pilote installe (une copie embarquee pourrait ne pas correspondre).
"""

import ctypes
import os

DLL_PATH = os.path.join(os.environ.get("ProgramFiles", r"C:\Program Files"), "vJoy", "x64", "vJoyInterface.dll")

HID_X, HID_Y, HID_Z = 0x30, 0x31, 0x32
AXIS_MIN, AXIS_MAX = 0x0001, 0x8000

VJD_STAT_OWN, VJD_STAT_FREE, VJD_STAT_BUSY, VJD_STAT_MISS = 0, 1, 2, 3
STATUS_TEXT = {0: "deja a nous", 1: "libre", 2: "utilise par un autre programme", 3: "absent"}


class VJoyError(RuntimeError):
    pass


def load():
    if not os.path.exists(DLL_PATH):
        raise VJoyError(f"vJoy introuvable ({DLL_PATH}). Est-il installe ?")
    vj = ctypes.WinDLL(DLL_PATH)
    if not vj.vJoyEnabled():
        raise VJoyError("vJoy est installe mais desactive (case 'Enable vJoy' dans vJoyConf).")
    dll_ver, drv_ver = ctypes.c_ushort(), ctypes.c_ushort()
    if not vj.DriverMatch(ctypes.byref(dll_ver), ctypes.byref(drv_ver)):
        raise VJoyError(f"DLL vJoy {dll_ver.value:x} et pilote {drv_ver.value:x} ne correspondent pas.")
    return vj


class Device:
    """Un peripherique vJoy acquis par ce programme."""

    def __init__(self, vj, rid):
        self.vj = vj
        self.rid = rid
        status = vj.GetVJDStatus(rid)
        if status not in (VJD_STAT_OWN, VJD_STAT_FREE):
            raise VJoyError(f"vJoy {rid} : {STATUS_TEXT.get(status, status)}")
        if not vj.AcquireVJD(rid):
            raise VJoyError(f"vJoy {rid} : acquisition refusee")
        vj.ResetVJD(rid)
        self.buttons = vj.GetVJDButtonNumber(rid)
        self.disc_povs = vj.GetVJDDiscPovNumber(rid)
        self.axes = {u: vj.GetVJDAxisExist(rid, u) == 1 for u in (HID_X, HID_Y, HID_Z)}

    def axis(self, usage, value):
        """value : entier de AXIS_MIN a AXIS_MAX."""
        if self.axes.get(usage):
            self.vj.SetAxis(int(value), self.rid, usage)

    def button(self, number, pressed):
        """number : 1 a 128."""
        if number <= self.buttons:
            self.vj.SetBtn(bool(pressed), self.rid, number)

    def pov(self, direction):
        """direction : -1 neutre, 0 haut, 1 droite, 2 bas, 3 gauche."""
        if self.disc_povs >= 1:
            self.vj.SetDiscPov(direction, self.rid, 1)

    def close(self):
        self.vj.ResetVJD(self.rid)
        self.vj.RelinquishVJD(self.rid)


# --- Retour de force (structures de vjoyinterface.h, alignement naturel) ---

PT_EFFREP, PT_ENVREP, PT_CONDREP, PT_PRIDREP, PT_CONSTREP, PT_RAMPREP = 0x01, 0x02, 0x03, 0x04, 0x05, 0x06
PT_EFOPREP, PT_BLKFRREP, PT_CTRLREP, PT_GAINREP, PT_NEWEFREP = 0x0A, 0x0B, 0x0C, 0x0D, 0x11

ET_CONST, ET_RAMP = 1, 2
ET_PERIODIC = (3, 4, 5, 6, 7)       # carre, sinus, triangle, dent de scie montante / descendante
EFFECT_NAMES = ["aucun", "constante", "rampe", "carre", "sinus", "triangle", "dent de scie +",
                "dent de scie -", "ressort", "amortisseur", "inertie", "friction", "personnalise"]
EFF_START, EFF_SOLO, EFF_STOP = 1, 2, 3
CTRL_ENACT, CTRL_DISACT, CTRL_STOPALL, CTRL_DEVRST, CTRL_DEVPAUSE, CTRL_DEVCONT = 1, 2, 3, 4, 5, 6


class FFB_EFF_REPORT(ctypes.Structure):
    _fields_ = [("EffectBlockIndex", ctypes.c_ubyte), ("EffectType", ctypes.c_uint32),
                ("Duration", ctypes.c_uint16), ("TrigerRpt", ctypes.c_uint16),
                ("SamplePrd", ctypes.c_uint16), ("StartDelay", ctypes.c_uint16),
                ("Gain", ctypes.c_ubyte), ("TrigerBtn", ctypes.c_ubyte),
                ("AxesEnabledDirection", ctypes.c_ubyte), ("Polar", ctypes.c_int32),
                ("Direction", ctypes.c_uint16), ("DirY", ctypes.c_uint16)]


class FFB_EFF_CONSTANT(ctypes.Structure):
    _fields_ = [("EffectBlockIndex", ctypes.c_ubyte), ("Magnitude", ctypes.c_int32)]


class FFB_EFF_RAMP(ctypes.Structure):
    _fields_ = [("EffectBlockIndex", ctypes.c_ubyte), ("Start", ctypes.c_int32), ("End", ctypes.c_int32)]


class FFB_EFF_PERIOD(ctypes.Structure):
    _fields_ = [("EffectBlockIndex", ctypes.c_ubyte), ("Magnitude", ctypes.c_uint32),
                ("Offset", ctypes.c_int32), ("Phase", ctypes.c_uint32), ("Period", ctypes.c_uint32)]


class FFB_EFF_OP(ctypes.Structure):
    _fields_ = [("EffectBlockIndex", ctypes.c_ubyte), ("EffectOp", ctypes.c_uint32), ("LoopCount", ctypes.c_ubyte)]


FFB_CALLBACK = ctypes.WINFUNCTYPE(None, ctypes.c_void_p, ctypes.c_void_p)


def parse_ffb(vj, packet):
    """Decode un paquet de retour de force : (rID, type, contenu) ou None."""
    ptype, rid = ctypes.c_uint32(), ctypes.c_uint()
    if vj.Ffb_h_Type(ctypes.c_void_p(packet), ctypes.byref(ptype)) != 0:
        return None
    vj.Ffb_h_DeviceID(ctypes.c_void_p(packet), ctypes.byref(rid))
    t = ptype.value
    readers = {
        PT_EFFREP: (vj.Ffb_h_Eff_Report, FFB_EFF_REPORT),
        PT_CONSTREP: (vj.Ffb_h_Eff_Constant, FFB_EFF_CONSTANT),
        PT_RAMPREP: (vj.Ffb_h_Eff_Ramp, FFB_EFF_RAMP),
        PT_EFOPREP: (vj.Ffb_h_EffOp, FFB_EFF_OP),
        PT_PRIDREP: (vj.Ffb_h_Eff_Period, FFB_EFF_PERIOD),
    }
    if t in readers:
        func, struct = readers[t]
        value = struct()
        if func(ctypes.c_void_p(packet), ctypes.byref(value)) != 0:
            return None
        return rid.value, t, value
    if t == PT_CTRLREP:
        value = ctypes.c_uint32()
        vj.Ffb_h_DevCtrl(ctypes.c_void_p(packet), ctypes.byref(value))
        return rid.value, t, value.value
    if t == PT_GAINREP:
        value = ctypes.c_ubyte()
        vj.Ffb_h_DevGain(ctypes.c_void_p(packet), ctypes.byref(value))
        return rid.value, t, value.value
    if t == PT_BLKFRREP:
        value = ctypes.c_uint()
        vj.Ffb_h_EffectBlockIndex(ctypes.c_void_p(packet), ctypes.byref(value))
        return rid.value, t, value.value
    return rid.value, t, None          # condition, periodique, enveloppe... pas encore traduits


def register_ffb(vj, handler):
    """handler(rid, type, contenu) est appele pour chaque paquet. Garder la valeur renvoyee."""
    def raw(packet, _userdata):
        try:
            parsed = parse_ffb(vj, packet)
            if parsed:
                handler(*parsed)
        except Exception as exc:                # une exception ici ferait planter vJoy
            print(f"[erreur retour de force : {exc}]")
    callback = FFB_CALLBACK(raw)
    vj.FfbRegisterGenCB(callback, None)
    return callback


def scale(value, lo, hi):
    """Ramene value (lo..hi) a la plage des axes vJoy."""
    return AXIS_MIN + (value - lo) * (AXIS_MAX - AXIS_MIN) // (hi - lo)
