# Nexus

A personal Windows desktop suite: Dynamic Island, taskbar, Start and system menus, Explorer, HyperSearch and Nexus Task Manager.

Nexus vendors and links HyperTask's source into Nexus.exe alongside the shell and Explorer. The native shell, shared GPUI Explorer runtime and task manager run in separate process roles for UI and failure isolation.

## Build and run

Use the x64 Windows MSVC Rust toolchain, Visual Studio C++ build tools and Windows SDK.

1. Quit the old PixelPerch and disable its start-with-Windows entry, and disable the installed rustyfiles Dock in its settings before testing. Do not select rustyfiles as the Windows shell.
2. Run `.\Build.ps1` in PowerShell. The first unified build updates `rustyfiles/Cargo.lock` to include the native engine. Review and commit that lockfile, then use `.\Build.ps1 -Locked` for reproducible builds.
3. Open `dist\Nexus\Nexus.exe`. To open Explorer directly, use `Nexus.exe --nexus-explorer`. There is no NexusExplorer.exe in the new bundle.
4. Optionally copy the old PixelPerch config.toml into dist\Nexus\data (keep startup and updates off and taskbar.rustyfiles on). Do not copy the full rustyfiles profile; the new Explorer has its own profile.
5. Launch `Nexus.exe --nexus-task-manager` or use the taskbar/system menu's Task Manager action. No HyperTask installation or download is required.

## Settings and appearance

Nexus Settings opens the GPUI settings interface from the shell tray, island or `Nexus.exe --settings`. Appearance is the common theme, accent, font and material page for Explorer, settings, Start/system menus and Task Manager. Use **Use frosted glass** to choose HyperGlass and enable shell appearance following. New profiles use glass; existing profiles keep their current preferences until the user applies the preset.

Island & taskbar contains the native shell's settings pages, using the same model and validated config writer (toggles, choices, stepper controls for numeric settings, local themes, languages and island tabs). Specialized editors such as calendar feeds, AI lists and player selection are still available via Advanced shell controls or `Nexus.exe --shell-settings`. General > Task Manager has chart motion (applies on the next Task Manager launch) and the shared Appearance link. The native island and taskbar approximate the shared tint with their existing compositor, rather than running another HyperGlass capture engine. Local opacity is not applied over the shared glass, and the previous local theme remains available by opting out. This is not a pixel-identical rendering across the engines.

## Runtime architecture

- `Nexus.exe` (no arguments): native island and taskbar; `--watchdog <pid>` starts an independent crash-recovery process of the same executable.
- `Nexus.exe --nexus-explorer`: one primary GPUI instance for the file manager, HyperSearch and Start/system menus. Menu requests use the existing single-instance handover; launch helpers exit when the primary accepts them. If no Explorer is running, a menu click starts it without opening a folder window. Hidden menu windows are retained for 30 seconds of inactivity and then cleaned up if no other UI needs the runtime. No installed rustyfiles executable is required for these explicit routes.
- Nexus Explorer's own dock/shell, preview, upstream installer and legacy standalone menu-host modes are blocked in the unified executable; Start and system menus remain available through the Nexus taskbar. The dock switch is forced off, including on settings edits.
- Explorer data is stored in dist\Nexus\data\explorer, with independent single-instance pipes. The island retains dist\Nexus\data\config.toml.
- `Nexus.exe --nexus-task-manager`: source-integrated Nexus Task Manager, with its own single-instance pipe and on-demand GPUI runtime. Appearance follows the private Explorer settings; rules use `data/task-manager`. Administrator restart and the Windows Task Manager fallback are retained. The standalone HyperTask IFEO replacement and global shortcut are intentionally disabled for the portable build.

Windows integration settings, remaining upstream labels and special helper routes still need an audit. The original source trees and license notices are preserved. Do not register this experimental build as your Windows shell or default file manager until the integration has been tested.

## Idle behavior and verification

Nexus uses its own shell mutex, Explorer and DirectLook IPC namespaces, startup entry and profile. It does not prelaunch DirectLook, poll upstream add-on updates, start the original dock or register a second global search shortcut. New Explorer profiles default to on-demand residency and no full-drive name index (you can enable indexing and background mode in Explorer settings). Existing explicit indexing and background choices are preserved. The built-in watchdog is intentionally separate and should remain running while Nexus replaces the Windows taskbar.

For an idle fresh profile, after closing the file manager, search, preview and task manager and letting the menu cache expire, expect the shell and watchdog to remain; this is a target, not a measured result. Run `./Inspect-Nexus.ps1` in PowerShell to inspect process roles and working sets. See [the Windows smoke test](windows-smoke-test.md) for functional and isolation checks.

## Development

Next: build on Windows, resolve compiler/linker issues, commit the updated workspace lockfile, and test the complete integration before making it the daily desktop shell. A complete single settings window, all upstream labels and unused optional modules remain follow-up work. No memory or CPU performance improvement has been measured yet. The original source modules remain in their directories; `rustyfiles/Cargo.toml` is the canonical build workspace.

Original project MIT licenses: PixelPerch/LICENSE, rustyfiles/LICENSE and rustyfiles/crates/nexus-task/LICENSE. HyperTask source provenance is recorded in rustyfiles/crates/nexus-task/UPSTREAM.md. The Nexus mark is a white geometric N on black.

## Notification permission and startup

Windows notification mirroring requires an opt-in sparse MSIX identity. Build.ps1 updates the already-linked manifest with Nexus's own identity (no second manifest). Open the island's Notifications tab and select Set up, or run `powershell.exe -NoProfile -File .\dist\Nexus\Nexus-Identity.ps1` from the repo. Setup generates a non-exportable signing key on this PC, signs a small Nexus-only package and asks for administrator approval to trust its exact public leaf certificate in Trusted People. It registers for the current user without installing the three upstream programs. Restart Nexus and allow notification access. To show banners only on Nexus, disable each sender's Windows banners but leave notifications and notification center on, then enable **Pop up when Windows' banners are off** in Island & taskbar > Notifications. This does not change Windows settings automatically. To undo package registration, exit Nexus and run the identity script with `-Remove`; the local certificate remains and can be removed separately by its exact recorded thumbprint if no longer needed. Start with Windows is supported in Island & taskbar > Shell general; it writes the per-user `Nexus` Run entry pointing at the built exe.

## Updating Nexus

After the first manual `git pull origin nexus` and `./Build.ps1`, use **Island & taskbar > Shell general > Update now**, or exit Nexus and run `./Update.ps1` from the clone. The updater fetches the private `nexus` branch using the current Git credentials, fast-forwards without resetting local work, builds into a staging directory using the existing Cargo cache, and replaces the program only after a successful build and normal exit of all Nexus roles. Settings and notification identity data are retained. The previous program files are saved in `dist/.nexus-update-backup` (not an automatic runtime rollback).

Enable **Automatic updates** on the same settings page to check at most once per 24 hours on a normal launch, including sign-in if Start with Windows is enabled. The shell starts after the check/build; a failed check/build starts the existing build and logs errors to `data/update-log.txt`. Launch `Nexus.exe --nexus-skip-update` if needed to bypass the check. This opt-in tracks the development branch, not verified releases; it requires Git, Cargo, the Windows SDK and access to the private clone. No scheduled service or upstream binary downloads.

## Standalone settings and universal theme

Nexus Settings opens a dedicated window without the File Explorer tab strip, sidebar or navigation history. It shares the existing GPUI runtime and settings model. The shell opens Appearance, the taskbar opens its own settings, File Explorer opens Files, DirectLook keeps its own route, and Task Manager's gear opens General > Task Manager. The existing advanced native editors are retained for specialized lists and feeds that have not yet been ported.

The first shell launch after upgrading migrates the shared appearance to Black/OLED, solid material and a fixed purple accent (captured from the current Windows or island accent if purple; fallback #8B4DFF). The original Explorer TOML is backed up as data/explorer/settings.before-unified-appearance.toml. Other settings are preserved. Future theme changes are made in Nexus Settings > Appearance, not in per-module theme pickers. No subsequent launch re-applies the preset.

Notification setup now uses an interactive console and writes data/notification-setup.log. It first attempts per-user certificate trust and only offers the machine Trusted People step if Windows explicitly rejects that trust. Registration must verify the Nexus package is registered at the installed path before the island restarts. Windows permission is still required. Do not turn Windows notifications off entirely.

## Simplified Settings

The standalone window now uses ten Nexus categories. General contains startup and updates; Taskbar, Task Manager and Notifications have dedicated pages. Use Show advanced options for secondary pages and fine tuning; search still finds non-retired options. The unused upstream dock, desktop, add-on marketplace, seasonal effects, Ferry, Organizer, HyperMouse and developer/benchmark pages are omitted from Nexus Settings. About contains the Nexus build revision and license notices rather than upstream social links and donation/update prompts. Source and existing preference data are not deleted.

## Prebuilt updates (optional)

Automatic updates now skip compilation entirely. When the current nexus branch commit has a matching private GitHub release, the updater uses authenticated GitHub CLI (`gh auth login`) to download its zip, checks SHA-256 and the embedded build revision, then uses the existing staged installation and rollback path. Update now offers local compilation only with consent if no binary is available. You can still build explicitly with `./Build.ps1` or `./Update.ps1 -BuildFromSource`. `Publish-Nexus.ps1` packages a successfully built clean revision and publishes it as an immutable-by-convention prerelease with a commit-specific tag; it excludes all personal data and certificate material. Do not publish from an untrusted build. No workflow has been started by this change.

The optional Windows workflow is triggered only by a manually requested build tag (or workflow dispatch when available). Ordinary branch pushes never start it. When you have quota and explicitly want a release, tag the desired Nexus commit with a unique `nexus-build-request-*` tag and push that tag. The workflow builds and publishes the commit-specific release; it consumes private-repository Windows runner quota. Do not push a request tag while out of quota. The repository remains private.

## Current public release workflow

The repository is now public. This supersedes older private-repository workflow and CLI-authentication notes above. Trusted pushes to `nexus` trigger a Windows x64 build and publish a commit-specific prerelease only if compilation and packaging succeed. Pull requests do not trigger publication. The updater downloads public HTTPS release assets without GitHub CLI or a token; SHA-256 and the embedded build revision are checked. If the matching commit is still building or failed, automatic checks leave the installed version intact. A source checkout is still required by the current updater. No local settings or signing certificates are included in release archives.

## Compiled build cache

Public Windows builds now restore Cargo's compiled dependencies, build-script outputs, fingerprints and incremental artifacts from the fast profile. The cache is keyed by runner architecture, Rust toolchain, dependency manifests and commit. A later source-only commit can restore the most recent compatible cache, while Cargo still decides what actually needs recompiling. A successful build publishes its release before uploading the compiled cache. New pushes cancel obsolete runs in the same workflow concurrency group. A cache miss or eviction still requires a cold build; cache upload is best-effort and does not invalidate an otherwise published release.

## Faster iteration builds

The `fast` profile retains incremental compilation, no LTO and optimized dependencies. The three large UI crates (`rf-app`, `pixelperch`, `nexus-task`) use optimization level 2 and 64 codegen units; file-processing and graphics engine crates retain their existing optimization. The `release` profile is unchanged. Measure cold and warm builds and Explorer/animation performance before further reductions. Nexus's revision comes from the packaged `build-revision.txt` instead of forcing Explorer code to recompile for a changed Git stamp. Toolbar layout rules and their tests now compile in rf-settings rather than rf-app; this is a first small extraction, not a complete UI crate split.

CI restores exact source timestamps only for matching tracked Git blobs, and falls back to a cache from the same compiler/architecture when manifests change (Cargo still checks fingerprints). Compilation reports are attached as the `nexus-cargo-timings` artifact. A manual workflow dispatch can test sccache (incremental off) and/or LLVM lld-link; these experimental builds upload an artifact without publishing a release or saving over the ordinary incremental cache. The normal build uses the Microsoft linker. For a local linker experiment use `./Build.ps1 -FastLinker` with LLVM installed and lld-link.exe on PATH. No paid or self-hosted runner is provisioned. The first build after changing profile options can recompile affected crates; future timings are not guaranteed.
