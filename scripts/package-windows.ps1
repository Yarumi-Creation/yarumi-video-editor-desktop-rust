# Builds Yarumi in release mode and assembles a portable folder (and a .zip of it) in dist\ for testing
# on Windows machines without a development setup. Needs the build environment from BUILDING.md
# (FFMPEG_DIR, LIBCLANG_PATH). The FFmpeg DLLs are copied from FFMPEG_DIR\bin. The folder carries
# yarumi-install.exe, the terminal installer (per-user install with Start menu shortcut and Settings -> Apps
# entry; run it with --help), and yarumi-uninstall.exe.
# It also builds dist\yarumi-<version>-windows-x64-setup.exe: the same folder inside a Rust setup program
# (crates/installer) with the same per-user install and an uninstaller. -NoSetup skips it.
#
# Code signing is optional: give the SHA-1 thumbprint of a code-signing certificate in your certificate
# store (-SignCert or YARUMI_SIGN_CERT_THUMBPRINT) and, ideally, your CA's RFC 3161 timestamp URL
# (-TimestampUrl or YARUMI_SIGN_TIMESTAMP_URL). Yarumi's own files are signed (yarumi.exe and the
# scripts); the FFmpeg DLLs and the web tools are left as their builders shipped them. Without a certificate the build is
# unsigned and Windows SmartScreen will warn about it.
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

cargo build --release --manifest-path (Join-Path $root 'Cargo.toml') -p yarumi -p yarumi-installer --bin yarumi --bin yarumi-install --bin yarumi-uninstall
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }

$name = "yarumi-$version-windows-x64"
$out = Join-Path $root "dist\$name"
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force (Join-Path $out 'licenses') | Out-Null

Copy-Item (Join-Path $root 'target\release\yarumi.exe') $out
Copy-Item (Join-Path $root 'target\release\yarumi-uninstall.exe') $out
Copy-Item (Join-Path $root 'target\release\yarumi-install.exe') $out
$dlls = Get-ChildItem (Join-Path $FfmpegDir 'bin') -Filter '*.dll'
if (-not $dlls) { throw "No DLLs in $FfmpegDir\bin" }
$dlls | Copy-Item -Destination $out
Copy-Item (Join-Path $FfmpegDir 'LICENSE') (Join-Path $out 'licenses\FFmpeg-LICENSE.txt')

# yt-dlp and Deno for "From the web...", at the versions and checksums in packaging\web-tools.txt, and the
# ffmpeg programs yt-dlp calls. They sit beside yarumi.exe because ffmpeg.exe needs the DLLs there.
foreach ($p in 'ffmpeg.exe', 'ffprobe.exe') { Copy-Item (Join-Path $FfmpegDir "bin\$p") $out }
$cache = Join-Path $root 'target\web-tools'
New-Item -ItemType Directory -Force $cache | Out-Null
foreach ($line in Get-Content (Join-Path $root 'packaging\web-tools.txt')) {
    $tool, $toolVersion, $system, $sum, $url = $line -split ' '
    if ($line.StartsWith('#') -or $system -ne 'windows') { continue }
    $file = Join-Path $cache "$toolVersion-$($url.Split('/')[-1])"
    if (-not (Test-Path $file)) {
        curl.exe -fsSL -o $file $url
        if ($LASTEXITCODE -ne 0) { throw "could not download $url" }
    }
    if ((Get-FileHash $file -Algorithm SHA256).Hash -ne $sum) {
        Remove-Item $file
        throw "$url does not match its checksum in packaging\web-tools.txt"
    }
    if ($file.EndsWith('.zip')) { Expand-Archive -Force $file $out } else { Copy-Item $file (Join-Path $out "$tool.exe") }
}
Copy-Item (Join-Path $root 'packaging\licenses\*') (Join-Path $out 'licenses')
foreach ($f in 'LICENSE', 'README.md', 'CHANGELOG.md', 'THIRD_PARTY_NOTICES.md') { Copy-Item (Join-Path $root $f) $out }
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
    foreach ($exe in 'yarumi.exe', 'yarumi-install.exe', 'yarumi-uninstall.exe') { Sign-Exe (Join-Path $out $exe) }
    Write-Host "Signed yarumi.exe, yarumi-install.exe and yarumi-uninstall.exe with $($cert.Subject)"
} else {
    Write-Warning 'Unsigned build: no code-signing certificate given (-SignCert / YARUMI_SIGN_CERT_THUMBPRINT).'
}
@"
Yarumi $version
Run it from here, or install it for your user from a terminal: .\yarumi-install.exe  (--help for options)
Licences: Yarumi's code is MIT; this package as a whole is GPL-3.0 because of FFmpeg. See THIRD_PARTY_NOTICES.md.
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
& (Join-Path $PSScriptRoot 'test-web-tools.ps1') -Dir $out

if (-not $NoZip) {
    $zip = "$out.zip"
    if (Test-Path $zip) { Remove-Item -Force $zip }
    Compress-Archive -Path (Join-Path $out '*') -DestinationPath $zip
    Write-Host "Wrote $zip"
}
Write-Host "Wrote $out"

if (-not $NoSetup) {
    # The setup carries the same folder as a .tar.gz.
    $payload = Join-Path $root "target\$name-payload.tar.gz"
    tar -czf $payload -C $out .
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
