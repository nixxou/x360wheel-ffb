# Installe le pilote WinUHid compilé par tools/build-winuhid.ps1 (droits administrateur).
#
# 1. Vérifie que le mode test de Windows est actif (sinon s'arrête sans rien changer).
# 2. Ajoute le certificat de test du WDK aux autorités racines et aux éditeurs approuvés
#    de la machine (nécessaire pour un catalogue signé par un certificat de test).
# 3. Crée le périphérique racine Root\WinUHid s'il n'existe pas, puis lui installe le pilote
#    (équivalent de « devcon install », par SetupAPI).
#
# Code de sortie : 0 réussite, 2 mode test inactif, 1 autre erreur.

param([string]$Dir = (Join-Path (Split-Path $PSScriptRoot -Parent) 'build\winuhid'))

$ErrorActionPreference = 'Stop'
$inf = Join-Path $Dir 'WinUHidDriver.inf'
$cer = Join-Path $Dir 'WDKTestCert.cer'
$hwid = 'Root\WinUHid'

$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $admin) { Write-Output 'Administrator rights required / droits administrateur nécessaires'; exit 1 }
foreach ($f in $inf, $cer) { if (-not (Test-Path $f)) { Write-Output "missing / absent: $f"; exit 1 } }

# 1. Mode test
$boot = (bcdedit /enum '{current}') -join "`n"
if ($boot -notmatch 'testsigning\s+Yes') {
    Write-Output 'Test signing is off / le mode test est inactif : rien n''a été modifié.'
    exit 2
}
Write-Output 'test signing: on'

# 2. Certificat
foreach ($store in 'Root', 'TrustedPublisher') {
    Import-Certificate -FilePath $cer -CertStoreLocation "Cert:\LocalMachine\$store" | Out-Null
    Write-Output "certificate added to LocalMachine\$store"
}

# 3. Périphérique racine et pilote
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class RootDevice {
    [StructLayout(LayoutKind.Sequential)]
    struct SP_DEVINFO_DATA { public int cbSize; public Guid ClassGuid; public int DevInst; public IntPtr Reserved; }

    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool SetupDiGetINFClassW(string inf, out Guid classGuid, StringBuilder className, int size, out int required);
    [DllImport("setupapi.dll", SetLastError = true)]
    static extern IntPtr SetupDiCreateDeviceInfoList(ref Guid classGuid, IntPtr hwnd);
    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool SetupDiCreateDeviceInfoW(IntPtr set, string name, ref Guid classGuid, string desc, IntPtr hwnd, int flags, ref SP_DEVINFO_DATA data);
    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool SetupDiSetDeviceRegistryPropertyW(IntPtr set, ref SP_DEVINFO_DATA data, int property, byte[] buffer, int size);
    [DllImport("setupapi.dll", SetLastError = true)]
    static extern bool SetupDiCallClassInstaller(int function, IntPtr set, ref SP_DEVINFO_DATA data);
    [DllImport("setupapi.dll", SetLastError = true)]
    static extern bool SetupDiDestroyDeviceInfoList(IntPtr set);
    [DllImport("newdev.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool UpdateDriverForPlugAndPlayDevicesW(IntPtr hwnd, string hwid, string inf, int flags, out bool reboot);

    const int DICD_GENERATE_ID = 1, SPDRP_HARDWAREID = 1, DIF_REGISTERDEVICE = 0x19, INSTALLFLAG_FORCE = 1;

    public static void Create(string inf, string hwid) {
        Guid cls; var name = new StringBuilder(64); int req;
        if (!SetupDiGetINFClassW(inf, out cls, name, name.Capacity, out req)) throw new System.ComponentModel.Win32Exception();
        IntPtr set = SetupDiCreateDeviceInfoList(ref cls, IntPtr.Zero);
        if (set == new IntPtr(-1)) throw new System.ComponentModel.Win32Exception();
        try {
            var data = new SP_DEVINFO_DATA { cbSize = Marshal.SizeOf(typeof(SP_DEVINFO_DATA)) };
            if (!SetupDiCreateDeviceInfoW(set, name.ToString(), ref cls, null, IntPtr.Zero, DICD_GENERATE_ID, ref data)) throw new System.ComponentModel.Win32Exception();
            byte[] ids = Encoding.Unicode.GetBytes(hwid + "\0\0");
            if (!SetupDiSetDeviceRegistryPropertyW(set, ref data, SPDRP_HARDWAREID, ids, ids.Length)) throw new System.ComponentModel.Win32Exception();
            if (!SetupDiCallClassInstaller(DIF_REGISTERDEVICE, set, ref data)) throw new System.ComponentModel.Win32Exception();
        } finally { SetupDiDestroyDeviceInfoList(set); }
    }

    public static bool InstallDriver(string inf, string hwid) {
        bool reboot;
        if (!UpdateDriverForPlugAndPlayDevicesW(IntPtr.Zero, hwid, inf, INSTALLFLAG_FORCE, out reboot)) throw new System.ComponentModel.Win32Exception();
        return reboot;
    }
}
'@

$existing = Get-PnpDevice -ErrorAction SilentlyContinue | Where-Object { $_.HardwareID -contains $hwid }
if ($existing) {
    Write-Output "root device already present: $($existing.InstanceId)"
} else {
    [RootDevice]::Create($inf, $hwid)
    Write-Output 'root device created'
}
$reboot = [RootDevice]::InstallDriver($inf, $hwid)
Write-Output "driver installed (reboot needed: $reboot)"
Get-PnpDevice | Where-Object { $_.HardwareID -contains $hwid } | ForEach-Object { Write-Output "device: $($_.InstanceId) status: $($_.Status)" }
exit 0
