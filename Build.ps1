$ErrorActionPreference = 'Stop'

Push-Location (Join-Path $PSScriptRoot 'PixelPerch')
try {
    cargo build --release --locked --target-dir target
    if ($LASTEXITCODE -ne 0) { throw 'PixelPerch build failed.' }
} finally {
    Pop-Location
}

Push-Location (Join-Path $PSScriptRoot 'rustyfiles')
try {
    cargo build --profile fast --locked -p rf-app --bin rustyfiles --target-dir target
    if ($LASTEXITCODE -ne 0) { throw 'Nexus Explorer build failed.' }
} finally {
    Pop-Location
}

$bundle = Join-Path $PSScriptRoot 'dist\Nexus'
$data = Join-Path $bundle 'data'
$config = Join-Path $data 'config.toml'
New-Item -ItemType Directory -Path $data -Force | Out-Null
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'PixelPerch\target\release\pixelperch.exe') -Destination (Join-Path $bundle 'Nexus.exe')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'rustyfiles\target\fast\rustyfiles.exe') -Destination (Join-Path $bundle 'NexusExplorer.exe')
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
