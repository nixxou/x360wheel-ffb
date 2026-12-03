"""Vérifie WinUHid (à lancer avec les droits administrateur) : version du pilote, puis création
quelques secondes d'une petite manette virtuelle de test (1209:0001), vue par Windows ?"""
import ctypes
import subprocess
import sys
import time
HOLD = float(sys.argv[2]) if len(sys.argv) > 2 else 3.0

DLL = sys.argv[1] if len(sys.argv) > 1 else r"build\winuhid\WinUHid.dll"
dll = ctypes.WinDLL(DLL, use_last_error=True)
dll.WinUHidGetDriverInterfaceVersion.restype = ctypes.c_ulong
v = dll.WinUHidGetDriverInterfaceVersion()
print("driver interface version:", v, "error:", ctypes.get_last_error())

# Manette de test : 1 axe X 8 bits, 8 boutons.
desc = bytes([0x05, 0x01, 0x09, 0x04, 0xA1, 0x01,
              0x09, 0x30, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x75, 0x08, 0x95, 0x01, 0x81, 0x02,
              0x05, 0x09, 0x19, 0x01, 0x29, 0x08, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02,
              0xC0])


class GUID(ctypes.Structure):
    _fields_ = [("a", ctypes.c_uint32), ("b", ctypes.c_uint16), ("c", ctypes.c_uint16), ("d", ctypes.c_ubyte * 8)]


class CFG(ctypes.Structure):
    _pack_ = 1
    _fields_ = [("SupportedEvents", ctypes.c_int), ("VendorID", ctypes.c_ushort), ("ProductID", ctypes.c_ushort),
                ("VersionNumber", ctypes.c_ushort), ("ReportDescriptorLength", ctypes.c_ushort),
                ("ReportDescriptor", ctypes.c_void_p), ("ContainerId", GUID), ("InstanceID", ctypes.c_wchar_p),
                ("HardwareIDs", ctypes.c_wchar_p), ("ReadReportPeriodUs", ctypes.c_uint)]


buf = ctypes.create_string_buffer(desc, len(desc))
cfg = CFG(0, 0x1209, 0x0001, 0x0100, len(desc), ctypes.cast(buf, ctypes.c_void_p))
dll.WinUHidCreateDevice.restype = ctypes.c_void_p
dll.WinUHidCreateDevice.argtypes = [ctypes.POINTER(CFG)]
dev = dll.WinUHidCreateDevice(ctypes.byref(cfg))
print("create:", "ok" if dev else f"failed {ctypes.get_last_error()}")
if dev:
    d = ctypes.c_void_p(dev)
    dll.WinUHidStartDevice.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p]
    print("start:", dll.WinUHidStartDevice(d, None, None))
    time.sleep(HOLD)
    dll.WinUHidSubmitInputReport.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_uint32]
    print("input report:", dll.WinUHidSubmitInputReport(d, bytes([200, 0x05]), 2))
    out = subprocess.run(["powershell", "-NoProfile", "-Command",
                          "Get-PnpDevice -PresentOnly | Where-Object { ($_.HardwareID -join ' ') -match 'VID_1209&PID_0001' } | "
                          "Format-List Status,Class,FriendlyName,InstanceId"], capture_output=True, text=True).stdout
    print("seen by Windows:\n" + (out.strip() or "nothing"))
    dll.WinUHidStopDevice.argtypes = [ctypes.c_void_p]
    dll.WinUHidDestroyDevice.argtypes = [ctypes.c_void_p]
    dll.WinUHidStopDevice(d)
    dll.WinUHidDestroyDevice(d)
    print("test device destroyed")
