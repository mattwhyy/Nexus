//! Keeps rustyfiles' menu host warm over its private stdin pipe.

use std::io::Write;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, GetWindowThreadProcessId};

use super::geometry::Side;
use crate::layout::RectI;

pub(super) struct Bridge {
    tx: SyncSender<String>,
    pid: Arc<AtomicU32>,
}

impl Bridge {
    pub(super) fn open() -> Option<Self> {
        let exe = std::env::current_exe().ok()?.with_file_name("rustyfiles-menu-host.exe");
        if !exe.is_file() {
            return None;
        }
        let (tx, rx) = mpsc::sync_channel::<String>(2);
        let pid = Arc::new(AtomicU32::new(0));
        let child_pid = pid.clone();
        std::thread::Builder::new().name("rustyfiles-menu-host".into()).spawn(move || {
            let mut session = None;
            for mut message in rx {
                message.push('\n');
                if session.as_mut().is_some_and(|s| send(s, &message)) {
                    continue;
                }
                session = start(&exe);
                child_pid.store(session.as_ref().map_or(0, |(child, _)| child.id()), Ordering::Relaxed);
                if !session.as_mut().is_some_and(|s| send(s, &message)) {
                    crate::log::debug("taskbar: the rustyfiles menu host could not accept a request");
                    session = None;
                    child_pid.store(0, Ordering::Relaxed);
                }
            }
            if let Some((mut child, input)) = session {
                drop(input);
                let _ = child.wait();
            }
        }).ok()?;
        Some(Self { tx, pid })
    }

    pub(super) fn request(&self, message: String) -> bool {
        matches!(self.tx.try_send(message), Ok(()) | Err(TrySendError::Full(_)))
    }

    pub(super) fn owns(&self, window: HWND) -> bool {
        let pid = self.pid.load(Ordering::Relaxed);
        if pid == 0 {
            return false;
        }
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut owner)) };
        owner == pid
    }
}

fn start(exe: &Path) -> Option<(Child, ChildStdin)> {
    let mut child = Command::new(exe)
        .arg("--pixelperch-menus")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn().ok()?;
    let input = child.stdin.take()?;
    Some((child, input))
}

fn send(session: &mut (Child, ChildStdin), message: &str) -> bool {
    unsafe {
        let _ = AllowSetForegroundWindow(session.0.id());
    }
    session.1.write_all(message.as_bytes()).is_ok()
}

pub(super) fn menu(system: bool, side: Side, button: RectI, work: RectI, scale: f32) -> String {
    let action = if system { "system" } else { "start" };
    let edge = match side {
        Side::Bottom => "bottom",
        Side::Top => "top",
        Side::Left => "left",
        Side::Right => "right",
    };
    format!(
        "{action} {edge} {} {} {} {} {} {} {} {} {scale}",
        button.left, button.top, button.right, button.bottom,
        work.left, work.top, work.right, work.bottom,
    )
}
