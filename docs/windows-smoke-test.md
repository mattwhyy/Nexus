# Windows smoke test — unified executable and shared Explorer menus

Run from the Nexus branch in a separate dist directory with both original applications closed (especially the rustyfiles dock). Do not register as the Windows shell or default file manager during this test.

- Build: .\Build.ps1. Confirm dist\Nexus contains Nexus.exe and no NexusExplorer.exe. Run Nexus.exe. Confirm the top island and taskbar.
- Run Nexus.exe --nexus-explorer directly; it must open a folder window rather than starting another island. Run Nexus.exe --settings; it must open the native shell settings.
- Run the mode-routing tests with cargo test -p rf-app --features nexus --bin nexus from the rustyfiles directory.
- Cold left-click Start. Its popup should appear without a folder window. Right-click Start: check the system menu, including Task Manager.
- Click Search and open a folder from the Start menu; verify Explorer, search and both menus work in the same long-lived Explorer-mode Nexus PID.
- With Explorer open, alternate left/right Start, change monitor, and open a folder from search. Check that the Explorer theme does not become transparent.
- Close Explorer while Start is visible; close Start, then wait at least 35 seconds. If Explorer is not configured to run in the background, the primary Explorer-mode Nexus process should exit. Reopen Start and repeat.
- Open a settings or search window and wait at least 35 seconds; it must not be closed by the menu cache.
- Launch Nexus.exe --dock, --shell and --pixelperch-menus separately; none should start a second taskbar or legacy host.
- Exit Nexus normally. Verify the Windows taskbar returns; test the watchdog only with no active file operations.

Inspect process roles (brief launch helpers and the separate Nexus watchdog are expected):

```powershell
Get-CimInstance Win32_Process |
  Where-Object { $_.Name -match 'Nexus|rustyfiles|PixelPerch|HyperTask' } |
  Select-Object ProcessId, ParentProcessId, Name, CommandLine |
  Format-Table -Wrap
```

Check that the combined lockfile was updated and inspect the resulting executable's icon and ProductName. Try the Explorer restart command and verify it reopens the Explorer, not the native island.

This checklist describes expected results, not verified results. This branch has not been built or GUI-tested on Windows.

## Task Manager integration

- Run `Nexus.exe --nexus-task-manager` with no installed HyperTask. Verify Processes, Performance, Services, Startup, Connections and Sensors, and inspect live CPU/RAM figures.
- Open Task Manager from both the native taskbar and the Explorer system menu. A second request should bring the existing Nexus task-manager window forward, not start a persistent duplicate.
- Restart Task Manager as administrator via its own button and confirm the elevated process still has the `--nexus-task-manager` role. Declining UAC must leave the original window open.
- Close the window and confirm its process and collector exit. The original HyperTask shortcut and Windows IFEO replacement must remain untouched. Existing legacy add-on files are deliberately not deleted.
- Check the task-manager crate with `cargo test -p nexus-task` from the rustyfiles directory. Verify `data/task-manager` is private to Nexus and the task manager follows Explorer appearance changes.

## Shared appearance

- Open Nexus Settings > General, use Explorer settings, Appearance and Task Manager buttons. Change Explorer's theme and accent while the shell and Task Manager are open. Check light/dark/black, system appearance, solid versus glass and accent; the shell maps the colours rather than copying all GPUI theme tokens.
- Existing profiles can enable Shared appearance on the native Appearance page; new profiles enable it automatically. Select a local island swatch to opt out. Confirm the original local custom themes are retained and Explorer's settings are not written by the shell.
- Temporarily damage Explorer settings.toml while the shell is open; the shell should keep the last valid shared appearance until a valid file is saved.


## Idle and isolation regression

- Disable the old PixelPerch startup entry before testing; Nexus uses its own entry and will not delete the original.
- After starting Nexus without opening any other module, run `./Inspect-Nexus.ps1`. Record the roles, working sets and CPU sample; the shell and crash-recovery watchdog are expected.
- Open Start and close it; wait 35 seconds. Open and close Explorer, Search and Task Manager, and repeat the sample. With fresh settings (background mode off), no permanent standalone menu host, old dock, prewarmed DirectLook or external HyperTask should remain.
- Check file preview (Space) opens on demand and search shortcut opens the built-in HyperSearch. Test file-name search with the optional index off, then enable it if required and verify indexed search separately.
- Start a standalone rustyfiles file-manager window (not its dock), then launch Nexus Explorer and change folders. Neither should receive the other's launch requests. Close Nexus Explorer; the original window must remain open. Repeat for DirectLook if installed.
- Restart Nexus Task Manager as administrator and open Nexus Explorer as a normal user. An elevated task-manager role must not be mistaken for an elevated Explorer.
- Verify Nexus still restores Windows' taskbar on normal exit; preserve the watchdog. Do not run both taskbar replacements simultaneously.
- Compare repeat samples under similar workloads. No memory or CPU savings are claimed until measured on Windows.


## Unified Settings follow-up

- Open Settings from the shell tray. Confirm it opens the GPUI appearance tab and not the native settings window. Use **Appearance > Theme and colours > Use frosted glass**. Verify the shared setting is enabled and compare Start, Explorer, Task Manager, the island and taskbar.
- Select Black with HyperGlass. The native shell must remain translucent (unless Solid when closed is enabled) even if an old local profile had opacity 100%. Change the shared accent and glass surface/tint; then opt out and confirm local themes remain available.
- Open Island & taskbar, check the shell general, geometry, taskbar, tabs, music and clipboard pages. Change a toggle, choice, numeric stepper and panel selection. Confirm the shell updates without restarting. Search for a shell setting. Use the advanced native editor for calendar feeds or other specialized rows.
- Open General > Task Manager, change chart animations to Power saving or Off, close Task Manager and reopen it. The saved mode should be used unless the environment explicitly overrides it. Test all standard Explorer settings as well.
- These changes have not been built or GUI-tested yet.

## Notification identity and startup

- Rebuild and confirm that the SDK manifest tool updated the executable. Launch normally without registering identity, then open the Notifications tab and use Set up. Accept the exact locally generated certificate only if desired. Restart Nexus and allow Windows notification access. Verify `Get-AppxPackage -Name Nexus.Personal` and that no upstream package is needed.
- Send a normal notification; verify the island receives it. Disable only that application's Windows banners and enable the Nexus without-banners switch. Verify new notifications still reach the notification center and island. Do not disable global notifications. Rebuild and verify the identity survives. Test removing and re-registering the package with Nexus exited.
- Enable Start with Windows and check `Get-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\Run -Name Nexus`. Sign out and in to verify shell and watchdog start once. Turn the option off to verify the entry is removed.

## File Explorer pin

- Open Island & taskbar > Taskbar, enable Pin File Explorer. Confirm a yellow folder icon appears even when all Explorer windows are closed. Left-click it: it must launch Nexus.exe --nexus-explorer, not Windows Explorer or the shell role. Open two browser windows; both should group under the same pin. Task Manager should not join it. Right-click the icon and verify pin/unpin, launch and close options. Drag it to reorder, restart, and verify persistence. Unpin and close all windows; the icon should disappear and remain unpinned after restart. Windows Explorer pins are preserved separately.

## Updates

- Build normally; check build-revision.txt matches HEAD. Run Update.ps1 with no changes and confirm it skips Cargo. Enable automatic updates and launch: verify once-per-day check, no extra permanent process, and shell startup afterwards. Test offline or Git authentication failure (old shell should start and log the error).
- With a newer fast-forward commit, run Update now from settings. Verify staging completes before requesting normal quit; close all roles and press Enter. Check settings, pinned apps and notification identity survive; build revision advances. Introduce a compile failure in a disposable test checkout and verify the installed executable stays unchanged. Check a running elevated role prevents replacing Nexus. No source reset, process kill or elevation should be requested by the updater.

## Dedicated Settings, appearance migration and notification retry

- After updating and closing all old roles, launch Nexus. Check the original Explorer TOML backup and the unified-appearance-v1 marker. Verify the shell, Start, Explorer and Task Manager are black/solid with a purple accent. Change Appearance once, restart and verify the new choice remains (no re-migration). Check old pinned applications and all other settings are retained.
- Open Settings from the shell, taskbar, File Explorer and Task Manager gear. Verify one window comes forward with the right section, no Explorer tabs/sidebar, and that closing an Explorer window leaves the separate Settings window alive. Check Settings search, reset confirmation and prompt dialogs. Test DirectLook and the advanced native editors separately.
- In Settings > Island & taskbar > Notifications, click Set up. Check that the console remains visible, including errors, and data/notification-setup.log exists. Verify Get-AppxPackage -Name Nexus.Personal, restart the shell and grant access. If denied, allow access in Windows privacy settings and use Try again in the island. Test notification mirroring before turning off individual Windows banners.

- Verify ten top-level Settings categories, General > Startup & updates, and separate Taskbar, Task Manager and Notifications. Toggle Show advanced options, check search and legacy deep links. Confirm About has no upstream Reddit/Discord/donation/update links and still exposes the license folder.

- Test prebuilt updates with an authenticated gh CLI and a matching private release; verify checksum rejection, no Cargo invocation and preserved data. With no release or no gh login, auto-update must launch the old shell without compiling; Update now must offer optional local compilation.

## Public release menus and notification setup

- With Black and Solid selected, open both Start and its right-click system menu. Both must be opaque black; check Light/Glass changes as well. Right-click the taskbar: verify Taskbar settings, the File Explorer pin toggle, auto-hide, restore Windows taskbar and Nexus lifecycle controls. Right-click the island: verify Island settings and island pause instead of taskbar-specific controls.
- Download a public release with Windows Explorer. Windows PowerShell RemoteSigned may block the extracted unsigned Nexus-Identity.ps1 because it retains Mark of the Web. Review the script against the release's source, then use the specific file's Properties > Unblock (or Unblock-File -LiteralPath) only if trusted. Do not change execution policy or disable Defender. If AllSigned or a managed policy requires signing, do not bypass it. Retry notification registration and check its log; this does not establish that Windows granted notification access.

- HyperSearch in Nexus must not show the old rustyfiles lightning logo or a replacement mark. Right-click the island on a monitor with an active Nexus taskbar: verify the same themed, rounded native flyout renderer and icons as the taskbar, the correct Island settings route, Escape/click-away dismissal, and pause/restart/quit. If no Nexus taskbar exists on that monitor, the Windows popup menu is the recovery fallback.

## Collapsed taskbar

- With bottom taskbar Auto-hide enabled, adjust Collapsed pill thickness between 2 and 12 DIP and width between 140 and 480 DIP in Taskbar settings. Verify it matches the top island's thin-line thickness when set to the same value, remains centered, animates, and can be hovered/clicked to expand at 100% and 150% scaling. Fullscreen hiding remains unchanged.

## Shortcut replacement and notification diagnostics

- General > Startup & updates > Use Nexus keyboard shortcuts is on by default for Nexus. Win+S should open Nexus Search; Ctrl+Shift+Esc should open Nexus Task Manager. Holding either shortcut must not open repeatedly, and other shortcuts must pass through. The hook is session-only and removed when Nexus exits or the toggle is turned off. Verify normal shortcuts are restored. The search header's Windows Search button injects Win+S, which the hook explicitly ignores. Test the direct Windows Task Manager button. No IFEO or persistent registry replacement is used.
- Notifications: leave Windows global notifications enabled; check Do Not Disturb and Snipping Tool app notification settings. The listener now polls periodically even when WinRT events registered. Check data/notification-status.txt for permission, read errors and counts (no notification content). The island's Test banner is a local renderer test, not proof of WinRT delivery. Windows notifications opens the native center; compare the source list there against Nexus and use Refresh. Do not disable original banners until the listener receives real notifications. Existing explicitly configured banner settings are preserved.

- Test Compact web chat with Edge installed and with Edge unavailable. The real chatgpt.com page must load using the browser's own profile and security settings. Check model and Temporary Chat manually; no prompt or screenshot may be transmitted by Nexus. Confirm File Explorer's tab-actions menu offers Open Windows File Explorer.

## Desktop menu and clock

- Right-click empty Explorer desktop space: the Nexus menu appears at the pointer on its monitor. Right-click a desktop icon, a file in Explorer or another app: the native menu remains. Shift + right-click bypasses Nexus; disabling Desktop context menu or the Nexus taskbar restores the original behavior. If UI Automation cannot positively identify blank space within its 100 ms bounded deadline, the native click remains untouched.
- Test Refresh, New folder and New text file (existing files must never be overwritten; redirected Desktop paths must work), Display settings, Personalize, Nexus Settings and Show Windows context menu. View has three icon sizes, auto-arrange and align-to-grid; Sort by has name, size, type and date. Paste invokes Explorer's own desktop background command and must preserve cut/copy and conflict prompts. Test these commands on a disposable desktop item; shell extensions and remaining options stay in the native fallback. Verify Escape and outside clicks dismiss the popup; verify mixed-DPI monitors and negative screen coordinates.
- Always show clock defaults on for Nexus; verify idle, music, maximized windows and after temporary notifications. Fullscreen hiding remains respected. Verify the Explorer Home no longer offers the upstream Quick setup or tip strip and the optional warm process switch is in Performance.

- Desktop with icons hidden: right-click an empty area of the verified Explorer desktop host; the custom popup opens, including nested WorkerW desktops. With icons shown, icon clicks must remain native. Check `data/desktop-menu.log` for the latest hit-test/popup diagnostic if the custom menu is not displayed.

## Native assistant using ChatGPT plan usage

- Fresh install via Update now: verify `assistant/Install-AssistantRuntime.ps1` and its runtime sources are packaged. Click the Assistant tab; it opens the native chat, not a browser. Install Node.js 22.12+ if missing, click Setup and finish the visible PowerShell process. Refresh; sign in in the official browser authorization flow, grant plan usage, return to Nexus. Select an eligible model, not Astra or Codex. Check the ChatGPT Usage settings and disable paid credit usage if offered. Check disconnect, cancelled sign-in, missing runtime, account/model selection, plan-limit error, and no paid API fallback.
- Ask a question, verify streamed text and New clearing transient chat. Capture a region (also Shift-click); review thumbnail, remove or send deliberately. Check cancellation never uploads a pending image. No clipboard write or image file is created by the assistant. Test pen, highlighter, undo, removal and the final marked PNG.
- Request a reminder tomorrow at 18:00. Clear direct typed requests may execute automatically; ambiguous or screenshot-derived requests must ask for confirmation. verify actual Calendar persistence, due notification and duplicate prevention. Reject a proposal; verify no reminder. List reminders requires explicit approval before sharing. Create a note and start a timer; verify existing Notes and Widgets state. A running timer is never replaced. Denied, expired, failed, malformed, duplicate or unknown calls must not silently succeed. Normal ChatGPT history, external calendars, shell execution and other unimplemented capabilities are not accessible.

## Groq provider

- Update with the usual updater; verify the Groq worker and Connect-Groq.ps1 are packaged. Groq opens by default; connect only a Free-plan key, without payment method or Developer upgrade, using the hidden local prompt. Refresh, Qwen selected by default. Check key encryption and Forget key, provider switching clears conversation and never sends it to the other provider, no automatic fallback/retry on 429. Test a screenshot, a text-only GPT-OSS selection, local action approval/denial and two-request usage count. Verify Groq streams text and aggregates complete tool calls; interrupt a partial tool call and verify nothing runs. No inference request is needed for Groq connection status or local model list. Live provider quotas and billing plan must be checked in Groq Console.

## Assistant redesign

- Use Ctrl+Alt+Space (default global shortcut) and the Assistant tab. Click outside while typing or while a response is pending, then reopen: the conversation remains in memory, and reopening does not make an inference request. The plus button clears transcript, image, and model history. Verify long responses expand only vertically to at most 40% of the monitor height, then scroll using the wheel and draggable native scrollbar. Test small screens and DPI changes, theme changes, code blocks, inline formatting, streamed Unicode and thinking dots.
- Copy the last response, edit the last prompt, and retry a text-only answer. Retry must not expose write tools or replay a prior action. Confirm that a plain timer command works even with no key and does not change request counters. A running timer must not be overwritten. Test direct reminder/note creation, private reminder-list confirmation, ambiguous screenshot calls and truthful failure feedback. Expand Usage to view the most recent request counts and remaining allowance; no paid retry/fallback.


## Offline Assistant voice

- Start fresh with voice off; verify no speech helper or microphone capture. Open Assistant with and without a Groq key; enable the single microphone button and say Hey Nexus, open Cloudtap, then check the action receipt and no provider usage. Try the wake mode while collapsed: Hey Nexus, open Cloudtap. Ordinary speech without the wake phrase must not execute a command. Test low-confidence/background speech, app aliases, an unknown app and two apps with the same name.
- Turn voice off, pause/hide the island, and close Nexus; verify the microphone is released and the owned speech host exits. Repeat rapidly to test cancellation and stale events. Temporarily deny microphone permission and test an unavailable English speech engine: show an error, never fall back to online recognition.
- Test explicit play/pause, next/previous, system volume 0/30/100 percent, timer without replacing an active timer, typed arithmetic and division by zero. No local or voice command should add provider history or use a provider request. Verify a pending screenshot is not sent by voice. Compare idle and listening CPU/RAM on the user's actual PC; no savings or recognition accuracy are claimed before measuring.


## On-screen lyrics and Explorer restoration

- Fresh profile: screen lyrics off and no separate caption window or lyrics timer. Turn on via Music tab while idle, start a song with known synced lyrics, collapse the island and ensure the caption remains visible. Try typed and wake-phrase on/off; confirm no Groq requests, toggle survives a restart and does not change inline lyrics.
- Verify that captions render inside the existing island, expand smoothly below the normal clock row, and create no separate window. Verify the shell's accent and text contrast in dark/light themes, multi-line lyrics, punctuation, high DPI and multiple monitors. Inspect estimated word timing, reduced motion, seeking backwards/forwards, track changes, pause, instrumental breaks, missing lyrics, shell pause and fullscreen hiding. No 16 ms timer while disabled or paused; no duplicate simultaneous lookup for inline and screen captions.
- With Explorer startup set to Continue and background disabled, open multiple tabs and split panes, choose an active tab, close all Explorer windows and press Win+E. Saved workspace should return, including the active tab. Verify explicit folder requests and other startup modes retain their existing behavior.
