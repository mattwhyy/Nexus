//! Session-only shortcut remapping. No IFEO, registry edits or key logging.
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLKHF_UP, PostMessageW,
};
use super::keyhook::KeyHook;
use crate::events::WM_APP_NEXUS_SHORTCUT;

pub const SEARCH: usize = 1;
pub const TASK_MANAGER: usize = 2;
pub const CAPTURE: usize = 3;
static TARGET: AtomicIsize = AtomicIsize::new(0);
static HELD: AtomicU32 = AtomicU32::new(0);

pub fn start(hwnd: HWND) -> Result<KeyHook, String> {
    TARGET.store(hwnd.0 as isize, Ordering::Relaxed);
    HELD.store(0, Ordering::Relaxed);
    KeyHook::start("nexus-shortcuts", hook)
}

fn down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(i32::from(key.0)) < 0 }
}

fn action(vk: u32, win: bool, ctrl: bool, shift: bool, alt: bool) -> Option<usize> {
    match (vk, win, ctrl, shift, alt) {
        (0x53, true, false, false, false) => Some(SEARCH),
        (0x53, true, false, true, false) => Some(CAPTURE),
        (0x1B, false, true, true, false) => Some(TASK_MANAGER),
        _ => None,
    }
}

/// Ignore synthetic events: the explicit Windows Search button can send
/// Win+S without recursively invoking Nexus. Suppress repeats and the up
/// event only for keys whose initial down event was taken.
unsafe extern "system" fn hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        let bit = match k.vkCode { 0x53 => 1, 0x1B => 2, _ => 0 };
        if bit != 0 && k.flags.0 & LLKHF_INJECTED.0 == 0 {
            let held = HELD.load(Ordering::Relaxed) & bit != 0;
            if k.flags.0 & LLKHF_UP.0 != 0 {
                if held {
                    HELD.fetch_and(!bit, Ordering::Relaxed);
                    return LRESULT(1);
                }
            } else if held {
                return LRESULT(1);
            } else if let Some(job) = action(k.vkCode, down(VK_LWIN) || down(VK_RWIN),
                down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU)) {
                let hwnd = HWND(TARGET.load(Ordering::Relaxed) as *mut _);
                if unsafe { PostMessageW(Some(hwnd), WM_APP_NEXUS_SHORTCUT, WPARAM(job), LPARAM(0)) }.is_ok() {
                    HELD.fetch_or(bit, Ordering::Relaxed);
                    if matches!(job, SEARCH | CAPTURE) {
                        // Same harmless key used by the existing Win+digit
                        // hook to stop a bare Win release opening Start.
                        crate::controls::system::send_keys(&[0xE8]);
                    }
                    return LRESULT(1);
                }
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_exact_shortcuts_are_remapped() {
        assert_eq!(action(0x53, true, false, false, false), Some(SEARCH));
        assert_eq!(action(0x1B, false, true, true, false), Some(TASK_MANAGER));
        assert_eq!(action(0x53, false, true, false, false), None);
        assert_eq!(action(0x53, true, false, true, false), Some(CAPTURE));
        assert_eq!(action(0x53, true, true, true, false), None);
        assert_eq!(action(0x1B, false, false, false, false), None);
        assert_eq!(action(0x1B, false, true, true, true), None);
    }
}
