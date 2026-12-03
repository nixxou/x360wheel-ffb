# Désinstalle WinUHid (droits administrateur) : supprime le périphérique Root\WinUHid, le
# paquet de pilote, et retire le certificat de test du WDK des magasins de la machine.
# Le mode test de Windows n'est pas modifié.

param([string]$Dir = (Join-Path (Split-Path $PSScriptRoot -Parent) 'build\winuhid'))

$ErrorActionPreference = 'Continue'
$hwid = 'Root\WinUHid'

foreach ($d in Get-PnpDevice -ErrorAction SilentlyContinue | Where-Object { $_.HardwareID -contains $hwid }) {
    pnputil.exe /remove-device "$($d.InstanceId)"
}
$drivers = Get-WindowsDriver -Online -ErrorAction SilentlyContinue | Where-Object { $_.OriginalFileName -like '*winuhiddriver.inf' }
foreach ($drv in $drivers) {
    pnputil.exe /delete-driver $drv.Driver /uninstall /force
}
$cer = Join-Path $Dir 'WDKTestCert.cer'
if (Test-Path $cer) {
    $thumb = (New-Object System.Security.Cryptography.X509Certificates.X509Certificate2 $cer).Thumbprint
    foreach ($store in 'Root', 'TrustedPublisher') {
        Get-ChildItem "Cert:\LocalMachine\$store\$thumb" -ErrorAction SilentlyContinue | Remove-Item
        Write-Output "certificate removed from LocalMachine\$store"
    }
}
exit 0
