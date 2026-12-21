//! Optional source updater for the personal checkout. No upstream installers.
use std::time::Duration;

pub fn start_if_due() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let Some(dir) = exe.parent() else { return false };
    let script = dir.join("Update.ps1");
    if !script.is_file() || !dir.join("build-revision.txt").is_file() { return false; }
    let marker = dir.join("data").join("update-last-check.txt");
    if marker.metadata().and_then(|m| m.modified()).ok()
        .and_then(|m| m.elapsed().ok()).is_some_and(|age| age < Duration::from_secs(24 * 60 * 60)) {
        return false;
    }
    let Some(root) = std::env::var_os("SystemRoot") else { return false };
    let powershell = std::path::PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    std::process::Command::new(powershell)
        .args(["-NoProfile", "-File"]).arg(script)
        .args(["-Auto", "-ParentPid"]).arg(std::process::id().to_string())
        .spawn().is_ok()
}
