# Installs stak on Windows from a GitHub release:
#
#   irm https://raw.githubusercontent.com/Ogwenya/stak/main/install.ps1 | iex
#
# Set these first to change what it does:
#   $env:STAK_VERSION = "v0.1.0"      a specific version instead of the latest
#   $env:STAK_INSTALL = "C:\tools"    another folder
#
# It runs inside the user's own session, so everything is in one block to keep
# its variables out of that session, and it throws instead of calling exit,
# which would close the window.
& {
    $ErrorActionPreference = "Stop"
    # Drawing the progress bar makes downloads very slow in Windows PowerShell.
    $ProgressPreference = "SilentlyContinue"

    $repo = "Ogwenya/stak"

    # On ARM, Windows 11 runs the x86_64 build through emulation.
    if (-not [Environment]::Is64BitOperatingSystem) {
        throw "stak needs 64-bit Windows"
    }
    $archive = "stak-x86_64-pc-windows-msvc.zip"

    $version = $env:STAK_VERSION
    if (-not $version) { $version = "latest" }
    if ($version -eq "latest") {
        $url = "https://github.com/$repo/releases/latest/download/$archive"
    } else {
        if ($version -notlike "v*") { $version = "v$version" }
        $url = "https://github.com/$repo/releases/download/$version/$archive"
    }

    $dir = $env:STAK_INSTALL
    if (-not $dir) { $dir = Join-Path $env:LOCALAPPDATA "Programs\stak" }
    $dir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($dir)
    $exe = Join-Path $dir "stak.exe"

    $tmp = Join-Path ([IO.Path]::GetTempPath()) ("stak-" + [Guid]::NewGuid())
    New-Item -ItemType Directory -Path $tmp | Out-Null
    try {
        Write-Host "Downloading stak ($version)..."
        $zip = Join-Path $tmp $archive
        foreach ($file in @(@($url, $zip), @("$url.sha256", "$zip.sha256"))) {
            try {
                Invoke-WebRequest -UseBasicParsing -Uri $file[0] -OutFile $file[1]
            } catch {
                throw "could not download $($file[0]): $($_.Exception.Message)"
            }
        }

        $expected = ([IO.File]::ReadAllText("$zip.sha256").Trim() -split "\s+")[0]
        $sha256 = [Security.Cryptography.SHA256]::Create()
        $hash = $sha256.ComputeHash([IO.File]::ReadAllBytes($zip))
        $actual = [BitConverter]::ToString($hash).Replace("-", "")
        if ($expected -ne $actual) {
            throw "checksum mismatch for $archive (expected $expected, got $actual)"
        }

        Expand-Archive -LiteralPath $zip -DestinationPath $tmp
        New-Item -ItemType Directory -Force -Path $dir | Out-Null

        # Windows won't overwrite a running program but will rename it, so move
        # the old one aside. If it is running, the next install deletes it.
        $old = Join-Path $dir ("stak-" + [Guid]::NewGuid() + ".old")
        $upgrading = Test-Path -LiteralPath $exe
        if ($upgrading) { Move-Item -LiteralPath $exe -Destination $old }
        try {
            Move-Item -LiteralPath (Join-Path $tmp "stak.exe") -Destination $exe
        } catch {
            if ($upgrading) { Move-Item -LiteralPath $old -Destination $exe }
            throw
        }
        Get-ChildItem -LiteralPath $dir -Filter "stak-*.old" |
            Remove-Item -Force -ErrorAction SilentlyContinue
    } finally {
        Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
    }
    Write-Host "Installed stak to $exe"

    # Edit the user's PATH in the registry: [Environment] would expand entries
    # such as %USERPROFILE% and save them that way.
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey("Environment")
    try {
        $path = [string]$key.GetValue("Path", "", "DoNotExpandEnvironmentNames")
        $entries = @($path -split ";" | Where-Object { $_ })
        $expanded = $entries | ForEach-Object { [Environment]::ExpandEnvironmentVariables($_).TrimEnd("\") }
        if ($expanded -notcontains $dir.TrimEnd("\")) {
            $key.SetValue("Path", (($entries + $dir) -join ";"), "ExpandString")
            # Changing any variable this way tells Windows to reload them all.
            $dummy = "stak-" + [Guid]::NewGuid()
            [Environment]::SetEnvironmentVariable($dummy, "1", "User")
            [Environment]::SetEnvironmentVariable($dummy, $null, "User")
            Write-Host "Added $dir to your PATH. Other open terminals need a restart to see it."
        }
    } finally {
        $key.Close()
    }
    if (($env:Path -split ";" | ForEach-Object { $_.TrimEnd("\") }) -notcontains $dir.TrimEnd("\")) {
        $env:Path = "$env:Path;$dir"
    }

    $found = Get-Command stak -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($found -and $found.Source -ne $exe) {
        Write-Host "Note: 'stak' currently runs $($found.Source), which comes first on your PATH."
    }
    if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
        Write-Host "stak needs git 2.30 or newer, which isn't installed."
    }
}
