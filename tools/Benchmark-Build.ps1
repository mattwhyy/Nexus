<#
.SYNOPSIS
Compare MSVC and LLVM lld-link with isolated Cargo target directories.
.DESCRIPTION
Optional developer benchmark. Does not package, install, or launch Nexus,
does not change tracked files, and never modifies the usual target cache.
Requires a Windows Rust/MSVC toolchain and a current committed Cargo.lock;
lld-link.exe must be on PATH. Cargo is always invoked with --locked.
Each linker gets a cold build, then a warm dependency rebuild of rf-app.
A no-op build is recorded separately (not a claim about incremental edits).
The output directory and timing reports are retained for analysis.
#>
param(
    [string]$OutputRoot
)

$ErrorActionPreference = 'Stop'
if (-not $OutputRoot) {
    $OutputRoot = Join-Path $env:TEMP ('Nexus-build-benchmark-' + [Guid]::NewGuid().ToString('N'))
}
$OutputRoot = [IO.Path]::GetFullPath($OutputRoot)
if (Test-Path -LiteralPath $OutputRoot) {
    throw 'Choose a new benchmark directory to keep the target caches isolated.'
}
$lld = Get-Command lld-link.exe -ErrorAction SilentlyContinue
if (-not $lld) { throw 'LLVM lld-link.exe must be installed and on PATH.' }
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { throw 'Cargo is not on PATH.' }
$hostTriple = (& rustc -vV | Where-Object { $_ -match '^host: ' }) -replace '^host: ', ''
if ($LASTEXITCODE -ne 0 -or $hostTriple -ne 'x86_64-pc-windows-msvc') {
    throw 'This benchmark requires the x86_64-pc-windows-msvc host toolchain.'
}
New-Item -ItemType Directory -Path $OutputRoot | Out-Null
$workspace = Join-Path (Split-Path $PSScriptRoot -Parent) 'rustyfiles'
$oldLinker = $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER
$results = New-Object 'System.Collections.Generic.List[object]'

function Invoke-MeasuredBuild([string]$Label, [string]$Phase, [string]$Target) {
    $cargoArgs = @('build','--locked','--profile','fast','-p','rf-app','--features','nexus','--bin','nexus','--target-dir',$Target,'--timings')
    $clock = [Diagnostics.Stopwatch]::StartNew()
    & cargo @cargoArgs
    $code = $LASTEXITCODE
    $clock.Stop()
    $report = Join-Path $Target 'cargo-timings\cargo-timing.html'
    $savedReport = Join-Path $OutputRoot "$Label-$Phase.html"
    if (Test-Path -LiteralPath $report) { Copy-Item -LiteralPath $report -Destination $savedReport }
    $results.Add([pscustomobject]@{
        linker=$Label; phase=$Phase; seconds=[Math]::Round($clock.Elapsed.TotalSeconds,2); exit_code=$code
    })
    $results | Export-Csv -LiteralPath (Join-Path $OutputRoot 'timings.csv') -NoTypeInformation
    if ($code -ne 0) { throw "$Label $Phase build failed (exit $code). Partial timings retained." }
}

Push-Location $workspace
try {
    foreach ($label in @('msvc','lld')) {
        $target = Join-Path $OutputRoot "target-$label"
        # Explicitly choose both linkers rather than inheriting a user's override.
        $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER = if ($label -eq 'lld') { $lld.Source } else { 'link.exe' }
        Invoke-MeasuredBuild $label 'cold' $target
        Invoke-MeasuredBuild $label 'no-op' $target
        # Only rf-app outputs in this NEW isolated target are removed.
        # This is a warm-dependencies rebuild, not an incremental-edit benchmark.
        & cargo clean -p rf-app --profile fast --target-dir $target
        if ($LASTEXITCODE -ne 0) { throw "$label isolated crate clean failed." }
        Invoke-MeasuredBuild $label 'warm-dependencies' $target
    }
} finally {
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER = $oldLinker
    Pop-Location
}
$results | Format-Table -AutoSize
Write-Host "Reports and isolated targets retained at: $OutputRoot"
Write-Host 'Remove that benchmark directory when the reports are no longer needed.'
