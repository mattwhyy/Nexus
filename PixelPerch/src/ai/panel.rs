//! A tile for every assistant the user keeps (#27).

use super::{Face, Tile, tiles};
use crate::config::Rgba;
use crate::controls::system;
use crate::events::AppEvent;
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::ui::brand::Brands;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};

const COLUMNS: usize = 7;
const GAP: f32 = 6.0;
const RADIUS: f32 = 16.0;
const TILE_ALPHA: u8 = 0x12;
const LOGO: f32 = 30.0;
const LABEL_H: f32 = 16.0;
/// Between a logo and its name.
const SPACE: f32 = 10.0;

/// A website's tile and an app's until its icon is read.
const GLYPH_SITE: char = '\u{E774}';
const GLYPH_APP: char = '\u{E71D}';

pub struct AiPanel {
    brands: Brands,
    tiles: Vec<Tile>,
}

impl Default for AiPanel {
    fn default() -> Self {
        Self { brands: Brands::default(), tiles: tiles(&Default::default()) }
    }
}

/// Tile number `i` of `n`: up to seven a row, fewer share the width.
fn tile(i: usize, n: usize, area: RectF) -> RectF {
    let cols = n.clamp(1, COLUMNS);
    let rows = n.div_ceil(cols).max(1);
    let w = (area.w - GAP * (cols - 1) as f32) / cols as f32;
    let h = (area.h - GAP * (rows - 1) as f32) / rows as f32;
    RectF { x: area.x + (i % cols) as f32 * (w + GAP), y: area.y + (i / cols) as f32 * (h + GAP), w, h }
}

// The browser owns authentication and renders the official ChatGPT page.
// Nexus neither injects scripts nor reads cookies, credentials or prompts.
const CHAT_URL: &str = "https://chatgpt.com/?temporary-chat=true";

/// Find a registered browser without assuming its install directory. Read
/// App Paths only (no registry writes or URL-association changes).
fn registered_browser(name: &str) -> Option<std::path::PathBuf> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_RT_REG_EXPAND_SZ, RegGetValueW};
    use windows::core::{HSTRING, PCWSTR};
    let key = HSTRING::from(format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{name}"));
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let mut size = 0u32;
        let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
        if unsafe { RegGetValueW(hive, &key, PCWSTR::null(), flags, None, None, Some(&mut size)) }.ok().is_err()
            || !(2..=65536).contains(&size) { continue; }
        let mut buf = vec![0u16; size.div_ceil(2) as usize];
        if unsafe { RegGetValueW(hive, &key, PCWSTR::null(), flags, None, Some(buf.as_mut_ptr().cast()), Some(&mut size)) }.ok().is_ok() {
            let text = String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]);
            let path = std::path::PathBuf::from(text.trim().trim_matches('"'));
            if path.is_file() { return Some(path); }
        }
    }
    None
}

fn browser_candidates(name: &str, relative: &str) -> Vec<std::path::PathBuf> {
    let mut paths: Vec<_> = registered_browser(name).into_iter().collect();
    for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "LOCALAPPDATA"] {
        if let Some(root) = std::env::var_os(var) {
            let path = std::path::PathBuf::from(root).join(relative);
            if !paths.contains(&path) && path.is_file() { paths.push(path); }
        }
    }
    paths
}

/// Launch the official ChatGPT page ONLY in Chromium app-window mode.
/// Brave is preferred to reuse the user's regular signed-in browser profile.
/// Never fall back to ShellExecute(URL), which would open an ordinary tab.
pub(crate) fn open_compact_chat() -> bool {
    for (name, relative) in [
        ("brave.exe", r"BraveSoftware\Brave-Browser\Application\brave.exe"),
        ("msedge.exe", r"Microsoft\Edge\Application\msedge.exe"),
        ("chrome.exe", r"Google\Chrome\Application\chrome.exe"),
    ] {
        for exe in browser_candidates(name, relative) {
            match std::process::Command::new(&exe)
                .arg(format!("--app={CHAT_URL}"))
                .args(["--window-size=540,720", "--new-window"])
                .spawn() {
                Ok(_) => return true,
                Err(e) => crate::log::debug(&format!("assistant {name}: {e}")),
            }
        }
    }
    false
}

// Only shown if the tab was reached by scrolling rather than a direct click.
const ASSISTANT_BUTTONS: [(&str, &str); 2] = [
    ("Open chat", "Temporary Chat"),
    ("Capture & ask", "Select an area, then paste"),
];

fn assistant_rect(i: usize, area: RectF) -> RectF {
    let gap = 7.0;
    let w = (area.w - 3.0 * gap) / 2.0;
    let h = (area.h - 67.0).max(0.0);
    RectF {
        x: area.x + gap + (i % 2) as f32 * (w + gap),
        y: area.y + 43.0 + (i / 2) as f32 * (h + gap),
        w, h,
    }
}

fn draw_assistant(p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
    let theme = p.theme.clone();
    let title = TextStyle { size: 15.0, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
    let label = TextStyle { size: 13.0, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
    let sub = TextStyle { size: 11.0, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
    p.text("Nexus Assistant", RectF { y: area.y + 1.0, h: 22.0, ..area }, &title);
    p.text("Click the AI tab to open chat directly", RectF { y: area.y + 24.0, h: 17.0, ..area }, &sub);
    for (i, (name, detail)) in ASSISTANT_BUTTONS.iter().enumerate() {
        let r = assistant_rect(i, area);
        let c = if i == 0 { theme.accent } else { theme.text };
        p.round_rect(r, 12.0, Rgba(c.0, c.1, c.2, if i == 0 { 0x35 } else { TILE_ALPHA }));
        let y = r.y + ((r.h - 34.0) / 2.0).max(0.0);
        p.text(name, RectF { y, h: 18.0, ..r }, &label);
        p.text(detail, RectF { y: y + 18.0, h: 16.0, ..r }, &sub);
        hits.push(HitRegion { rect: r, action: Action::Ai(i), drag: false });
    }
    p.text("Shift-click the AI tab to capture; Ctrl+V attaches your selection.", RectF { y: area.y + area.h - 17.0, h: 16.0, ..area }, &sub);
}

impl Panel for AiPanel {
    fn id(&self) -> PanelId {
        PanelId::Ai
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        if cfg!(feature = "nexus") { return; }
        self.tiles = tiles(&ctx.cfg.ai);
        if self.tiles.iter().any(|t| matches!(t.face, Face::App(_))) {
            crate::ui::app_icons::start(ctx.tx.clone());
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {}

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        if cfg!(feature = "nexus") {
            draw_assistant(p, area, hits);
            return;
        }
        let theme = p.theme.clone();
        let name = TextStyle { size: 11.0, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
        let n = self.tiles.len();
        for (i, t) in self.tiles.iter().enumerate() {
            let r = tile(i, n, area);
            p.round_rect(r, RADIUS, Rgba(theme.text.0, theme.text.1, theme.text.2, TILE_ALPHA));
            let y = r.y + (r.h - LOGO - SPACE - LABEL_H) / 2.0;
            let logo = RectF { x: r.x + (r.w - LOGO) / 2.0, y, w: LOGO, h: LOGO };
            match &t.face {
                Face::Brand(b) => self.brands.draw(p, *b, logo),
                Face::App(source) => match crate::ui::app_icons::get(source) {
                    Some(bmp) => p.scaled_image(&bmp, logo),
                    None => p.icon(GLYPH_APP, logo, 22.0, theme.subtext),
                },
                Face::Site => p.icon(GLYPH_SITE, logo, 22.0, theme.text),
            }
            p.text(&t.name, RectF { y: y + LOGO + SPACE, h: LABEL_H, ..r }, &name);
            hits.push(HitRegion { rect: r, action: Action::Ai(i), drag: false });
        }
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        if cfg!(feature = "nexus") {
            if let Action::Ai(i) = a {
                match *i {
                    0 => {
                        ctx.tx.send(AppEvent::AssistantOpen);
                    }
                    1 => ctx.tx.send(AppEvent::AssistantScreenshot),
                    _ => {}
                }
            }
            return false;
        }
        if let Action::Ai(i) = a
            && let Some(t) = self.tiles.get(*i)
        {
            if super::is_site(&t.target) {
                system::open(&t.target);
            } else if super::opens(&t.target) && !crate::taskbar::pins::invoke_item(&t.target) {
                crate::log::debug("ai: the app did not start");
            }
            ctx.tx.send(AppEvent::CloseIsland);
        }
        false
    }

    fn on_event(&mut self, _e: &AppEvent, _ctx: &mut Ctx) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_assistant_has_a_tile_of_its_own_with_room_for_its_name() {
        let area = RectF { x: 0.0, y: 0.0, w: 528.0, h: 202.0 };
        let mut hits = Vec::new();
        if cfg!(feature = "nexus") {
            crate::ui::painter::shot::take("ai", 528, 202, |p| AiPanel::default().draw(p, area, &mut hits));
            assert_eq!(hits.len(), ASSISTANT_BUTTONS.len());
            assert!(hits.iter().all(|hit| hit.rect.x >= area.x && hit.rect.y >= area.y
                && hit.rect.x + hit.rect.w <= area.x + area.w
                && hit.rect.y + hit.rect.h <= area.y + area.h - 17.0));
            return;
        }
        crate::ui::painter::shot::take("ai", 528, 202, |p| {
            AiPanel::default().draw(p, area, &mut hits);
            let st = TextStyle { size: 11.0, weight: 600, ..TextStyle::default() };
            for l in &super::super::LINKS {
                assert!(p.text_width(l.name, &st) <= tile(0, super::super::LINKS.len(), area).w, "{}", l.name);
                assert!(l.url.starts_with("https://"));
            }
        });
        assert_eq!(hits.len(), super::super::LINKS.len());
        let last = hits.last().unwrap().rect;
        assert!(last.x + last.w <= area.w + 0.01 && last.y + last.h <= area.h + 0.01);
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_ai() {
        crate::ui::painter::shot::tab(PanelId::Ai, |p, area, hits| AiPanel::default().draw(p, area, hits));
    }
}
