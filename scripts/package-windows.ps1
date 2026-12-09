# Builds Yarumi in release mode and assembles a portable folder (and a .zip of it) in dist\ for testing
# on Windows machines without a development setup. Needs the build environment from BUILDING.md
# (FFMPEG_DIR, LIBCLANG_PATH). The FFmpeg DLLs are copied from FFMPEG_DIR\bin. The folder carries
# install.ps1 / uninstall.ps1 for a per-user install (Start menu shortcut, Settings -> Apps entry).
# It also builds dist\yarumi-<version>-windows-x64-setup.exe: the same folder inside a Rust setup program
# (crates/installer) with the same per-user install and an uninstaller. -NoSetup skips it.
#
# Code signing is optional: give the SHA-1 thumbprint of a code-signing certificate in your certificate
# store (-SignCert or YARUMI_SIGN_CERT_THUMBPRINT) and, ideally, your CA's RFC 3161 timestamp URL
# (-TimestampUrl or YARUMI_SIGN_TIMESTAMP_URL). Yarumi's own files are signed (yarumi.exe and the
# scripts); the FFmpeg DLLs are left as their builders shipped them. Without a certificate the build is
# unsigned and Windows SmartScreen will warn about it.
#
# Not a release: the licences for distribution are not settled (see THIRD_PARTY_NOTICES.md: Slint needs
# a licence choice, and a GPL FFmpeg build makes the bundle GPL). Do not publish the output until they are.
param(
    [string]$FfmpegDir = $env:FFMPEG_DIR,
    [switch]$NoZip,
    [switch]$NoSetup,
    [string]$SignCert = $env:YARUMI_SIGN_CERT_THUMBPRINT,
    [string]$TimestampUrl = $env:YARUMI_SIGN_TIMESTAMP_URL
)
$ErrorActionPreference = 'Stop'

if (-not $FfmpegDir -or -not (Test-Path (Join-Path $FfmpegDir 'bin'))) {
    throw 'FFMPEG_DIR is not set to an FFmpeg shared build (see BUILDING.md).'
}
$root = Split-Path $PSScriptRoot -Parent
$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value

cargo build --release --manifest-path (Join-Path $root 'Cargo.toml') -p yarumi -p yarumi-installer --bin yarumi --bin yarumi-uninstall
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }

$name = "yarumi-$version-windows-x64"
$out = Join-Path $root "dist\$name"
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force (Join-Path $out 'licenses') | Out-Null

Copy-Item (Join-Path $root 'target\release\yarumi.exe') $out
Copy-Item (Join-Path $root 'target\release\yarumi-uninstall.exe') $out
$dlls = Get-ChildItem (Join-Path $FfmpegDir 'bin') -Filter '*.dll'
if (-not $dlls) { throw "No DLLs in $FfmpegDir\bin" }
$dlls | Copy-Item -Destination $out
Copy-Item (Join-Path $FfmpegDir 'LICENSE') (Join-Path $out 'licenses\FFmpeg-LICENSE.txt')
foreach ($f in 'README.md', 'CHANGELOG.md', 'THIRD_PARTY_NOTICES.md') { Copy-Item (Join-Path $root $f) $out }
Copy-Item (Join-Path $root 'scripts\installer\*.ps1') $out
$version | Set-Content -Encoding ascii (Join-Path $out 'version.txt')

if ($SignCert) {
    $SignCert = $SignCert -replace '\s', ''
    $cert = @(Get-ChildItem "Cert:\CurrentUser\My\$SignCert", "Cert:\LocalMachine\My\$SignCert" -ErrorAction SilentlyContinue)[0]
    if (-not $cert) { throw "No certificate with thumbprint $SignCert in the CurrentUser or LocalMachine 'My' store." }
    $signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
        Sort-Object FullName -Descending | Select-Object -First 1
    if (-not $signtool) { throw 'signtool.exe not found; install the Windows SDK.' }
    $signArgs = @('sign', '/fd', 'SHA256', '/sha1', $SignCert)
    if ($TimestampUrl) {
        $signArgs += '/tr', $TimestampUrl, '/td', 'SHA256'
    } else {
        Write-Warning 'No timestamp URL: the signature stops validating when the certificate expires.'
    }
    function Sign-Exe([string]$path) {
        & $signtool.FullName @signArgs $path
        if ($LASTEXITCODE -ne 0) { throw "signtool sign failed for $path" }
        & $signtool.FullName verify /pa $path
        if ($LASTEXITCODE -ne 0) { throw 'signtool verify failed: is the certificate trusted on this machine?' }
    }
    foreach ($exe in 'yarumi.exe', 'yarumi-uninstall.exe') { Sign-Exe (Join-Path $out $exe) }
    foreach ($ps in Get-ChildItem $out -Filter '*.ps1') {
        $sig = if ($TimestampUrl) {
            Set-AuthenticodeSignature $ps.FullName -Certificate $cert -HashAlgorithm SHA256 -TimestampServer $TimestampUrl
        } else {
            Set-AuthenticodeSignature $ps.FullName -Certificate $cert -HashAlgorithm SHA256
        }
        if ($sig.Status -ne 'Valid') { throw "Signing $($ps.Name) failed: $($sig.StatusMessage)" }
    }
    Write-Host "Signed yarumi.exe, yarumi-uninstall.exe and the install scripts with $($cert.Subject)"
} else {
    Write-Warning 'Unsigned build: no code-signing certificate given (-SignCert / YARUMI_SIGN_CERT_THUMBPRINT).'
}
@"
Yarumi $version - portable test build, NOT a release.
Run it from here, or install it for your user: powershell -ExecutionPolicy Bypass -File install.ps1
Licences for redistribution are not settled; see THIRD_PARTY_NOTICES.md.
FFmpeg DLLs come from: $(Split-Path $FfmpegDir -Leaf)
Manim Studio needs Python with Manim installed separately (YARUMI_PYTHON or python on PATH).
"@ | Set-Content -Encoding utf8 (Join-Path $out 'BUILD-NOTE.txt')

# The executable must start with only the bundled DLLs: run it with a PATH that has no FFmpeg on it.
$savedPath = $env:PATH
try {
    $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
    $check = Start-Process (Join-Path $out 'yarumi.exe') -ArgumentList '--version' -PassThru -Wait -NoNewWindow
} finally {
    $env:PATH = $savedPath
}
if ($check.ExitCode -ne 0) {
    throw "yarumi.exe --version failed with only the bundled DLLs (exit code $($check.ExitCode))"
}

if (-not $NoZip) {
    $zip = "$out.zip"
    if (Test-Path $zip) { Remove-Item -Force $zip }
    Compress-Archive -Path (Join-Path $out '*') -DestinationPath $zip
    Write-Host "Wrote $zip"
}
Write-Host "Wrote $out"

if (-not $NoSetup) {
    # The setup carries the folder as a .tar.gz (the .ps1 installers are for the portable zip only).
    $payload = Join-Path $root "target\$name-payload.tar.gz"
    tar -czf $payload --exclude install.ps1 --exclude uninstall.ps1 -C $out .
    if ($LASTEXITCODE -ne 0) { throw 'tar failed' }
    $env:YARUMI_SETUP_PAYLOAD = $payload
    try {
        cargo build --release --manifest-path (Join-Path $root 'Cargo.toml') -p yarumi-installer --bin yarumi-setup
        if ($LASTEXITCODE -ne 0) { throw 'cargo build of yarumi-setup failed' }
    } finally {
        Remove-Item Env:YARUMI_SETUP_PAYLOAD
    }
    $setup = Join-Path $root "dist\$name-setup.exe"
    Copy-Item -Force (Join-Path $root 'target\release\yarumi-setup.exe') $setup
    if ($SignCert) { Sign-Exe $setup }
    Write-Host "Wrote $setup"
}
Write-Warning 'Portable test build only: licences for redistribution are not settled (THIRD_PARTY_NOTICES.md).'
