<div align="center">
  <img src="assets/nexus.svg" alt="Nexus logo" width="92">
  <h1>Nexus</h1>
  <p>A personal, vibe-coded Windows desktop UI.</p>
  <p><a href="https://github.com/mattwhyy/Nexus/releases">Builds & releases</a> · <a href="https://github.com/mattwhyy/Nexus/tree/nexus">Source</a></p>
</div>

**This README was written by Codex. The only reason the repo is public is so that I can have unlimited GitHub Action minutes.**

Nexus is my attempt at making Windows feel a little more like *my* operating system. It's a personal project, built with a lot of AI-assisted coding and some very opinionated UI choices. I wanted the Dynamic Island, taskbar, file manager and task manager I was already using to feel like one app instead of three unrelated ones.

This is not a new operating system or a polished commercial product. It's an experimental desktop customization project for Windows, based on existing open-source software. Expect bugs, unfinished features and occasional questionable decisions.

## What's in it?

- A Dynamic Island with media controls, clipboard, calendar and notification panels.
- A replacement taskbar with Start, search, pinned apps and window previews.
- A built-in tabbed file explorer and quick search.
- A built-in task manager.
- One Nexus Settings window and a shared appearance. The default look is solid black with a purple accent.
- A portable build and an optional updater.

All of the main components are built into `Nexus.exe`. Some run as separate process roles, including the taskbar recovery watchdog, so a single executable does not mean a single process.

## Try it

Nexus targets Windows 11 x64. Development happens on the [`nexus` branch](https://github.com/mattwhyy/Nexus/tree/nexus).

If a build is available under [Releases](https://github.com/mattwhyy/Nexus/releases), download the Windows x64 ZIP and its SHA-256 checksum, verify the archive, and extract it to a writable folder. Launch `Nexus.exe`. Builds are experimental and may be unsigned.

To build it yourself, install Git, Rust (Windows x64 MSVC), Visual Studio C++ Build Tools and the Windows SDK. Then open PowerShell:

```powershell
git clone -b nexus https://github.com/mattwhyy/Nexus.git
cd Nexus
.\Build.ps1
.\dist\Nexus\Nexus.exe
```

Quit other taskbar replacements before starting Nexus. Keep Windows Explorer available as a fallback. Nexus is not intended to replace the Windows shell permanently. Quit Nexus normally to restore the stock taskbar.

Settings and other local data live in the `data` folder next to the executable. Start with Windows is optional. Notifications require a separate, opt-in Windows permission setup; see [development notes](docs/windows-smoke-test.md). Don't disable Windows notification banners until Nexus is actually receiving them.

### Updates

For a source-checkout installation, use Nexus Settings → General → Startup & updates. The updater prefers a precompiled release matching the fetched development commit and keeps the previous executable if compilation or installation fails. Automatic checks never compile locally; a manual update can offer a source build if a binary isn't available.

The current updater still expects the original Git checkout. If you only downloaded a ZIP, update manually by replacing the program files with a new verified release while Nexus is closed. Keep your `data` folder.

## Credits

Nexus is a modification and integration of these projects, not a claim that I wrote their original code:

- [PixelPerch](https://github.com/Rover1218/PixelPerch) by Rover1218 — Dynamic Island and native taskbar ([MIT](PixelPerch/LICENSE)).
- [rustyfiles](https://github.com/gelenmedya/rustyfiles) by Özer Güzel (gelenmedya) — Explorer, Start menu, search and GPUI interfaces ([MIT](rustyfiles/LICENSE)).
- [HyperTask](https://github.com/gelenmedya/hypertask) — Task Manager, vendored from v0.3.0 ([MIT](rustyfiles/crates/nexus-task/LICENSE), [upstream details](rustyfiles/crates/nexus-task/UPSTREAM.md)).

The upstream source trees and license notices are retained, including third-party assets and fonts under their respective licenses. See the [Inal Sans license](rustyfiles/crates/rf-app/assets/fonts/InalSans-OFL.txt).

Nexus is an independent personal project, not affiliated with Microsoft or the original projects. Use it at your own risk; there is no support commitment or guarantee that it will work on your setup.

For implementation details, testing and known limitations, see [development notes](docs/development.md) and [the Windows smoke tests](docs/windows-smoke-test.md).

### Assistant

Click the island's Assistant tab to open a small, standalone ChatGPT window immediately. It opens the official Temporary Chat page in Brave, Edge or Chrome app mode (no ordinary browser-tab fallback); sign into your existing account if necessary and verify Chat, Instant and Temporary Chat before sending. The browser may reuse its profile and choose the final window bounds. No API billing, private endpoints, injected scripts, credential access, or automatic submissions are involved.

Shift-click the Assistant tab, or choose Tools > Ask AI, to use Nexus's native screenshot overlay. Drag a rectangle or click a window; Esc cancels. Nexus copies the confirmed crop to the clipboard and opens ChatGPT, where Ctrl+V attaches it for review. It does not save a separate screenshot file or send it to ChatGPT. Freehand markup is not implemented in the native picker. The bottom taskbar's auto-hidden pill has independent width (140–480 DIP, default 220) and thickness (2–12 DIP, default 6, matching the island's default thin line) controls in Taskbar settings.

Windows shortcut replacement is session-only and can be turned off in General. Win+S and Ctrl+Shift+Esc route to Nexus Search and Task Manager, with explicit Windows fallback controls. The notification panel has a native Windows center fallback, refresh and a local banner test.
