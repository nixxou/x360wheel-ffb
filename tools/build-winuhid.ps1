# Compile WinUHid (sous-module third_party/WinUHid) : pilote UMDF et DLL.
#
# Prérequis : Visual Studio 2022 (C++) avec les outils de pilote, et un WDK.
# Testé le 3 décembre 2026 avec le WDK 10.0.19041 (prévu pour VS 2019) :
#   - WDKBuildFolder=. : ce WDK range ses fichiers de build dans build\ et non build\<version>\ ;
#   - VisualStudioVersion=16.0 : il ne fournit que Microsoft.DriverKit.Build.Tasks.16.0.dll ;
#   - SpectreMitigation=false : bibliothèques « Spectre-mitigated » non installées.
# Avec un WDK récent installé pour VS 2022, ces trois réglages ne sont pas nécessaires.
#
# Par défaut, le catalogue du pilote est signé avec le certificat de test du WDK
# (« WDKTestCert <utilisateur> »). Avec -Release, pour une version à distribuer :
#   - les sources sont compilées depuis un dossier neutre (-BuildDir), et les DLL ne gardent
#     que le nom de leur fichier PDB : aucun chemin de la machine dans les binaires ;
#   - le pilote et son catalogue sont signés avec un certificat de test au nom du projet
#     (« x360wheel-ffb WinUHid test »), créé au premier passage dans Cert:\CurrentUser\My.
# Dans les deux cas, l'installation demande le mode test de Windows (voir docs/virtual-g920.md).
#
# Message « 'pwsh.exe' is not recognized » en fin de compilation : étape facultative du projet,
# sans effet sur les fichiers produits.

param(
    [switch]$Release,
    [string]$BuildDir = 'G:\x360wheel-build'
)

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

if ($Release) {
    # Copie des sources dans un dossier neutre, PDB référencé par son seul nom.
    if (Test-Path $BuildDir) { Remove-Item -Recurse -Force $BuildDir }
    Copy-Item -Recurse $src $BuildDir
    Get-ChildItem $BuildDir -Recurse -Directory -Filter build | Remove-Item -Recurse -Force
    $src = $BuildDir
    $env:LINK = '/PDBALTPATH:%_PDB%'
    $driverArgs += @('/p:SignMode=Off')
}

& $msbuild (Join-Path $src 'WinUHid Driver\WinUHid Driver.vcxproj') @driverArgs
& $msbuild (Join-Path $src 'WinUHid\WinUHid.vcxproj') @common

$out = Join-Path $root 'build\winuhid'
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item (Join-Path $src 'WinUHid Driver\build\Release\x64\WinUHid Driver\*') $out -Force
Copy-Item (Join-Path $src 'WinUHid\build\Release\x64\WinUHid.dll') $out -Force

if ($Release) {
    $kits = 'C:\Program Files (x86)\Windows Kits\10\bin'
    $signtool = Get-ChildItem $kits -Recurse -Filter signtool.exe | Where-Object { $_.FullName -match '\\x64\\' } | Sort-Object FullName | Select-Object -Last 1
    $inf2cat = Get-ChildItem $kits -Recurse -Filter Inf2Cat.exe | Select-Object -First 1
    $subject = 'CN=x360wheel-ffb WinUHid test'
    $cert = Get-ChildItem Cert:\CurrentUser\My | Where-Object { $_.Subject -eq $subject -and $_.NotAfter -gt (Get-Date) } | Select-Object -First 1
    if (-not $cert) {
        $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $subject -CertStoreLocation Cert:\CurrentUser\My -NotAfter (Get-Date).AddYears(10)
    }
    Remove-Item (Join-Path $out '*.cat') -ErrorAction SilentlyContinue
    & $signtool.FullName sign /sha1 $cert.Thumbprint /fd sha256 (Join-Path $out 'WinUHidDriver.dll')
    if ($LASTEXITCODE) { throw "signtool: $LASTEXITCODE" }
    & $inf2cat.FullName /driver:$out /os:10_X64 /uselocaltime
    if ($LASTEXITCODE) { throw "inf2cat: $LASTEXITCODE" }
    & $signtool.FullName sign /sha1 $cert.Thumbprint /fd sha256 (Join-Path $out 'winuhiddriver.cat')
    if ($LASTEXITCODE) { throw "signtool: $LASTEXITCODE" }
    Remove-Item Env:\LINK
}

# Partie publique du certificat qui a signé le catalogue (utilisée par install-winuhid.ps1).
$signer = (Get-AuthenticodeSignature (Join-Path $out 'winuhiddriver.cat')).SignerCertificate
if ($signer) { Export-Certificate -Cert $signer -FilePath (Join-Path $out 'WDKTestCert.cer') | Out-Null }
Get-ChildItem $out | Select-Object Name, Length
