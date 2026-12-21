$ErrorActionPreference = 'Stop'

Push-Location (Join-Path $PSScriptRoot 'PixelPerch')
try {
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw 'PixelPerch build failed.' }
} finally {
    Pop-Location
}

Push-Location (Join-Path $PSScriptRoot 'rustyfiles')
try {
    cargo build --profile fast --locked -p rf-app --bin rustyfiles
    if ($LASTEXITCODE -ne 0) { throw 'rustyfiles menu-host build failed.' }
} finally {
    Pop-Location
}

$bundle = Join-Path $PSScriptRoot 'dist\PixelPerch-Rustyfiles'
$data = Join-Path $bundle 'data'
$config = Join-Path $data 'config.toml'
New-Item -ItemType Directory -Path $data -Force | Out-Null
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'PixelPerch\target\release\pixelperch.exe') -Destination (Join-Path $bundle 'PixelPerch.exe')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'rustyfiles\target\fast\rustyfiles.exe') -Destination (Join-Path $bundle 'rustyfiles-menu-host.exe')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'PixelPerch\LICENSE') -Destination (Join-Path $bundle 'LICENSE-PixelPerch')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'rustyfiles\LICENSE') -Destination (Join-Path $bundle 'LICENSE-rustyfiles')

if (-not (Test-Path -LiteralPath $config)) {
    @'
[general]
start_with_windows = false
updates = false

[taskbar]
enabled = true
rustyfiles = true

[preview]
enabled = false
'@ | Set-Content -LiteralPath $config -Encoding utf8
}

Write-Output $bundle
