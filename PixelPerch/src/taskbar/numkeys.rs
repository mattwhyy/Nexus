//! Win+1 to Win+9 for the dock's apps, in the dock's order (with Shift, a
//! new window). Windows' own taskbar keeps these keys even while hidden and
//! counts by its own order, so a low-level keyboard hook on its own thread
//! takes them first. Nexus also handles a bare Win tap and Win+L; other
//! shortcuts are passed through to their existing handlers or Windows.

use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_LWIN,
    VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLKHF_UP, MSG, PM_NOREMOVE, PeekMessageW, PostMessageW,
    PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_QUIT,
};

use crate::events::WM_APP_NUMBER;

/// Which modifier keys are down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub win: bool,
    pub shift: bool,
    pub other: bool,
}

/// The app (counted from 0) `vk` asks for, if the dock takes it: 1 to 9
/// with Win, alone or with Shift.
pub fn number(vk: u32, m: Mods) -> Option<usize> {
    let digit = vk.checked_sub(u32::from(b'1')).filter(|d| *d < 9)?;
    (m.win && !m.other).then_some(digit as usize)
}

/// The window told about a press (`WM_APP_NUMBER`).
static TARGET: AtomicIsize = AtomicIsize::new(0);
/// The digit taken and still held, whose repeats do nothing.
static HELD: AtomicU32 = AtomicU32::new(0);
// Nonzero only during a potential unmodified physical Windows-key tap.
static WIN_TAP: AtomicU32 = AtomicU32::new(0);
pub(super) const START: usize = 9;
/// A key Windows gives no meaning: pressed while Win is down, it keeps
/// Start from opening when Win is let go (the digit itself never arrives).
const VK_NOTHING: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

/// The hook and its thread; dropping it gives the keys back to Windows.
pub struct NumberKeys {
    thread_id: u32,
    handle: Option<JoinHandle<()>>,
}

impl NumberKeys {
    pub fn start(target: HWND) -> Result<NumberKeys, String> {
        TARGET.store(target.0 as isize, Ordering::Relaxed);
        WIN_TAP.store(0,Ordering::Relaxed);
        HELD.store(0,Ordering::Relaxed);
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::Builder::new().name("number-keys".into()).spawn(move || run(&tx)).map_err(|e| format!("number keys: {e}"))?;
        match rx.recv() {
            Ok(Ok(thread_id)) => Ok(NumberKeys { thread_id, handle: Some(handle) }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("number keys thread ended early".into()),
        }
    }

    /// Presses go to another window from now on.
    pub fn report_to(&self, target: HWND) {
        TARGET.store(target.0 as isize, Ordering::Relaxed);
    }
}

impl Drop for NumberKeys {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run(ready: &Sender<Result<u32, String>>) {
    let mut msg = MSG::default();
    let id = unsafe {
        // Give the thread its message queue before anyone posts to it.
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        GetCurrentThreadId()
    };
    let hook = unsafe { GetModuleHandleW(None).and_then(|m| SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), Some(m.into()), 0)) };
    let hook = match hook {
        Ok(h) => h,
        Err(e) => {
            let _ = ready.send(Err(format!("number keys hook: {e}")));
            return;
        }
    };
    let _ = ready.send(Ok(id));
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {}
    unsafe {
        let _ = UnhookWindowsHookEx(hook);
    }
}

fn down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(i32::from(vk.0)) < 0 }
}

fn mods() -> Mods {
    Mods { win: down(VK_LWIN) || down(VK_RWIN), shift: down(VK_SHIFT), other: down(VK_CONTROL) || down(VK_MENU) }
}

fn press_nothing() {
    let key = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_NOTHING, dwFlags: flags, ..Default::default() } },
    };
    unsafe {
        SendInput(&[key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32);
    }
}

/// Keep Windows' actual lock/authentication path, not a desktop overlay.
fn lock_chord(vk: u32, m: Mods) -> bool {
    vk == u32::from(b'L') && m.win && !m.shift && !m.other
}

#[link(name="user32")]
unsafe extern "system" { fn LockWorkStation() -> i32; }

/// Replace a bare Windows-key release with a harmless key followed by the
/// same release. The OS already saw the down event, so Win chords work
/// normally; the dummy prevents Explorer from opening its Start menu.
fn release_without_start(vk:u32)->bool{
    let key=|v:VIRTUAL_KEY,flags:KEYBD_EVENT_FLAGS| INPUT{
        r#type:INPUT_KEYBOARD,Anonymous:INPUT_0{ki:KEYBDINPUT{wVk:v,dwFlags:flags,..Default::default()}}
    };
    let keys=[key(VK_NOTHING,KEYBD_EVENT_FLAGS(0)),key(VK_NOTHING,KEYEVENTF_KEYUP),
        key(VIRTUAL_KEY(vk as u16),KEYEVENTF_KEYUP|KEYEVENTF_EXTENDEDKEY)];
    unsafe{SendInput(&keys,size_of::<INPUT>() as i32)==keys.len() as u32}
}

/// Runs for every key; remembers only whether Win was tapped or chorded.

unsafe extern "system" fn hook_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, lParam points to the key's KBDLLHOOKSTRUCT.
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        let injected=k.flags.0 & LLKHF_INJECTED.0 != 0;
        let up=k.flags.0 & LLKHF_UP.0 != 0;
        let win=k.vkCode==u32::from(VK_LWIN.0)||k.vkCode==u32::from(VK_RWIN.0);
        if cfg!(feature="nexus"){
            if win && !injected{
                if up{
                    let tap=WIN_TAP.swap(0,Ordering::Relaxed)==k.vkCode;
                    if tap && !down(VK_CONTROL)&&!down(VK_MENU)&&!down(VK_SHIFT){
                        let target=HWND(TARGET.load(Ordering::Relaxed) as *mut _);
                        if !target.is_invalid() && release_without_start(k.vkCode){
                            let _=unsafe{PostMessageW(Some(target),WM_APP_NUMBER,WPARAM(START),LPARAM(0))};
                            return LRESULT(1);
                        }
                    }
                }else if WIN_TAP.load(Ordering::Relaxed)!=k.vkCode{
                    let m=mods();
                    WIN_TAP.store(if !m.win&&!m.shift&&!m.other{k.vkCode}else{0},Ordering::Relaxed);
                }
            }else if !up{
                // Includes the harmless injected key from our Win+S hook.
                WIN_TAP.store(0,Ordering::Relaxed);
            }
            if !injected && !up && k.vkCode==u32::from(b'L'){
                if lock_chord(k.vkCode, mods()){
                    // Only consume the shortcut if Windows accepted the
                    // genuine session-lock request; otherwise pass it through.
                    if unsafe{LockWorkStation()}!=0{
                        press_nothing();
                        return LRESULT(1);
                    }
                }
            }
        }
        let digit = (u32::from(b'1')..=u32::from(b'9')).contains(&k.vkCode) && !injected;
        if digit {
            let held = HELD.load(Ordering::Relaxed) == k.vkCode;
            if k.flags.0 & LLKHF_UP.0 != 0 {
                if held {
                    // Its press never arrived anywhere; nor does this.
                    HELD.store(0, Ordering::Relaxed);
                    return LRESULT(1);
                }
            } else if held {
                return LRESULT(1);
            } else {
                let m = mods();
                if let Some(n) = number(k.vkCode, m) {
                    HELD.store(k.vkCode, Ordering::Relaxed);
                    press_nothing();
                    let target = HWND(TARGET.load(Ordering::Relaxed) as *mut _);
                    unsafe {
                        let _ = PostMessageW(Some(target), WM_APP_NUMBER, WPARAM(n), LPARAM(isize::from(m.shift)));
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
    fn only_unmodified_win_l_requests_secure_lock() {
        let win = Mods { win: true, ..Mods::default() };
        assert!(lock_chord(u32::from(b'L'), win));
        assert!(!lock_chord(u32::from(b'L'), Mods::default()));
        assert!(!lock_chord(u32::from(b'L'), Mods { shift: true, ..win }));
        assert!(!lock_chord(u32::from(b'L'), Mods { other: true, ..win }));
        assert!(!lock_chord(u32::from(b'E'), win));
        assert!(!lock_chord(u32::from(b'D'), win));
    }

    #[test]
    fn only_win_and_a_digit_is_taken() {
        let win = Mods { win: true, ..Mods::default() };
        assert_eq!(number(u32::from(b'1'), win), Some(0));
        assert_eq!(number(u32::from(b'9'), win), Some(8));
        assert_eq!(number(u32::from(b'3'), Mods { shift: true, ..win }), Some(2));
        // Typing a digit, Win+0, Win+D and Win+Alt+1 are not ours.
        assert_eq!(number(u32::from(b'1'), Mods::default()), None);
        assert_eq!(number(u32::from(b'0'), win), None);
        assert_eq!(number(u32::from(b'D'), win), None);
        assert_eq!(number(u32::from(b'1'), Mods { other: true, ..win }), None);
    }
}
