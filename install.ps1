# Harmus installer for Windows.
#
#   irm https://raw.githubusercontent.com/fumaly/harmus/main/install.ps1 | iex
#
# Installs the official `harmus-v<version>-windows-x64.zip` release archive into
# %LOCALAPPDATA%\Harmus (or $env:HARMUS_HOME): the `harmus` launcher, the Rust
# engine, the OpenTUI interface, the CLI bundle, and the Bun runtime it needs.
# No Rust or Bun toolchain is required.
#
# Flags:
#   -Version <x.y.z>   release to install (default: newest stable)
#   -Home <dir>        install root
#   -Repo <owner/name> releases repository (default: fumaly/harmus)
#   -Source            build from a checkout instead of the archive
#   -Help
param(
    [string]$Version = $env:HARMUS_VERSION,
    [string]$Home = $(if ($env:HARMUS_HOME) { $env:HARMUS_HOME } else { Join-Path $env:LOCALAPPDATA 'Harmus' }),
    [string]$Repo = $(if ($env:HARMUS_REPO) { $env:HARMUS_REPO } else { 'fumaly/harmus' }),
    [switch]$Source,
    [switch]$Help
)

$ErrorActionPreference = 'Stop'

function Say($message) { Write-Host "harmus: $message" -ForegroundColor Cyan }
function Die($message) { Write-Host "harmus: $message" -ForegroundColor Red; exit 1 }

if ($Help) {
    Get-Content $PSCommandPath | Select-Object -First 22 | ForEach-Object { $_ -replace '^# ?', '' }
    exit 0
}

if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') {
    Die "no prebuilt Windows release for $env:PROCESSOR_ARCHITECTURE; build from source with -Source"
}

if (-not $Version) {
    try {
        $release = Invoke-RestMethod "https://api.github.com/repos/$Repo/releases/latest"
        $Version = $release.tag_name.TrimStart('v')
    } catch { Die 'could not determine the newest release; pass -Version' }
}

if ($Source) {
    Die 'the source build path is not implemented for Windows; install WSL and use install.sh, or read docs/installation.md'
}

$asset = "harmus-v$Version-windows-x64.zip"
$base = if ($env:HARMUS_RELEASE_BASE) { $env:HARMUS_RELEASE_BASE } else { "https://github.com/$Repo/releases/download/v$Version" }
$tmp = Join-Path $env:TEMP ("harmus-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $tmp | Out-Null

try {
    Say "downloading Harmus v$Version for windows-x64..."
    Invoke-WebRequest -Uri "$base/$asset" -OutFile (Join-Path $tmp $asset)
    Invoke-WebRequest -Uri "$base/SHA256SUMS" -OutFile (Join-Path $tmp 'SHA256SUMS')

    $expected = (Get-Content (Join-Path $tmp 'SHA256SUMS') |
        Where-Object { $_ -match "\s\*?$([regex]::Escape($asset))$" } |
        ForEach-Object { ($_ -split '\s+')[0] } | Select-Object -First 1)
    if (-not $expected) { Die "$asset is not listed in SHA256SUMS - refusing to install" }
    $actual = (Get-FileHash -Algorithm SHA256 (Join-Path $tmp $asset)).Hash.ToLower()
    if ($actual -ne $expected.ToLower()) { Die "checksum mismatch for $asset" }
    Say 'checksum verified.'

    Expand-Archive -LiteralPath (Join-Path $tmp $asset) -DestinationPath (Join-Path $tmp 'pkg') -Force
    $staged = Join-Path $tmp 'pkg'
    if (-not (Test-Path (Join-Path $staged 'bin\harmus-core.exe'))) { Die "$asset does not contain bin/harmus-core.exe" }

    $backup = Join-Path $Home ".backup-install-$Version"
    if (Test-Path $backup) { Remove-Item $backup -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $backup | Out-Null
    foreach ($dir in 'bin', 'lib', 'share') {
        $target = Join-Path $Home $dir
        if (Test-Path $target) { Move-Item $target (Join-Path $backup $dir) }
    }

    foreach ($dir in 'bin', 'lib', 'share') {
        Copy-Item -Recurse -Force (Join-Path $staged $dir) (Join-Path $Home $dir)
    }

    $reported = & (Join-Path $Home 'bin\harmus.exe') version 2>$null | Select-Object -First 1
    if ($reported -notmatch [regex]::Escape("v$Version")) {
        foreach ($dir in 'bin', 'lib', 'share') {
            Remove-Item -Recurse -Force (Join-Path $Home $dir) -ErrorAction SilentlyContinue
            if (Test-Path (Join-Path $backup $dir)) { Move-Item (Join-Path $backup $dir) (Join-Path $Home $dir) }
        }
        Die "the new installation does not start ($reported) - the previous version is still in place"
    }

    $marker = [ordered]@{
        method      = 'install.sh'
        version     = $Version
        prefix      = $Home
        installedAt = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
    }
    $marker | ConvertTo-Json | Set-Content (Join-Path $Home 'install.json')

    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if ($userPath -notlike "*$(Join-Path $Home 'bin')*") {
        [Environment]::SetEnvironmentVariable('Path', "$(Join-Path $Home 'bin');$userPath", 'User')
        Say "added $(Join-Path $Home 'bin') to your user PATH (open a new terminal)"
    }
    Say "installed $reported"
} finally {
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Host ''
Write-Host '  1. harmus models   # pick a model'
Write-Host '  2. harmus init     # scaffold a project'
Write-Host '  3. harmus          # the interactive TUI'
Write-Host '  4. harmus update   # check for newer releases'
