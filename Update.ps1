[CmdletBinding()]
param([switch]$Auto, [switch]$Interactive, [int]$ParentPid = 0, [switch]$BuildFromSource, [string]$InstallRoot, [switch]$RefreshUpdater)

$ErrorActionPreference = 'Stop'
# Supports both repo-root and bundled copies. The clone is never replaced.
$root = if ($InstallRoot) { (Resolve-Path -LiteralPath $InstallRoot).Path } elseif (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'Build.ps1')) { $PSScriptRoot } else { (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path }
$bundle = Join-Path $root 'dist\Nexus'
$exe = Join-Path $bundle 'Nexus.exe'
$data = Join-Path $bundle 'data'
$stage = Join-Path $root 'dist\.nexus-update-stage'
$backup = Join-Path $root 'dist\.nexus-update-backup'
$lock = $null
$failed = $false
$startAfter = $false
$started = $false
$changed = @()
. (Join-Path $PSScriptRoot 'desktop-update-core.ps1')

function Invoke-NexusGit([string[]]$Arguments) {
    $out = & git.exe -C $root @Arguments
    if ($LASTEXITCODE -ne 0) { throw "Git $($Arguments -join ' ') failed ($LASTEXITCODE)." }
    return $out
}
# Use the Windows HTTPS client rather than the legacy PowerShell 5.1
# web stack. Normal certificate validation is retained.
function Get-NexusDownload([string]$Uri, [string]$Path, [int]$Timeout = 120) {
    $curl = Get-Command curl.exe -ErrorAction Stop
    & $curl.Source --fail --location --silent --show-error --retry 3 --connect-timeout 20 --max-time $Timeout --proto '=https' --proto-redir '=https' --output $Path $Uri
    if ($LASTEXITCODE -ne 0) { throw "Download failed (curl exit $LASTEXITCODE): $Uri" }
}
function Running-Nexus {
    # Never close another install or a process whose image cannot be verified.
    $session = (Get-Process -Id $PID).SessionId
    @(Get-CimInstance Win32_Process -Filter "Name='Nexus.exe'" | Where-Object {
        $_.SessionId -eq $session -and $_.ExecutablePath -and $_.ExecutablePath -ieq $exe
    })
}
function Assert-Stopped {
    $left = @(Running-Nexus)
    if ($left.Count -gt 0) {
        throw "Nexus did not finish shutting down (PIDs: $($left.ProcessId -join ', ')). No process was force-terminated. Finish pending file operations or close elevated windows and retry."
    }
    try {
        $probe = [IO.File]::Open($exe, [IO.FileMode]::Open, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
        $probe.Dispose()
    } catch { throw 'The installed Nexus executable is still locked or not writable. Close any elevated Nexus windows and retry.' }
}
function Close-Nexus {
    if (-not ('NexusUpdateNative' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;
public static class NexusUpdateNative {
    public delegate bool EnumProc(IntPtr h, IntPtr p);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr p);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h,uint m,IntPtr w,IntPtr l);
    [DllImport("kernel32.dll", SetLastError=true)] public static extern bool GetNamedPipeServerProcessId(SafePipeHandle h,out uint pid);
    public static void Close(uint[] pids) {
        HashSet<uint> ids=new HashSet<uint>(pids);
        EnumWindows(delegate(IntPtr h,IntPtr unused) {
            uint pid; GetWindowThreadProcessId(h,out pid);
            if(!ids.Contains(pid)) return true;
            StringBuilder cls=new StringBuilder(128); GetClassName(h,cls,cls.Capacity);
            if(cls.ToString()=="NexusOverlay") PostMessage(h,0x800B,IntPtr.Zero,IntPtr.Zero);
            else if(IsWindowVisible(h)) PostMessage(h,0x0010,IntPtr.Zero,IntPtr.Zero);
            return true;
        },IntPtr.Zero);
    }
}
'@
    }
    Write-Host 'Closing Nexus safely and waiting for pending operations...'
    $deadline = [DateTime]::UtcNow.AddSeconds(120)
    $asked = @{}
    $pipeAsked = @{}
    do {
        $processes = @(Running-Nexus)
        if ($processes.Count -eq 0) {
            # Image handles can outlive the last reported process briefly.
            # Keep waiting rather than fail on the first transient file lock.
            try { Assert-Stopped; return } catch {
                if ([DateTime]::UtcNow -ge $deadline) { throw }
                Start-Sleep -Milliseconds 250
                continue
            }
        }
        $ids = [uint32[]]@($processes.ProcessId)
        $new = [uint32[]]@($ids | Where-Object { -not $asked.ContainsKey($_) })
        if ($new.Count) {
            [NexusUpdateNative]::Close($new)
            foreach ($id in $new) { $asked[$id] = $true }
        }
        # Explorer can stay resident with no windows. Its existing search
        # pipe supports a graceful quit, including waiting for file copies.
        # Verify the server PID is this installation before writing anything.
        try {
            foreach ($path in [IO.Directory]::GetFiles('\\.\pipe\','nexus-explorer-*-search-*')) {
                $name = $path.Substring('\\.\pipe\'.Length)
                $pipe = New-Object IO.Pipes.NamedPipeClientStream('.', $name, [IO.Pipes.PipeDirection]::Out)
                try {
                    $pipe.Connect(150)
                    $server = [uint32]0
                    if ([NexusUpdateNative]::GetNamedPipeServerProcessId($pipe.SafePipeHandle,[ref]$server) -and $ids -contains $server -and -not $pipeAsked.ContainsKey($server)) {
                        $bytes = [Text.Encoding]::UTF8.GetBytes(([string][char]1) + "quit" + [char]10)
                        $pipe.Write($bytes,0,$bytes.Length)
                        $pipe.Flush()
                        $pipeAsked[$server] = $true
                    }
                } catch {} finally { $pipe.Dispose() }
            }
        } catch {}
        Start-Sleep -Milliseconds 750
    } while ([DateTime]::UtcNow -lt $deadline)
    Assert-Stopped
}

try {
    if (-not (Test-Path -LiteralPath $exe)) { throw 'Build Nexus once before using the updater.' }
    if ($ParentPid -gt 0) {
        Wait-Process -Id $ParentPid -Timeout 15 -ErrorAction SilentlyContinue
    }
    New-Item -ItemType Directory -Path $data -Force | Out-Null
    # Prevent concurrent update helpers. FileShare.None releases automatically
    # if this helper crashes. Never remove another process's lock.
    try {
        $lock = [IO.File]::Open((Join-Path $data 'update.lock'), [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
    } catch { throw 'Another Nexus update is already running.' }

    if ($Auto) {
        $startAfter = $true
        Set-Content -LiteralPath (Join-Path $data 'update-last-check.txt') -Value ([DateTime]::UtcNow.ToString('o')) -Encoding Ascii
        # Do not let an unattended sign-in wait for a Git credentials prompt.
        $env:GIT_TERMINAL_PROMPT = '0'
        $env:GCM_INTERACTIVE = 'Never'
    }
    if ((Invoke-NexusGit @('branch','--show-current')) -ne 'nexus') { throw 'Switch the local repository to the nexus branch before updating.' }
    # Preserve edits. Cargo.lock is normally regenerated by the first merged
    # build; git itself refuses a merge that would overwrite it.
    $changes = @(Invoke-NexusGit @('status','--porcelain','--untracked-files=no') | Where-Object { $_ -notmatch '^ M rustyfiles/Cargo\.lock$' })
    if ($changes.Count -gt 0) { throw 'Local tracked source changes exist. Commit or stash them manually before updating.' }
    Write-Host 'Checking for Nexus updates...'
    Invoke-NexusGit @('fetch','--no-tags','origin','nexus') | Out-Host
    $remote = Invoke-NexusGit @('rev-parse','FETCH_HEAD')
    $local = Invoke-NexusGit @('rev-parse','HEAD')
    & git.exe -C $root merge-base --is-ancestor $local $remote
    if ($LASTEXITCODE -ne 0) { throw 'The local nexus branch is ahead of or diverged from origin. Automatic updates will not reset it.' }
    $revisionFile = Join-Path $bundle 'build-revision.txt'
    $installed = if (Test-Path -LiteralPath $revisionFile) { (Get-Content -LiteralPath $revisionFile -Raw).Trim() } else { '' }
    if ($installed -eq $remote) {
        Write-Host 'Nexus is up to date.'
        return
    }

    # The branch may have a newer, unfinished build. Choose the newest
    # published revision on its first-parent history, not an unbuilt HEAD.
    if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
    $prebuilt = $false
    $target = $remote
    if (-not $BuildFromSource) {
        $download = Join-Path $stage 'download'
        New-Item -ItemType Directory -Path $download -Force | Out-Null
        $listing = Join-Path $download 'releases.json'
        Get-NexusDownload 'https://api.github.com/repos/mattwhyy/Nexus/releases?per_page=100' $listing
        $releases = Get-Content -LiteralPath $listing -Raw | ConvertFrom-Json
        $available = @{}
        foreach ($r in $releases) {
            if (-not $r.draft -and $r.tag_name -match '^nexus-build-([0-9a-f]{40})$') {
                $rev = $Matches[1]
                $names = @($r.assets | ForEach-Object { $_.name })
                if ($names -contains 'Nexus-windows-x64.zip' -and $names -contains 'Nexus-windows-x64.sha256') {
                    $available[$rev] = $true
                }
            }
        }
        $history = @(Invoke-NexusGit @('rev-list','--first-parent',$remote))
        $candidate = $history | Where-Object { $available.ContainsKey($_) } | Select-Object -First 1
        if ($candidate) {
            $target = $candidate
            if ($installed -eq $target) {
                Write-Host 'Nexus already has the newest published build. A newer source commit may still be compiling.'
                return
            }
            Write-Host "Installed revision: $installed"
            Write-Host "Published candidate: $target"
            if ($installed -match '^[0-9a-f]{40}$') {
                # First-parent history selects the release; Git itself checks
                # ancestry, including merged commits and case-normalized IDs.
                & git.exe -C $root cat-file -e "$installed^{commit}" 2>$null
                if ($LASTEXITCODE -ne 0) { throw "Installed revision $installed is not present in the local Git history. Keeping the installed version." }
                & git.exe -C $root merge-base --is-ancestor $installed $target
                $ancestorExit = $LASTEXITCODE
                if ($ancestorExit -eq 1) { throw "Published candidate $target is not a descendant of installed revision $installed. Keeping the installed version." }
                if ($ancestorExit -ne 0) { throw "Git could not verify update ancestry (exit $ancestorExit)." }
            }
            $release = "https://github.com/mattwhyy/Nexus/releases/download/nexus-build-$target"
            $sum = Join-Path $download 'Nexus-windows-x64.sha256'
            $zip = Join-Path $download 'Nexus-windows-x64.zip'
            Write-Host "Downloading published Nexus $($target.Substring(0,7))..."
            Get-NexusDownload "$release/Nexus-windows-x64.sha256" $sum
            Get-NexusDownload "$release/Nexus-windows-x64.zip" $zip 600
            $expected = (Get-Content -LiteralPath $sum -Raw).Trim()
            if ($expected -notmatch '^[a-fA-F0-9]{64}$' -or (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ine $expected) {
                throw 'Prebuilt archive checksum mismatch.'
            }
            Expand-Archive -LiteralPath $zip -DestinationPath $stage
            Remove-Item -LiteralPath $download -Recurse -Force
            $prebuilt = $true
        }
    }
    if (-not $prebuilt) {
        if (-not $BuildFromSource) {
            Write-Host 'No compatible published Nexus update yet. The current version will remain installed.'
            return
        }
        if ($local -ne $remote) { Invoke-NexusGit @('merge','--ff-only',$remote) | Out-Host }
        $target = $remote
        Write-Host "Building Nexus $($remote.Substring(0,7))..."
        & (Join-Path $root 'Build.ps1') -BundlePath $stage
    } else {
        Write-Host 'Prebuilt Nexus downloaded and checksum verified; no Cargo build required.'
        # Binary installs never modify the source checkout.
    }
    # A verified checksum is not enough if the published archive omitted a
    # required file. Refuse incomplete releases before shutting down Nexus.
    foreach ($required in @('Nexus.exe','Update.ps1','desktop-update-core.ps1','build-revision.txt')) {
        if (-not (Test-Path -LiteralPath (Join-Path $stage $required) -PathType Leaf)) {
            throw "Incomplete Nexus release: missing $required. The current installation was not changed."
        }
    }
    if ((Get-Content -LiteralPath (Join-Path $stage 'build-revision.txt') -Raw).Trim() -ne $target) { throw 'Built revision does not match the selected release.' }

    # Explicit recovery invocation can retain this trusted, fetched updater
    # when installing a release whose bundled script predates the fix.
    # Include the refreshed scripts in the same backup/rollback transaction.
    if ($RefreshUpdater -and $prebuilt) {
        Copy-Item -LiteralPath $PSCommandPath -Destination (Join-Path $stage 'Update.ps1') -Force
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'desktop-update-core.ps1') -Destination (Join-Path $stage 'desktop-update-core.ps1') -Force
    }

    # The Update now click authorizes a graceful restart. Only stop after
    # verification succeeds, so downloads do not interrupt the desktop.
    $startAfter = $true
    Close-Nexus
    Assert-Stopped
    # Use the same transaction as the Cloudtap local installer.
    $files = @(Get-ChildItem -LiteralPath $stage -Recurse -File | ForEach-Object {
        $_.FullName.Substring($stage.Length + 1)
    } | Where-Object { $_ -notmatch '^data[\\/]' -and $_ -ne 'build-revision.txt' })
    $files += 'build-revision.txt'
    $changed = @(Install-ProgramFiles $stage $bundle $backup $files)
    try {
        $null = Start-VerifiedProgram $exe @('--nexus-skip-update')
        $started = $true
    } catch {
        if (@(Running-Nexus).Count -eq 0) {
            Restore-ProgramFiles $bundle $backup $changed
            $changed = @()
        }
        throw
    }
    Write-Host 'Nexus updated and restarted. Previous program files retained for recovery.'
} catch {
    $failed = $true
    $message = $_.Exception.Message
    Write-Host "Nexus update stopped: $message" -ForegroundColor Yellow
    if (Test-Path -LiteralPath $data) {
        $details = ($_ | Format-List * -Force | Out-String)
        Add-Content -LiteralPath (Join-Path $data 'update-log.txt') -Value "$(Get-Date -Format o) $details" -ErrorAction SilentlyContinue
        Write-Host "Diagnostic log: $(Join-Path $data 'update-log.txt')"
    }
} finally {
    if ($lock) { $lock.Dispose() }
    if ($startAfter -and -not $started -and (Test-Path -LiteralPath $exe) -and @(Running-Nexus).Count -eq 0) {
        Start-Process -FilePath $exe -ArgumentList '--nexus-skip-update'
    }
}
if ($failed) { exit 1 }
