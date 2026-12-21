//! Hosts Start and system menus beside a button in Nexus's taskbar.

use std::cell::RefCell;
use std::io::BufRead;
use std::rc::Rc;
use std::str::FromStr;
use std::sync::atomic::Ordering;

use futures::{StreamExt, channel::mpsc};
use gpui_kit::*;
use rf_win::dock::layout::Rect;
use rf_win::dock::panel::GAP;

use super::{actions, backdrop::{self, IslandGlass}, host::MonId, look::Env, panel, sys_menu};
use crate::settings::{self, AnimPref, Settings, SettingsExt, ThemePref};

pub const ARG: &str = "--pixelperch-menus";

/// Marks a real taskbar popup for the native shell's auto-hide logic. The
/// marker is scoped to the window, not the shared Explorer process.
pub(super) fn mark_panel(hwnd: isize) {
    #[cfg(windows)]
    if hwnd != 0 && crate::is_nexus_explorer() {
        use windows::Win32::Foundation::{HANDLE, HWND};
        use windows::Win32::UI::WindowsAndMessaging::SetPropW;
        use windows::core::w;
        unsafe {
            let _ = SetPropW(HWND(hwnd as *mut _), w!("Nexus.TaskbarPanel"), Some(HANDLE(1usize as *mut _)));
        }
    }
}
const SHARED_PREFIX: &str = "--nexus-menu=";
const IDLE_GRACE: std::time::Duration = std::time::Duration::from_secs(30);

/// The command-line and handover formats are identical. Invalid geometry is
/// rejected here, not passed on to the file manager as a folder path.
pub(crate) fn shared_message(arg: &str) -> Option<String> {
    let payload = arg.strip_prefix(SHARED_PREFIX)?;
    payload.parse::<Request>().ok()?;
    Some(arg.to_string())
}

pub(crate) fn is_shared_argument(arg: &str) -> bool {
    arg.starts_with(SHARED_PREFIX)
}

struct SharedMenus {
    glass: Rc<RefCell<IslandGlass>>,
    last_request: std::time::Instant,
}
impl Global for SharedMenus {}

/// Last-window handling must not tear down the reusable menu windows.
pub(crate) fn keeps_alive(cx: &App) -> bool {
    cx.has_global::<SharedMenus>()
}

/// Called on the primary Explorer UI thread, for both a cold start and an
/// acknowledged handover. This is the only GPUI application for these menus.
pub(crate) fn route_shared(message: &str, cx: &mut App) -> Option<bool> {
    let payload = message.strip_prefix(SHARED_PREFIX)?;
    if !crate::is_nexus_explorer() {
        return Some(false);
    }
    let Ok(request) = payload.parse::<Request>() else {
        return Some(false);
    };
    if !cx.has_global::<SharedMenus>() {
        let glass = Rc::new(RefCell::new(IslandGlass::new()));
        panel::init_companion(glass.clone(), cx);
        cx.set_global(SharedMenus { glass, last_request: std::time::Instant::now() });
        watch_shared_idle(cx);
    }
    let settings = cx.global::<Settings>().clone();
    // These are dock-only presentation preferences, not Explorer's theme.
    if crate::is_nexus_explorer() {
        // The native taskbar owns the bar. Its GPUI popups follow the shared
        // Appearance material, not the retired rustyfiles dock preferences.
        let solid = settings.backdrop == crate::settings::BackdropPref::Solid;
        super::look::set_plain(solid);
        super::look::set_popup_no_glass(settings.backdrop != crate::settings::BackdropPref::Glass);
        super::look::set_opacity(None);
        super::look::set_follows_app_theme(true);
        rf_win::glass::set_tint_opacity_override(None);
    } else {
        super::look::set_plain(settings.dock_opaque || settings.dock_performance);
        super::look::set_opacity(settings.dock_opacity);
        super::look::set_follows_app_theme(settings.dock_bar_app_theme);
    }
    let state = cx.global_mut::<SharedMenus>();
    state.last_request = std::time::Instant::now();
    let glass = state.glass.clone();
    match request {
        Request::TaskManager => actions::open_task_manager_using(true),
        Request::Menu(menu, position) => show(menu, position, glass, cx),
    }
    Some(true)
}

/// Keep the hidden menu windows warm briefly, but never close a real
/// Explorer, HyperSearch, picker or settings window to reclaim the cache.
fn watch_shared_idle(cx: &mut App) {
    cx.spawn(async move |cx| {
        let mut idle_since: Option<std::time::Instant> = None;
        loop {
            cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
            let done = cx.update(|cx| {
                let Some(state) = cx.try_global::<SharedMenus>() else { return true };
                let now = std::time::Instant::now();
                let quiet = !panel::is_open(cx)
                    && !super::sys_menu::is_open(cx)
                    && panel::only_panels_left(cx);
                if !quiet {
                    idle_since = None;
                    return false;
                }
                let since = idle_since.get_or_insert(now);
                // A new click resets the grace period even between polls.
                if now.duration_since((*since).max(state.last_request)) < IDLE_GRACE {
                    return false;
                }
                cx.remove_global::<SharedMenus>();
                panel::shutdown(cx);
                if cx.has_global::<Anchor>() {
                    cx.remove_global::<Anchor>();
                }
                crate::last_window::settle(cx, false);
                true
            });
            if done { break; }
        }
    }).detach();
}


#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge { Bottom, Top, Left, Right }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Menu { Start, System }

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Anchor {
    pub button: Rect,
    pub work: Rect,
    pub scale: f32,
    edge: Edge,
}

impl Global for Anchor {}

impl Anchor {
    pub(super) fn place(self, size: (f32, f32)) -> Rect {
        let gap = (GAP * self.scale).round() as i32;
        let w = ((size.0 * self.scale).round() as i32).clamp(1, self.work.width());
        let h = ((size.1 * self.scale).round() as i32).clamp(1, self.work.height());
        let b = self.button;
        let (x, y) = match self.edge {
            Edge::Bottom => (b.left, b.top - gap - h),
            Edge::Top => (b.left, b.bottom + gap),
            Edge::Left => (b.right + gap, b.top),
            Edge::Right => (b.left - gap - w, b.top),
        };
        let x = x.clamp(self.work.left, self.work.right - w);
        let y = y.clamp(self.work.top, self.work.bottom - h);
        Rect::new(x, y, x + w, y + h)
    }

    pub(super) fn room(self) -> f32 {
        let px = match self.edge {
            Edge::Bottom => self.button.top - self.work.top,
            Edge::Top => self.work.bottom - self.button.bottom,
            Edge::Left | Edge::Right => return self.work.height() as f32 / self.scale,
        };
        (px as f32 / self.scale - GAP).max(0.0)
    }
}

pub(super) fn anchor(cx: &App) -> Option<Anchor> {
    cx.try_global::<Anchor>().copied()
}

enum Request {
    Menu(Menu, Anchor),
    TaskManager,
}

impl FromStr for Request {
    type Err = ();

    fn from_str(line: &str) -> std::result::Result<Self, Self::Err> {
        if line == "task-manager" {
            return Ok(Self::TaskManager);
        }
        let mut words = line.split_ascii_whitespace();
        let menu = match words.next() {
            Some("start") => Menu::Start,
            Some("system") => Menu::System,
            _ => return Err(()),
        };
        let edge = match words.next() {
            Some("bottom") => Edge::Bottom,
            Some("top") => Edge::Top,
            Some("left") => Edge::Left,
            Some("right") => Edge::Right,
            _ => return Err(()),
        };
        let mut rect = || {
            let mut value = || words.next()?.parse::<i32>().ok().filter(|v| (-100_000..=100_000).contains(v));
            let r = Rect::new(value()?, value()?, value()?, value()?);
            (r.width() > 0 && r.height() > 0).then_some(r)
        };
        let button = rect().ok_or(())?;
        let work = rect().ok_or(())?;
        let scale = words.next().ok_or(())?.parse::<f32>().map_err(|_| ())?;
        if words.next().is_some() || !(0.5..=8.0).contains(&scale) {
            return Err(());
        }
        Ok(Self::Menu(menu, Anchor { button, work, scale, edge }))
    }
}

pub(crate) fn is_running() -> bool {
    std::env::args().nth(1).as_deref() == Some(ARG)
}

pub(crate) fn run() {
    let _ = env_logger::try_init();
    let mut settings = Settings::load_raw();
    settings.dock_own_start = true;
    settings.dock_start_grow = false;
    settings.dock_hypertask = true;
    crate::i18n::set(settings.language);
    rf_win::accent::set_override(rf_win::accent::parse_hex(&settings.accent_color));
    rf_win::dock::layout::set_radius(settings.dock_corner_radius as f32);
    rf_win::glass::set_look(settings.hyperglass_look());
    rf_win::glass::set_tint_opacity_override(settings.dock_opacity.map(|opacity| f32::from(opacity.min(100)) / 100.0));
    if crate::is_nexus_explorer() {
        // The native taskbar owns the bar. Its GPUI popups follow the shared
        // Appearance material, not the retired rustyfiles dock preferences.
        let solid = settings.backdrop == crate::settings::BackdropPref::Solid;
        super::look::set_plain(solid);
        super::look::set_popup_no_glass(settings.backdrop != crate::settings::BackdropPref::Glass);
        super::look::set_opacity(None);
        super::look::set_follows_app_theme(true);
        rf_win::glass::set_tint_opacity_override(None);
    } else {
        super::look::set_plain(settings.dock_opaque || settings.dock_performance);
        super::look::set_opacity(settings.dock_opacity);
        super::look::set_follows_app_theme(settings.dock_bar_app_theme);
    }
    settings::ANIM.store(if settings.dock_performance { AnimPref::Off as u8 } else { settings.animations as u8 }, Ordering::Relaxed);
    settings::DOCK_HYPERTASK.store(true, Ordering::Relaxed);
    settings::THEME.store(settings.theme as u8, Ordering::Relaxed);
    gpui_platform_windows::hybrid::set_mode(settings::renderer_mode(settings.renderer, true));
    gpui_platform_windows::SMOOTH_SCROLL.store(settings.smooth_scroll, Ordering::Relaxed);
    crate::quick_search::set_file_search_options(settings.show_hidden, settings.quick_search_file_limit());
    settings.apply_text_size();

    let (tx, mut rx) = mpsc::unbounded();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(|line| line.ok()) {
            if let Ok(request) = line.parse::<Request>() && tx.unbounded_send(request).is_err() {
                break;
            }
        }
    });

    gpui_kit::application().with_assets(gpui_kit::assets::AllAssets).run(move |cx| {
        rf_win::shell::mark_ui_thread();
        gpui_kit::init(cx);
        cx.set_global(settings);
        settings::apply_component_theme(cx);
        let glass = Rc::new(RefCell::new(IslandGlass::new()));
        panel::init_companion(glass.clone(), cx);
        cx.spawn(async move |cx| {
            while let Some(request) = rx.next().await {
                cx.update(|cx| match request {
                    Request::TaskManager => actions::open_task_manager_using(true),
                    Request::Menu(menu, position) => show(menu, position, glass.clone(), cx),
                });
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

fn show(menu: Menu, position: Anchor, glass: Rc<RefCell<IslandGlass>>, cx: &mut App) {
    let env = Env::read_sized(position.scale, 1.0);
    let dark = match cx.global::<Settings>().theme {
        ThemePref::Light => false,
        ThemePref::Dark | ThemePref::Black => true,
        ThemePref::System => env.dark,
    };
    cx.set_global(env);
    glass.borrow_mut().sync(dark, position.scale, backdrop::now_ms());
    cx.set_global(position);
    match menu {
        Menu::Start => panel::toggle_start_on(MonId::HOME, cx),
        Menu::System => sys_menu::open(MonId::HOME, glass, cx),
    }
}

#[cfg(test)]
mod tests {
    use super::{Rect, Request, shared_message};

    #[test]
    fn a_start_popup_follows_the_button_across_monitor_edges() {
        let line = |edge| format!("start {edge} -700 40 -650 90 -1920 0 0 1080 1.25");
        let request = |edge| match line(edge).parse::<Request>().unwrap() {
            Request::Menu(_, anchor) => anchor,
            Request::TaskManager => panic!("expected an anchored menu"),
        };
        assert_eq!(request("top").place((200.0, 100.0)), Rect::new(-700, 100, -450, 225));
        assert_eq!(request("left").place((200.0, 100.0)), Rect::new(-640, 40, -390, 165));
        assert_eq!(request("right").place((200.0, 100.0)), Rect::new(-960, 40, -710, 165));
    }

    #[test]
    fn the_menu_stays_inside_the_monitor_when_the_dock_is_on_its_bottom_edge() {
        let Request::Menu(_, anchor) = "system bottom 1880 1020 1920 1060 0 0 1920 1080 1".parse().unwrap() else { panic!("expected system menu") };
        assert_eq!(anchor.place((240.0, 300.0)), Rect::new(1680, 712, 1920, 1012));
    }

    #[test]
    fn the_shared_protocol_accepts_only_valid_menu_commands() {
        let valid = "--nexus-menu=start bottom 10 100 50 140 0 0 1920 1080 1";
        assert_eq!(shared_message(valid).as_deref(), Some(valid));
        assert!(shared_message("--nexus-menu=task-manager").is_some());
        assert!(shared_message("--nexus-menu=start bottom NaN").is_none());
        assert!(shared_message("--nexus-menu=run arbitrary-command").is_none());
        assert!(shared_message("C:\\Users").is_none());
    }

    #[test]
    fn invalid_geometry_is_rejected_before_it_reaches_the_ui() {
        for line in [
            "start bottom 1 1 0 2 0 0 1920 1080 1",
            "system bottom 1 1 2 2 0 0 1920 1080 NaN",
            "system left 1 1 2 2 0 0 1920 1080 1 extra",
            "run something",
        ] {
            assert!(line.parse::<Request>().is_err(), "{line}");
        }
        assert!(matches!("task-manager".parse(), Ok(Request::TaskManager)));
    }
}
