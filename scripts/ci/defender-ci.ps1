# SPDX-License-Identifier: MPL-2.0

# Add Windows Defender exclusions on GitHub-hosted Windows runners so real-time
# scanning does not inspect every .rlib, .obj, .pdb, .exe and test binary written
# during CI or release builds.
#
# ASCII ONLY (PowerShell 5.1 BOM-less parsing rule).
#
# Reuses scripts/setup/defender-exclusions.ps1 -IncludeProcesses and adds the
# CI-specific temp and rustup locations. Fails soft if Defender cmdlets are
# absent or the runner is not elevated so an image change never breaks a build.

$ErrorActionPreference = "Continue"

if (-not (Get-Command Add-MpPreference -ErrorAction SilentlyContinue)) {
    Write-Host "Windows Defender cmdlets unavailable; skipping exclusions."
    exit 0
}

$id = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = New-Object Security.Principal.WindowsPrincipal($id)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Write-Host "Runner shell is not elevated; skipping Defender exclusions."
    exit 0
}

$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$setupScript = Join-Path $repo "scripts\setup\defender-exclusions.ps1"
if (Test-Path $setupScript) {
    & $setupScript -IncludeProcesses
}

$extraPaths = @(
    $env:RUNNER_TEMP,
    $env:RUSTUP_HOME,
    (Join-Path $env:USERPROFILE ".rustup")
) | Where-Object { $_ } | Select-Object -Unique

foreach ($path in $extraPaths) {
    try {
        Add-MpPreference -ExclusionPath $path -ErrorAction Stop
        Write-Host "  ok   $path"
    } catch {
        Write-Host "  skip $path ($($_.Exception.Message))"
    }
}

exit 0
