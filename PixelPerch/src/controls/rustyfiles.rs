//! Launches the installed rustyfiles tools from the island and dock.

use std::path::{Path, PathBuf};
use std::process::Command;

use windows::Win32::UI::Shell::FOLDERID_LocalAppData;
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};

use crate::setup::install::known;

pub fn open(args: &[&str]) -> bool {
    known(&FOLDERID_LocalAppData).is_some_and(|local| {
        start(&local.join(r"rustyfiles\current\rustyfiles.exe"), args)
    })
}

pub fn search() -> bool {
    open(&["--quick-search"])
}

fn hypertask_exe(addon: &Path, manifest: &[u8]) -> Option<PathBuf> {
    #[derive(serde::Deserialize)]
    struct Installed {
        version: String,
        exe: String,
    }

    let installed: Installed = serde_json::from_slice(manifest).ok()?;
    let version = &installed.version;
    // The add-on manifest may select a version, but only within HyperTask's folder.
    let valid_version = version.len() <= 64 && version.split('.').all(|part| {
        !part.is_empty() && part.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    });
    (valid_version && installed.exe.eq_ignore_ascii_case("hypertask.exe"))
        .then(|| addon.join(version).join("hypertask.exe"))
}

pub fn task_manager() -> bool {
    let Some(local) = known(&FOLDERID_LocalAppData) else { return false };
    [r"rustyfiles-addons\hypertask", r"rustyfiles\addons\hypertask"].into_iter().any(|folder| {
        let addon = local.join(folder);
        std::fs::read(addon.join("installed.json")).ok()
            .and_then(|manifest| hypertask_exe(&addon, &manifest))
            .is_some_and(|exe| start(&exe, &[]))
    })
}

fn start(exe: &Path, args: &[&str]) -> bool {
    if !exe.is_file() {
        return false;
    }
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    match Command::new(exe).args(args).spawn() {
        Ok(_) => true,
        Err(e) => {
            crate::log::debug(&format!("opening a rustyfiles tool failed: {e}"));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hypertask_uses_the_installed_version_from_the_addon_manifest() {
        let addon = Path::new(r"C:\Apps\rustyfiles-addons\hypertask");
        assert_eq!(
            hypertask_exe(addon, br#"{"version":"0.3.0-beta.1","exe":"hypertask.exe"}"#),
            Some(addon.join(r"0.3.0-beta.1\hypertask.exe")),
        );
    }

    #[test]
    fn hypertask_rejects_manifests_that_could_launch_a_different_program() {
        let addon = Path::new(r"C:\Apps\rustyfiles-addons\hypertask");
        for manifest in [
            br#"{"version":"..\\elsewhere","exe":"hypertask.exe"}"#.as_slice(),
            br#"{"version":"..","exe":"hypertask.exe"}"#,
            br#"{"version":"0.3.0","exe":"elsewhere.exe"}"#,
            br#"{"version":"0.3.0"}"#,
        ] {
            assert_eq!(hypertask_exe(addon, manifest), None);
        }
    }
}
