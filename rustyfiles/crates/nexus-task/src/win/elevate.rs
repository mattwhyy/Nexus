//! Starts an elevated helper process and waits for its exit code: the UAC prompt (`runas`), then the process
//! handle. Both the "Run as administrator" restart and the Task Manager replacement's registry write go
//! through here (`crate::elevate`), so there is one place that answers for the prompt.
//!
//! The start goes through `ShellExecuteExW` with `SEE_MASK_NOCLOSEPROCESS`: `ShellExecuteW` reports success
//! as an `HINSTANCE` above 32 but hands back no process handle to wait on, and an elevated helper that shows
//! no window of its own can't be waited on any other reliable way (there is no window to find, and the PID
//! is not returned either). A declined prompt is an error from `ShellExecuteExW` (`ERROR_CANCELLED`), mapped
//! to `None` like any other failed start.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::core::PCWSTR;

/// One command line from arguments that hold no `"` (language codes, theme names, numbers, our own flags).
pub fn quote_args(args: &[String]) -> String {
    args.iter().map(|a| format!("\"{a}\"")).collect::<Vec<_>>().join(" ")
}

/// Starts `exe` with `params` through the UAC prompt and returns the new process's handle.
/// `None` when the user declined the prompt or the start failed.
pub fn spawn_elevated(exe: &Path, params: &str) -> Option<HANDLE> {
    let wide: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let params: Vec<u16> = params.encode_utf16().chain(Some(0)).collect();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: windows::core::w!("runas"),
        lpFile: PCWSTR(wide.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL.0,
        ..Default::default()
    };
    let ok = unsafe { ShellExecuteExW(&mut info) };
    if ok.is_err() || info.hProcess.is_invalid() {
        return None;
    }
    Some(info.hProcess)
}

/// Waits until the elevated process exits and returns its exit code. The handle is closed either way.
pub fn wait_exit_code(handle: HANDLE) -> u32 {
    let code = unsafe {
        if WaitForSingleObject(handle, u32::MAX) != WAIT_OBJECT_0 {
            1
        } else {
            let mut code = 1u32;
            let _ = GetExitCodeProcess(handle, &mut code);
            code
        }
    };
    unsafe {
        let _ = CloseHandle(handle);
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_argument_is_quoted() {
        let args = ["--lang".to_string(), "ru-RU".to_string()];
        assert_eq!(quote_args(&args), "\"--lang\" \"ru-RU\"");
        assert_eq!(quote_args(&[]), "");
    }
}
