# Nexus

A personal Windows desktop suite: Dynamic Island, taskbar, Start and system menus, Explorer, HyperSearch and HyperTask.

Phase 4 vendors and links HyperTask's source into Nexus.exe alongside the shell and Explorer. The native shell, shared GPUI Explorer runtime and task manager run in separate process roles for UI and failure isolation.

## Build and run

Use the x64 Windows MSVC Rust toolchain, Visual Studio C++ build tools and Windows SDK.

1. Quit the old PixelPerch and disable the installed rustyfiles Dock in its settings before testing. Do not select rustyfiles as the Windows shell.
2. Run `.\Build.ps1` in PowerShell. The first unified build updates `rustyfiles/Cargo.lock` to include the native engine. Review and commit that lockfile, then use `.\Build.ps1 -Locked` for reproducible builds.
3. Open `dist\Nexus\Nexus.exe`. To open Explorer directly, use `Nexus.exe --nexus-explorer`. There is no NexusExplorer.exe in the new bundle.
4. Optionally copy the old PixelPerch config.toml into dist\Nexus\data (keep startup and updates off and taskbar.rustyfiles on). Do not copy the full rustyfiles profile; the new Explorer has its own profile.
5. Launch `Nexus.exe --nexus-task-manager` or use the taskbar/system menu's Task Manager action. No HyperTask installation or download is required.

## Settings and appearance

Open Nexus Settings from the island or taskbar (or run Nexus.exe --settings). Its General page links to Explorer settings, the shared Appearance page, and Task Manager. New profiles follow Explorer's theme and accent by default; existing shell profiles can enable Shared appearance under Appearance. Choosing a local island swatch opts out. Explorer owns the shared appearance file, and the native shell watches the private Explorer directory for changes; Task Manager already follows that same file. Each renderer maps the basic light/dark/black mode, solid versus glass and accent to its own palette. Custom Explorer theme packs, typography and module-specific settings are still separate; this is a shared appearance policy and settings hub, not a fully merged settings window.

## Runtime architecture

- `Nexus.exe` (no arguments): native island and taskbar; `--watchdog <pid>` starts an independent crash-recovery process of the same executable.
- `Nexus.exe --nexus-explorer`: one primary GPUI instance for the file manager, HyperSearch and Start/system menus. Menu requests use the existing single-instance handover; launch helpers exit when the primary accepts them. If no Explorer is running, a menu click starts it without opening a folder window. Hidden menu windows are retained for 30 seconds of inactivity and then cleaned up if no other UI needs the runtime. No installed rustyfiles executable is required for these explicit routes.
- Nexus Explorer's own dock/shell, preview, upstream installer and legacy standalone menu-host modes are blocked in the unified executable; Start and system menus remain available through the Nexus taskbar. The dock switch is forced off, including on settings edits.
- Explorer data is stored in dist\Nexus\data\explorer, with independent single-instance pipes. The island retains dist\Nexus\data\config.toml.
- `Nexus.exe --nexus-task-manager`: source-integrated Nexus Task Manager, with its own single-instance pipe and on-demand GPUI runtime. Appearance follows the private Explorer settings; rules use `data/task-manager`. Administrator restart and the Windows Task Manager fallback are retained. The standalone HyperTask IFEO replacement and global shortcut are intentionally disabled for the portable build.

Windows integration settings, remaining upstream labels and special helper routes still need an audit. The original source trees and license notices are preserved. Do not register this experimental build as your Windows shell or default file manager until the integration has been tested.

## Development

Next: compile and verify the unified executable on Windows, commit the resolved workspace lockfile, audit remaining helper routes, finish the settings UI consolidation and optimize background services. The original source modules remain in their directories; `rustyfiles/Cargo.toml` is the canonical build workspace.

Original project MIT licenses: PixelPerch/LICENSE, rustyfiles/LICENSE and rustyfiles/crates/nexus-task/LICENSE. HyperTask source provenance is recorded in rustyfiles/crates/nexus-task/UPSTREAM.md. The Nexus mark is a white geometric N on black.
