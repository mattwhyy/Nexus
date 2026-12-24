//! One settings surface for the native shell and the GPUI modules.
//! Use the native model and validated config writer rather than duplicating defaults.
use std::cell::RefCell;
use std::time::{Duration, Instant};

use gpui_kit::*;
use gpui_kit::assets::IconName as L;
use gpui_kit::component::h_flex;
use pixelperch::nexus_settings as native;
use native::Control;

use crate::theme::Palette;
use crate::select_box::{Choice, select_box};
use super::{button, card, switch};

thread_local! {
    static CACHE: RefCell<Option<(Instant, Result<native::Config, String>)>> = const { RefCell::new(None) };
    static ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
    static UPDATE_CHILD: RefCell<Option<std::process::Child>> = const { RefCell::new(None) };
    static UPDATE_RESULT: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn read() -> Result<native::Config, String> {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if let Some((at, config)) = c.as_ref() {
            if at.elapsed() < Duration::from_millis(350) { return config.clone(); }
        }
        let config = native::read();
        *c = Some((Instant::now(), config.clone()));
        config
    })
}

fn report(result: Result<(), String>, cx: &mut App) {
    ERROR.with(|e| *e.borrow_mut() = result.err());
    CACHE.with(|c| *c.borrow_mut() = None);
    cx.refresh_windows();
}

fn write(table: &str, key: &str, value: &str, cx: &mut App) {
    report(native::save_key(table, key, value).map(|_| ()), cx);
}

fn launch(args: &[&str], cx: &mut App) {
    let result = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(args).spawn()).map(|_| ()).map_err(|e| e.to_string());
    report(result, cx);
}

// The transaction stays in the shared installer; Settings owns the visible
// progress and diagnostics. Capture stdout/stderr even if the script cannot start.
fn update_log_path() -> Result<std::path::PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(exe.with_file_name("data").join("update-console.log"))
}
fn update_tail() -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(update_log_path().ok()?).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(8192))).ok()?;
    let mut bytes = Vec::new();
    file.take(8192).read_to_end(&mut bytes).ok()?;
    let raw = String::from_utf8_lossy(&bytes);
    let status = raw.lines().rev().map(str::trim).find(|line| {
        ["Checking for Nexus", "Downloading published Nexus", "Prebuilt Nexus downloaded",
         "Closing Nexus safely", "Building Nexus", "Nexus updated and restarted",
         "Nexus is up to date", "Nexus already has the newest", "No newer compatible",
         "No compatible published", "Nexus update stopped:"].iter().any(|prefix| line.starts_with(prefix))
    });
    status.map(|line| line.chars().take(240).collect())
}
fn update_running() -> bool {
    UPDATE_CHILD.with(|c| c.borrow().is_some())
}
fn poll_update() -> bool {
    UPDATE_CHILD.with(|c| {
        let mut c = c.borrow_mut();
        let Some(child) = c.as_mut() else { return false };
        match child.try_wait() {
            Ok(None) => true,
            Ok(Some(status)) => {
                *c = None;
                let message = if status.success() {
                    update_tail().unwrap_or_else(|| "Update check completed. See update log for details.".into())
                } else {
                    format!("Update failed ({status}). {}", update_tail().unwrap_or_else(|| "Open the update log for details.".into()))
                };
                UPDATE_RESULT.with(|r| *r.borrow_mut() = Some(message));
                false
            }
            Err(e) => {
                *c = None;
                UPDATE_RESULT.with(|r| *r.borrow_mut() = Some(format!("Could not monitor update: {e}")));
                false
            }
        }
    })
}
fn start_update(cx: &mut App) {
    if update_running() { return; }
    let result = (|| -> Result<std::process::Child, String> {
        use std::os::windows::process::CommandExt;
        use std::process::Stdio;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let script = exe.with_file_name("Update.ps1");
        if !script.is_file() { return Err("Update.ps1 is missing; rebuild Nexus first".into()); }
        let root = std::env::var_os("SystemRoot").ok_or("Windows directory not found")?;
        let ps = std::path::PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let log = update_log_path()?;
        std::fs::create_dir_all(log.parent().ok_or("Update log directory missing")?).map_err(|e| e.to_string())?;
        let file = std::fs::File::create(log).map_err(|e| e.to_string())?;
        let err = file.try_clone().map_err(|e| e.to_string())?;
        std::process::Command::new(ps)
            .args(["-NoProfile", "-NonInteractive", "-File"]).arg(script)
            .env("GIT_TERMINAL_PROMPT", "0").env("GCM_INTERACTIVE", "Never")
            .stdin(Stdio::null()).stdout(Stdio::from(file)).stderr(Stdio::from(err))
            .creation_flags(0x08000000) // CREATE_NO_WINDOW
            .spawn().map_err(|e| e.to_string())
    })();
    match result {
        Ok(child) => {
            UPDATE_CHILD.with(|c| *c.borrow_mut() = Some(child));
            UPDATE_RESULT.with(|r| *r.borrow_mut() = None);
            report(Ok(()), cx);
            cx.spawn(async move |cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(750)).await;
                    let running = cx.update(|cx| {
                        let running = poll_update();
                        cx.refresh_windows();
                        running
                    });
                    if !running { break; }
                }
            }).detach();
        }
        Err(e) => report(Err(e), cx),
    }
}
fn error_row(p: &Palette) -> Option<AnyElement> {
    ERROR.with(|e| e.borrow().clone()).map(|e| div().p_3().text_sm().text_color(p.text_secondary).child(format!("Settings: {e}")).into_any_element())
}

pub(super) fn shared_card(p: &Palette) -> AnyElement {
    card(p, L::Palette, "Nexus appearance",
        Some("One theme, accent and material for the island, taskbar, Start, Explorer, Settings and Task Manager. Changes here apply to the entire app."),
        button("nexus-black-preset", p, "Black + purple", |_, cx| {
            crate::settings::update(cx, |s| {
                s.theme = crate::settings::ThemePref::Black;
                s.backdrop = crate::settings::BackdropPref::Solid;
                s.menu_material = crate::settings::MenuMaterial::Solid;
                if s.accent_color.is_empty() || !s.accent_color.eq_ignore_ascii_case("#8B4DFF") {
                    s.accent_color = "#8B4DFF".into();
                }
                s.theme_folder.clear();
                s.tint = None;
                s.background_image = None;
                s.windows_file_explorer_theme = false;
            });
            report(Ok(()), cx);
        }))
}

// Semantic icons for individual controls, rather than repeating the
// category glyph dozens of times. Use the existing toolkit icon family.
fn row_icon(control: &Control, fallback: L) -> L {
    let (table,key) = match control {
        Control::Toggle{table,key,..}|Control::Choice{table,key,..}|Control::Slider{table,key,..}=>(*table,*key),
        Control::Language=>return L::Languages,
        Control::Panel(name)=>return match *name {
            "music"=>L::Activity, "ai"=>L::Sparkles, "calendar"=>L::CalendarClock,
            "todo"=>L::ListChecks, "notes"=>L::FileText, "widgets"=>L::LayoutGrid,
            "tools"=>L::Wrench, "shelf"=>L::Archive, "clipboard"=>L::Copy,
            "notifications"=>L::Bell, "search"=>L::Search, "taskmgr"=>L::Gauge,
            "controls"=>L::SlidersHorizontal, "wallpaper"=>L::Image, "screentime"=>L::Clock,
            _=>fallback,
        },
        _=>return fallback,
    };
    match (table,key) {
        ("general","start_with_windows")=>L::Power,
        ("general","follow")|("taskbar","monitors"|"apps"|"tray")=>L::Monitor,
        ("general","show_tray_icon")=>L::Inbox,
        ("island","hide_in_fullscreen"|"dodge")=>L::Maximize2,
        ("island","always_clock")|("taskbar","clock")=>L::Clock,
        ("island","reserve")|("taskbar","under")=>L::Layers,
        ("island","shape")|("taskbar","shape")=>L::AppWindow,
        ("island","solid")=>L::Square,
        ("island","collapsed_w"|"expanded_w")|("taskbar","width"|"collapsed_width")=>L::ArrowLeftRight,
        ("island","collapsed_h"|"expanded_h"|"slim_h")|("taskbar","height"|"collapsed_height")=>L::ArrowUpDown,
        ("island","radius_collapsed"|"radius_expanded"|"top_offset")|("taskbar","gap"|"edge")=>L::Ruler,
        ("island","hover_delay_ms"|"collapse_delay_ms")=>L::MousePointer,
        ("popups","duration_ms")=>L::Clock,
        ("popups","volume")|("taskbar","sound"|"wheel_volume")=>L::Volume2,
        ("popups","mic")|("taskbar","mic")=>L::Activity,
        ("popups","caps_lock")=>L::Keyboard,
        ("popups","brightness")=>L::SunMoon,
        ("popups","bluetooth"|"bluetooth_gone")=>L::Link,
        ("popups","wifi")|("taskbar","network"|"net_speed")=>L::Network,
        ("popups","notifications")|("notifications","enabled"|"without_banners")|("taskbar","badges")=>L::Bell,
        ("taskbar","enabled")=>L::PanelBottom,
        ("taskbar","autohide"|"hide")=>L::EyeOff,
        ("taskbar","start_logo"|"start")=>L::LayoutGrid,
        ("taskbar","search")|("search","key")=>L::Search,
        ("taskbar","language")=>L::Languages,
        ("taskbar","battery")=>L::Power,
        ("taskbar","quick")=>L::SlidersHorizontal,
        ("taskbar","desktop"|"desktop_line")=>L::Monitor,
        ("taskbar","zoom"|"icons")=>L::Maximize2,
        ("taskbar","speed")=>L::Gauge,
        ("screenshots","key"|"copy")=>L::Image,
        ("widgets","units")=>L::SunMoon,
        ("taskmgr","rows")=>L::Rows3,
        ("taskmgr","sort")=>L::ArrowDownWideNarrow,
        ("music","lyrics")=>L::ScrollText,
        ("music","tint")=>L::Palette,
        ("music","icons_only")=>L::LayoutGrid,
        ("calendar","notes")=>L::CalendarClock,
        ("clipboard","enabled")=>L::Copy,
        ("clipboard","paste_on_click")=>L::ClipboardPaste,
        ("clipboard","capture_private")=>L::Lock,
        ("clipboard","max_items")=>L::Archive,
        _=>fallback,
    }
}

pub(super) fn shell_page(index: u8, p: &Palette) -> Vec<AnyElement> {
    let mut out = Vec::new();
    if let Some(e) = error_row(p) { out.push(e); }
    let cfg = match read() {
        Ok(c) => c,
        Err(e) => {
            out.push(div().p_4().child(format!("Cannot read shell settings: {e}")).into_any_element());
            if native::recovery_available() {
                out.push(card(p,L::Activity,"Settings recovery",
                    Some("Restore the last valid shell settings. The damaged original is preserved."),
                    button("nexus-restore-settings",p,"Restore settings",|_,cx|report(native::restore_recovery(),cx))));
            }
            out.push(advanced_card(p));
            return out;
        }
    };
    let pages = native::pages();
    let Some(page) = pages.get(index as usize) else { return out };
    let icon = crate::settings_nav::info(crate::settings_nav::Sub::NexusShell(index)).icon;
    let mut advanced = false;
    if index==0 {
        let diagnostic=native::performance_summary();
        out.push(card(p,L::Activity,"Performance diagnostics",Some(&diagnostic),
            button("nexus-performance-log",p,"Open log",|_,cx|{
                report(native::open_performance_log(),cx);
            })));
        let running = update_running();
        let status = if running {
            update_tail().unwrap_or_else(|| "Checking for updates…".into())
        } else {
            UPDATE_RESULT.with(|r| r.borrow().clone()).or_else(update_tail)
                .unwrap_or_else(|| "Download and verify the newest published build, then restart safely. Settings are retained.".into())
        };
        let mut controls = h_flex().gap_2();
        if running {
            controls = controls.child(div().text_sm().text_color(p.text_secondary).child("Updating…"));
        } else {
            controls = controls.child(button("nexus-update-now", p, "Update now", |_, cx| start_update(cx)));
        }
        if update_log_path().is_ok_and(|path| path.is_file()) {
            controls = controls.child(button("nexus-update-log", p, "View log", |_, cx| {
                let result = update_log_path().and_then(|path| std::process::Command::new("notepad.exe").arg(path).spawn().map(|_| ()).map_err(|e| e.to_string()));
                report(result, cx);
            }));
        }
        out.push(card(p, L::Download, "Nexus updates", Some(&status), controls.into_any_element()));
    }
    if index == 4 {
        let on = native::explorer_pinned(&cfg);
        out.push(card(p, L::Folder, "Pin File Explorer",
            Some("Keep the built-in Nexus File Explorer on your taskbar even when all its windows are closed."),
            switch("nexus-pin-explorer", p, on, move |_, cx| report(native::set_explorer_pinned(!on), cx))));
    }
    if index == 6 {
        out.push(card(p, L::Sparkles, "AI Assistant",
            Some("Native chat powered only by Groq Qwen 3.8 27B. Your Free-plan key is encrypted locally. No ChatGPT usage or automatic paid fallback."),
            button("nexus-assistant-models", p, "Usage", |_, cx| {
                let r = std::process::Command::new("explorer.exe").arg("https://console.groq.com/settings/limits").spawn().map(|_| ()).map_err(|e| e.to_string());
                report(r, cx);
            })));
        out.push(card(p, L::ShieldCheck, "Screenshots and privacy",
            Some("Select Capture or Shift-click Assistant. Review the marked region before sending. Actions are always available; sensitive requests require approval. Chat is kept in memory only."),
            button("nexus-assistant-temporary", p, "Connection guide", |_, cx| {
                let r = std::process::Command::new("explorer.exe").arg("https://console.groq.com/keys").spawn().map(|_| ()).map_err(|e| e.to_string());
                report(r, cx);
            })));
        let installed = native::neural_voice_installed();
        let status = if installed {
            "Local neural voice installed. Choose Auto or Piper below. Windows is the fallback if synthesis fails."
        } else {
            "Install the local Lessac neural voice (about 86 MB). Confirm the setup in the console. Once installed, replies work offline; no API usage."
        };
        out.push(card(p, L::Volume2, "Natural voice", Some(status),
            button("nexus-install-voice", p, if installed {"Check voice setup"} else {"Install voice"}, |_, cx| {
                report(native::install_neural_voice(), cx);
            })));
        // Do not return here: the shared model contains the speech backend and
        // dictation choices. The old early return hid all of them in GPUI.
    }
    if index == 10 {
        out.push(card(p, L::Activity, "Notification status",
            Some("Open the listener's diagnostics to check Windows permission and the number of notifications returned. Refresh the island's Notifications tab to check the listener."),
            button("nexus-notification-status", p, "Open status", |_, cx| {
                let result = (|| -> Result<(), String> {
                    let file = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("data").join("notification-status.txt");
                    if !file.is_file() { return Err("No listener status yet. Open the island's Notifications tab and restart Nexus if needed.".into()); }
                    std::process::Command::new("notepad.exe").arg(file).spawn().map(|_| ()).map_err(|e| e.to_string())
                })();
                report(result, cx);
            })));
        out.push(card(p, L::Bell, "Set up notifications",
            Some("Register Nexus's local identity. If PowerShell says the downloaded script is not signed, review Nexus-Identity.ps1, then unblock only that file in Windows Properties if you trust it. Keep your execution policy unchanged. Setup logs to data/notification-setup.log."),
            button("nexus-setup-notifications", p, "Set up", |_, cx| {
                let result = (|| -> Result<(), String> {
                    use std::os::windows::process::CommandExt;
                    let script = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("Nexus-Identity.ps1");
                    if !script.is_file() { return Err("Missing notification setup script. Rebuild Nexus first.".into()); }
                    let ps = std::path::PathBuf::from(std::env::var_os("SystemRoot").ok_or("Windows directory not found")?).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
                    std::process::Command::new(ps).args(["-NoProfile", "-NoExit", "-File"]).arg(script).arg("-Interactive").creation_flags(0x00000010).spawn().map(|_| ()).map_err(|e| e.to_string())
                })();
                report(result, cx);
            })));
        out.push(card(p, L::Lock, "Notification access",
            Some("Windows must grant access to the locally signed Nexus identity. Restart Nexus after registration."),
            button("nexus-notification-privacy", p, "Windows privacy", |_, cx| {
                let result = std::process::Command::new("explorer.exe").arg("ms-settings:privacy-notifications").spawn().map(|_| ()).map_err(|e| e.to_string());
                report(result, cx);
            })));
        out.push(card(p, L::Bell, "Island-only banners",
            Some("Keep Windows notifications enabled so Nexus can read them. Turn on Do not disturb and remove unwanted priority exceptions, or turn off individual apps' banners while keeping Notification Center enabled. Enable Pop up when Windows' banners are off in Nexus."),
            button("nexus-notification-windows", p, "Windows notifications", |_, cx| {
                let result = std::process::Command::new("explorer.exe").arg("ms-settings:notifications").spawn().map(|_| ()).map_err(|e| e.to_string());
                report(result, cx);
            })));
    }
    for (i, row) in page.rows.iter().enumerate() {
        let key = match &row.control {
            Control::Toggle { table, key, .. } | Control::Choice { table, key, .. }
            | Control::Slider { table, key, .. } => Some((*table, *key)),
            _ => None,
        };
        if matches!(key, Some(("taskbar", "rustyfiles") | ("general", "updates" | "shared_appearance" | "windows_accent")
            | ("island", "opacity") | ("wallpapers", "daily") | ("preview", "enabled"))) { continue; }
        // The closed Nexus music pill always uses artwork, time and date.
        // Old title and separate clock switches no longer control that UI.
        if matches!(key,Some(("island","music_title")|("music","clock"))) { continue; }
        // Keep dependent options visible only where they have an effect.
        if matches!(key,Some(("taskbar","hide"))) && !native::taskbar_autohide(&cfg) { continue; }
        // Clock-first mode makes the old mutually exclusive thin-line/music settings ineffective.
        if cfg.island.always_clock && matches!(key, Some(("island", "dodge" | "idle" | "slim_h" | "music_line" | "music_title") | ("music", "clock"))) { continue; }
        if !crate::settings_nav::advanced_options() && !super::collecting() && matches!(key,
            Some(("island", "slim_h" | "radius_collapsed" | "radius_expanded" | "top_offset" | "music_line" | "reserve" | "collapse_delay_ms")
            | ("taskbar", "under" | "net_speed" | "desktop_line" | "wheel_volume" | "zoom" | "gap")
            | ("popups", "bluetooth_gone" | "wifi" | "duration_ms")
            | ("music", "icons_only" | "clock") | ("clipboard", "capture_private" | "max_items"))) { continue; }
        let id = format!("nexus-shell-{index}-{i}");
        let desc = (!row.desc.is_empty()).then_some(row.desc);
        let control = match &row.control {
            Control::Toggle { table, key, get } => {
                let (table, key, on) = (*table, *key, get(&cfg));
                // The shared accent is controlled in Appearance rather than independently.
                if table == "general" && matches!(key, "windows_accent" | "shared_appearance") { continue; }
                switch(SharedString::from(id), p, on, move |_, cx| write(table, key, if on { "false" } else { "true" }, cx))
            }
            Control::Choice { table, key, options, get } => {
                let (table, key, options, current) = (*table, *key, *options, get(&cfg));
                let label = options.iter().find(|(v, _)| *v == current).map(|(_, l)| *l).unwrap_or(current);
                select_box(id, p, label, move |_| options.iter().map(|&(v, l)| {
                    Choice::new(l, current == v, move |_, cx| write(table, key, &native::toml_string(v), cx))
                }).collect())
            }
            Control::Slider { table, key, min, max, step, unit, get } => {
                let (table, key, min, max, step, unit, value) = (*table, *key, *min, *max, *step, *unit, get(&cfg));
                if cfg.general.shared_appearance && table == "island" && key == "opacity" { continue; }
                let down = native::slider_toml((value - step).max(min), step);
                let up = native::slider_toml((value + step).min(max), step);
                h_flex().gap_2()
                    .child(button(SharedString::from(format!("{id}-down")), p, "−", move |_, cx| write(table, key, &down, cx)))
                    .child(div().min_w(px(70.)).text_center().child(format!("{value}{unit}")))
                    .child(button(SharedString::from(format!("{id}-up")), p, "+", move |_, cx| write(table, key, &up, cx)))
                    .into_any_element()
            }
            Control::Panel(name) => {
                let name = *name;
                let on = cfg.panels.iter().any(|p| p == name);
                switch(SharedString::from(id), p, on, move |_, cx| {
                    let result = native::read().and_then(|c| {
                        let list = native::toggle_panel(&c.panels, name, !on);
                        if list.is_empty() { return Err("Keep at least one island tab".into()); }
                        let value = native::toml_array(&list);
                        native::save_keys("", &[("panels", &value), ("panels_version", "2")]).map(|_| ())
                    });
                    report(result, cx);
                })
            }
            Control::Themes => continue,
            Control::Language => {
                let current = cfg.general.language.clone();
                let options = native::languages();
                let label = options.iter().find(|(v, _)| *v == current).map(|(_, l)| *l).unwrap_or("Same as Windows");
                select_box(id, p, label, move |_| options.iter().map(|&(v, l)| {
                    Choice::new(l, current == v, move |_, cx| write("general", "language", &native::toml_string(v), cx))
                }).collect())
            }
            Control::SpeechPath(_) => { advanced = true; continue; }
            Control::NexusModules | Control::Updates => continue,
            // These controls involve calendars, player enumeration, app lists or
            // data actions. Keep the existing working native editors reachable.
            _ => { advanced = true; continue; }
        };
        let row_icon = row_icon(&row.control, icon);
        let label = if row.label=="Use PixelPerch's taskbar" {"Use Nexus taskbar"} else {row.label};
        out.push(card(p, row_icon, label, desc, control));
    }
    if advanced && (crate::settings_nav::advanced_options() || matches!(index, 6 | 7 | 8 | 9 | 10 | 11)) {
        out.push(advanced_card(p));
    }
    out
}

fn advanced_card(p: &Palette) -> AnyElement {
    card(p, L::Wrench, "Advanced shell controls",
        Some("Calendar feeds, media players, custom speech model paths and other specialized editors remain available in the native Nexus settings window."),
        button("nexus-advanced-shell", p, "Open", |_, cx| launch(&["--shell-settings"], cx)))
}

fn chart_path() -> Result<std::path::PathBuf, String> {
    std::env::current_exe().map(|p| p.with_file_name("data").join("task-manager").join("chart-mode.txt")).map_err(|e| e.to_string())
}

fn chart_mode() -> String {
    chart_path().ok().and_then(|p| std::fs::read_to_string(p).ok()).map(|s| s.trim().to_string()).unwrap_or_else(|| "balanced".into())
}

fn set_chart_mode(mode: &str) -> Result<(), String> {
    let path = chart_path()?;
    let dir = path.parent().ok_or("Missing task manager directory")?;
    let tmp = path.with_extension("tmp");
    std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&tmp, mode)).and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| e.to_string())
}

pub(super) fn task_page(p: &Palette) -> Vec<AnyElement> {
    let mut out = Vec::new();
    if let Some(e) = error_row(p) { out.push(e); }
    let current = chart_mode();
    let options = [("smooth", "Smooth"), ("balanced", "Balanced"), ("power-saving", "Power saving"), ("off", "Off")];
    let label = options.iter().find(|(v, _)| *v == current).map(|(_, l)| *l).unwrap_or("Balanced");
    out.push(card(p, L::Gauge, "Chart animations", Some("Choose smooth motion or lower rendering overhead. Takes effect the next time Task Manager is opened."),
        select_box("nexus-task-chart", p, label, move |_| options.iter().map(|&(v, l)| {
            Choice::new(l, current == v, move |_, cx| report(set_chart_mode(v), cx))
        }).collect())));
    out.push(card(p, L::AppWindow, "Nexus Task Manager", Some("Process list, performance, startup, services, connections and sensors."),
        button("nexus-open-task", p, "Open", |_, cx| launch(&["--nexus-task-manager"], cx))));
    out
}

/// Nexus's About page has no upstream social links, donation prompts or updater.
pub(super) fn about_page(p: &Palette) -> Vec<AnyElement> {
    let dir = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf()));
    let revision = dir.as_ref().and_then(|d| std::fs::read_to_string(d.join("build-revision.txt")).ok())
        .map(|s| s.trim().chars().take(12).collect::<String>()).unwrap_or_else(|| "Local build".into());
    let copied_revision = revision.clone();
    let mut out = vec![
        card(p, L::Info, "Nexus", Some(&revision),
            button("nexus-copy-build", p, "Copy build", move |_, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied_revision.clone())))),
        card(p, L::Download, "Updates", Some("Manage Nexus updates and startup in General."),
            button("nexus-about-updates", p, "General", |_, cx| super::open_place(crate::settings_nav::Place::sub(crate::settings_nav::Sub::NexusShell(0)), cx))),
        card(p, L::Folder, "Open source credits", Some("Third-party source and font license notices are included in the Nexus installation folder."),
            button("nexus-licenses", p, "Open folder", move |_, cx| {
                let r = dir.as_ref().ok_or_else(|| "Installation folder unavailable".to_string())
                    .and_then(|d| std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg(d).spawn()).map(|_| ()).map_err(|e| e.to_string()));
                report(r, cx);
            })),
    ];
    if let Some(e) = error_row(p) { out.push(e); }
    out
}
