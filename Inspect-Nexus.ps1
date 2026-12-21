param([ValidateRange(1,30)][int]$SampleSeconds = 2)

# Read-only diagnostic: does not stop applications, write settings or alter Windows.
$ErrorActionPreference = 'Stop'
function Get-NexusSnapshot {
    $rows = Get-CimInstance Win32_Process | Where-Object {
        $_.Name -match '^(Nexus|NexusExplorer|PixelPerch|rustyfiles|HyperTask|DirectLook)\.exe$'
    }
    foreach ($row in $rows) {
        $p = Get-Process -Id $row.ProcessId -ErrorAction SilentlyContinue
        if ($null -eq $p) { continue }
        $cmd = [string]$row.CommandLine
        $role = if ($row.Name -ine 'Nexus.exe') { 'Legacy / external' }
            elseif ($cmd -match '(?:^|\s)--watchdog(?:\s|$)') { 'Watchdog' }
            elseif ($cmd -match '(?:^|\s)--nexus-task-manager(?:\s|$)') { 'Task Manager' }
            elseif ($cmd -match '(?:^|\s)--directlook(?:\s|$)') { 'Preview' }
            elseif ($cmd -match '--nexus-menu=|--quick-search|--nexus-explorer|--settings=') { 'Explorer / menus' }
            else { 'Shell / other' }
        [pscustomobject]@{
            PID = $row.ProcessId
            Role = $role
            Name = $row.Name
            WorkingMiB = [math]::Round($p.WorkingSet64 / 1MB, 1)
            PrivateMiB = [math]::Round($p.PrivateMemorySize64 / 1MB, 1)
            CPUSeconds = $p.CPU
            CommandLine = $cmd
        }
    }
}
$clock = [Diagnostics.Stopwatch]::StartNew()
$before = @(Get-NexusSnapshot)
Start-Sleep -Seconds $SampleSeconds
$after = @(Get-NexusSnapshot)
$elapsed = $clock.Elapsed.TotalSeconds
$results = foreach ($p in $after) {
    $old = $before | Where-Object PID -eq $p.PID | Select-Object -First 1
    $cpu = if ($null -ne $old -and $null -ne $p.CPUSeconds -and $null -ne $old.CPUSeconds) {
        [math]::Round([math]::Max(0, $p.CPUSeconds - $old.CPUSeconds) / $elapsed / [Environment]::ProcessorCount * 100, 2)
    } else { $null }
    $p | Select-Object PID, Name, Role, WorkingMiB, PrivateMiB, @{Name='CPUPercent'; Expression={$cpu}}, CommandLine
}
$results | Format-Table -AutoSize -Wrap
# Working sets can share pages; their sum is NOT unique physical RAM use.
