# Runs install.ps1 the way users do, with downloads served from a local folder,
# then `stak uninstall`. It changes the user's PATH, so it is meant for CI.
param([Parameter(Mandatory)] [string] $Dist)

$ErrorActionPreference = "Stop"
$script = [IO.File]::ReadAllText((Join-Path $PSScriptRoot "../install.ps1"))
$Dist = (Resolve-Path $Dist).Path
$work = Join-Path $env:RUNNER_TEMP ("stak test " + [Guid]::NewGuid())
$env:STAK_INSTALL = Join-Path $work "bin"
$env:STAK_DATA = Join-Path $work "data"
$env:STAK_CONFIG = Join-Path $work "config"
$exe = Join-Path $env:STAK_INSTALL "stak.exe"
$badChecksum = $false
$urls = New-Object Collections.ArrayList

# A function takes precedence over the cmdlet of the same name.
function Invoke-WebRequest([switch] $UseBasicParsing, [string] $Uri, [string] $OutFile) {
    [void]$urls.Add($Uri)
    if ($badChecksum -and $Uri -like "*.sha256") {
        Set-Content -LiteralPath $OutFile "0000  bad"
    } else {
        Copy-Item -LiteralPath (Join-Path $Dist ($Uri -split "/")[-1]) -Destination $OutFile
    }
}
function Assert($condition, $what) {
    if (-not $condition) { throw "FAILED: $what" }
    Write-Host "ok: $what"
}
function Get-PathCount {
    $entries = [Environment]::GetEnvironmentVariable("Path", "User") -split ";"
    @($entries | Where-Object { $_ -eq $env:STAK_INSTALL }).Count
}

$script | Invoke-Expression
& $exe --version
Assert ($LASTEXITCODE -eq 0) "installs a stak that runs"
Assert ($urls[0] -like "*/releases/latest/download/*") "downloads the latest version by default"
Assert ((Get-Command stak).Source -eq $exe) "stak is on this session's PATH"

# A copy of cmd under stak's name stands in for a stak that is running.
Copy-Item $env:ComSpec $exe -Force
$running = Start-Process $exe "/c ping -n 60 127.0.0.1" -PassThru -WindowStyle Hidden
try {
    $env:STAK_VERSION = "0.1.0"
    $script | Invoke-Expression
    Assert (-not $running.HasExited) "the old stak was still running during the upgrade"
} finally {
    Stop-Process -Id $running.Id -ErrorAction SilentlyContinue
    $running.WaitForExit()
}
& $exe --version
Assert ($LASTEXITCODE -eq 0) "upgrades while stak is running"
Assert ($urls[-1] -like "*/releases/download/v0.1.0/*") "downloads the version asked for"

$before = (Get-Item $exe).LastWriteTimeUtc
$badChecksum = $true
$message = ""
try { $script | Invoke-Expression } catch { $message = "$_" }
Assert ($message -like "checksum mismatch*") "refuses a bad checksum"
Assert ((Get-Item $exe).LastWriteTimeUtc -eq $before) "a failed install keeps the old stak"

$badChecksum = $false
$script | Invoke-Expression
Assert (-not (Get-ChildItem $env:STAK_INSTALL -Filter *.old)) "the next install cleans up the old stak"
Assert ((Get-PathCount) -eq 1) "adds itself to the user's PATH once"

& $exe uninstall -y
Assert ($LASTEXITCODE -eq 0) "uninstalls"
Assert (-not (Test-Path $exe)) "the program is gone"
Assert ((Get-PathCount) -eq 0) "uninstalling takes it off the user's PATH"
# A background process deletes the folder once stak has exited.
for ($i = 0; $i -lt 60 -and (Test-Path $env:STAK_INSTALL); $i++) { Start-Sleep -Milliseconds 500 }
Assert (-not (Test-Path $env:STAK_INSTALL)) "uninstalling deletes its empty folder"
