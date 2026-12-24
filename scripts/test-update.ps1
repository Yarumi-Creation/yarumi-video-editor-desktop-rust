# Updates an installed Yarumi through its own buttons, from a package served on this computer.
#   .\scripts\test-update.ps1 -Dir <folder of a Yarumi install> -Package dist\yarumi-<v>-windows-x64.zip
# It opens the real window and writes the user's Yarumi settings: back settings.json up first.
param([Parameter(Mandatory)][string]$Dir, [Parameter(Mandatory)][string]$Package)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes

function Get-Yarumi { Get-Process yarumi -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq (Join-Path $Dir 'yarumi.exe') } }

function Invoke-Button([string]$name, [int]$seconds) {
    $deadline = (Get-Date).AddSeconds($seconds)
    $what = New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty), $name
    while ((Get-Date) -lt $deadline) {
        $p = Get-Yarumi
        if ($p -and $p.MainWindowHandle -ne 0) {
            $window = [Windows.Automation.AutomationElement]::FromHandle($p.MainWindowHandle)
            $button = $window.FindFirst([Windows.Automation.TreeScope]::Descendants, $what)
            if ($button -and $button.Current.IsEnabled) {
                $button.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
                Write-Host "pressed '$name'"
                return
            }
        }
        Start-Sleep -Milliseconds 300
    }
    throw "no '$name' button after $seconds s"
}

$marker = Join-Path $Dir 'yarumi-install.txt'
$before = (Get-Item $marker).LastWriteTimeUtc
$server = Start-Process python -ArgumentList "`"$PSScriptRoot\fake-release.py`"", '9.0.0', "`"$Package`"" -PassThru -WindowStyle Hidden
$log = Join-Path ([IO.Path]::GetTempPath()) 'yarumi-update-test.log'
try {
    $env:YARUMI_REPO_URL = 'http://127.0.0.1:8765'
    # Yarumi asks once, at startup, so the server must be there first.
    $deadline = (Get-Date).AddSeconds(60)
    while ($true) {
        try { Invoke-WebRequest "$env:YARUMI_REPO_URL/releases/latest" -UseBasicParsing | Out-Null; break }
        catch { if ((Get-Date) -gt $deadline) { throw 'the test server did not start' }; Start-Sleep -Milliseconds 300 }
    }
    $old = Start-Process (Join-Path $Dir 'yarumi.exe') -WorkingDirectory $Dir -PassThru -RedirectStandardOutput $log
    Invoke-Button 'Update now' 60
    Invoke-Button 'Restart to update' 120
    if (-not $old.WaitForExit(30000)) { throw 'Yarumi did not close' }
    $deadline = (Get-Date).AddSeconds(120)
    while (-not (Get-Yarumi) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 300 }
    if (-not (Get-Yarumi)) { throw 'Yarumi did not open again' }
    if ((Get-Item $marker).LastWriteTimeUtc -le $before) { throw 'the install was not replaced' }
    Write-Host 'Updated and opened again'
} catch {
    Get-Content $log -ErrorAction SilentlyContinue | Write-Host
    throw
} finally {
    Remove-Item Env:YARUMI_REPO_URL
    Get-Yarumi | Stop-Process -Confirm:$false
    Stop-Process -Id $server.Id -Confirm:$false
}
