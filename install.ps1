# install.ps1 — phimint installer (Windows)
#
#   irm https://get.phimint.hibuka.com/install.ps1 | iex
#   (the CDN in front of the OSS bucket picks the nearest edge; the script then
#    races GitHub and Gitee for the release index and takes whichever answers
#    first — no region flag needed)
#
# Env:
#   $env:PHIMINT_MIRROR = "gitee"|"github"   pin one download mirror (default: race both)
#   $env:PHIMINT_INDEX_URL = "<url> [<url>…]"  fetch the flat index from here
#                            (space-separated: several mirrors race each other)
#   $env:PHIMINT_INSTALL_DIR = "<dir>"       install location (default: ~\.local\bin)
#   $env:PHIMINT_NO_PATH_EDIT = "1"          do not touch the user PATH
#   $env:PHIMINT_NO_SHORTCUT = "1"           do not create the Start Menu shortcut
#
# The flat index (install-index.txt) is generated from the same source as
# manifest.json, so this script and install.sh read the same three fields.

$ErrorActionPreference = "Stop"

$GithubIndex = "https://github.com/hibuka-labs/phimint/releases/latest/download/install-index.txt"
# Same asset name on both mirrors: the release run (deploy/release.sh step
# 7.2b) uploads the Gitee-URL variant (install-index-gitee.txt from
# scripts/gen-manifest.py) renamed to install-index.txt on the Gitee release.
$GiteeIndex = "https://gitee.com/chenkangzeng_admin/phimint/releases/download/latest/install-index.txt"

# One clean line, like install.sh's `fail`. Write-Error prints a whole red
# error record (CategoryInfo + position inside a script the user cannot see),
# which reads like a crash instead of a message.
function Fail([string]$Msg) { Write-Host "❌ $Msg" -ForegroundColor Red; exit 1 }

# The user's home.
#
# NOT $HOME: in PowerShell $HOME is an automatic variable derived from the
# real user's profile, and it ignores $env:HOME. A caller that redirects
# the home directory (the contract test does exactly that) would get the
# real profile instead of the sandbox.
#
# The environment variable comes first, because an environment variable is
# what a caller can actually redirect. GetFolderPath reads the real
# profile and ignores the environment, so it is only the fallback
# (2026-11-13: the state.json check still failed with the API first).
$UserHome = $env:USERPROFILE
if (-not $UserHome) { $UserHome = $env:HOME }
if (-not $UserHome) { $UserHome = [Environment]::GetFolderPath("UserProfile") }
if (-not $UserHome) { $UserHome = $HOME }

# ── 1. Platform detection (keys match the update manifest) ──────────────────
# Windows on ARM runs the x64 binary via emulation.
$Arch = "x86_64"
$Key = "windows-$Arch"

# ── 2. Index fetch: whichever mirror answers first wins ─────────────────────
# Both mirrors are fetched at once and the first successful answer decides the
# install; a mirror that answers later is still kept as a download fallback.
# A pinned mirror (PHIMINT_MIRROR) is the only one fetched, so forcing one
# never pays for the other's timeout.
$Endpoints = @($GithubIndex, $GiteeIndex)
if ($env:PHIMINT_MIRROR -eq "gitee") { $Endpoints = @($GiteeIndex) }
elseif ($env:PHIMINT_MIRROR -eq "github") { $Endpoints = @($GithubIndex) }
# Whitespace-separated, like install.sh's PHIMINT_INDEX_URL: one custom index,
# or several to rehearse the mirror race against local fixtures.
if ($env:PHIMINT_INDEX_URL) { $Endpoints = @($env:PHIMINT_INDEX_URL -split '\s+') }

# Windows PowerShell 5.1 on older builds still defaults to TLS 1.0; GitHub
# refuses that handshake, so the fetch would look like a dead mirror.
try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
} catch { }

# Every probe is a WebClient task, so the two fetches run at the same time and
# the first one back wins. WebClient.DownloadStringTaskAsync decodes the body
# to a string itself — the byte[] trap that made `irm install.ps1 | iex` fail
# on 2026-11-16 (GitHub serves release assets as application/octet-stream)
# does not apply here.
$Sw = [System.Diagnostics.Stopwatch]::StartNew()
$Probes = @()
foreach ($Endpoint in $Endpoints) {
    $Client = New-Object System.Net.WebClient
    $Probes += [pscustomobject]@{
        Url     = $Endpoint
        Client  = $Client
        Task    = $Client.DownloadStringTaskAsync($Endpoint)
        Settled = $false
        DoneAt  = 0
    }
}

# Wait until a probe has settled successfully past `Known`, giving up after
# `WaitMs` or once every probe has settled. Returns $true when a new success
# arrived.
function Wait-Probe($probes, $sw, [int]$WaitMs, [int]$Known) {
    $Deadline = $sw.ElapsedMilliseconds + $WaitMs
    while ($true) {
        foreach ($p in $probes) {
            if (-not $p.Settled -and $p.Task.IsCompleted) {
                $p.Settled = $true
                $p.DoneAt = $sw.ElapsedMilliseconds
            }
        }
        $Ok = @($probes | Where-Object { $_.Settled -and $_.Task.Status -eq 'RanToCompletion' })
        if ($Ok.Count -gt $Known) { return $true }
        if (@($probes | Where-Object { $_.Settled }).Count -ge $probes.Count) { return $false }
        if ($sw.ElapsedMilliseconds -ge $Deadline) { return $false }
        Start-Sleep -Milliseconds 150
    }
}

# Turn the probes that answered into download candidates, fastest first.
$Printed = @{}
function Get-Candidate($probes, [string]$Key) {
    $Out = @()
    foreach ($p in ($probes | Where-Object { $_.Settled -and $_.Task.Status -eq 'RanToCompletion' } | Sort-Object DoneAt)) {
        $Index = $p.Task.Result
        if (-not $Index) { continue }
        $Version = $null
        $Url = $null
        $Sha = $null
        foreach ($Line in ($Index -split "`r?`n")) {
            $Trimmed = $Line.Trim()
            if (-not $Trimmed) { continue }
            $Parts = $Trimmed -split '\s+'
            if ($Parts[0] -eq "version") {
                if ($Parts.Count -ge 2) { $Version = $Parts[1] }
                continue
            }
            if ($Parts[0] -eq $Key -and $Parts.Count -ge 3) {
                $Url = $Parts[1]
                $Sha = $Parts[2]
            }
        }
        if (-not $Url) { continue }
        if (-not $script:Printed.ContainsKey($p.Url)) {
            $script:Printed[$p.Url] = $true
            Write-Host "  fetching index: $($p.Url)"
        }
        $Out += [pscustomobject]@{ Version = $Version; Url = $Url; Sha = $Sha }
    }
    return $Out
}

[void](Wait-Probe $Probes $Sw 10000 0)
$Candidates = @(Get-Candidate $Probes $Key)
if ($Candidates.Count -eq 0) { Fail "could not fetch the release index from any mirror." }

# ── 3. Download the binary and checksum it ─────────────────────────────────
# Each mirror's index carries its own asset URL, so a mirror that answers the
# probe but then fails the download falls through to the next candidate — and
# a probe still in flight gets a bounded chance to add one.
$Tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("phimint-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Path $Tmp | Out-Null
$Archive = Join-Path $Tmp "phimint.zip"
$Tried = @()
$Chosen = $null
while (-not $Chosen) {
    $Next = $null
    foreach ($Cand in $Candidates) {
        if ($Tried -contains $Cand.Url) { continue }
        $Next = $Cand
        break
    }
    if (-not $Next) {
        $Known = @($Probes | Where-Object { $_.Settled -and $_.Task.Status -eq 'RanToCompletion' }).Count
        if (-not (Wait-Probe $Probes $Sw 10000 $Known)) { break }
        $Candidates = @(Get-Candidate $Probes $Key)
        continue
    }
    $Tried += $Next.Url
    Write-Host "  phimint $($Next.Version) for $Key"
    try {
        Invoke-WebRequest -Uri $Next.Url -OutFile $Archive -UseBasicParsing -TimeoutSec 300
        $Chosen = $Next
    } catch {
        Write-Host "  download failed: $($Next.Url)"
    }
}
foreach ($p in $Probes) { try { $p.Client.Dispose() } catch { } }
if (-not $Chosen) { Fail "could not fetch a prebuilt binary for $Key." }
$Version = $Chosen.Version
$Sha = $Chosen.Sha
$Url = $Chosen.Url

if ($Sha) {
    $Actual = (Get-FileHash -Algorithm SHA256 $Archive).Hash.ToLower()
    if ($Actual -ne $Sha.ToLower()) {
        Fail "checksum mismatch (expected $Sha, got $Actual)"
    }
    Write-Host "  checksum ok"
} else {
    Write-Host "  checksum: the index has none - installing unverified"
}

# ── 4. Install binary: temp file first, then rename into place ─────────────
# Writing phimint.exe.tmp and renaming it means a half-written binary is
# never visible as phimint.exe.
$InstallDir = if ($env:PHIMINT_INSTALL_DIR) { $env:PHIMINT_INSTALL_DIR } else { Join-Path $UserHome ".local\bin" }
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
Expand-Archive -Path $Archive -DestinationPath $Tmp -Force
$ExePath = Join-Path $InstallDir "phimint.exe"
$TmpExe = Join-Path $InstallDir "phimint.exe.tmp"
Copy-Item -Force (Join-Path $Tmp "phimint.exe") $TmpExe
Move-Item -Force $TmpExe $ExePath
Write-Host "  installed -> $ExePath"

# ── 5. User PATH (Windows keeps it in the registry) ─────────────────────────
if ($env:PHIMINT_NO_PATH_EDIT -ne "1") {
    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $Want = $InstallDir.TrimEnd('\').ToLower()
    $Present = $false
    if ($UserPath) {
        foreach ($Entry in ($UserPath -split ';')) {
            if ($Entry.Trim().TrimEnd('\').ToLower() -eq $Want) { $Present = $true }
        }
    }
    if (-not $Present) {
        $NewPath = if ($UserPath) { "$UserPath;$InstallDir" } else { $InstallDir }
        [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
        Write-Host "  added $InstallDir to user PATH (restart your shell)"
    }
}

# ── 6. Start Menu shortcut ──────────────────────────────────────────────────
# One entry, named phimint, pointing at the installed binary and wearing the
# binary's own icon. A shortcut is a convenience, never a requirement: if the
# COM object is unavailable the install still succeeds.
if ($env:PHIMINT_NO_SHORTCUT -ne "1") {
    try {
        # The shortcut's folder: the user's Start Menu by default, or wherever
        # the caller says. A folder that does not exist is not an error — the
        # shortcut is a convenience, and the install still succeeds without it
        # (2026-11-13: a CI runner has no Start Menu at all).
        $Programs = if ($env:PHIMINT_SHORTCUT_DIR) { $env:PHIMINT_SHORTCUT_DIR } else { [Environment]::GetFolderPath("Programs") }
        if ($Programs -and (Test-Path $Programs)) {
            $ShortcutPath = Join-Path $Programs "phimint.lnk"
            $WshShell = New-Object -ComObject WScript.Shell
            $Shortcut = $WshShell.CreateShortcut($ShortcutPath)
            $Shortcut.TargetPath = $ExePath
            $Shortcut.WorkingDirectory = $InstallDir
            $Shortcut.IconLocation = "$ExePath,0"
            $Shortcut.Description = "phimint - a terminal AI coding agent"
            $Shortcut.Save()
            Write-Host "  Start Menu shortcut: $ShortcutPath"
        } else {
            Write-Host "  no Start Menu folder here (skipping the shortcut)"
        }
    } catch {
        Write-Host "  could not create the Start Menu shortcut (skipping)"
    }
}

Remove-Item -Recurse -Force $Tmp

# ── 7. Record the install source + let the App write the config ────────────
$PhimintDir = Join-Path $UserHome ".phimint"
New-Item -ItemType Directory -Force -Path $PhimintDir | Out-Null
$StatePath = Join-Path $PhimintDir "state.json"
if (-not (Test-Path $StatePath)) {
    Set-Content -Path $StatePath -Value "{`n  `"install_source`": `"standalone`"`n}"
} else {
    # The App owns this file and keeps every other field, so only the one
    # value is replaced.
    $Raw = Get-Content $StatePath -Raw
    if ($Raw -match '"install_source"') {
        Set-Content -Path $StatePath -Value ($Raw -replace '"install_source"\s*:\s*"[^"]*"', '"install_source": "standalone"')
    }
}
Write-Host "  install source recorded (upgrade: phimint update)"

# The App writes the config skeleton - one source of truth for its shape.
# Name the file the App will actually read - its resolve_path rule (an
# existing LLM_CONFIG, else the first existing default, else the skeleton
# fallback), not a parallel rule of our own.
if ($env:LLM_CONFIG -and (Test-Path $env:LLM_CONFIG)) {
    $ConfigPath = $env:LLM_CONFIG
} elseif (Test-Path (Join-Path $PhimintDir "config.json")) {
    $ConfigPath = Join-Path $PhimintDir "config.json"
} elseif (Test-Path (Join-Path $UserHome ".config/phimint/config.json")) {
    $ConfigPath = Join-Path $UserHome ".config/phimint/config.json"
} elseif ($env:LLM_CONFIG) {
    $ConfigPath = $env:LLM_CONFIG
} else {
    $ConfigPath = Join-Path $PhimintDir "config.json"
}
$Written = $false
try {
    & $ExePath init --if-missing | Out-Null
    $Written = ($LASTEXITCODE -eq 0)
} catch {
    $Written = $false
}
if ($Written) {
    Write-Host "  config file: $ConfigPath"
} else {
    Write-Host "  could not write $ConfigPath - create it and fill in api_key"
}

Write-Host ""
Write-Host "✅ phimint $Version ready."
Write-Host ""
Write-Host "Next: open $ConfigPath, fill in api_key, then run:  phimint"
Write-Host ""
Write-Host '  Quick start - one provider for all three tiers:'
Write-Host '  {'
Write-Host '    "base_url": "https://api.openai.com/v1",'
Write-Host '    "api_key": "sk-...",'
Write-Host '    "main": "gpt-5.4-mini",      // chat & coding'
Write-Host '    "lite": "gpt-4o-mini",       // sub-agents & summaries'
Write-Host '    "advanced": "o1-preview"     // architecture & hard problems'
Write-Host '  }'
Write-Host '  (lite/advanced are optional and fall back to main)'
Write-Host ""
Write-Host '  Advanced - a different provider per tier; api_key can be "${ENV:VAR}"'
Write-Host '  to keep the key out of the file (set the var in your shell: $env:NAME'
Write-Host '  = "sk-..."; a literal "sk-..." works too):'
Write-Host '  {'
Write-Host '    "main": {'
Write-Host '      "model": "gpt-5.4-mini",'
Write-Host '      "base_url": "https://api.openai.com/v1",'
Write-Host '      "api_key": "${ENV:OPENAI_API_KEY}"'
Write-Host '    },'
Write-Host '    "lite": {'
Write-Host '      "model": "deepseek-chat",'
Write-Host '      "base_url": "https://api.deepseek.com/v1",'
Write-Host '      "api_key": "${ENV:DEEPSEEK_API_KEY}"'
Write-Host '    },'
Write-Host '    "advanced": {'
Write-Host '      "model": "claude-opus-4",'
Write-Host '      "base_url": "https://api.anthropic.com",'
Write-Host '      "api_key": "${ENV:ANTHROPIC_API_KEY}"'
Write-Host '    }'
Write-Host '  }'
