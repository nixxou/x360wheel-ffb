# Compile WinUHid (sous-module third_party/WinUHid) : pilote UMDF et DLL.
#
# Prérequis : Visual Studio 2022 (C++) avec les outils de pilote, et un WDK.
# Testé le 3 décembre 2026 avec le WDK 10.0.19041 (prévu pour VS 2019) :
#   - WDKBuildFolder=. : ce WDK range ses fichiers de build dans build\ et non build\<version>\ ;
#   - VisualStudioVersion=16.0 : il ne fournit que Microsoft.DriverKit.Build.Tasks.16.0.dll ;
#   - SpectreMitigation=false : bibliothèques « Spectre-mitigated » non installées.
# Avec un WDK récent installé pour VS 2022, ces trois réglages ne sont pas nécessaires.
#
# Le catalogue du pilote est signé avec le certificat de test du WDK (« WDKTestCert <utilisateur> »).
# L'installation demande le mode test de Windows (voir docs/virtual-g920.md).
#
# Message « 'pwsh.exe' is not recognized » en fin de compilation : étape facultative du projet,
# sans effet sur les fichiers produits.

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$src = Join-Path $root 'third_party\WinUHid'
if (-not (Test-Path (Join-Path $src 'WinUHid.sln'))) {
    git -C $root submodule update --init third_party/WinUHid
}
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = & $vswhere -latest -products * -requires Microsoft.Component.MSBuild -property installationPath
$msbuild = Join-Path $vs 'MSBuild\Current\Bin\amd64\MSBuild.exe'

$common = @('/p:Configuration=Release', '/p:Platform=x64', '/p:SpectreMitigation=false', '/m', '/nologo', '/v:minimal')
$driverArgs = $common + @('/p:Driver_SpectreMitigation=false')
if (-not (Test-Path 'C:\Program Files (x86)\Windows Kits\10\build\bin\Microsoft.DriverKit.Build.Tasks.17.0.dll')) {
    $driverArgs += @('/p:WindowsTargetPlatformVersion=10.0.19041.0', '/p:WDKBuildFolder=.', '/p:VisualStudioVersion=16.0')
}

& $msbuild (Join-Path $src 'WinUHid Driver\WinUHid Driver.vcxproj') @driverArgs
& $msbuild (Join-Path $src 'WinUHid\WinUHid.vcxproj') @common

$out = Join-Path $root 'build\winuhid'
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item (Join-Path $src 'WinUHid Driver\build\Release\x64\WinUHid Driver\*') $out -Force
Copy-Item (Join-Path $src 'WinUHid\build\Release\x64\WinUHid.dll') $out -Force
# Partie publique du certificat de test qui a signé le catalogue (utilisée par install-winuhid.ps1).
$signer = (Get-AuthenticodeSignature (Join-Path $out 'winuhiddriver.cat')).SignerCertificate
if ($signer) { Export-Certificate -Cert $signer -FilePath (Join-Path $out 'WDKTestCert.cer') | Out-Null }
Get-ChildItem $out | Select-Object Name, Length
