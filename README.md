# Nexus

A personal Windows desktop suite: Dynamic Island, taskbar, Start and system menus, Explorer, HyperSearch and HyperTask.

Phase 1 consolidates the distribution and runtime routing; it does not yet link both UI engines into one binary.

## Build and run

Use the x64 Windows MSVC Rust toolchain, Visual Studio C++ build tools and Windows SDK.

1. Quit the old PixelPerch and disable the installed rustyfiles Dock in its settings before testing. Do not select rustyfiles as the Windows shell.
2. Run `.\Build.ps1` in PowerShell.
3. Open `dist\Nexus\Nexus.exe`. Keep NexusExplorer.exe in the same folder.
4. Optionally copy the old PixelPerch config.toml into dist\Nexus\data (keep startup and updates off and taskbar.rustyfiles on). Do not copy the full rustyfiles profile; the new Explorer has its own profile.
5. The build imports an existing HyperTask installation into Nexus's private add-ons folder if available. Otherwise install HyperTask in Nexus Explorer's add-ons page, or use the Windows Task Manager fallback.

## Runtime architecture

- Nexus.exe: island and taskbar, plus a separate crash-recovery watchdog mode.
- NexusExplorer.exe: GPUI file manager, search and the on-demand Start/system menu host. No installed rustyfiles executable is required for these explicit routes.
- Nexus Explorer's own dock/shell command modes are blocked in the packaged binary; the upstream menu code is retained.
- Explorer data is stored in dist\Nexus\data\explorer, with independent single-instance pipes. The island retains dist\Nexus\data\config.toml.
- HyperTask remains an optional binary add-on, not yet linked or vendored from source.

Windows integration settings, remaining upstream labels and special helper routes still need an audit. The original source trees and license notices are preserved. Do not register this experimental build as your Windows shell or default file manager until the integration has been tested.

## Development

Next: audit remaining stock-app paths and duplicated services, integrate menus into the Explorer GPUI runtime, unify settings/appearance, vendor HyperTask, and investigate a single Rust executable with isolated watchdog mode.

Original project MIT licenses: PixelPerch/LICENSE and rustyfiles/LICENSE. The Nexus mark is a white geometric N on black.
