# PixelPerch + rustyfiles

A personal Windows build with PixelPerch's island and taskbar, the actual
rustyfiles Start and system menus, HyperSearch, and HyperTask.

| Action | Opens |
| --- | --- |
| Click the Start button | rustyfiles Start |
| Right-click the Start button | rustyfiles system menu next to the button |
| Click Search or press the PixelPerch Search shortcut | HyperSearch |
| Choose Task Manager in either menu | HyperTask |
| Open a drive or choose Show in folder | rustyfiles |

The menu host opens on demand and keeps its windows for later clicks. It
ends when PixelPerch closes the connection. The installed rustyfiles copy
continues to handle folders, search, and its own background services.

## Build and run

Use the x64 Windows MSVC Rust toolchain and the Visual Studio C++ build
tools with a Windows SDK. Install rustyfiles and its HyperTask add-on
through **Settings → Add-ons**.

Run `.\Build.ps1` in PowerShell. This builds both apps into
`dist\PixelPerch-Rustyfiles`. Keep `PixelPerch.exe` and
`rustyfiles-menu-host.exe` in the same folder.

Quit the other PixelPerch copy before opening the portable one. The setup
creates a basic profile on the first build. To bring over your existing
preferences, copy the stock app's `data\config.toml` to the portable
`data` folder, enable **Use rustyfiles** under **Settings → Taskbar**,
and keep automatic updates and startup off for the portable copy.

Each upstream project retains its license and attribution under its
source directory. The repository excludes local preferences, clipboard
history, and build outputs.
