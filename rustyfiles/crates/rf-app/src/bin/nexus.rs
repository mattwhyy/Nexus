#![windows_subsystem = "windows"]

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mode {
    Shell,
    Explorer,
    TaskManager,
    Disabled,
}

// Keep the original argument list intact for the selected engine. The
// native watchdog must never initialize GPUI, even when Explorer is active.
fn mode(first: Option<&str>) -> Mode {
    match first {
        None | Some("--settings" | "--shell-settings" | "--watchdog" | "--nexus-skip-update") => Mode::Shell,
        Some("--nexus-task-manager") => Mode::TaskManager,
        Some("--dock" | "--shell" | "--shell-restart" | "--pixelperch-menus"
            | "--bar-preview" | "--desktop-preview" | "--switcher-preview"
            | "--update" | "--install-to" | "--uninstall" | "--uninstall-from"
            | "--trust" | "--untrust") => Mode::Disabled,
        // Existing Explorer and helper protocols remain unchanged.
        Some(_) => Mode::Explorer,
    }
}

#[cfg(windows)]
fn main() {
    let first = std::env::args().nth(1);
    match mode(first.as_deref()) {
        Mode::Shell => pixelperch::run_shell(),
        Mode::Explorer => rf_app::run_nexus_explorer(),
        Mode::TaskManager => nexus_task::run(),
        Mode::Disabled => {}
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Nexus is a Windows application.");
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::{mode, Mode};

    #[test]
    fn shell_and_watchdog_do_not_enter_gpui() {
        for arg in [None, Some("--settings"), Some("--shell-settings"), Some("--watchdog"), Some("--nexus-skip-update")] {
            assert_eq!(mode(arg), Mode::Shell);
        }
    }

    #[test]
    fn all_explorer_and_helper_requests_use_the_same_executable() {
        for arg in ["--nexus-explorer", "--quick-search", "--nexus-menu=task-manager",
                    "--nexus-menu=start bottom 10 100 50 140 0 0 1920 1080 1",
                    "--settings=general", "--directlook", "--pick", "--select", "/select,C:\\file.txt",
                    "C:\\Users", "shell:RecycleBinFolder", "--background", "--no-window"] {
            assert_eq!(mode(Some(arg)), Mode::Explorer, "{arg}");
        }
    }

    #[test]
    fn task_manager_has_its_own_role() {
        assert_eq!(mode(Some("--nexus-task-manager")), Mode::TaskManager);
    }

    #[test]
    fn upstream_docks_and_installers_cannot_take_over() {
        for arg in ["--dock", "--shell", "--shell-restart", "--pixelperch-menus",
                    "--bar-preview", "--desktop-preview", "--switcher-preview",
                    "--update", "--install-to", "--uninstall", "--uninstall-from",
                    "--trust", "--untrust"] {
            assert_eq!(mode(Some(arg)), Mode::Disabled, "{arg}");
        }
    }
}
