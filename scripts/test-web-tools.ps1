# Starts the programs shipped for "From the web..." in a Yarumi folder, without any others on PATH.
param([Parameter(Mandatory)][string]$Dir)
$ErrorActionPreference = 'Stop'
$savedPath = $env:PATH
try {
    $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
    foreach ($t in @('yt-dlp', '--version'), @('deno', '--version'), @('ffmpeg', '-version'), @('ffprobe', '-version')) {
        # All of the output: with Select-Object -First the program may still be running afterwards.
        $says = @(& (Join-Path $Dir "$($t[0]).exe") $t[1])[0]
        if (-not $says) { throw "$($t[0]) does not start" }
        Write-Host "$($t[0]): $says"
    }
} finally {
    $env:PATH = $savedPath
}
