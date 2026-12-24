# User-initiated local Piper setup. No elevation, registry edits, Python,
# auto-start service or changes to the existing Nexus configuration.
[CmdletBinding()]
param([string]$DataDir=(Join-Path (Split-Path $PSScriptRoot -Parent) 'data'),[switch]$SelfTest)
$ErrorActionPreference='Stop'
$root=Join-Path $DataDir 'speech'
$dest=Join-Path $root 'piper'
$stage=Join-Path $root ('voice-install-' + [Guid]::NewGuid().ToString('N'))
$lock=$null
$failed=$false
$release='https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_windows_amd64.zip'
$voice='https://huggingface.co/rhasspy/piper-voices/resolve/b145f2ac26522d6a2ccde0164b7b0e48b1e3199c/en/en_US/lessac/medium'
function Download([string]$Uri,[string]$Path,[int64]$Limit) {
    & curl.exe --fail --location --silent --show-error --retry 2 --connect-timeout 20 --max-time 300 --max-filesize $Limit --proto '=https' --proto-redir '=https' --output $Path $Uri
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $Path -PathType Leaf)) {throw "Download failed: $Uri"}
    $size=(Get-Item -LiteralPath $Path).Length
    if ($size -le 0 -or $size -gt $Limit) {throw 'Downloaded file is outside its size budget.'}
}
# Nexus launches Windows PowerShell 5.1, whose ConvertFrom-Json creates
# case-insensitive PSObject properties. Piper's phoneme map has valid,
# distinct case-sensitive keys; never rewrite or drop those entries.
function Assert-VoiceConfig([string]$Json) {
    Add-Type -AssemblyName System.Web.Extensions
    $parser=New-Object System.Web.Script.Serialization.JavaScriptSerializer
    $parser.MaxJsonLength=1MB
    $parser.RecursionLimit=100
    $cfg=$parser.DeserializeObject($Json)
    if ($cfg -isnot [System.Collections.IDictionary] -or $cfg['phoneme_type'] -cne 'espeak' -or
        $cfg['audio'] -isnot [System.Collections.IDictionary] -or $cfg['audio']['sample_rate'] -isnot [int] -or
        $cfg['audio']['sample_rate'] -ne 22050) {
        throw 'Unexpected voice configuration.'
    }
}
if ($SelfTest) {
    # Escapes keep this script ASCII and reproduce the reported key collision.
    Assert-VoiceConfig '{"phoneme_type":"espeak","audio":{"sample_rate":22050},"phoneme_id_map":{"\u00c9\u0141":[1],"\u00c9\u0142":[2],"A":[3],"a":[4]}}'
    foreach ($bad in @(
        '{"phoneme_type":"text","audio":{"sample_rate":22050}}',
        '{"phoneme_type":"espeak","audio":{"sample_rate":999999}}',
        '{"phoneme_type":"espeak","audio":{"sample_rate":"22050"}}',
        '{"phoneme_type":"espeak","audio":null}',
        '{not json}'
    )) {
        $rejected=$false
        try { Assert-VoiceConfig $bad } catch { $rejected=$true }
        if (-not $rejected) {throw 'Invalid voice configuration accepted.'}
    }
    Write-Host 'Voice configuration regression tests passed (no downloads).'
    exit 0
}
try {
    if (-not [Environment]::Is64BitOperatingSystem -or $env:PROCESSOR_ARCHITECTURE -notin @('AMD64','ARM64')) {throw 'This setup requires 64-bit Windows; x64 emulation may be needed on ARM64.'}
    New-Item -ItemType Directory -Force -Path $root | Out-Null
    $lock=[IO.File]::Open((Join-Path $root 'piper-install.lock'),'OpenOrCreate','ReadWrite','None')
    if (Test-Path -LiteralPath $dest) {
        if ((Test-Path -LiteralPath (Join-Path $dest 'engine\piper.exe') -PathType Leaf) -and (Test-Path -LiteralPath (Join-Path $dest 'voice\en_US-lessac-medium.onnx') -PathType Leaf) -and (Test-Path -LiteralPath (Join-Path $dest 'voice\en_US-lessac-medium.onnx.json') -PathType Leaf)) {
            Write-Host 'The local voice is already installed. Select Auto or Piper in Nexus AI settings.'
            return
        }
        throw 'A partial voice directory already exists. Move it aside manually; setup will not overwrite it.'
    }
    Write-Host 'Nexus local voice setup (about 86 MB of downloads).'
    Write-Host 'Engine: official archived rhasspy/Piper Windows release 2023.11.14-2.'
    Write-Host 'Voice: Lessac English medium, pinned source revision. See the model card and dataset license.'
    Write-Host 'The old engine release has no publisher SHA-256 digest; the archive is checked by HTTPS source and published size.'
    Write-Host 'The voice model is verified against its published SHA-256. No reply text will be sent over the internet.'
    if ((Read-Host 'Install these local speech files? Type YES to continue') -cne 'YES') {return}
    New-Item -ItemType Directory -Path $stage | Out-Null
    $zip=Join-Path $stage 'piper.zip'
    Download $release $zip 22477236
    if ((Get-Item -LiteralPath $zip).Length -ne 22477236) {throw 'Piper archive size did not match the official release.'}
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive=[IO.Compression.ZipFile]::OpenRead($zip)
    try {
        $expanded=0L
        $extract=Join-Path $stage 'extract'
        $prefix=[IO.Path]::GetFullPath($extract).TrimEnd('\')+'\'
        if ($archive.Entries.Count -gt 10000) {throw 'Too many ZIP entries.'}
        foreach ($entry in $archive.Entries) {
            $name=$entry.FullName.Replace('/','\')
            $path=[IO.Path]::GetFullPath((Join-Path $extract $name))
            if ([IO.Path]::IsPathRooted($name) -or $name.Contains(':') -or -not $path.StartsWith($prefix,[StringComparison]::OrdinalIgnoreCase)) {throw 'Unsafe path in Piper ZIP.'}
            $expanded+=$entry.Length
            if ($expanded -gt 200MB) {throw 'Piper ZIP is too large when expanded.'}
        }
    } finally {$archive.Dispose()}
    [IO.Compression.ZipFile]::ExtractToDirectory($zip,$extract)
    $found=@(Get-ChildItem -LiteralPath $extract -Recurse -File -Filter 'piper.exe')
    if ($found.Count -ne 1) {throw 'Expected one piper.exe in the official archive.'}
    $ready=Join-Path $stage 'ready'
    $models=Join-Path $ready 'voice'
    New-Item -ItemType Directory -Path $models -Force | Out-Null
    Move-Item -LiteralPath $found[0].Directory.FullName -Destination (Join-Path $ready 'engine')
    $model=Join-Path $models 'en_US-lessac-medium.onnx'
    Download "$voice/en_US-lessac-medium.onnx" $model 100MB
    if ((Get-FileHash -LiteralPath $model -Algorithm SHA256).Hash -ine '5efe09e69902187827af646e1a6e9d269dee769f9877d17b16b1b46eeaaf019f') {throw 'Voice model checksum mismatch.'}
    Download "$voice/en_US-lessac-medium.onnx.json" "$model.json" 1MB
    Download "$voice/MODEL_CARD" (Join-Path $models 'MODEL_CARD') 64KB
    Assert-VoiceConfig ([IO.File]::ReadAllText("$model.json",[Text.UTF8Encoding]::new($false,$true)))
    @{engine_url=$release;archive_sha256=(Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash;voice_url=$voice;model_sha256=(Get-FileHash -LiteralPath $model -Algorithm SHA256).Hash} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $ready 'sources.json') -Encoding UTF8
    # Publish only a complete installation. All downloads were staged.
    [IO.Directory]::Move($ready,$dest)
    Write-Host 'Local voice installed. Choose Auto or Piper in Nexus AI settings. The next reply will use the local model.'
} catch {
    $failed=$true
    Write-Host $_.Exception.Message -ForegroundColor Yellow
} finally {
    if ($lock) {$lock.Dispose()}
    if (Test-Path -LiteralPath $stage) {Remove-Item -LiteralPath $stage -Recurse -Force}
    if ($failed) {$null=Read-Host 'Press Enter to close'}
}
if ($failed) {exit 1}
