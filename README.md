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

For a source-checkout installation, use Nexus Settings → General → Startup & updates. The updater prefers a precompiled release matching the fetched development commit and keeps the previous executable if compilation or installation fails. Automatic checks never compile locally; a manual update can offer a source build if a binary isn't available. Manual updates show progress in Settings and save console output to `data/update-console.log` without opening a terminal.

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

The Assistant is a native, temporary chat inside the island. Groq Qwen 3.8 27B is the only supported provider and model. Connect a Free-plan Groq API key, then Refresh. Keys are encrypted with Windows DPAPI locally. Requests use bounded history and omit previous screenshots. There is no automatic paid or alternate-provider fallback.

Open Assistant with Ctrl+Alt+Space or the island tab. The theme-colored orb, chat bubbles, streaming text, formatted code and common Markdown, native scrollbar, and vertically growing island (up to 40% of the monitor height) are native. The visible conversation stays in memory across collapses; opening it consumes no API requests. Groq sends only up to 2,400 characters of earlier text on each turn and omits old images. The plus button clears the current chat, including model context. Copy and edit the latest exchange; retry is read-only and unavailable after actions or image messages.

Shift-click Assistant or use Capture or Tools > Ask AI to select a screen region. Use the pen, highlighter, undo and remove controls in its preview. The marked crop is encoded only when sent, with no separate screenshot file or clipboard write. Actions are always available. Direct typed requests for non-destructive additions may run automatically; ambiguous and screenshot-derived requests, and reading private reminders, require confirmation. Clear whole-minute timer commands run offline and never replace a running timer. No access to external calendar accounts or normal ChatGPT history.

Windows shortcut replacement is session-only and can be turned off in General. Win+S and Ctrl+Shift+Esc route to Nexus Search and Task Manager, with explicit Windows fallback controls. The notification panel has a native Windows center fallback, refresh and a local banner test.

### Offline voice commands (experimental)

In Assistant, click the single microphone button beside the message field to enable wake recognition; click again to release the microphone. Say **Hey Nexus**, then a command within eight seconds, or use one continuous phrase. The assistant opens for recognised speech and can speak brief local replies. Say **turn off voice replies** to silence those replies. Shift-click the disabled mic for dictation, or say **dictate a question** and review the draft before sending. The toggle is session-only and off at launch; hiding or pausing the island stops recognition. Windows English speech recognition and microphone permission are required. The initial implementation uses the built-in Windows SAPI recognizer through an invisible, owned .NET Framework speech helper. This is a temporary evaluation host: once the speech engine is selected and tested, integrate recognition directly into Nexus without PowerShell. It uses a finite local command grammar, no cloud speech service, no audio files and no model download. A local command never uses Groq or adds the transcript to provider history. Try Open Cloudtap, Play music, Pause music, Next song, Previous song, Set volume to thirty percent, or Set a timer for five minutes. Typed arithmetic (e.g. What's 15% of 240?) also works locally. App names are discovered at each voice activation, and common aliases are included. Voice does not run arbitrary shell commands or automatically submit questions to the AI. Recognition quality, microphone lifecycle and resource usage require a live Windows smoke test.

### On-screen lyrics (Nexus)

The Music tab's **Lyrics · Off / On** button enables lyrics within the closed island, directly below its clock, date and artwork. The opt-in is saved in `[music] screen_lyrics`; default is off. Say **Hey Nexus, turn on lyrics** or **Hey Nexus, turn off lyrics** when hands-free voice is enabled, or type the same commands in Assistant. No Groq requests are used. As with the existing inline lyrics, enabling this feature sends track title, artist, album and duration to LRCLIB to find synced lines. Word highlighting is estimated from line timestamps, not exact word timings. The island expands using its existing shape animation, targets a 16 ms redraw interval during lyrics, preserves the clock row, and is hidden when playback pauses, lyrics are absent, or the shell is paused/hidden. Instrumental gaps use a slower timer; disabled/paused playback has no lyrics timer. The inline lyric preference is separate.

The temporary Windows speech host now recognizes basic spoken binary arithmetic (whole-number operands 0–1000: plus, minus, times, divided by, percent of). For example, “Hey Nexus, what is fifteen percent of two hundred forty?” returns a local result. **Dictate** in Assistant opens a separate one-shot Windows dictation grammar, populating a draft for review; press Send yourself to ask Groq. Hands-free listening never enables freeform dictation. No recognized audio is transmitted by Nexus. Recognition accuracy and latency still require Windows testing.
