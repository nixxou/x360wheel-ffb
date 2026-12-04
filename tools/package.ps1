# Fabrique la release : dist\x360wheel-ffb\ et dist\x360wheel-ffb-<version>.zip.
#
# Contenu (même disposition que celle que l'application cherche à côté de son exécutable) :
#   x360wheel-ffb.exe, x360wheel_ffb_oem.dll (pilote d'effets G920, 64 bits), oem\x86\ (32 bits),
#   WinUHid.dll, build\winuhid\ + tools\install|uninstall-winuhid.ps1, vjoy\, vigembus\,
#   logisdk\ (kit Logitech, s'il est présent dans third_party\logisdk ; jamais dans git),
#   NOTICE.md, README.md.
#
#   powershell -ExecutionPolicy Bypass -File tools\package.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
Write-Host "x360wheel-ffb $version"

# Aucun chemin local dans les binaires : compilation dans un dossier neutre (certaines
# bibliothèques gardent le chemin de compilation), chemins des sources réécrits.
$build = Join-Path $env:SystemDrive 'x360wheel-build'
$env:CARGO_TARGET_DIR = $build
$remap = @("--remap-path-prefix=$root=x360wheel-ffb")
if ($env:CARGO_HOME) { $remap += "--remap-path-prefix=$($env:CARGO_HOME)=cargo" }
$remap += "--remap-path-prefix=$($env:USERPROFILE)=home"
# Runtime C intégré : l'application et le pilote d'effets démarrent aussi sur un PC sans le
# runtime Visual C++ (VCRUNTIME140.dll).
$env:RUSTFLAGS = ($remap + '-C target-feature=+crt-static') -join ' '

Write-Host 'Compilation (release, 64 bits)...'
cmd /c "cargo build --release --workspace 2>&1"
if ($LASTEXITCODE) { throw 'compilation 64 bits' }
Write-Host 'Compilation du pilote d''effets 32 bits...'
cmd /c "cargo build --release -p x360wheel-ffb-oem --target i686-pc-windows-msvc 2>&1"
if ($LASTEXITCODE) { throw 'compilation 32 bits' }

$out = Join-Path $root 'dist\x360wheel-ffb'
if (Test-Path $out) { Remove-Item $out -Recurse -Force }
New-Item -ItemType Directory -Force $out | Out-Null

function Copy-To($src, $dst) {
    if (-not (Test-Path $src)) { throw "introuvable : $src" }
    $d = Join-Path $out $dst
    New-Item -ItemType Directory -Force (Split-Path $d -Parent) | Out-Null
    Copy-Item $src $d -Recurse -Force
}

Copy-To "$build\release\x360wheel-ffb.exe" 'x360wheel-ffb.exe'
Copy-To "$build\release\x360wheel_ffb_oem.dll" 'x360wheel_ffb_oem.dll'
Copy-To "$build\i686-pc-windows-msvc\release\x360wheel_ffb_oem.dll" 'oem\x86\x360wheel_ffb_oem.dll'
Copy-To 'third_party\vjoy' 'vjoy'
# Outils de démonstration de vJoy jamais utilisés par l'application (moniteur, feeder, liste,
# et leurs bibliothèques) : restent dans third_party, pas dans la release. Gardés : vJoyConfig
# et vJoyConf (configuration), vJoyInstall, vJoyInterface et les bibliothèques d'exécution.
foreach ($f in 'JoyMonitor.exe', 'vJoyMonitor.dll', 'msvcp120.dll', 'msvcr120.dll', 'vJoyFeeder.exe', 'vJoyList.exe',
        'mfc140u.dll', 'LBIndustrialCtrls.dll', 'vJoyInterfaceWrap.dll', 'vGenInterface.dll', 'msvcp140_1.dll') {
    Remove-Item (Join-Path $out "vjoy\x64\$f") -ErrorAction SilentlyContinue
}
# vJoyConfig et msvcp140 ont aussi besoin de vcruntime140_1.dll, absent du paquet vJoy : copié
# depuis les fichiers redistribuables de Visual Studio (déploiement local prévu par Microsoft).
$vsdir = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -property installationPath
$crt = Get-ChildItem (Join-Path $vsdir 'VC\Redist\MSVC') -Recurse -Filter vcruntime140_1.dll -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -match '\\x64\\Microsoft\.VC\d+\.CRT\\' } | Sort-Object FullName -Descending | Select-Object -First 1
if (-not $crt) { throw 'vcruntime140_1.dll (x64) introuvable dans les fichiers redistribuables de Visual Studio' }
Copy-Item $crt.FullName (Join-Path $out 'vjoy\x64\vcruntime140_1.dll') -Force
Copy-To 'third_party\vigembus' 'vigembus'

# WinUHid (pilote du G920 virtuel), compilé par tools\build-winuhid.ps1.
if (Test-Path 'build\winuhid\WinUHid.dll') {
    Copy-To 'build\winuhid\WinUHid.dll' 'WinUHid.dll'
    Copy-To 'build\winuhid' 'build\winuhid'
    Copy-To 'tools\install-winuhid.ps1' 'tools\install-winuhid.ps1'
    Copy-To 'tools\uninstall-winuhid.ps1' 'tools\uninstall-winuhid.ps1'
} else {
    Write-Warning 'WinUHid absent (build\winuhid) : la release n''aura pas le G920 virtuel. Lancez tools\build-winuhid.ps1.'
}

# Kit Logitech : binaire de Logitech, livré tel quel mais jamais versionné.
foreach ($arch in 'x64', 'x86') {
    $sdk = "third_party\logisdk\$arch\LogitechSteeringWheel.dll"
    if (Test-Path $sdk) {
        $sig = Get-AuthenticodeSignature $sdk
        if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch 'O=Logitech Inc') {
            throw "kit Logitech $arch : signature Logitech invalide ($($sig.Status))"
        }
        Copy-To $sdk "logisdk\$arch\LogitechSteeringWheel.dll"
    } else {
        Write-Warning "kit Logitech $arch absent (third_party\logisdk\$arch) : non inclus."
    }
}
Copy-To 'third_party\logisdk\README.md' 'logisdk\README.md'

Copy-To 'NOTICE.md' 'NOTICE.md'
Copy-To 'README.md' 'README.md'

# Vérification : aucun nom d'utilisateur ni chemin personnel dans nos binaires.
$me = [regex]::Escape($env:USERNAME)
foreach ($f in Get-ChildItem $out -Recurse -File -Include *.exe, *.dll | Where-Object { $_.FullName -notmatch '\\(vjoy|vigembus|logisdk)\\' }) {
    $bytes = [IO.File]::ReadAllBytes($f.FullName)
    $a = [Text.Encoding]::ASCII.GetString($bytes)
    $w = [Text.Encoding]::Unicode.GetString($bytes)
    if ($a -match $me -or $w -match $me -or $a -match 'C:\\Users\\') {
        throw "chemin personnel dans $($f.Name)"
    }
}

$zip = Join-Path $root "dist\x360wheel-ffb-$version.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
Compress-Archive -Path $out -DestinationPath $zip
Write-Host "Release : $zip"
Get-ChildItem $out -Recurse -File | ForEach-Object { $_.FullName.Substring($out.Length + 1) }
