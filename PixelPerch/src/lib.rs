// Modules are wired up task by task; remove this allow in Task 17.
#![allow(dead_code)]

#[macro_use]
mod i18n;
mod ai;
mod app;
mod autostart;
mod calendar;
mod clipboard;
mod controls;
mod notes;
mod notifications;
mod config;
mod events;
mod diagnostics;
mod kept;
mod layout;
mod log;
mod monitors;
mod music;
mod net;
mod panels;
mod settings;

// The GPUI settings front end consumes the same rows and validation as the native one.
#[cfg(feature = "nexus")]
pub mod nexus_settings {
    pub use crate::config::{Config, parse_live};
    pub use crate::settings::edit::{save_key, save_keys, toml_array, toml_string, recovery_available, restore_recovery};
    pub use crate::settings::model::{Control, Page, pages, slider_toml, toggle_panel, languages};
    /// Called only on the explicit original-Windows search button.
    pub fn open_windows_search() {
        crate::controls::system::send_keys(&[crate::controls::system::VK_LWIN, b'S' as u16]);
    }
    /// Shared GPUI controls use the same managed offline voice as the island.
    pub fn neural_voice_installed()->bool{crate::ai::tts::managed_ready()}
    pub fn install_neural_voice()->std::result::Result<(),String>{crate::ai::tts::install_voice()}
    pub fn performance_summary()->String{crate::diagnostics::summary()}
    pub fn open_performance_log()->std::result::Result<(),String>{
        let path=crate::diagnostics::path();
        if !path.is_file(){return Err("Performance sample is not ready yet".into())}
        std::process::Command::new("notepad.exe").arg(path).spawn().map(|_|()).map_err(|e|e.to_string())
    }
    pub fn taskbar_autohide(cfg: &Config) -> bool {
        cfg.taskbar.hiding() != crate::config::BarHide::Off
    }
    pub fn explorer_pinned(cfg: &Config) -> bool {
        cfg.taskbar.pinned.as_ref().is_none_or(|list| list.iter().any(|e| crate::taskbar::pins::is_explorer_pin(e)))
    }
    pub fn set_explorer_pinned(on: bool) -> std::result::Result<(), String> {
        let cfg = read()?;
        let mut entries = cfg.taskbar.pinned.unwrap_or_else(crate::taskbar::pins::import_windows_pins);
        if on {
            entries = crate::taskbar::pins::pinned_with(&entries, crate::taskbar::pins::EXPLORER_PIN);
        } else {
            entries.retain(|e| !crate::taskbar::pins::is_explorer_pin(e));
        }
        save_key("taskbar", "pinned", &toml_array(&entries)).map(|_| ())
    }
    pub fn read() -> std::result::Result<Config, String> {
        let text = std::fs::read_to_string(crate::config::config_path()).map_err(|e| e.to_string())?;
        parse_live(&text).map_err(|e| e.to_string())
    }
}
mod shelf;
mod setup;
mod store;
mod support;
mod taskbar;
mod popups;
mod presence;
mod preview;
mod render;
mod screentime;
mod search;
mod taskmgr;
mod todo;
mod tools;
mod ui;
mod update;
#[cfg(feature = "nexus")]
mod nexus_update;
mod wallpaper;
mod widgets;
mod window;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions};
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, FindWindowW, GetMessageW, MSG, PostMessageW, TranslateMessage};
use windows::System::DispatcherQueueController;
use windows::core::{Result, w};

pub fn run_shell() {
    if let Err(e) = run() {
        log::debug(&format!("fatal: {e}"));
        std::process::exit(1);
    }
}

/// What windows with glass need on their thread. Keep it while they are there.
pub fn ui_thread() -> Result<DispatcherQueueController> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        // Drag-out of clipboard items needs OLE on the UI thread.
        windows::Win32::System::Ole::OleInitialize(None)?;
        // The compositor needs a DispatcherQueue on this (UI) thread.
        CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })
    }
}

fn run() -> Result<()> {
    // `pixelperch.exe --settings` opens the Settings window.
    let args: Vec<String> = std::env::args().collect();
    // `pixelperch.exe --watchdog <pid>` restores Windows' taskbar if that
    // process dies while it is hidden. Not a second instance of the app.
    if let Some(pid) = taskbar::watchdog::watchdog_pid(&args) {
        taskbar::watchdog::run(pid);
        return Ok(());
    }
    // The words' language, for the setup window too.
    i18n::apply(&app::load_startup_config().0.general.language);
    // Installing, updating, removing.
    let exe = std::env::current_exe().unwrap_or_default();
    if !cfg!(feature = "nexus") && let Some(job) = setup::job(&exe, &args[1.min(args.len())..]) {
        std::process::exit(setup::run(job));
    }
    let settings: usize = if args.iter().any(|a| a == "--shell-settings") { 2 } else if args.iter().any(|a| a == "--settings") { 1 } else { 0 };
    unsafe {
        let name = if cfg!(feature = "nexus") { w!("Local\\Nexus.Personal.Shell") } else { w!("Local\\PixelPerch.Personal.SingleInstance") };
        let mutex = CreateMutexW(None, true, name)?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(existing) = FindWindowW(window::overlay::CLASS_NAME, None) {
                let _ = PostMessageW(Some(existing), events::WM_APP_SHOW, WPARAM(settings as usize), LPARAM(0));
            }
            return Ok(());
        }

        // A run that ended without restoring Windows' taskbar left a marker.
        // With the dock on, it takes over the taskbar as it is, still hidden.
        #[cfg(feature = "nexus")]
        if let Err(e) = config::nexus_appearance::prepare() {
            log::debug(&format!("shared appearance migration: {e}"));
        }
        let (cfg, cfg_err) = app::load_startup_config();
        #[cfg(feature = "nexus")]
        if args.len() == 1 && cfg.general.nexus_auto_update && cfg_err.is_none()
            && nexus_update::start_if_due() {
            // The updater waits for this process to exit and always launches
            // the last available build with --nexus-skip-update afterwards.
            let _ = windows::Win32::Foundation::CloseHandle(mutex);
            return Ok(());
        }
        if !taskbar::takes_over(&cfg.taskbar) {
            taskbar::explorer::recover_at_startup();
        }
        store::come_back_after_updates();
        let _queue = ui_thread()?;

        let hwnd = window::overlay::create()?;
        let (tx, rx) = events::EventSender::new(hwnd);
        if let Some(e) = cfg_err {
            log::debug(&e.to_string());
        }
        let app = app::App::new(cfg, tx, rx, mutex)?;
        window::overlay::attach(hwnd, Box::new(app));
        if settings != 0 {
            let _ = PostMessageW(Some(hwnd), events::WM_APP_SHOW, WPARAM(settings), LPARAM(0));
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Ok(())
    }
}
