# Removes the stak that runs this, whose path is in STAK_EXE and process id in
# STAK_PID. See uninstall.rs.
$ErrorActionPreference = "Stop"
$exe = $env:STAK_EXE
$dir = [IO.Path]::GetDirectoryName($exe)

# Windows won't delete a running program but will rename it. The names match
# the ones install.ps1 uses when it upgrades a running stak.
Move-Item -LiteralPath $exe -Destination (Join-Path $dir ("stak-" + [Guid]::NewGuid() + ".old"))

# A folder with anything else in it isn't only stak's, so it stays on the PATH.
$others = Get-ChildItem -LiteralPath $dir -Force | Where-Object { $_.Name -notlike "stak-*.old" }
if (-not $others) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey("Environment")
    try {
        $path = [string]$key.GetValue("Path", "", "DoNotExpandEnvironmentNames")
        $entries = @($path -split ";" | Where-Object { $_ })
        $kept = @($entries | Where-Object {
            [Environment]::ExpandEnvironmentVariables($_).TrimEnd("\") -ne $dir.TrimEnd("\")
        })
        if ($kept.Count -ne $entries.Count) {
            $key.SetValue("Path", ($kept -join ";"), "ExpandString")
            # Changing any variable this way tells Windows to reload them all.
            $dummy = "stak-" + [Guid]::NewGuid()
            [Environment]::SetEnvironmentVariable($dummy, "1", "User")
            [Environment]::SetEnvironmentVariable($dummy, $null, "User")
        }
    } finally {
        $key.Close()
    }
}

# Delete the renamed program once it exits, then its folder if that is empty.
$env:STAK_DIR = $dir
$env:STAK_CLEANUP = @'
Wait-Process -Id $env:STAK_PID -ErrorAction SilentlyContinue
Get-ChildItem -LiteralPath $env:STAK_DIR -Filter "stak-*.old" | Remove-Item -Force -ErrorAction SilentlyContinue
if (-not (Get-ChildItem -LiteralPath $env:STAK_DIR -Force)) { Remove-Item -LiteralPath $env:STAK_DIR }
'@
Start-Process powershell.exe -WindowStyle Hidden -WorkingDirectory ([IO.Path]::GetTempPath()) `
    -ArgumentList "-NoProfile", "-Command", 'Invoke-Expression $env:STAK_CLEANUP'
