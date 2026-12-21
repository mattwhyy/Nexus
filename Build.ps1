param([switch]$Locked)

$ErrorActionPreference = 'Stop'
# One Cargo graph: the existing GPUI workspace owns the lockfile and links
# PixelPerch as a Rust library. The first merged build must resolve the new
# dependency graph; use -Locked once the updated Cargo.lock is committed.
Push-Location (Join-Path $PSScriptRoot 'rustyfiles')
try {
    $cargoArgs = @('build', '--profile', 'fast', '-p', 'rf-app', '--features', 'nexus', '--bin', 'nexus', '--target-dir', 'target')
    if ($Locked) { $cargoArgs += '--locked' }
    & cargo @cargoArgs
    if ($LASTEXITCODE -ne 0) { throw 'Unified Nexus build failed.' }
} finally {
    Pop-Location
}

$bundle = Join-Path $PSScriptRoot 'dist\Nexus'
$data = Join-Path $bundle 'data'
$config = Join-Path $data 'config.toml'
New-Item -ItemType Directory -Path $data -Force | Out-Null
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'rustyfiles\target\fast\nexus.exe') -Destination (Join-Path $bundle 'Nexus.exe')
# Only the old executable is obsolete. All settings and add-ons are retained.
$legacy = Join-Path $bundle 'NexusExplorer.exe'
if (Test-Path -LiteralPath $legacy) { Remove-Item -LiteralPath $legacy }
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'PixelPerch\LICENSE') -Destination (Join-Path $bundle 'LICENSE-PixelPerch')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'rustyfiles\LICENSE') -Destination (Join-Path $bundle 'LICENSE-rustyfiles')

if (-not (Test-Path -LiteralPath $config)) {
    $initial = @'
[general]
start_with_windows = false
updates = false

[taskbar]
enabled = true
rustyfiles = true

[preview]
enabled = false
'@
    [IO.File]::WriteAllText($config, $initial + [Environment]::NewLine, [Text.UTF8Encoding]::new($false))
}

# Preserve a previously installed Nexus add-on. If this is the first build,
# optionally import HyperTask from the old installation (no network required).
$explorerData = Join-Path $data 'explorer'
$addons = Join-Path $explorerData 'addons'
New-Item -ItemType Directory -Path $addons -Force | Out-Null
if (-not (Test-Path -LiteralPath (Join-Path $addons 'hypertask'))) {
    foreach ($relative in @('rustyfiles-addons\hypertask', 'rustyfiles\addons\hypertask')) {
        $source = Join-Path $env:LOCALAPPDATA $relative
        if (Test-Path -LiteralPath (Join-Path $source 'installed.json')) {
            Copy-Item -LiteralPath $source -Destination (Join-Path $addons 'hypertask') -Recurse
            break
        }
    }
}
Write-Output $bundle
