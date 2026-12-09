# Removes the Yarumi install this script sits in: its Start menu shortcut, its Settings -> Apps entry and
# the install folder. Your projects and settings (%APPDATA%\Yarumi) are kept.
$ErrorActionPreference = 'Stop'
$dir = [IO.Path]::GetFullPath($PSScriptRoot).TrimEnd('\')
if (-not (Test-Path (Join-Path $dir 'yarumi-install.txt'))) {
    throw "$dir is not an installed Yarumi folder (no yarumi-install.txt); nothing removed."
}
if (Get-Process yarumi -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path.StartsWith($dir, 'OrdinalIgnoreCase') }) {
    throw 'Yarumi is running; close it first.'
}
# Shell integration only if it points at this install.
$lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'Yarumi.lnk'
if (Test-Path $lnk) {
    $t = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk).TargetPath
    if ($t -and $t.StartsWith($dir, 'OrdinalIgnoreCase')) { Remove-Item -Force $lnk }
}
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Yarumi'
if ((Test-Path $key) -and ((Get-ItemProperty $key).InstallLocation -eq $dir)) { Remove-Item -Recurse -Force $key }
Set-Location $env:TEMP
Remove-Item -Recurse -Force $dir
Write-Host "Removed $dir (projects and settings in $env:APPDATA\Yarumi were kept)"
