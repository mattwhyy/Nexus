# Shared Windows desktop update transaction (Nexus / Cloudtap).
# The caller stages and validates the package and asks its own processes to
# quit gracefully. Never kill a process, change user data, or reset Git.
# Windows PowerShell 5.1 coerces $null to an empty string for a .NET
# string parameter. NullString.Value passes a real null backup filename
# to File.Replace; the independent rollback copies are kept in $Backup.
function Restore-ProgramFiles([string]$Destination,[string]$Backup,[string[]]$Changed) {
    for ($i=$Changed.Count-1; $i -ge 0; $i--) {
        $rel=$Changed[$i]; $dest=Join-Path $Destination $rel; $old=Join-Path $Backup $rel
        if (Test-Path -LiteralPath $old -PathType Leaf) {
            $tmp="$dest.rollback-$PID"
            Copy-Item -LiteralPath $old -Destination $tmp -Force
            if (Test-Path -LiteralPath $dest) { [IO.File]::Replace($tmp,$dest,[System.Management.Automation.Language.NullString]::Value) }
            else { [IO.File]::Move($tmp,$dest) }
        } elseif (Test-Path -LiteralPath $dest -PathType Leaf) {
            Remove-Item -LiteralPath $dest -Force
        }
    }
}
function Install-ProgramFiles([string]$Stage,[string]$Destination,[string]$Backup,[string[]]$RelativeFiles) {
    $changed=New-Object 'System.Collections.Generic.List[string]'
    if (Test-Path -LiteralPath $Backup) { Remove-Item -LiteralPath $Backup -Recurse -Force }
    New-Item -ItemType Directory -Path $Backup -Force | Out-Null
    try {
        foreach ($rel in $RelativeFiles) {
            if ([IO.Path]::IsPathRooted($rel) -or $rel -match '(^|[\\/])\.\.([\\/]|$)' -or $rel -match '^data([\\/]|$)') { throw "Unsafe update path: $rel" }
            $src=Join-Path $Stage $rel; $dest=Join-Path $Destination $rel; $old=Join-Path $Backup $rel
            if (-not (Test-Path -LiteralPath $src -PathType Leaf)) { throw "Missing staged file: $rel" }
            New-Item -ItemType Directory -Path (Split-Path -Parent $dest) -Force | Out-Null
            if (Test-Path -LiteralPath $dest -PathType Leaf) {
                New-Item -ItemType Directory -Path (Split-Path -Parent $old) -Force | Out-Null
                Copy-Item -LiteralPath $dest -Destination $old
            }
            $changed.Add($rel)
            $tmp="$dest.update-$PID"
            Copy-Item -LiteralPath $src -Destination $tmp -Force
            try {
                if (Test-Path -LiteralPath $dest) { [IO.File]::Replace($tmp,$dest,[System.Management.Automation.Language.NullString]::Value) }
                else { [IO.File]::Move($tmp,$dest) }
            } finally { if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Force } }
        }
        return $changed.ToArray()
    } catch {
        Restore-ProgramFiles $Destination $Backup $changed.ToArray()
        throw
    }
}
function Start-VerifiedProgram([string]$Exe,[string[]]$Arguments=@(),[int]$StartupSeconds=6) {
    $params=@{FilePath=$Exe;WorkingDirectory=(Split-Path -Parent $Exe);PassThru=$true}
    if ($Arguments.Count) { $params.ArgumentList=$Arguments }
    $p=Start-Process @params
    if ($p.WaitForExit($StartupSeconds*1000)) { throw "Updated program exited during startup (exit $($p.ExitCode))." }
    return $p
}
