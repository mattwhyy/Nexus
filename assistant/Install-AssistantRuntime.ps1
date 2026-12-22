# Explicit one-time setup, run by the native assistant or manually.
$ErrorActionPreference = 'Stop'
$revision = '0a36fefeb913055c8c7a1a29b63d82b96b2e841a'
$node = Get-Command node.exe -ErrorAction Stop
$npm = Get-Command npm.cmd -ErrorAction Stop
$git = Get-Command git.exe -ErrorAction Stop
$version = (& $node.Source --version).Trim().TrimStart('v')
if ([version]$version -lt [version]'22.12.0') { throw 'Install Node.js 22.12 or later first.' }
$parent = Join-Path $env:LOCALAPPDATA 'Nexus\assistant-runtime'
$dest = Join-Path $parent ($revision + '-nexus1')
$worker = Join-Path $dest 'packages\local\dist\nexus-worker.mjs'
if (Test-Path -LiteralPath $worker) { Write-Output "Runtime already installed: $dest"; return }
if (Test-Path -LiteralPath $dest) { throw 'An incomplete runtime exists. Remove only that incomplete runtime folder and retry.' }
New-Item -ItemType Directory -Force -Path $parent | Out-Null
$temp = Join-Path $parent ('.setup-' + [guid]::NewGuid().ToString('N'))
try {
    & $git.Source clone --no-checkout https://github.com/openai/sign-in-with-chatgpt-devkit.git $temp
    if ($LASTEXITCODE) { throw 'DevKit download failed.' }
    & $git.Source -C $temp checkout --detach $revision
    if ($LASTEXITCODE -or (& $git.Source -C $temp rev-parse HEAD).Trim() -ne $revision) { throw 'Pinned DevKit checkout failed.' }
    Push-Location $temp
    try {
        & $npm.Source ci --workspace '@siwc/local' --include-workspace-root --ignore-scripts --no-audit --no-fund
        if ($LASTEXITCODE) { throw 'DevKit dependency installation failed.' }
        & $npm.Source run build -w '@siwc/local'
        if ($LASTEXITCODE) { throw 'DevKit build failed.' }
        & $node.Source (Join-Path $PSScriptRoot 'runtime\extend-devkit.mjs') $temp
        if ($LASTEXITCODE) { throw 'Nexus DevKit extension failed.' }
        & $node.Source --check 'packages/local/dist/nexus-worker.mjs'
        if ($LASTEXITCODE) { throw 'Nexus worker syntax validation failed.' }
    } finally { Pop-Location }
    [IO.File]::WriteAllText((Join-Path $temp 'node-path.txt'), $node.Source, [Text.UTF8Encoding]::new($false))
    Move-Item -LiteralPath $temp -Destination $dest
    Write-Output 'Nexus assistant runtime installed.'
} finally {
    if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp -Recurse -Force }
}
