param([switch]$Locked, [string]$BundlePath, [switch]$FastLinker, [switch]$Timings)

$ErrorActionPreference = 'Stop'
# One Cargo graph: the existing GPUI workspace owns the lockfile and links
# PixelPerch as a Rust library. The first merged build must resolve the new
# dependency graph; use -Locked once the updated Cargo.lock is committed.
$totalClock = [Diagnostics.Stopwatch]::StartNew()
$cargoClock = [Diagnostics.Stopwatch]::new()
$previousLinker = $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER
if ($FastLinker) {
    $lld = Get-Command lld-link.exe -ErrorAction SilentlyContinue
    if (-not $lld) { throw 'FastLinker requires LLVM lld-link.exe on PATH.' }
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER = $lld.Source
}
Push-Location (Join-Path $PSScriptRoot 'rustyfiles')
try {
    $cargoArgs = @('build', '--profile', 'fast', '-p', 'rf-app', '--features', 'nexus', '--bin', 'nexus', '--target-dir', 'target')
    if ($Locked) { $cargoArgs += '--locked' }
    if ($Timings -or $env:GITHUB_ACTIONS -eq 'true') { $cargoArgs += '--timings' }
    $cargoClock.Start()
    & cargo @cargoArgs
    if ($LASTEXITCODE -ne 0) { throw 'Unified Nexus build failed.' }
} finally {
    $cargoClock.Stop()
    Pop-Location
    if ($FastLinker) {
        $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER = $previousLinker
    }
}

$bundle = if ($BundlePath) { [IO.Path]::GetFullPath($BundlePath) } else { Join-Path $PSScriptRoot 'dist\Nexus' }
$data = Join-Path $bundle 'data'
$config = Join-Path $data 'config.toml'
New-Item -ItemType Directory -Path $data -Force | Out-Null
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'rustyfiles\target\fast\nexus.exe') -Destination (Join-Path $bundle 'Nexus.exe')
# Only the old executable is obsolete. All settings and add-ons are retained.
$legacy = Join-Path $bundle 'NexusExplorer.exe'
if (Test-Path -LiteralPath $legacy) { Remove-Item -LiteralPath $legacy }
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'PixelPerch\LICENSE') -Destination (Join-Path $bundle 'LICENSE-PixelPerch')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'rustyfiles\LICENSE') -Destination (Join-Path $bundle 'LICENSE-rustyfiles')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'rustyfiles\crates\nexus-calc\LICENSE-fend.md') -Destination (Join-Path $bundle 'LICENSE-Fend')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'PixelPerch\licenses\rqrr\LICENSE-MIT') -Destination (Join-Path $bundle 'LICENSE-rqrr-MIT')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'PixelPerch\licenses\rqrr\LICENSE-ISC') -Destination (Join-Path $bundle 'LICENSE-rqrr-ISC')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'PixelPerch\licenses\gif\LICENSE-MIT') -Destination (Join-Path $bundle 'LICENSE-gif-MIT')

if (-not (Test-Path -LiteralPath $config)) {
    $initial = @'
[general]
start_with_windows = false
updates = false
nexus_auto_update = false
shared_appearance = true

[taskbar]
enabled = true
rustyfiles = true

[preview]
enabled = false
'@
    [IO.File]::WriteAllText($config, $initial + [Environment]::NewLine, [Text.UTF8Encoding]::new($false))
}

# Fresh profiles default to on-demand Explorer and no full-drive name index.
# Never overwrite an existing profile or its explicit choices.
$explorer = Join-Path $data 'explorer'
New-Item -ItemType Directory -Path $explorer -Force | Out-Null
$settings = Join-Path $explorer 'settings.toml'
if (-not (Test-Path -LiteralPath $settings)) {
    $initialExplorer = @'
run_in_background = false
name_index = false
dock_enabled = false
dock_bar_app_theme = true
theme = "black"
backdrop = "solid"
menu_material = "solid"
accent_color = "#8B4DFF"
catch_explorer_windows = false
'@
    [IO.File]::WriteAllText($settings, $initialExplorer + [Environment]::NewLine, [Text.UTF8Encoding]::new($false))
}

# Task Manager is part of Nexus.exe. Never import or launch a legacy add-on.
# Preserve any existing data rather than deleting the user's old add-on.
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'rustyfiles\crates\nexus-task\LICENSE') -Destination (Join-Path $bundle 'LICENSE-HyperTask')
New-Item -ItemType Directory -Path (Join-Path $data 'task-manager') -Force | Out-Null
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'rustyfiles\crates\rf-app\assets\fonts\InalSans-OFL.txt') -Destination (Join-Path $bundle 'LICENSE-InalSans.txt')
# Package identity is optional to register, but the EXE must advertise it
# on every rebuild. mt updates the existing GPUI manifest in place.
$identity = Join-Path $bundle 'identity'
New-Item -ItemType Directory -Path $identity -Force | Out-Null
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'package\Nexus.AppxManifest.xml') -Destination (Join-Path $identity 'AppxManifest.xml') -Force
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'PixelPerch\package\content\Assets') -Destination $identity -Recurse -Force
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'package\Nexus-Identity.ps1') -Destination (Join-Path $bundle 'Nexus-Identity.ps1') -Force
& (Join-Path $bundle 'Nexus-Identity.ps1') -EmbedOnly
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'Update.ps1') -Destination (Join-Path $bundle 'Update.ps1') -Force
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'desktop-update-core.ps1') -Destination $bundle -Force
# Only public assistant setup sources, never local runtime data or credentials.
$assistant = Join-Path $bundle 'assistant'
New-Item -ItemType Directory -Force -Path (Join-Path $assistant 'runtime') | Out-Null
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'assistant\Install-AssistantRuntime.ps1') -Destination $assistant -Force
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'assistant\Connect-Groq.ps1') -Destination $assistant -Force
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'assistant\Install-NeuralVoice.ps1') -Destination $assistant -Force
foreach ($file in @('nexus-turn.mjs','nexus-worker.mjs','extend-devkit.mjs','groq-turn.mjs','groq-worker.mjs','claude-usage-statusline.mjs')) {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot "assistant\runtime\$file") -Destination (Join-Path $assistant 'runtime') -Force
}
$revision = & git -C $PSScriptRoot rev-parse HEAD
if ($LASTEXITCODE -eq 0 -and $revision -match '^[0-9a-f]{40}$') {
    Set-Content -LiteralPath (Join-Path $bundle 'build-revision.txt') -Value $revision -Encoding Ascii
}
Write-Host ('Nexus timings: Cargo {0:N1}s; packaging {1:N1}s; total {2:N1}s.' -f $cargoClock.Elapsed.TotalSeconds, ($totalClock.Elapsed.TotalSeconds - $cargoClock.Elapsed.TotalSeconds), $totalClock.Elapsed.TotalSeconds)
Write-Output $bundle
