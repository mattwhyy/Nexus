#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    #[cfg(windows)]
    {
        // Use the same profile for the file manager, search and menu host.
        // Set process-local environment before GPUI or any worker starts.
        if let Ok(exe) = std::env::current_exe() {
            if exe.file_name().is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("NexusExplorer.exe")) {
                let profile = exe.with_file_name("data").join("explorer");
                if let Err(e) = std::fs::create_dir_all(&profile) {
                    eprintln!("Cannot create Nexus Explorer profile: {e}");
                    std::process::exit(1);
                }
                // SAFETY: this is the first code in main, before spawning any threads.
                unsafe {
                    std::env::set_var("RUSTYFILES_CONFIG_DIR", profile);
                    std::env::set_var("RUSTYFILES_NO_DOCK", "1");
                }
                // The island's taskbar is the only supported dock in Nexus.
                if matches!(std::env::args().nth(1).as_deref(), Some("--dock" | "--shell" | "--shell-restart" | "--pixelperch-menus")) {
                    return;
                }
            }
        }
    }
    rf_app::main();
}
