# SPDX-License-Identifier: MPL-2.0

param(
    [ValidateSet("Prepare", "Probe", "GatewayProbe", "SearchProbe", "SaveProbe", "BackupProbe", "Inspect", "LaunchNoProfile", "LaunchKnownRoot", "Grep")]
    [string]$Action = "Probe",
    [string]$Root = "",
    [string]$ProbeExe = "target\debug\examples\directory_roots_probe.exe",
    [string]$GatewayProbeExe = "target\debug\examples\directory_gateway_probe.exe",
    [string]$SearchProbeExe = "target\debug\examples\directory_search_gateway_probe.exe",
    [string]$SaveProbeExe = "target\debug\examples\directory_save_probe.exe",
    [string]$StoreExe = "target\debug\koru-store-server.exe",
    [string]$AppExe = "target\debug\koru.exe",
    [string[]]$Needle = @(),
    [string[]]$Path = @()
)

# The hands of docs/features/directory-workspaces/VERIFICATION.md. Only this
# checkout's target/directory-roots-acceptance tree is writable. The native
# examples create disposable fixtures; no existing Store, working folder, account,
# registry registration or installed executable is copied, modified or stopped.
# ASCII source for Windows PowerShell 5.1; Unicode fixtures are built from code
# points. UI launch records are always pending until a person checks the result.
$ErrorActionPreference = "Stop"
if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) {
    throw "This physical acceptance harness is Windows-only; native follow-up has separate verification"
}
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot "..\.."))
$base = [IO.Path]::GetFullPath((Join-Path $repo "target\directory-roots-acceptance"))
$utf8 = New-Object System.Text.UTF8Encoding($false)

function Assert-Within([string]$Candidate, [string]$Parent) {
    $full = [IO.Path]::GetFullPath($Candidate)
    $prefix = $Parent.TrimEnd('\', '/') + [IO.Path]::DirectorySeparatorChar
    if (-not $full.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Refusing a path outside the isolated acceptance directory: $full"
    }
    return $full
}

function Assert-NoReparseAncestors([string]$Candidate) {
    $current = [IO.Path]::GetFullPath($Candidate)
    while ($current -and $current.Length -ge $repo.Length) {
        if (Test-Path -LiteralPath $current) {
            $item = Get-Item -LiteralPath $current -Force
            if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
                throw "An acceptance root or evidence ancestor is a link: $current"
            }
        }
        if ($current -eq $repo) { break }
        $current = [IO.Path]::GetDirectoryName($current)
    }
}

if ($Root -eq "") {
    if ($Action -notin @("Prepare", "Probe", "GatewayProbe", "SearchProbe", "SaveProbe")) {
        throw "$Action needs -Root <an earlier acceptance run directory>"
    }
    $unicode = [string][char]0x03B1 + [char]0x65E5
    $name = "run {0} {1} {2}" -f (Get-Date -Format "yyyyMMdd-HHmmss"), $unicode, ([guid]::NewGuid().ToString("N").Substring(0, 8))
    $Root = Join-Path $base $name
}
$Root = Assert-Within $Root $base
Assert-NoReparseAncestors $Root
$receipt = Join-Path $Root "acceptance-root.json"
$evidence = Join-Path $Root "evidence"
$files = Join-Path $Root "files"
$state = Join-Path $Root "state"

function Write-Json([string]$Destination, $Value) {
    $destination = Assert-Within $Destination $Root
    Assert-NoReparseAncestors $destination
    [IO.File]::WriteAllText($destination, ($Value | ConvertTo-Json -Depth 12), $utf8)
}

function Record-Result([string]$Name, [string]$Status, $Details) {
    $stamp = Get-Date -Format "yyyyMMdd-HHmmss-fff"
    $destination = Join-Path $evidence ("{0}-{1}-{2}.json" -f $stamp, $Name, ([guid]::NewGuid().ToString("N").Substring(0, 6)))
    Write-Json $destination ([ordered]@{
        name = $Name
        status = $Status
        at_utc = [DateTime]::UtcNow.ToString("o")
        details = $Details
    })
    Write-Output "${Name}: $Status ($destination)"
}

function Prepare-Root {
    if (Test-Path -LiteralPath $Root) {
        throw "Prepare requires a fresh directory; nothing was reused: $Root"
    }
    [IO.Directory]::CreateDirectory($evidence) | Out-Null
    [IO.Directory]::CreateDirectory($state) | Out-Null
    Write-Json $receipt ([ordered]@{
        format_version = 1
        repository = $repo
        root = $Root
        created_utc = [DateTime]::UtcNow.ToString("o")
        working_root = $files
        isolated_state = $state
        procedures = [ordered]@{
            D1 = "Pending UI launch/attachment; native probes are separate evidence"
            D2 = "Pending save/error/race and editor measurements"
            D3 = "Pending installed integration ownership"
            D4 = "Pending real cloud placeholder checks"
            D5 = "Pending external search/MCP/sync/export isolation"
            D6 = "Pending recycling and partial failures"
        }
    })
    Write-Output "Prepared isolated acceptance root: $Root"
}

function Read-Receipt {
    if (-not (Test-Path -LiteralPath $receipt -PathType Leaf)) {
        throw "No acceptance receipt in $Root; use Prepare or Probe with a fresh root"
    }
    $saved = Get-Content -LiteralPath $receipt -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($saved.format_version -ne 1 -or $saved.repository -ne $repo -or $saved.root -ne $Root) {
        throw "The acceptance receipt does not belong to this checkout and run"
    }
    Assert-NoReparseAncestors $evidence
    Assert-NoReparseAncestors $state
}

function Built-Executable([string]$Executable) {
    if (-not [IO.Path]::IsPathRooted($Executable)) { $Executable = Join-Path $repo $Executable }
    $resolved = Assert-Within $Executable (Join-Path $repo "target")
    Assert-NoReparseAncestors $resolved
    if (-not (Test-Path -LiteralPath $resolved -PathType Leaf)) {
        throw "Build the requested executable first: $resolved"
    }
    return $resolved
}

function Invoke-NativeProbe([string]$Name, [string]$Executable, [string[]]$Arguments) {
    $previous = $ErrorActionPreference
    try {
        # Capture native stderr as evidence without making a PowerShell
        # ErrorRecord the only evidence of an executable's nonzero exit.
        $ErrorActionPreference = "Continue"
        $output = @(& $Executable @Arguments 2>&1 | ForEach-Object { "$_" })
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $previous
    }
    $status = if ($code -eq 0) { "Passed" } else { "Failed" }
    Record-Result $Name $status ([ordered]@{ executable = $Executable; arguments = $Arguments; exit_code = $code; output = $output })
    $output | ForEach-Object { Write-Output $_ }
    if ($code -ne 0) { throw "$Name failed with exit code $code; fixtures and evidence were retained" }
}

if ($Action -eq "Prepare") { Prepare-Root; exit 0 }
if ($Action -in @("Probe", "GatewayProbe", "SearchProbe", "SaveProbe") -and -not (Test-Path -LiteralPath $Root)) { Prepare-Root }
Read-Receipt

switch ($Action) {
    "SearchProbe" {
        $probe = Built-Executable $SearchProbeExe
        $backend = Assert-Within (Join-Path $Root "search-backend") $Root
        Assert-NoReparseAncestors $backend
        if (Test-Path -LiteralPath $backend) { throw "SearchProbe needs fresh backend state; use a new acceptance run" }
        Invoke-NativeProbe "D4-D5-local-search" $probe @($backend)
        Write-Output "Local indexing, scope/isolation and 10,000-file journey passed. Real cloud-provider and desktop interaction remain pending."
    }
    "SaveProbe" {
        $probe = Built-Executable $SaveProbeExe
        $working = Assert-Within (Join-Path $Root "save-files") $Root
        Assert-NoReparseAncestors $working
        if (Test-Path -LiteralPath $working) { throw "SaveProbe needs fresh fixtures; use a new acceptance run" }
        Invoke-NativeProbe "D2-native-save-copy" $probe @($working)
        Write-Output "Native save/copy and process-exit recovery passed. GUI and power-loss durability remain separate checks."
    }
    "BackupProbe" {
        $store = Built-Executable $StoreExe
        $python = @(Get-Command python -CommandType Application -ErrorAction Stop)[0].Source
        Invoke-NativeProbe "D5-backup-isolation" $python @((Join-Path $repo "scripts\dev\directory-backup-probe.py"), "--run", $Root, "--store-exe", $store)
    }
    "GatewayProbe" {
        $probe = Built-Executable $GatewayProbeExe
        $backend = Assert-Within (Join-Path $Root "gateway-backend") $Root
        Assert-NoReparseAncestors $backend
        if (Test-Path -LiteralPath $backend) { throw "GatewayProbe needs fresh backend state; use a new acceptance run" }
        # The example owns only this new subtree. It hosts a disposable embedded
        # Store and calls the production gateway router in process: no listeners,
        # Agent, user profile copies, registry changes, or UI-state reuse.
        Invoke-NativeProbe "D1-D5-backend-gateway" $probe @($backend)
        Write-Output "Backend HTTP journey passed. UI, Agent admission handshake, and installed integration remain pending."
    }
    "Probe" {
        $probe = Built-Executable $ProbeExe
        if (Test-Path -LiteralPath $files) { throw "Probe needs a fresh working root; use a new acceptance run" }
        Invoke-NativeProbe "D1-native-files" $probe @($files)
        $outside = Join-Path $Root "outside-folder"
        $linked = Join-Path $files "linked-folder"
        $alias = Join-Path $Root "root-alias"
        foreach ($new in @($outside, $linked, $alias)) {
            if (Test-Path -LiteralPath $new) { throw "Refusing an existing junction fixture: $new" }
            Assert-Within $new $Root | Out-Null
        }
        [IO.Directory]::CreateDirectory($outside) | Out-Null
        [IO.File]::WriteAllText((Join-Path $outside "sentinel.txt"), "DIRECTORY_OUTSIDE_SENTINEL", $utf8)
        # Native PowerShell only. These two links target this run's own fixtures;
        # neither the target nor the link is moved or deleted by the harness.
        New-Item -ItemType Junction -Path $linked -Target $outside | Out-Null
        New-Item -ItemType Junction -Path $alias -Target $files | Out-Null
        Invoke-NativeProbe "D1-junctions-and-aliases" $probe @("--inspect-existing", $files)
        Write-Output "Native probes passed. D1 UI and D5 external isolation remain pending; see VERIFICATION.md."
    }
    "Inspect" {
        Get-Content -LiteralPath $receipt -Raw -Encoding UTF8
        Get-ChildItem -LiteralPath $evidence -File | ForEach-Object { Get-Content -LiteralPath $_.FullName -Raw -Encoding UTF8 }
    }
    { $_ -in @("LaunchNoProfile", "LaunchKnownRoot") } {
        $app = Built-Executable $AppExe
        if (-not (Test-Path -LiteralPath $files -PathType Container)) { throw "Run Probe before launching a fixture" }
        if ($Action -eq "LaunchNoProfile") {
            if (@(Get-ChildItem -LiteralPath $state -Force).Count -ne 0) {
                throw "No-profile launch requires untouched state; use a new acceptance run"
            }
            $target = $files
        } else {
            $target = Join-Path $files "sub"
            Write-Output "Known-root expectation requires prior attachment in this isolated state. No attachment is inferred here."
        }
        # Paths are absolute, have no trailing separator or embedded quotes,
        # and are passed directly to the executable (never through a shell).
        $arguments = @("--root", ('"{0}"' -f $state), ('"{0}"' -f $target))
        $process = Start-Process -FilePath $app -ArgumentList $arguments -WorkingDirectory $repo -WindowStyle Hidden -PassThru
        Record-Result ("D1-" + $Action) "Pending manual observation" ([ordered]@{
            executable = $app; arguments = $arguments; process_id = $process.Id
            expected = if ($Action -eq "LaunchNoProfile") { "NeedsProfile onboarding; retain pending path until ordinary workspace creation succeeds" } else { "Open the already attached workspace; subfolder lookup must not create a duplicate root" }
        })
    }
    "Grep" {
        if ($Needle.Count -eq 0 -or $Path.Count -eq 0) { throw "Grep needs -Needle and explicit -Path evidence files" }
        $hits = @()
        foreach ($candidate in $Path) {
            $candidate = Assert-Within $candidate $evidence
            Assert-NoReparseAncestors $candidate
            if (-not (Test-Path -LiteralPath $candidate -PathType Leaf)) { throw "Not an evidence file: $candidate" }
            foreach ($sentinel in $Needle) {
                foreach ($found in @(Select-String -LiteralPath $candidate -SimpleMatch -Pattern $sentinel -CaseSensitive)) {
                    $hits += [ordered]@{ file = $candidate; line = $found.LineNumber; sentinel = $sentinel }
                }
            }
        }
        $status = if ($hits.Count -eq 0) { "No sentinel matches in supplied evidence" } else { "Failed: sentinel matches" }
        Record-Result "D5-sentinel-scan" $status ([ordered]@{ files = $Path; needles = $Needle; hits = $hits })
        if ($hits.Count -gt 0) { exit 1 }
    }
}
