//! Session-only, fail-open desktop context menu. No registry changes or Explorer injection.
//! Only known Explorer desktop list views are eligible; UI Automation must confirm
//! that the point is the list itself, not an icon. COM stays on a worker thread.
use std::cell::Cell;
use std::sync::{Mutex, atomic::{AtomicIsize, Ordering}, mpsc};
use std::time::Duration;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, UIA_ListControlTypeId};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::Win32::UI::WindowsAndMessaging::{CallNextHookEx, GetClassNameW, GetParent, GetShellWindow, GetWindowThreadProcessId, WindowFromPoint, PostMessageW, HC_ACTION, MSLLHOOKSTRUCT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU};
use super::keyhook::KeyHook;
use crate::events::WM_APP_NEXUS_DESKTOP_MENU;

type Query = (i32, i32, isize, mpsc::SyncSender<bool>);
static TARGET: AtomicIsize = AtomicIsize::new(0);
static CHECK: Mutex<Option<mpsc::SyncSender<Query>>> = Mutex::new(None);
thread_local! {
    static TAKEN: Cell<Option<(isize, i32, i32)>> = const { Cell::new(None) };
}

pub struct DesktopHook {
    hook: Option<KeyHook>,
}
impl DesktopHook {
    pub fn start(hwnd: HWND) -> Result<Self, String> {
        let (tx, rx) = mpsc::sync_channel::<Query>(0);
        std::thread::Builder::new().name("nexus-desktop-uia".into()).spawn(move || {
            // A hung accessibility provider must never block the mouse hook.
            if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() { return; }
            {
                let automation: windows::core::Result<IUIAutomation> = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) };
                while let Ok((x, y, view, reply)) = rx.recv() {
                    let blank = automation.as_ref().is_ok_and(|a| {
                        let found = unsafe { a.ElementFromPoint(POINT { x, y }) };
                        found.is_ok_and(|e| unsafe {
                            e.CurrentControlType().ok() == Some(UIA_ListControlTypeId)
                                && e.CurrentNativeWindowHandle().ok() == Some(HWND(view as *mut _))
                        })
                    });
                    let _ = reply.try_send(blank);
                }
            }
            unsafe { CoUninitialize() };
        }).map_err(|e| e.to_string())?;
        *CHECK.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
        TARGET.store(hwnd.0 as isize, Ordering::Relaxed);
        match KeyHook::start_mouse("nexus-desktop-menu", hook) {
            Ok(hook) => Ok(Self { hook: Some(hook) }),
            Err(e) => {
                *CHECK.lock().unwrap_or_else(|e| e.into_inner()) = None;
                Err(e)
            }
        }
    }
}
impl Drop for DesktopHook {
    fn drop(&mut self) {
        self.hook.take();
        *CHECK.lock().unwrap_or_else(|e| e.into_inner()) = None;
        TARGET.store(0, Ordering::Relaxed);
    }
}
fn class_is(h: HWND, name: &str) -> bool {
    let mut b = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut b) };
    n > 0 && String::from_utf16_lossy(&b[..n as usize]) == name
}
fn owner(h: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}
fn desktop_view(h: HWND) -> bool {
    if !class_is(h, "SysListView32") { return false; }
    let Ok(parent) = (unsafe { GetParent(h) }) else { return false };
    let Ok(root) = (unsafe { GetParent(parent) }) else { return false };
    let shell = unsafe { GetShellWindow() };
    let pid = owner(shell);
    pid != 0 && owner(h) == pid && owner(root) == pid && class_is(parent, "SHELLDLL_DefView")
        && (class_is(root, "Progman") || class_is(root, "WorkerW"))
}
fn modifiers() -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].into_iter().any(|key| unsafe { GetAsyncKeyState(i32::from(key.0)) < 0 })
}
fn blank(pt: POINT, h: HWND) -> bool {
    let (tx, rx) = mpsc::sync_channel(1);
    let Ok(guard) = CHECK.try_lock() else { return false };
    let sent = guard.as_ref().is_some_and(|s| s.try_send((pt.x, pt.y, h.0 as isize, tx)).is_ok());
    drop(guard);
    sent && rx.recv_timeout(Duration::from_millis(45)).unwrap_or(false)
}
fn pack(x: i32, y: i32) -> LPARAM {
    LPARAM((x as u16 as usize | ((y as u16 as usize) << 16)) as isize)
}
pub fn unpack(lp: LPARAM) -> (i32, i32) {
    (lp.0 as u16 as i16 as i32, (lp.0 >> 16) as u16 as i16 as i32)
}
/// Delegate to Explorer itself; never move the cursor or inject a click.
pub fn native_menu(view: HWND, x: i32, y: i32) {
    if desktop_view(view) {
        unsafe { let _ = PostMessageW(Some(view), WM_CONTEXTMENU, WPARAM(view.0 as usize), pack(x, y)); }
    }
}
/// Commands operate on Explorer's real desktop shell view, not simulated
/// keypresses, registry values or an ordinary folder window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Refresh,
    IconSize(i32),
    ToggleArrange,
    ToggleGrid,
    SortName,
    SortSize,
    SortType,
    SortDate,
    Paste,
}

pub fn run_command(command: Command) {
    std::thread::spawn(move || {
        use windows::Win32::System::Com::COINIT_APARTMENTTHREADED;
        if unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_err() { return; }
        let result = shell_command(command);
        unsafe { CoUninitialize() };
        if let Err(e) = result { crate::log::debug(&format!("desktop {command:?}: {e}")); }
    });
}

fn shell_command(command: Command) -> windows::core::Result<()> {
    use windows::Win32::System::Com::{CLSCTX_ALL, IServiceProvider};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Shell::{
        IShellWindows, ShellWindows, SWC_DESKTOP, SWFO_NEEDDISPATCH, IShellBrowser,
        SID_STopLevelBrowser, IFolderView2, FVM_ICON, FWF_AUTOARRANGE, FWF_SNAPTOGRID,
        SORTCOLUMN, SORT_ASCENDING, IContextMenu, SVGIO_BACKGROUND, CMF_NORMAL,
        CMINVOKECOMMANDINFO,
    };
    use windows::Win32::UI::Shell::PropertiesSystem::PSGetPropertyKeyFromName;
    use windows::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu, SW_SHOWNORMAL};
    use windows::core::{Interface, w, s};
    unsafe {
        // The same documented desktop-only lookup used by rf-win's desktop
        // icon importer; it never targets an open Explorer folder.
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
        let mut hwnd = 0i32;
        let dispatch = windows.FindWindowSW(&VARIANT::from(0i32), &VARIANT::default(), SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)?;
        let sp: IServiceProvider = dispatch.cast()?;
        let browser: IShellBrowser = sp.QueryService(&SID_STopLevelBrowser)?;
        let view = browser.QueryActiveShellView()?;
        match command {
            Command::Refresh => view.Refresh(),
            Command::Paste => {
                // Explorer interprets its own clipboard data, including
                // copy versus move, shell items and conflict dialogs.
                let menu: IContextMenu = view.GetItemObject(SVGIO_BACKGROUND)?;
                let popup = CreatePopupMenu()?;
                let result = (|| {
                    // QueryContextMenu returns a raw HRESULT (success can be nonzero).
                    menu.QueryContextMenu(popup, 0, 1, 0x7fff, CMF_NORMAL).ok()?;
                    let info = CMINVOKECOMMANDINFO {
                        cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
                        hwnd: view.GetWindow()?,
                        lpVerb: s!("paste"),
                        nShow: SW_SHOWNORMAL.0,
                        ..Default::default()
                    };
                    menu.InvokeCommand(&info)
                })();
                let _ = DestroyMenu(popup);
                result
            }
            _ => {
                let fv: IFolderView2 = view.cast()?;
                match command {
                    Command::IconSize(size) => fv.SetViewModeAndIconSize(FVM_ICON, size),
                    Command::ToggleArrange | Command::ToggleGrid => {
                        let mask = if command == Command::ToggleArrange { FWF_AUTOARRANGE.0 as u32 } else { FWF_SNAPTOGRID.0 as u32 };
                        let flags = fv.GetCurrentFolderFlags()?;
                        fv.SetCurrentFolderFlags(mask, (flags ^ mask) & mask)
                    }
                    _ => {
                        let property = match command {
                            Command::SortName => w!("System.ItemNameDisplay"),
                            Command::SortSize => w!("System.Size"),
                            Command::SortType => w!("System.ItemTypeText"),
                            _ => w!("System.DateModified"),
                        };
                        let mut sort = SORTCOLUMN::default();
                        PSGetPropertyKeyFromName(property, &mut sort.propkey)?;
                        sort.direction = SORT_ASCENDING;
                        fv.SetSortColumns(&[sort])
                    }
                }
            }
        }
    }
}
unsafe extern "system" fn hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && matches!(wp.0 as u32, WM_RBUTTONDOWN | WM_RBUTTONUP) {
        let m = unsafe { &*(lp.0 as *const MSLLHOOKSTRUCT) };
        let pt = m.pt;
        // Ignore injected clicks; no recording, no work for other mouse events.
        if m.flags & 1 == 0 {
            if wp.0 as u32 == WM_RBUTTONDOWN {
                TAKEN.with(|c| c.set(None));
                if !modifiers() && i16::try_from(pt.x).is_ok() && i16::try_from(pt.y).is_ok() {
                    let view = unsafe { WindowFromPoint(pt) };
                    if desktop_view(view) && blank(pt, view) {
                        TAKEN.with(|c| c.set(Some((view.0 as isize, pt.x, pt.y))));
                        return LRESULT(1);
                    }
                }
            } else if let Some((view, x, y)) = TAKEN.with(|c| c.take()) {
                let view = HWND(view as *mut _);
                // Both halves of an intercepted gesture are swallowed. A drag
                // starting on blank space never becomes an icon drag.
                if unsafe { WindowFromPoint(pt) } == view && (pt.x-x).abs() <= 4 && (pt.y-y).abs() <= 4 {
                    let target = HWND(TARGET.load(Ordering::Relaxed) as *mut _);
                    if modifiers() || unsafe { PostMessageW(Some(target), WM_APP_NEXUS_DESKTOP_MENU, WPARAM(view.0 as usize), pack(x, y)) }.is_err() {
                        native_menu(view, x, y);
                    }
                }
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

/// Use the real, possibly redirected user desktop and create atomically:
/// never overwrite an existing folder or file.
pub fn create_item(folder: bool) {
    std::thread::spawn(move || {
        let result = (|| -> Result<(), String> {
            let raw = unsafe { SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None) }.map_err(|e| e.to_string())?;
            let path = unsafe { raw.to_string() };
            unsafe { CoTaskMemFree(Some(raw.0 as *const _)) };
            let dir = std::path::PathBuf::from(path.map_err(|e| e.to_string())?);
            for n in 1..=9999 {
                let stem = if folder { "New folder" } else { "New text document" };
                let name = if n == 1 { stem.to_owned() } else { format!("{stem} ({n})") };
                let target = dir.join(if folder { name } else { format!("{name}.txt") });
                let r = if folder { std::fs::create_dir(&target) } else { std::fs::OpenOptions::new().write(true).create_new(true).open(&target).map(|_| ()) };
                match r {
                    Ok(()) => return Ok(()),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(e.to_string()),
                }
            }
            Err("No free name on desktop".into())
        })();
        if let Err(e) = result { crate::log::debug(&format!("desktop create: {e}")); }
    });
}

#[cfg(test)]
mod tests {
    use super::{pack, unpack};
    #[test]
    fn signed_monitor_coordinates_round_trip() {
        for (x,y) in [(0,0),(-1920,200),(2100,-1080)] {
            assert_eq!(unpack(pack(x,y)), (x,y));
        }
    }
}
