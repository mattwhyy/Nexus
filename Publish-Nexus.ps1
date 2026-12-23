[CmdletBinding()]
param([string]$BundlePath = (Join-Path $PSScriptRoot 'dist\Nexus'), [switch]$Build)

$ErrorActionPreference = 'Stop'
# Explicit publishing only. Never include a personal configuration or a
# notification signing certificate in an archive. Publish a clean program
# bundle, tied to the exact checked-out commit.
$root = $PSScriptRoot
$revision = & git.exe -C $root rev-parse HEAD
if ($LASTEXITCODE -ne 0 -or $revision -notmatch '^[a-f0-9]{40}$') { throw 'Cannot determine Git revision.' }
$gh = Get-Command gh.exe -ErrorAction Stop
if ($Build) { & (Join-Path $root 'Build.ps1') -BundlePath $BundlePath }
$record = Join-Path $BundlePath 'build-revision.txt'
if (-not (Test-Path -LiteralPath $record) -or (Get-Content -LiteralPath $record -Raw).Trim() -ne $revision) {
    throw 'Build revision does not match HEAD. Build this revision before publishing.'
}
$changes = @(& git.exe -C $root status --porcelain --untracked-files=no | Where-Object { $_ -notmatch '^ M rustyfiles/Cargo\.lock$' })
if ($LASTEXITCODE -ne 0 -or $changes.Count -gt 0) { throw 'Tracked changes exist; refusing to publish an ambiguous build.' }
$work = Join-Path ([IO.Path]::GetTempPath()) ("Nexus-publish-" + [guid]::NewGuid().ToString('N'))
try {
    New-Item -ItemType Directory -Path $work | Out-Null
    $program = Join-Path $work 'program'
    New-Item -ItemType Directory -Path $program | Out-Null
    foreach ($name in @('Nexus.exe','Update.ps1','desktop-update-core.ps1','Nexus-Identity.ps1','build-revision.txt','LICENSE-PixelPerch','LICENSE-rustyfiles','LICENSE-HyperTask','LICENSE-InalSans.txt','identity','assistant')) {
        Copy-Item -LiteralPath (Join-Path $BundlePath $name) -Destination $program -Recurse
    }
    # Refuse to publish an incomplete updater bundle, even if the build succeeded.
    foreach ($required in @('Nexus.exe','Update.ps1','desktop-update-core.ps1','build-revision.txt')) {
        if (-not (Test-Path -LiteralPath (Join-Path $program $required) -PathType Leaf)) { throw "Missing required release file: $required" }
    }
    $zip = Join-Path $work 'Nexus-windows-x64.zip'
    $sum = Join-Path $work 'Nexus-windows-x64.sha256'
    Compress-Archive -Path (Join-Path $program '*') -DestinationPath $zip -CompressionLevel Fastest
    Set-Content -LiteralPath $sum -Value (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -Encoding Ascii
    $tag = "nexus-build-$revision"
    # No overwrite: a published revision is immutable from the updater's perspective.
    & $gh.Source release create $tag $zip $sum --repo mattwhyy/Nexus --target $revision --title "Nexus $($revision.Substring(0,7))" --notes "Windows x64 development build of $revision." --prerelease --latest=false
    if ($LASTEXITCODE -ne 0) { throw 'Release publication failed.' }
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
