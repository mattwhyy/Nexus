//! Sends Start and system menu requests to the same GPUI runtime as Explorer.

use std::process::Command;
use std::sync::mpsc::{self, SyncSender, TrySendError};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, GetPropW, IsWindowVisible};
use windows::core::w;

use super::geometry::Side;
use crate::layout::RectI;

pub(super) struct Bridge {
    tx: SyncSender<String>,
}

impl Bridge {
    pub(super) fn open() -> Option<Self> {
        let current = std::env::current_exe().ok()?;
        let exe = if cfg!(feature = "nexus") { current } else { current.with_file_name("NexusExplorer.exe") };
        if !exe.is_file() {
            return None;
        }
        let (tx, rx) = mpsc::sync_channel::<String>(2);
        // The helper forwards the request through Explorer's existing single-instance
        // handover pipe. It exits after delivery, or becomes Explorer on a cold start.
        // Never wait for GPUI or a process launch on the island's UI thread.
        std::thread::Builder::new().name("nexus-menu-launch".into()).spawn(move || {
            for message in rx {
                match Command::new(&exe).arg(format!("--nexus-menu={message}")).spawn() {
                    Ok(child) => {
                        unsafe { let _ = AllowSetForegroundWindow(child.id()); }
                    }
                    Err(e) => crate::log::debug(&format!("Nexus menu launch failed: {e}")),
                }
            }
        }).ok()?;
        Some(Self { tx })
    }

    /// Only actual Start/system popup windows count as our panels. Explorer
    /// shares their process, so identifying them by PID would be incorrect.
    pub(super) fn owns(&self, hwnd: HWND) -> bool {
        !hwnd.is_invalid() && unsafe {
            IsWindowVisible(hwnd).as_bool()
                && !GetPropW(hwnd, w!("Nexus.TaskbarPanel")).is_invalid()
        }
    }

    pub(super) fn request(&self, message: String) -> bool {
        matches!(self.tx.try_send(message), Ok(()) | Err(TrySendError::Full(_)))
    }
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
