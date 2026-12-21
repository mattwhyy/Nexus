//! One Task Manager per user. The first instance owns a named pipe; a second start sends it "show" and exits, so
//! the Dock (or anything else) can start the add-on again to bring it forward (gelenmedya/rustyfiles#1156).
//!
//! The pipe accepts only this user and SYSTEM, never remote clients, and carries a medium integrity label so an
//! unelevated start can still reach an instance that runs as administrator. Anything that goes wrong here starts a
//! window of its own instead: a broken pipe must never stop Task Manager from opening.

use std::io::{Read as _, Write as _};
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::thread;
use std::time::Duration;

use futures::channel::mpsc;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GetLastError, HANDLE, HLOCAL,
    INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeServerProcessId, PIPE_READMODE_MESSAGE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_MESSAGE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
use windows::core::{HSTRING, PWSTR};

const SHOW: &[u8] = b"show";

pub enum Claim {
    /// This is the first instance: the receiver yields once per later start.
    First(mpsc::UnboundedReceiver<()>),
    /// Another instance was told to show itself; this one should exit.
    Shown,
    /// The pipe could not be set up or reached: run without it.
    Alone,
}

/// Claims the pipe, or hands the start over to the instance that has it.
pub fn claim() -> Claim {
    // a test copy beside the user's own window, as rustyfiles' RUSTYFILES_MULTI_INSTANCE: without it a second start
    // only brings the running HyperTask forward
    if std::env::var_os("HYPERTASK_MULTI_INSTANCE").is_some_and(|v| v == "1") {
        return Claim::Alone;
    }
    let Some(sid) = user_sid() else {
        return Claim::Alone;
    };
    let name = pipe_name(&sid);
    match create(&name, &sid) {
        Ok(pipe) => Claim::First(serve(pipe)),
        Err(e) if e == ERROR_ACCESS_DENIED || e == ERROR_PIPE_BUSY => {
            if notify(&name) {
                Claim::Shown
            } else {
                Claim::Alone
            }
        }
        Err(e) => {
            log::warn!("single-instance pipe: {e:?}");
            Claim::Alone
        }
    }
}

/// Per user, so two people signed in at once each get their own Task Manager.
fn pipe_name(sid: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    if let Some(dir) = crate::state::config_dir() {
        dir.to_string_lossy().to_lowercase().hash(&mut hash);
    }
    format!(r"\\.\pipe\nexus-task-manager-{sid}-{:016x}", hash.finish())
}

/// Only this user and SYSTEM; `NW` for medium integrity lets an unelevated start write to an elevated instance's pipe.
fn sddl(sid: &str) -> String {
    format!("D:P(A;;GA;;;SY)(A;;GA;;;{sid})S:(ML;;NW;;;ME)")
}

fn create(name: &str, sid: &str) -> Result<OwnedHandle, windows::Win32::Foundation::WIN32_ERROR> {
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(sddl(sid)), SDDL_REVISION_1, &mut sd, None)
    }
    .map_err(|_| unsafe { GetLastError() })?;
    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: false.into(),
    };
    let h = unsafe {
        CreateNamedPipeW(
            &HSTRING::from(name),
            PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            0,
            64,
            0,
            Some(&sa),
        )
    };
    let err = unsafe { GetLastError() };
    unsafe {
        let _ = LocalFree(Some(HLOCAL(sd.0)));
    }
    if h == INVALID_HANDLE_VALUE {
        return Err(err);
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(h.0) })
}

/// Waits for later starts on a thread of its own and passes each "show" on.
fn serve(pipe: OwnedHandle) -> mpsc::UnboundedReceiver<()> {
    let (tx, rx) = mpsc::unbounded();
    let spawned = thread::Builder::new()
        .name("hypertask-single".into())
        .spawn(move || {
            let h = HANDLE(pipe.as_raw_handle());
            loop {
                // A client that connected before this call shows as PIPE_CONNECTED, or as NO_DATA when it already
                // wrote and closed its end; what it wrote is still there to read in both cases.
                if let Err(e) = unsafe { ConnectNamedPipe(h, None) } {
                    let c = e.code();
                    if c != ERROR_PIPE_CONNECTED.to_hresult() && c != ERROR_NO_DATA.to_hresult() {
                        log::warn!("single-instance pipe stopped accepting: {e}");
                        return;
                    }
                }
                // At most a few bytes: anything longer or different is ignored.
                let mut buf = [0u8; 16];
                let mut file = unsafe { std::fs::File::from_raw_handle(h.0) };
                let n = file.read(&mut buf).unwrap_or(0);
                std::mem::forget(file); // the handle stays the pipe's
                unsafe {
                    let _ = DisconnectNamedPipe(h);
                }
                if &buf[..n] == SHOW && tx.unbounded_send(()).is_err() {
                    return; // the window is gone
                }
            }
        });
    if let Err(e) = spawned {
        log::warn!("single-instance thread: {e}");
    }
    rx
}

/// Tells the running instance to show itself. Lets it take the foreground first: Windows gives that right to the
/// process the user just started (this one), not to a background one.
fn notify(name: &str) -> bool {
    let Ok(mut pipe) = std::fs::OpenOptions::new().write(true).open(name) else {
        return false;
    };
    let mut server = 0u32;
    if unsafe { GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &mut server) }.is_ok() {
        unsafe {
            let _ = AllowSetForegroundWindow(server);
        }
    }
    pipe.write_all(SHOW).is_ok()
}

/// The current user's SID as text ("S-1-5-21-..."), the same elevated or not.
fn user_sid() -> Option<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let mut len = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len);
        let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
        let ok = GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr().cast()), len, &mut len).is_ok();
        let _ = CloseHandle(token);
        if !ok {
            return None;
        }
        let user = &*buf.as_ptr().cast::<TOKEN_USER>();
        let mut s = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut s).ok()?;
        let text = s.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(s.0.cast())));
        text
    }
}

/// Waits for the instance that restarted this one as administrator to exit, so this one doesn't find its pipe and
/// hand the start back to a window that is closing. Gives up after a few seconds and starts anyway.
pub fn wait_for_exit(pid: u32) {
    let Ok(h) = (unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }) else {
        return; // already gone
    };
    let r = unsafe { WaitForSingleObject(h, Duration::from_secs(5).as_millis() as u32) };
    if r != WAIT_OBJECT_0 {
        log::warn!("the previous instance (PID {pid}) is still running");
    }
    unsafe {
        let _ = CloseHandle(h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_descriptor_parses_and_names_only_the_user_and_system() {
        let sid = user_sid().expect("own SID");
        assert!(sid.starts_with("S-1-"), "{sid}");
        let text = sddl(&sid);
        assert!(text.contains(&sid) && text.contains("SY") && !text.contains("WD"));
        let mut sd = PSECURITY_DESCRIPTOR::default();
        unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(text), SDDL_REVISION_1, &mut sd, None) }
            .unwrap();
        unsafe {
            let _ = LocalFree(Some(HLOCAL(sd.0)));
        }
    }

    #[test]
    fn a_second_claim_is_handed_to_the_first() {
        // a name of the test's own, so a running Task Manager is not disturbed
        let sid = user_sid().unwrap();
        let name = format!(r"\\.\pipe\rustyfiles-hypertask-test-{}", std::process::id());
        let mut rx = serve(create(&name, &sid).unwrap());
        assert!(create(&name, &sid).is_err(), "only one instance may own the pipe");
        assert!(notify(&name));
        let got = futures::executor::block_on(futures::StreamExt::next(&mut rx));
        assert_eq!(got, Some(()));
    }
}
