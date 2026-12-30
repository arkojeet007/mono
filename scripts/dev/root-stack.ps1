# SPDX-License-Identifier: MPL-2.0

param(
    [ValidateSet("Start", "Stop", "Open")]
    [string]$Action = "Start",

    [AllowEmptyString()]
    [string]$Root = "",

    [ValidateSet("root", "root-offline", "root-open", "root-stop", "mcp-add")]
    [string]$LauncherCommand,
    [switch]$RegisterMcp,
    [switch]$ValidateOnly
)

# The shipped launcher deliberately does NOT mirror this script, and nobody
# should later "align" the two. What is below - start the Agent, wait for its
# supervised API Gateway, then ask that Agent to launch Koru - belongs in
# koru.exe, and
# it is already there: it dials the Agent, spawns one beside itself if nothing
# answers, waits a bounded three seconds, and degrades rather than dying. A
# package's koru.bat is four lines that hand the arguments to koru.exe and get
# out of the way.
#
# This one is orchestration in PowerShell precisely because it can be:
# $LASTEXITCODE says what happened and Start-Process can hide a
# console-subsystem debug binary. cmd.exe has neither, so the same shape written
# as a .bat would be a fixed sleep and a hope. It is a development tool for
# running an isolated stack on one root, not a preview of how Koru starts for a
# user.
#
# ASCII only, like every .ps1 here: Windows PowerShell 5.1 reads a BOM-less file
# as ANSI, and a UTF-8 dash arrives as three cp1252 characters, one of which is a
# curly quote that silently opens a string.
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot 'mcp-registration.ps1')

# Parse before dotenv imports, setup, stopping processes, or resolving a root.
# A leading dash is always an option; use .\--mcp for a literal directory.
try {
    $mcpName = 'koru'
    # Several paths are several roots, side by side (`koru.bat root A B`).
    $roots = New-Object System.Collections.Generic.List[string]
    if ($LauncherCommand) {
        if ($LauncherCommand -eq 'root-offline' -and [int]$env:ROOT_COMMAND_COUNT -ne 0) {
            throw 'root-offline takes no arguments.'
        }
        $pathSeen = $false
        $flagSeen = $false
        for ($index = 0; $index -lt [int]$env:ROOT_COMMAND_COUNT; $index++) {
            $value = [Environment]::GetEnvironmentVariable("ROOT_COMMAND_ARG_$index", 'Process')
            if ([string]::IsNullOrWhiteSpace($value)) { throw "${LauncherCommand}: empty argument." }
            if ($LauncherCommand -eq 'root' -and $value -eq '--mcp') {
                if ($flagSeen) { throw 'root: --mcp was supplied more than once.' }
                $RegisterMcp = $true
                $flagSeen = $true
            } elseif ($value.StartsWith('-')) {
                throw "${LauncherCommand}: unknown option '$value'."
            } elseif ($LauncherCommand -eq 'mcp-add') {
                if ($pathSeen) { throw 'mcp-add: takes at most one name.' }
                $mcpName = $value
                $pathSeen = $true
            } else {
                $roots.Add($value)
            }
        }
        if ($roots.Count -gt 0) { $Root = $roots[0] }
        # One registration name per checkout, so it can point at one root.
        if ($RegisterMcp -and $roots.Count -gt 1) { throw 'root: --mcp registers one root; give it one path.' }
        switch ($LauncherCommand) {
            'root-open' { $Action = 'Open' }
            'root-stop' { $Action = 'Stop' }
            'mcp-add' { Assert-McpName $mcpName }
        }
    }
    if ($RegisterMcp -and $Action -ne 'Start') { throw '--RegisterMcp requires Start.' }
} catch {
    [Console]::Error.WriteLine("koru: $($_.Exception.Message)")
    exit 2
}
if ($ValidateOnly) { exit 0 }

# **Several roots: one at a time, each in its own process.** The first `root`
# builds and starts; every later one is `root-open`, which starts a stopped root
# from the binaries just built without stopping the one before it (a second
# `root` would rebuild, and on Windows that stops every root in this checkout).
# A child per root because a root's own .env.local is imported into the process
# environment, where the shell's values win - so a second root sharing this
# process would quietly take the first root's settings. Each child gets its one
# path through the same environment transport koru.bat uses.
if ($roots.Count -gt 1) {
    for ($index = 0; $index -lt $roots.Count; $index++) {
        $verb = $LauncherCommand
        if ($verb -eq 'root' -and $index -gt 0) { $verb = 'root-open' }
        [Environment]::SetEnvironmentVariable('ROOT_COMMAND_COUNT', '1', 'Process')
        [Environment]::SetEnvironmentVariable('ROOT_COMMAND_ARG_0', $roots[$index], 'Process')
        & powershell -NoProfile -ExecutionPolicy Bypass -File $PSCommandPath -LauncherCommand $verb
        if ($LASTEXITCODE -ne 0) {
            [Console]::Error.WriteLine("koru: ${verb} $($roots[$index]) failed; the roots after it were left as they were.")
            exit $LASTEXITCODE
        }
    }
    exit 0
}

function Get-FileSha256([string] $Path) {
    # Compute SHA-256 directly through .NET rather than `Get-FileHash`:
    # koru.bat runs Windows PowerShell 5.1, which cannot load PowerShell 7's
    # Microsoft.PowerShell.Utility module when launched from a `pwsh` shell.
    $sha = [System.Security.Cryptography.SHA256]::Create()
    $stream = [IO.File]::Open(
        $Path,
        [IO.FileMode]::Open,
        [IO.FileAccess]::Read,
        ([IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete)
    )
    try {
        return ([BitConverter]::ToString($sha.ComputeHash($stream))).Replace('-', '')
    } finally {
        $stream.Dispose()
        $sha.Dispose()
    }
}

function Install-BotSessionHelper([string] $Source, [string] $Directory) {
    $target = Join-Path $Directory 'koru-bot-session.exe'
    # A live connection can keep its previous image mapped across rebuilds.
    # Retire only our own backups, retrying locked ones on the next launch.
    foreach ($file in Get-ChildItem -LiteralPath $Directory -File -Filter 'koru-bot-session.exe.*.old') {
        if ($file.Name -cmatch '\Akoru-bot-session\.exe\.[a-f0-9]{32}\.old\z') {
            Remove-Item -LiteralPath $file.FullName -ErrorAction SilentlyContinue
        }
    }
    $installed = Test-Path -LiteralPath $target -PathType Leaf
    if ($installed -and (Get-FileSha256 $Source) -eq (Get-FileSha256 $target)) {
        return
    }
    # Windows denies in-place writes to a running executable. Publish the
    # complete new image by name and let existing connections keep the old one.
    $prefix = "$target.$([Guid]::NewGuid().ToString('N'))"
    $staged = "$prefix.new"
    try {
        [IO.File]::Copy($Source, $staged)
        if ($installed) {
            [IO.File]::Replace($staged, $target, "$prefix.old")
            Remove-Item -LiteralPath "$prefix.old" -ErrorAction SilentlyContinue
        } else {
            [IO.File]::Move($staged, $target)
        }
    } finally {
        [IO.File]::Delete($staged)
    }
}

function Import-DotenvFile([string] $Path, [string] $Label) {
    # Every name in the file, not a list this script keeps in step by hand.
    # The cherry-picking version is why a person who set a value once had it
    # last exactly as long as that terminal did.
    if (-not (Test-Path -LiteralPath $Path)) { return 0 }
    $count = 0
    foreach ($line in Get-Content -LiteralPath $Path) {
        $text = $line.Trim()
        if ($text.Length -eq 0 -or $text.StartsWith("#")) { continue }
        $split = $text.IndexOf("=")
        if ($split -lt 1) { continue }
        $name = $text.Substring(0, $split).Trim()
        if ($name -notmatch '^[A-Za-z_][A-Za-z0-9_]*$') { continue }
        $value = $text.Substring($split + 1).Trim()
        if ($value.Length -ge 2 -and
            (($value[0] -eq '"' -and $value[$value.Length - 1] -eq '"') -or
             ($value[0] -eq "'" -and $value[$value.Length - 1] -eq "'"))) {
            $value = $value.Substring(1, $value.Length - 2)
        }
        # **Anything already in this process wins.** A value typed in the shell
        # before launching is a deliberate one-off, and a file that overrode it
        # would make that impossible to do.
        #
        # **But a disagreement is announced.** Shell-wins is also how somebody
        # ends up on production with a localhost support URL: `setup-envs` and
        # a stray `set` both outlive the command that wrote them, and the file
        # then applies four of its five lines in silence. The override still
        # stands; it just stops being invisible. Identical values say nothing,
        # or every launch would carry noise nobody reads.
        $existing = [Environment]::GetEnvironmentVariable($name, "Process")
        if (-not [string]::IsNullOrWhiteSpace($existing)) {
            if ($existing -cne $value -and -not [string]::IsNullOrWhiteSpace($value)) {
                Write-Warning "This shell overrides $name : $existing (the file says $value). Open a new terminal to use the file."
            }
            continue
        }
        if (-not [string]::IsNullOrWhiteSpace($value)) {
            [Environment]::SetEnvironmentVariable($name, $value, "Process")
            $count = $count + 1
        }
    }
    if ($count -gt 0) { Write-Host "[Koru] ${Label}: $count settings" }
    return $count
}

function Use-SharedDevelopmentDictionaries([string] $Repo) {
    $configured = [Environment]::GetEnvironmentVariable("KORU_DICTIONARIES", "Process")
    if (-not [string]::IsNullOrWhiteSpace($configured)) {
        Write-Host "[Koru] spell dictionaries: configured by KORU_DICTIONARIES"
        return
    }

    # Channel roots isolate authored data and process rendezvous. Dictionaries
    # are immutable development resources, so every disposable root in this
    # worktree may read one ignored cache instead of downloading its own copy.
    $shared = Join-Path $Repo ".dev-data\dictionaries"
    $complete = (Test-Path -LiteralPath (Join-Path $shared "manifest.toml")) -and
        (Test-Path -LiteralPath (Join-Path $shared "en-US\dictionary.aff")) -and
        (Test-Path -LiteralPath (Join-Path $shared "en-US\dictionary.dic"))
    if ($complete) {
        [Environment]::SetEnvironmentVariable("KORU_DICTIONARIES", $shared, "Process")
        Write-Host "[Koru] spell dictionaries: shared worktree cache"
        return
    }

    Write-Warning "Spell check has no development dictionaries. Run: powershell -NoProfile -ExecutionPolicy Bypass -File scripts\setup\fetch-dictionaries.ps1 -Dest .dev-data\dictionaries"
}

# What `koru-agent status` printed, or an empty string if it could not be run.
#
# **Read rather than exit-coded.** `koru-agent status` answers "koru-agent is
# not running" and exits 0, because not running is an answer rather than a
# failure - so an exit code says only that the executable started. The two
# readiness questions below are answered from the text.
function Get-AgentStatus([string] $Executable, [string] $RootPath) {
    $previous = $ErrorActionPreference
    try {
        $ErrorActionPreference = "Continue"
        return (& $Executable --root $RootPath status 2>$null | Out-String)
    } catch {
        return ""
    } finally {
        $ErrorActionPreference = $previous
    }
}

function Invoke-NativeBestEffort([string] $Executable, [string[]] $Arguments) {
    # Exact-root stop is idempotent: an Agent that is not running answers
    # "not running" and succeeds, so this is safe to call before a start.
    $previous = $ErrorActionPreference
    try {
        $ErrorActionPreference = "Continue"
        & $Executable @Arguments *> $null
    } catch {
        # There may be nothing left to answer; the operation is already done.
    } finally {
        $ErrorActionPreference = $previous
    }
}
$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)

Push-Location -LiteralPath $repo
try {
    if ($RegisterMcp) { $mcpName = Get-BranchMcpName $repo }
    $bin = Get-DevelopmentBin $repo
    $bridge = Join-Path $bin 'koru-mcp.exe'
    if ($LauncherCommand -eq 'mcp-add') {
        $registrationRoot = $env:KORU_ROOT
        if (-not [string]::IsNullOrWhiteSpace($registrationRoot)) {
            $registrationRoot = [IO.Path]::GetFullPath($registrationRoot)
        }
        & (Join-Path $PSScriptRoot 'stop-exact-exe.ps1') -ExecutablePath @($bridge)
        & cargo build --target-dir (Split-Path -Parent $bin) -p koru-mcp
        if ($LASTEXITCODE -ne 0) { throw 'the MCP bridge did not build; nothing was registered.' }
        Register-McpBridge $mcpName $bridge $registrationRoot
        exit 0
    }
    $offlineRoot = [IO.Path]::GetFullPath((Join-Path $repo '.dev-data\root-offline'))
    if ($LauncherCommand -eq 'root-offline') { $Root = $offlineRoot }
    if ([string]::IsNullOrWhiteSpace($Root)) {
        if (-not [string]::IsNullOrWhiteSpace($env:KORU_ROOT)) {
            $Root = $env:KORU_ROOT
        } else {
            $Root = Join-Path $repo ".dev-data\root-mode"
        }
    }
    # Resolve once and hand the exact same spelling to every process.
    # Endpoint isolation hashes the text, so equivalent-looking spellings are
    # intentionally not allowed to drift between launches.
    $Root = [System.IO.Path]::GetFullPath($Root)
    $buildBin = $bin
    $offline = $Root -eq $offlineRoot
    $cloudRoot = $Root -eq [IO.Path]::GetFullPath((Join-Path $repo '.dev-data\root-cloud'))
    $rootName = Split-Path -Leaf $Root
    $testRoot = (Split-Path -Parent $Root) -eq (Join-Path $repo '.dev-data') -and $rootName -match '^root-(test[0-9]+|live[0-9]*)$'
    $isolated = $offline -or $cloudRoot -or $testRoot
    if ($isolated) {
        # Keep the separate device's companion tickets beside its own binaries.
        # Never sign out an existing account or copy the normal root's data.
        $output = if ($testRoot) { "target\$rootName-preview" } elseif ($offline) { 'target\offline-preview' } else { 'target\cloud-preview' }
        $bin = Join-Path $repo $output
        $bridge = Join-Path $bin 'koru-mcp.exe'
    }
    $agent = Join-Path $bin "koru-agent.exe"
    $app = Join-Path $bin "koru.exe"
    # An optional, locally provisioned companion. Ordinary checkouts need
    # neither the operator tools nor the experimental routing features.
    $companion = Join-Path $repo ".dev-data\cloud-bot-preview"
    $preview = (Test-Path -LiteralPath (Join-Path $companion 'koru-cloud-prepare.ps1')) -and
        ($isolated -or $Root -eq [IO.Path]::GetFullPath((Join-Path $repo ".dev-data\root-mode"))) -and
        ($buildBin -eq [IO.Path]::GetFullPath((Join-Path $repo "target\debug")))
    $placed = @(Get-ChildItem -LiteralPath $bin -Filter "vm-*.json" -File -ErrorAction SilentlyContinue).Count -gt 0
    if ($Action -ne 'Stop' -and $placed -and !$preview) {
        throw "A Bot is assigned to the cloud VM. Use the original root and companion to move it local first."
    }

    # **One ask, because there is one process to ask.** The API Gateway and the
    # session host are roles of koru-agent.exe now, supervised children ended by
    # the Agent's Job Object, so stopping the Agent stops the stack. There is no
    # second executable left to ask, and no `koru-api-gateway.exe` to ask it of.
    function Stop-RootServices {
        if (Test-Path -LiteralPath $agent) {
            Invoke-NativeBestEffort $agent @("--root", $Root, "stop")
        }
    }

    if ($Action -eq "Open") {
        if (-not (Test-Path -LiteralPath $agent) -or -not (Test-Path -LiteralPath $app)) {
            throw "Koru is not built; run koru.bat root `"$Root`" first"
        }
        $status = Get-AgentStatus $agent $Root
        if ($status -match '(?m)^running, version ') {
            & $agent --root $Root open
            if ($LASTEXITCODE -ne 0) {
                throw "Koru Agent could not open the workspace window (exit $LASTEXITCODE)"
            }
            exit 0
        }
        # A rebuild must stop every root sharing this executable. Reopen a
        # stopped root with the built binaries, without stopping its peers.
    }

    if ($Action -eq "Stop") {
        Stop-RootServices
        Write-Host "[Koru] stopped root services: $Root"
        Write-Host "[Koru] close any Koru windows on that root separately."
        exit 0
    }

    # Two files, narrowest last, and the shell beats both.
    #
    # The repository one, `.env.production` - the same file `koru.bat run`
    # reads - names the Koru Cloud this root signs in to; it survives a reboot,
    # a fresh worktree and a new channel root. Whoever runs a Cloud writes
    # their own (CONTRIBUTING.md); anybody else has none. The root one, the
    # root's own `.env.local`, is for what genuinely differs between roots --
    # the LAN address a second machine or a phone must be told, rather than
    # the loopback a single machine uses.
    #
    # **No repository file is no Cloud, said in one line** -- koru.bat's rule.
    # The Cloud's own names are cleared after both files, so neither a stale
    # shell value nor a root's own file can quietly become the Cloud a root
    # with no desktop file talks to. With a file, everything applies unchanged.
    $desktopFile = ".env.production"
    $desktopPath = Join-Path $repo $desktopFile
    $cloudConfigured = Test-Path -LiteralPath $desktopPath
    if ($cloudConfigured) {
        Write-Host "[Koru] configuration: $desktopFile"
        Import-DotenvFile $desktopPath "desktop settings" | Out-Null
    }
    Import-DotenvFile (Join-Path $Root ".env.local") "root settings" | Out-Null

    if (-not $cloudConfigured) {
        foreach ($name in @("KORU_PUBLIC_API_ORIGIN", "KORU_PUBLIC_API_ISSUER", "KORU_PUBLIC_API_CREDENTIAL_ROLLOUT")) {
            [Environment]::SetEnvironmentVariable($name, $null, "Process")
        }
        Write-Host "[Koru] no ${desktopFile}: starting with Koru Cloud not configured; CONTRIBUTING.md says how to set one up."
    } elseif ([string]::IsNullOrWhiteSpace([Environment]::GetEnvironmentVariable("KORU_PUBLIC_API_ORIGIN", "Process"))) {
        # **No guessing an API here.** Answering a missing origin by pointing
        # this root at some default would be the wrong-API-for-an-afternoon
        # failure wearing a helpful face. With no origin at all this root has
        # no Cloud, which is a valid choice (an empty file says so), and the
        # Agent says the same when it starts.
        Write-Warning "Koru account sign-in is unavailable in this root: $desktopFile names no KORU_PUBLIC_API_ORIGIN."
    } else {
        Write-Host "[Koru] account client: $([Environment]::GetEnvironmentVariable('KORU_PUBLIC_API_ORIGIN', 'Process'))"
    }
    if ($preview) {
        $env:KORU_ROOT = $Root
        $env:KORU_ENABLE_AGENTS = '1'
        Write-Host "[Koru] Move to cloud uses an existing account Pod. Test Pod checkout simulates deployment with Stripe test mode."
    }
    Use-SharedDevelopmentDictionaries $repo
    Write-Host "[Koru] isolated root: $Root"
    if ($Action -eq "Start") {
        # A window keeps the Gateway endpoint it discovered at launch. Leaving one
        # alive while restarting Agent can make the newly spawned Koru hand its
        # activation to that stale window; the new child then exits, Agent sees no
        # owned window, and its supervised Gateway shuts down. Stop this worktree's
        # debug Koru image before the services so the replacement window must
        # discover the replacement Gateway. Other worktrees and installed builds
        # have different executable paths and remain untouched.
        & (Join-Path $PSScriptRoot "stop-exact-exe.ps1") -ExecutablePath @($app, $bridge)
        Stop-RootServices
        # Every root in this checkout shares these images. Stopping only $Root
        # leaves other Agents, their Gateway/session roles and readers holding
        # Windows executable locks. The exact-path helper waits for all of them
        # to exit; installed Koru and other worktrees are outside its target set.
        Write-Host "[Koru] stopping shared debug binaries across this checkout's roots before rebuilding"
        # An isolated root runs copies in $bin, but Cargo replaces the
        # originals in $buildBin. Either directory can have a live process.
        $rootExecutables = 'koru.exe', 'koru-agent.exe', 'koru-read-worker.exe', 'koru-voice-worker.exe', 'koru-mcp.exe'
        $rebuildImages = foreach ($directory in (@($bin, $buildBin) | Select-Object -Unique)) {
            foreach ($name in $rootExecutables) {
                Join-Path $directory $name
            }
        }
        & (Join-Path $PSScriptRoot "stop-exact-exe.ps1") -ExecutablePath $rebuildImages

        # Agent hosts the gateway and session roles, while the Store's reader
        # and the dictation worker are separate executables resolved beside
        # koru-agent.exe. Build both here too: a missing koru-voice-worker.exe
        # leaves every microphone list empty and stalls dictation, and a plain
        # test build can have replaced koru-read-worker.exe with one that cannot
        # recognize pictures or scanned pages. Runtime chats also launch the
        # sibling MCP bridge, so it must match this build even without --mcp.
        # koru.bat has verified and extracted the shared ONNX Runtime archive.
        if (-not $env:ORT_LIB_PATH) {
            $env:ORT_LIB_PATH = Join-Path $repo "third-party\sherpa-onnx\1.13.6\sherpa-onnx-v1.13.6-win-x64-static-MT-Release-no-tts-lib\lib"
        }
        $features = 'koru-read-worker/recognition'
        if ($preview) { $features += ',koru-agent/cloud-bot-preview,koru/cloud-bot-preview' }
        & cargo build --target-dir (Split-Path -Parent $buildBin) -p koru-agent -p koru -p koru-mcp -p koru-voice-worker -p koru-read-worker --features $features
        if ($LASTEXITCODE -ne 0) {
            throw "the root stack did not build (close any Koru window using this debug binary and retry)"
        }
        if ($isolated) {
            [IO.Directory]::CreateDirectory($bin) | Out-Null
            foreach ($name in $rootExecutables) {
                Copy-Item -LiteralPath (Join-Path $buildBin $name) -Destination $bin -Force
            }
        }
        if ($preview) {
            # Leave the live companion, its private ticket and the guest intact on rebuild.
            if (!$placed -and !(Get-ChildItem -LiteralPath $bin -Filter "vm-*.json" -File -ErrorAction Stop)) {
                $pool = Join-Path $companion 'agent37.pool'
                $poolEnabled = Test-Path -LiteralPath $pool -PathType Leaf
                if ($poolEnabled) {
                    foreach ($folder in $companion,$bin) {
                        foreach ($legacy in 'agent37-host.json','agent37-pilot.json','agent37.independent') {
                            if (Test-Path -LiteralPath (Join-Path $folder $legacy)) {
                                throw "Use an isolated companion and output directory for pool tests."
                            }
                        }
                    }
                    $selected = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($pool))
                    foreach ($file in 'agent37.host','agent37.shared','agent37.light') {
                        if ($selected -cnotmatch '\A[0-9a-f]{64}\z' -or
                            [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes((Join-Path $companion $file))) -cne $selected) {
                            throw "Pool preview markers do not match."
                        }
                    }
                } elseif (Test-Path -LiteralPath (Join-Path $bin 'agent37.pool')) {
                    throw "Use a clean output directory before switching away from the pool preview."
                }
                foreach ($name in 'koru-cloud-prepare.ps1','koru-cloud-setup.ps1','cloud_peer.exe','computer.py','route.py','viewer.py') {
                    Copy-Item -LiteralPath (Join-Path $companion $name) -Destination $bin -Force
                }
                if (Test-Path -LiteralPath (Join-Path $companion 'move_tools.py')) {
                    Copy-Item -LiteralPath (Join-Path $companion 'move_tools.py') -Destination $bin -Force
                    if (Test-Path -LiteralPath (Join-Path $companion 'routine_transfer.py')) {
                        Copy-Item -LiteralPath (Join-Path $companion 'routine_transfer.py') -Destination $bin -Force
                    }
                }
                # Keep the operator's optional destination available after a
                # clean build. Never copy an active Bot ticket or a credential.
                $hostMarker = Join-Path $companion 'agent37.host'
                $shared = Join-Path $companion 'agent37.shared'
                $destinationFiles = @('agent37-host.json','agent37.host')
                if ($poolEnabled) { $destinationFiles = @('agent37.pool','agent37.host') }
                if (Test-Path -LiteralPath $shared) {
                    # Only stage sharing with a matching host pin and no live
                    # placements. Never change an active operator's mode.
                    $pin = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($hostMarker))
                    if ($pin -cnotmatch '\A[0-9a-f]{64}\z' -or
                        [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($shared)) -cne $pin) {
                        throw "The shared Bot host marker does not match this host."
                    }
                    $destinationFiles += 'agent37.shared'
                    $light = Join-Path $companion 'agent37.light'
                    if ((Test-Path -LiteralPath $light) -and
                        [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($light)) -ceq $pin) {
                        $destinationFiles += 'agent37.light'
                    }
                }
                if (Test-Path -LiteralPath $hostMarker) {
                    foreach ($name in $destinationFiles) {
                        Copy-Item -LiteralPath (Join-Path $companion $name) -Destination $bin -Force -ErrorAction Stop
                    }
                }
                Copy-Item -LiteralPath (Join-Path $companion 'novnc') -Destination $bin -Recurse -Force
            }
            # A placement pins the peer and its ticket. New session helpers
            # speak the local Agent protocol and must follow its build,
            # even when this root still uses a previously staged pool.
            if (Test-Path -LiteralPath (Join-Path $bin 'agent37.pool') -PathType Leaf) {
                & cargo build --target-dir (Split-Path -Parent $buildBin) -p koru-account-runtime --features bot-session --bin koru-bot-session
                if ($LASTEXITCODE -ne 0) { throw "The Bot session helper did not build." }
                if ($isolated) {
                    Install-BotSessionHelper (Join-Path $buildBin 'koru-bot-session.exe') $bin
                }
            }
            (Get-FileSha256 $agent) | Set-Content -LiteralPath (Join-Path $bin 'preview-agent.sha256') -Encoding ASCII
        }
    }

    if ($RegisterMcp) {
        Write-Host "[Koru] registering $mcpName on isolated root: $Root"
        Register-McpBridge $mcpName $bridge $Root
    }

    # Start-Process joins ArgumentList into a Windows command line. Quote the
    # value explicitly so a root below a user folder with spaces stays one arg.
    # A trailing backslash escapes the closing quote under Windows' native
    # argv rules (`C:\` is the important case), so double trailing slashes.
    $escapedRoot = $Root -replace '(\\+)$', '$1$1'
    $rootArg = '"' + $escapedRoot.Replace('"', '\"') + '"'
    $agentProcess = Start-Process `
        -FilePath $agent `
        -ArgumentList @("--root", $rootArg, "--tray") `
        -WorkingDirectory $repo `
        -WindowStyle Hidden `
        -PassThru

    # **Both questions come out of one answer now.** `koru-agent status` prints
    # whether the Agent is running and, on its own line, whether a gateway is
    # serving on this root - the second probed directly against the gateway's
    # rendezvous rather than taken from what the Agent believes about its child,
    # so a wedged supervisor cannot report a stack that is not there. The
    # command it replaces, `koru-api-gateway --root <root> status`, went with
    # the executable.
    $agentReady = $false
    $gatewayReady = $false
    for ($attempt = 0; $attempt -lt 200; $attempt++) {
        Start-Sleep -Milliseconds 100
        $status = Get-AgentStatus $agent $Root
        $agentReady = $status -match '(?m)^running, version '
        $gatewayReady = $status -match '(?m)^\s*gateway:\s+serving'
        if ($agentReady -and $gatewayReady) {
            break
        }
        if ($agentProcess.HasExited) {
            break
        }
    }
    if (-not $agentReady) {
        throw "Koru Agent did not become ready for $Root"
    }
    if (-not $gatewayReady) {
        throw "Koru API Gateway did not become ready for $Root"
    }

    Write-Host "[Koru] API Gateway ready, Agent pid $($agentProcess.Id)"
    Write-Host "[Koru] rooted Agent global shortcuts are enabled; Windows arbitrates conflicts"
    Write-Host "[Koru] stop services with: koru.bat root-stop `"$Root`""
    Write-Host "[Koru] asking the Agent to launch Koru..."
    # The Agent spawns the window, with the Agent's own root. workspace.destroy
    # and workspace.migrate need the Agent's vouch, which it gives any process
    # running the koru.exe beside it (ADR-267).
    & $agent --root $Root open
    if ($LASTEXITCODE -ne 0) {
        throw "Koru Agent could not open the workspace window (exit $LASTEXITCODE)"
    }
} catch {
    Write-Error $_
    exit 1
} finally {
    Pop-Location
}
