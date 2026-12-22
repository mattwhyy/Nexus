//! Session-only, fail-open desktop context menu. No registry changes or Explorer injection.
//! Only known Explorer desktop hosts are eligible; UI Automation must confirm
//! the list itself rather than an icon, unless Explorer has hidden its icons.
//! COM stays on a worker thread.
use std::cell::Cell;
use std::sync::{Mutex, atomic::{AtomicIsize, Ordering}, mpsc};
use std::time::Duration;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, UIA_ListControlTypeId, UIA_PaneControlTypeId};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::Win32::UI::WindowsAndMessaging::{CallNextHookEx, GetClassNameW, GetParent, GetShellWindow, GetWindowThreadProcessId, WindowFromPoint, FindWindowExW, GetWindowRect, IsWindowVisible, PostMessageW, HC_ACTION, MSLLHOOKSTRUCT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU};
use super::keyhook::KeyHook;
use crate::events::WM_APP_NEXUS_DESKTOP_MENU;

type Query = (i32, i32, isize, mpsc::SyncSender<bool>);

/// Only the last diagnostic is retained, no coordinates, filenames or input
/// history. Written off the mouse hook thread.
pub fn diagnostic(message: &str) {
    crate::log::debug(&format!("desktop menu: {message}"));
    let _ = std::fs::write(crate::config::data_dir().join("desktop-menu.log"), message);
}
static TARGET: AtomicIsize = AtomicIsize::new(0);
static MENU: AtomicIsize = AtomicIsize::new(0);

/// Track only the active desktop menu. A fading old window must never
/// clear the identity of a newly opened menu.
pub(crate) fn menu_opened(hwnd:HWND){MENU.store(hwnd.0 as isize,Ordering::Release);}
pub(crate) fn menu_closed(hwnd:HWND){let _=MENU.compare_exchange(hwnd.0 as isize,0,Ordering::AcqRel,Ordering::Acquire);}
static CHECK: Mutex<Option<mpsc::SyncSender<Query>>> = Mutex::new(None);
thread_local! {
    static TAKEN: Cell<Option<(isize, i32, i32)>> = const { Cell::new(None) };
}

pub struct DesktopHook {
    hook: Option<KeyHook>,
}
impl DesktopHook {
    pub fn start(hwnd: HWND) -> Result<Self, String> {
        let (tx, rx) = mpsc::sync_channel::<Query>(1);
        std::thread::Builder::new().name("nexus-desktop-uia".into()).spawn(move || {
            // A hung accessibility provider must never block the mouse hook.
            if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
                diagnostic("UI Automation COM initialization failed");
                return;
            }
            {
                let automation: windows::core::Result<IUIAutomation> = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) };
                while let Ok((x, y, view, reply)) = rx.recv() {
                    let view = HWND(view as *mut _);
                    let (blank, reason) = if let Ok(a) = &automation {
                        match unsafe { a.ElementFromPoint(POINT { x, y }) } {
                            Ok(e) => {
                                let role = unsafe { e.CurrentControlType() }.ok();
                                let container = role == Some(UIA_ListControlTypeId) || role == Some(UIA_PaneControlTypeId);
                                // Some Explorer providers expose no native HWND on their
                                // UIA wrapper. Compare with the real list's UIA identity as
                                // well, but never accept a list item or unknown role.
                                let same = container && (unsafe { e.CurrentNativeWindowHandle() }.ok() == Some(view)
                                    || unsafe { a.ElementFromHandle(view) }.is_ok_and(|root| {
                                        unsafe { a.CompareElements(&root, &e) }.is_ok_and(|v| v.as_bool())
                                    }));
                                (same, if same { "Confirmed blank desktop container" } else if container { "Desktop container identity did not match; native fallback" } else { "Desktop icon or unrecognized element; native fallback" })
                            }
                            Err(_) => (false, "UI Automation hit test failed; native fallback"),
                        }
                    } else { (false, "UI Automation unavailable; native fallback") };
                    let _ = reply.try_send(blank);
                    diagnostic(reason);
                }
            }
            unsafe { CoUninitialize() };
        }).map_err(|e| e.to_string())?;
        *CHECK.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
        TARGET.store(hwnd.0 as isize, Ordering::Relaxed);
        match KeyHook::start_mouse("nexus-desktop-menu", hook) {
            Ok(hook) => { diagnostic("Desktop hook installed; awaiting desktop click"); Ok(Self { hook: Some(hook) }) },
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
fn shell_host(h: HWND) -> bool {
    class_is(h, "Progman") || class_is(h, "WorkerW")
}

fn verified_defview(h: HWND, pid: u32) -> bool {
    if !class_is(h, "SHELLDLL_DefView") || pid == 0 || owner(h) != pid { return false; }
    // Windows 11 can nest WorkerW below Progman instead of placing it at
    // top level. Only the shell process and these known hosts are accepted.
    unsafe { GetParent(h) }.is_ok_and(|parent| owner(parent) == pid && shell_host(parent))
}

fn desktop_view(h: HWND) -> bool {
    let pid = owner(unsafe { GetShellWindow() });
    verified_defview(h, pid) || (class_is(h, "SysListView32") && owner(h) == pid
        && unsafe { GetParent(h) }.is_ok_and(|p| verified_defview(p, pid)))
}

fn contains_point(h: HWND, pt: POINT) -> bool {
    let mut r = RECT::default();
    unsafe { GetWindowRect(h, &mut r) }.is_ok()
        && r.left <= pt.x && pt.x < r.right && r.top <= pt.y && pt.y < r.bottom
}

/// A desktop host can itself receive the click, especially when icons are
/// hidden. Search only its known, same-process desktop children.
fn find_defview(host: HWND, pid: u32, pt: POINT, depth: u8) -> Option<HWND> {
    use windows::core::{w, PCWSTR};
    if depth == 0 || owner(host) != pid || !shell_host(host) { return None; }
    if let Ok(h) = unsafe { FindWindowExW(Some(host), None, w!("SHELLDLL_DefView"), PCWSTR::null()) }
        && verified_defview(h, pid) && contains_point(h, pt) { return Some(h); }
    let mut after = None;
    for _ in 0..16 {
        let Ok(child) = (unsafe { FindWindowExW(Some(host), after, w!("WorkerW"), PCWSTR::null()) }) else { break };
        if let Some(h) = find_defview(child, pid, pt, depth - 1) { return Some(h); }
        after = Some(child);
    }
    None
}

/// Return the verified desktop view and whether an icon hit test is needed.
fn desktop_target(hit: HWND, pt: POINT) -> Option<(HWND, bool)> {
    use windows::core::{w, PCWSTR};
    if !class_is(hit, "SysListView32") && !class_is(hit, "SHELLDLL_DefView") && !shell_host(hit) {
        return None;
    }
    let pid = owner(unsafe { GetShellWindow() });
    if pid == 0 || owner(hit) != pid { return None; }
    if class_is(hit, "SysListView32") {
        return desktop_view(hit).then_some((hit, true));
    }
    let defview = if verified_defview(hit, pid) { hit } else { find_defview(hit, pid, pt, 3)? };
    let list = unsafe { FindWindowExW(Some(defview), None, w!("SysListView32"), PCWSTR::null()) }.ok()?;
    if !desktop_view(list) { return None; }
    // If the actual desktop icon list is hidden, there is no icon to
    // intercept. Keep the parent as the native fallback target.
    if !unsafe { IsWindowVisible(list) }.as_bool() { return Some((defview, false)); }
    contains_point(list, pt).then_some((list, true))
}
fn modifiers() -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].into_iter().any(|key| unsafe { GetAsyncKeyState(i32::from(key.0)) < 0 })
}
fn blank(pt: POINT, h: HWND) -> bool {
    let (tx, rx) = mpsc::sync_channel(1);
    let Ok(guard) = CHECK.try_lock() else { return false };
    let sent = guard.as_ref().is_some_and(|s| s.try_send((pt.x, pt.y, h.0 as isize, tx)).is_ok());
    drop(guard);
    sent && rx.recv_timeout(Duration::from_millis(100)).unwrap_or(false)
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
    if code==HC_ACTION as i32 && matches!(wp.0 as u32,windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONDOWN|WM_RBUTTONDOWN) {
        let m=unsafe{&*(lp.0 as *const MSLLHOOKSTRUCT)};
        let menu=HWND(MENU.load(Ordering::Acquire) as *mut _);
        if !menu.is_invalid() && !contains_point(menu,m.pt) {
            unsafe{let _=PostMessageW(Some(menu),windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,WPARAM(0),LPARAM(0));}
        }
        // Never eat the outside click: ordinary desktop and application input
        // continues, including Shift+right-click for the Windows menu.
    }
    if code == HC_ACTION as i32 && matches!(wp.0 as u32, WM_RBUTTONDOWN | WM_RBUTTONUP) {
        let m = unsafe { &*(lp.0 as *const MSLLHOOKSTRUCT) };
        let pt = m.pt;
        // Ignore injected clicks; no recording, no work for other mouse events.
        if m.flags & 1 == 0 {
            if wp.0 as u32 == WM_RBUTTONDOWN {
                TAKEN.with(|c| c.set(None));
                if !modifiers() && i16::try_from(pt.x).is_ok() && i16::try_from(pt.y).is_ok() {
                    let hit = unsafe { WindowFromPoint(pt) };
                    if let Some((view, needs_check)) = desktop_target(hit, pt)
                        && (!needs_check || blank(pt, view))
                    {
                        TAKEN.with(|c| c.set(Some((view.0 as isize, pt.x, pt.y))));
                        return LRESULT(1);
                    }
                }
            } else if let Some((view, x, y)) = TAKEN.with(|c| c.take()) {
                let view = HWND(view as *mut _);
                // Both halves of an intercepted gesture are swallowed. A drag
                // starting on blank space never becomes an icon drag.
                if desktop_target(unsafe { WindowFromPoint(pt) }, pt).is_some_and(|(target, _)| target == view)
                    && (pt.x-x).abs() <= 4 && (pt.y-y).abs() <= 4 {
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
