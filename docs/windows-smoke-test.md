# Windows smoke test — shared Explorer menus

Run from the Nexus branch in a separate dist directory with both original applications closed (especially the rustyfiles dock). Do not register as the Windows shell or default file manager during this test.

- Build: .\Build.ps1. Run dist\Nexus\Nexus.exe. Confirm the top island and taskbar.
- Cold left-click Start. Its popup should appear without a folder window. Right-click Start: check the system menu, including Task Manager.
- Click Search and open a folder from the Start menu; verify Explorer, search and both menus work in the same long-lived NexusExplorer PID.
- With Explorer open, alternate left/right Start, change monitor, and open a folder from search. Check that the Explorer theme does not become transparent.
- Close Explorer while Start is visible; close Start, then wait at least 35 seconds. If Explorer is not configured to run in the background, the primary NexusExplorer should exit. Reopen Start and repeat.
- Open a settings or search window and wait at least 35 seconds; it must not be closed by the menu cache.
- Launch NexusExplorer.exe --dock, --shell and --pixelperch-menus separately; none should start a second taskbar or legacy host.
- Exit Nexus normally. Verify the Windows taskbar returns; test the watchdog only with no active file operations.

Inspect process roles (brief launch helpers and the separate Nexus watchdog are expected):

```powershell
Get-CimInstance Win32_Process |
  Where-Object { $_.Name -match 'Nexus|rustyfiles|PixelPerch|HyperTask' } |
  Select-Object ProcessId, ParentProcessId, Name, CommandLine |
  Format-Table -Wrap
```

This checklist describes expected results, not verified results. This branch has not been built or GUI-tested on Windows.
