# Per-user install of this unpacked Yarumi folder. It copies the folder to %LOCALAPPDATA%\Programs\Yarumi,
# adds a Start menu shortcut and an entry under Settings -> Apps (with uninstall). It needs no administrator
# rights and never touches your projects or settings (%APPDATA%\Yarumi).
#   powershell -ExecutionPolicy Bypass -File install.ps1
# -InstallDir picks another folder; -NoShellIntegration skips the shortcut and the Apps entry.
param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'Programs\Yarumi'),
    [switch]$NoShellIntegration
)
$ErrorActionPreference = 'Stop'
$src = $PSScriptRoot
$exe = Join-Path $src 'yarumi.exe'
if (-not (Test-Path $exe)) { throw 'Run install.ps1 from the unpacked Yarumi folder (yarumi.exe is missing).' }
$InstallDir = [IO.Path]::GetFullPath($InstallDir)
if ($InstallDir.TrimEnd('\') -eq ([IO.Path]::GetFullPath($src)).TrimEnd('\')) { throw 'This folder is already the install folder.' }
$marker = 'yarumi-install.txt'
$version = (Get-Content (Join-Path $src 'version.txt') -ErrorAction SilentlyContinue | Select-Object -First 1)
if (-not $version) { $version = 'unknown' }

if (Get-Process yarumi -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path.StartsWith($InstallDir, 'OrdinalIgnoreCase') }) {
    throw 'Yarumi is running from the install folder; close it first.'
}
if (Test-Path $InstallDir) {
    # Replace only an earlier Yarumi install (it has the marker file) or an empty folder; never unknown data.
    $hasMarker = Test-Path (Join-Path $InstallDir $marker)
    $isEmpty = -not (Get-ChildItem -Force $InstallDir | Select-Object -First 1)
    if (-not ($hasMarker -or $isEmpty)) { throw "$InstallDir exists and is not a Yarumi install; choose another -InstallDir." }
    Remove-Item -Recurse -Force $InstallDir
}
New-Item -ItemType Directory -Force $InstallDir | Out-Null
Get-ChildItem -Force $src | Where-Object { $_.Name -ne 'install.ps1' } | Copy-Item -Destination $InstallDir -Recurse
"Yarumi $version installed $(Get-Date -Format s) from $src" | Set-Content -Encoding utf8 (Join-Path $InstallDir $marker)

$target = Join-Path $InstallDir 'yarumi.exe'
if (-not $NoShellIntegration) {
    $lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'Yarumi.lnk'
    $shell = New-Object -ComObject WScript.Shell
    $s = $shell.CreateShortcut($lnk)
    $s.TargetPath = $target
    $s.WorkingDirectory = $InstallDir
    $s.Description = 'Yarumi video editor'
    $s.Save()
    $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Yarumi'
    New-Item -Force $key | Out-Null
    $size = [int]((Get-ChildItem -Recurse -File $InstallDir | Measure-Object Length -Sum).Sum / 1KB)
    $values = @{
        DisplayName     = 'Yarumi'
        DisplayVersion  = $version
        InstallLocation = $InstallDir
        DisplayIcon     = $target
        UninstallString = "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$InstallDir\uninstall.ps1`""
    }
    foreach ($k in $values.Keys) { Set-ItemProperty -Path $key -Name $k -Value $values[$k] }
    foreach ($k in 'NoModify', 'NoRepair') { Set-ItemProperty -Path $key -Name $k -Value 1 -Type DWord }
    Set-ItemProperty -Path $key -Name EstimatedSize -Value $size -Type DWord
    Write-Host "Start menu shortcut: $lnk"
}
Write-Host "Installed Yarumi $version to $InstallDir"
