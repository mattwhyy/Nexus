//! The clipboard panel: a scrolling strip of cards (text, links, pictures,
//! files) with tabs, search, pin, delete, copy back and drag out.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::Ole::DROPEFFECT_COPY;
use windows::Win32::System::SystemInformation::GetTickCount64;

use super::dragout::{self, DragPayload};
use super::imaging;
use crate::i18n::{tr, trf};
use super::store::{ClipItem, ClipKind, ClipStore, MAX_IMAGE_BYTES, MAX_IMAGE_DIR_BYTES, accept_text, classify_text, prune_images, image_fingerprint};
use super::watch::{self, Captured, Payload};
use crate::config::Rgba;
use crate::events::AppEvent;
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Panel, PanelId};
use crate::render::device::RenderDevice;
use crate::render::image::{decode_art, exe_icon};
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};

const HEAD_H: f32 = 26.0;
const CARD_W: f32 = if cfg!(feature="nexus"){164.0}else{132.0};
const CARD_GAP: f32 = 10.0;
const CARD_R: f32 = 14.0;
const FOOT_H: f32 = 26.0;
const SEARCH_W: f32 = 150.0;
const THUMB_PX: u32 = 256;
const MAX_THUMBS: usize = 24;
const SAVE_EVERY_MS: u64 = 1000;
/// How long the bin waits for the confirming second click.
const CLEAR_CONFIRM_MS: u64 = 3000;
const DANGER: Rgba = Rgba(0xFF, 0x45, 0x3A, 0xFF);
const WHEEL_STEP: f32 = 60.0;

const GLYPH_TEXT: char = '\u{E8A5}';
const GLYPH_LINK: char = '\u{E71B}';
const GLYPH_IMAGE: char = '\u{EB9F}';
const GLYPH_FILES: char = '\u{E8B7}';
const GLYPH_PIN: char = '\u{E718}';
/// "Blocked": keep no more copies from this app.
const GLYPH_SKIP_APP: char = '\u{E733}';
const GLYPH_PINNED: char = '\u{E840}';
const GLYPH_DELETE: char = '\u{E74D}';
const GLYPH_SEARCH: char = '\u{E721}';
const GLYPH_PAUSE: char = '\u{E769}';
const GLYPH_RECORD: char = '\u{E768}';
const GLYPH_EMPTY: char = '\u{E77F}';
const GLYPH_LOCK: char = '\u{E72E}';

const TABS: [(&str, Option<ClipKind>); 5] = [
    (k!("All"), None),
    (k!("Text"), Some(ClipKind::Text)),
    (k!("Links"), Some(ClipKind::Link)),
    (k!("Images"), Some(ClipKind::Image)),
    (k!("Files"), Some(ClipKind::Files)),
];

#[derive(Clone, Debug, PartialEq)]
pub enum ClipAction {
    Tab(Option<ClipKind>),
    FocusSearch,
    TogglePinned,
    ToggleFavorites,
    Favorite(u64, bool),
    EditGroup(u64),
    SaveGroup,
    CancelGroup,
    Copy(u64),
    IndexImage(u64),
    Pin(u64, bool),
    Delete(u64),
    ClearUnpinned,
    TogglePause,
    /// Keep no more copies from the app item `0` came from (#22).
    SkipApp(u64),
    DragStart(u64),
}

/// Short "how long ago" for a card footer.
pub fn relative_time(now_ms: i64, at_ms: i64) -> String {
    let s = (now_ms - at_ms).max(0) / 1000;
    match s {
        0..60 => tr("now").into(),
        60..3600 => trf("{}m", &[&(s / 60)]),
        3600..86_400 => trf("{}h", &[&(s / 3600)]),
        _ => trf("{}d", &[&(s / 86_400)]),
    }
}

/// Keeps the strip's scroll offset between the first and last card.
pub fn clamp_scroll(offset: f32, count: usize, card: f32, gap: f32, view: f32) -> f32 {
    let content = count as f32 * (card + gap) - gap;
    offset.clamp(0.0, (content - view).max(0.0))
}

/// The bin clears only on a second click made soon after the first.
pub fn clear_confirmed(armed_at: Option<u64>, now: u64) -> bool {
    armed_at.is_some_and(|t| now.saturating_sub(t) <= CLEAR_CONFIRM_MS)
}

/// The host of a link, for the card's headline.
pub fn link_host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.strip_prefix("www.").unwrap_or(host)
}

pub fn now_unix_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

pub fn tick_ms() -> u64 {
    unsafe { GetTickCount64() }
}

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

fn dir() -> PathBuf {
    let d = crate::config::data_dir().join("clipboard");
    let _ = std::fs::create_dir_all(d.join("images"));
    d
}

// Every image written by Nexus uses its numeric item ID as the stem.
fn safe_image_name(name: &str) -> bool {
    name.strip_suffix(".png").is_some_and(|stem| !stem.is_empty() && stem.len() <= 20 && stem.bytes().all(|b| b.is_ascii_digit()))
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

pub struct ClipPanel {
    store: ClipStore,
    next_id: u64,
    tab: Option<ClipKind>,
    pinned_only: bool,
    favorites_only: bool,
    group_edit: Option<u64>,
    group_field: Field,
    ocr_pending: Option<u64>,
    ocr_error: Option<u64>,
    search: Field,
    paused: bool,
    scroll: f32,
    thumbs: HashMap<u64, ID2D1Bitmap1>,
    dirty: bool,
    last_save: u64,
    max_items: usize,
    retention_days: u32,
    last_expire: Option<u64>,
    /// When the bin was clicked once; a second click soon after clears.
    clear_armed: Option<u64>,
}

impl ClipPanel {
    pub fn new() -> Self {
        let max = crate::config::ClipboardCfg::default().max_items;
        let store = ClipStore::load(&dir().join("history.json"), max);
        let next_id = store.items.iter().map(|i| i.id).max().unwrap_or(0) + 1;
        ClipPanel {
            store,
            next_id,
            tab: None,
            pinned_only: false,
            favorites_only: false,
            group_edit: None,
            group_field: Field::default(),
            ocr_pending: None,
            ocr_error: None,
            search: Field::default(),
            paused: false,
            scroll: 0.0,
            thumbs: HashMap::new(),
            dirty: false,
            last_save: 0,
            max_items: max,
            retention_days: 0,
            last_expire: None,
            clear_armed: None,
        }
    }

    fn save(&mut self, force: bool) {
        if !self.dirty || (!force && tick_ms().saturating_sub(self.last_save) < SAVE_EVERY_MS) {
            return;
        }
        if let Err(e) = self.store.save(&dir().join("history.json")) {
            log::debug(&format!("clipboard save failed: {e}"));
            return;
        }
        self.dirty = false;
        self.last_save = tick_ms();
    }

    /// Run on existing clipboard/open events, not a new polling thread.
    fn apply_retention(&mut self, days: u32, force: bool) {
        let days = days.min(90);
        let now = tick_ms();
        let changed = self.retention_days != days;
        self.retention_days = days;
        if days == 0 { return; }
        if !force && !changed && self.last_expire.is_some_and(|t| now.saturating_sub(t) < 60_000) { return; }
        self.last_expire = Some(now);
        let before = self.store.items.len();
        let dropped = self.store.expire(now_unix_ms(), days);
        if self.store.items.len() == before { return; }
        self.thumbs.retain(|id, _| self.store.items.iter().any(|item| item.id == *id));
        self.dirty = true;
        self.save(true);
        // Do not unlink pictures still referenced by an unsaved history.
        if !self.dirty { self.delete_files(dropped); }
    }

    fn delete_files(&mut self, files: Vec<String>) {
        let images = dir().join("images");
        for f in files {
            if safe_image_name(&f) && !self.store.items.iter().any(|i| i.image_file.as_deref() == Some(f.as_str())) {
                let _ = std::fs::remove_file(images.join(&f));
            }
        }
    }

    /// Keeps the picture folder under its size cap.
    fn prune_image_dir(&mut self) {
        let images = dir().join("images");
        let sizes: Vec<(String, u64, bool, i64)> = self
            .store
            .items
            .iter()
            .filter_map(|i| {
                let f = i.image_file.clone()?;
                if !safe_image_name(&f) { return None; }
                let len = std::fs::metadata(images.join(&f)).map(|m| m.len()).unwrap_or(0);
                Some((f, len, i.pinned, i.at_ms))
            })
            .collect();
        for f in prune_images(&sizes, MAX_IMAGE_DIR_BYTES) {
            if let Some(i) = self.store.items.iter().find(|i| i.image_file.as_deref() == Some(f.as_str())) {
                let id = i.id;
                self.store.remove(id);
            }
            self.delete_files(vec![f]);
        }
    }

    fn item(&self, id: u64, kind: ClipKind) -> ClipItem {
        ClipItem { id, kind, text: None, files: vec![], image_file: None, pinned: false, at_ms: now_unix_ms(), private: false, app: None, group: None, favorite: false, image_fingerprint: None, html: None, ocr_text: None }
    }

    fn capture(&mut self, c: Captured, private: bool, app: Option<String>, dev: &RenderDevice) {
        // DPAPI storage currently protects text only. Never persist marked
        // private pictures or file paths in the unencrypted image/JSON store.
        if private && !matches!(&c, Captured::Text(_)) { return; }
        let id = self.next_id;
        let item = match c {
            Captured::Files(files) => ClipItem { files, ..self.item(id, ClipKind::Files) },
            Captured::Text(t) if accept_text(&t) => ClipItem { kind: classify_text(&t), text: Some(t), ..self.item(id, ClipKind::Text) },
            Captured::Text(_) => return,
            Captured::FormattedText { text, html } if !private && accept_text(&text) => ClipItem { kind: classify_text(&text), text: Some(text), html: Some(html), ..self.item(id, ClipKind::Text) },
            Captured::FormattedText { .. } => return,
            Captured::Image(bytes) => {
                let png = match imaging::to_png(&bytes) {
                    Ok(p) if p.len() <= MAX_IMAGE_BYTES => p,
                    Ok(_) => return,
                    Err(e) => {
                        log::debug(&format!("clipboard image skipped: {e}"));
                        return;
                    }
                };
                let fingerprint = image_fingerprint(&png);
                let images = dir().join("images");
                // Only compare exact encoded bytes with candidates from the
                // same source. Legacy entries without fingerprints are not scanned.
                let duplicate = self.store.items.iter().find(|old| {
                    !old.private && old.kind == ClipKind::Image && old.app == app &&
                    old.image_fingerprint == Some(fingerprint) &&
                    old.image_file.as_ref().filter(|f| safe_image_name(f)).is_some_and(|f| {
                        let path = images.join(f);
                        std::fs::metadata(&path).is_ok_and(|m| m.len() == png.len() as u64) &&
                            std::fs::read(path).is_ok_and(|b| b == png)
                    })
                }).map(|i| i.id);
                if let Some(existing) = duplicate {
                    self.store.touch(existing, now_unix_ms());
                    self.load_thumb(existing, dev);
                    self.scroll = 0.0;
                    self.dirty = true;
                    self.save(false);
                    return;
                }
                let name = format!("{id}.png");
                // Never overwrite an orphan left by a previous interrupted save.
                use std::io::Write as _;
                let result = std::fs::OpenOptions::new().create_new(true).write(true)
                    .open(images.join(&name)).and_then(|mut f| f.write_all(&png));
                if let Err(e) = result {
                    log::debug(&format!("clipboard image save failed: {e}"));
                    self.next_id = self.next_id.saturating_add(1);
                    return;
                }
                ClipItem { image_file: Some(name), image_fingerprint: Some(fingerprint), ..self.item(id, ClipKind::Image) }
            }
        };
        self.next_id += 1;
        let dropped = self.store.add(ClipItem { private, app, ..item });
        self.delete_files(dropped);
        self.prune_image_dir();
        self.load_thumb(id, dev);
        self.scroll = 0.0;
        self.dirty = true;
        self.save(false);
    }

    fn load_thumb(&mut self, id: u64, dev: &RenderDevice) {
        if self.thumbs.contains_key(&id) {
            return;
        }
        let Some(item) = self.store.items.iter().find(|i| i.id == id) else { return };
        if item.private { return; }
        let bmp = match (&item.kind, &item.image_file, item.files.first()) {
            (ClipKind::Image, Some(f), _) if safe_image_name(f) => std::fs::read(dir().join("images").join(f))
                .ok()
                .and_then(|b| decode_art(dev, &b, THUMB_PX).ok())
                .map(|a| a.bitmap),
            (ClipKind::Files, _, Some(path)) => exe_icon(dev, path).ok(),
            _ => None,
        };
        if let Some(b) = bmp {
            if self.thumbs.len() >= MAX_THUMBS {
                let keep: Vec<u64> = self.store.items.iter().take(MAX_THUMBS / 2).map(|i| i.id).collect();
                self.thumbs.retain(|k, _| keep.contains(k));
            }
            self.thumbs.insert(id, b);
        }
    }

    /// Puts an item back on the clipboard; true when it worked.
    fn copy_back(&mut self, id: u64, hwnd: HWND, plain: bool) -> bool {
        let Some(item) = self.store.items.iter().find(|i| i.id == id).cloned() else { return false };
        if item.private && !matches!(item.kind, ClipKind::Text | ClipKind::Link) { return false; }
        let res = match item.kind {
            ClipKind::Text | ClipKind::Link if item.private => {
                let Some(text) = item.text.as_deref() else { return false };
                watch::write(hwnd, Payload::PrivateText(text))
            }
            ClipKind::Text | ClipKind::Link => {
                let Some(text)=item.text.as_deref() else { return false };
                match item.html.as_deref().filter(|_| !plain) {
                    Some(html)=>watch::write(hwnd,Payload::FormattedText { text,html }),
                    None=>watch::write(hwnd,Payload::Text(text)),
                }
            }
            ClipKind::Files => watch::write(hwnd, Payload::Files(&item.files)),
            ClipKind::Image => {
                let Some(f) = item.image_file.as_ref().filter(|f| safe_image_name(f)) else { return false };
                match std::fs::read(dir().join("images").join(f)) {
                    Ok(png) => match imaging::png_to_dib(&png) {
                        Ok(dib) => watch::write(hwnd, Payload::Image { png: &png, dib: &dib }),
                        Err(e) => Err(e),
                    },
                    Err(e) => {
                        log::debug(&format!("clipboard image missing: {e}"));
                        return false;
                    }
                }
            }
        };
        if let Err(e) = res {
            log::debug(&format!("copy back failed: {e}"));
            return false;
        }
        // Bump to the top.
        if let Some(pos) = self.store.items.iter().position(|i| i.id == id) {
            let mut it = self.store.items.remove(pos);
            it.at_ms = now_unix_ms();
            self.store.items.insert(0, it);
            self.dirty = true;
            self.save(false);
        }
        true
    }

    fn drag_out(&mut self, id: u64) {
        let Some(item) = self.store.items.iter().find(|i| i.id == id).cloned() else { return };
        if item.private { return; }
        let image_path: Vec<String> =
            item.image_file.iter().filter(|f| safe_image_name(f)).map(|f| dir().join("images").join(f).to_string_lossy().into_owned()).collect();
        let res = match item.kind {
            ClipKind::Text | ClipKind::Link => dragout::drag(DragPayload::Text(item.text.as_deref().unwrap_or("")), DROPEFFECT_COPY),
            ClipKind::Files => dragout::drag(DragPayload::Files(&item.files), DROPEFFECT_COPY),
            ClipKind::Image => dragout::drag(DragPayload::Files(&image_path), DROPEFFECT_COPY),
        };
        if let Err(e) = res {
            log::debug(&format!("drag out failed: {e}"));
        }
    }

    fn finish_group(&mut self, save: bool) {
        if let Some(id) = self.group_edit.take() {
            if save && self.store.set_group(id, &self.group_field.text) {
                self.dirty = true;
                self.save(true);
            }
        }
        self.group_field.release();
        self.group_field = Field::default();
    }

    fn draw_head(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        if self.group_edit.is_some() {
            let label = RectF { w: 86.0, ..r };
            p.text("Group name", label, &TextStyle { size: 12.0, color: theme.text, ..Default::default() });
            let cancel = RectF { x: r.x + r.w - 24.0, w: 24.0, ..r };
            let save = RectF { x: cancel.x - 26.0, ..cancel };
            let field = RectF { x: label.x + label.w, w: (save.x - label.x - label.w - 6.0).max(1.0), ..r };
            p.round_rect(field, 8.0, faint(theme.text, 0x20));
            self.group_field.draw(p, RectF { x: field.x + 8.0, w: (field.w - 16.0).max(1.0), ..field }, "Empty removes group", 12.0);
            p.icon('\u{E73E}', save, 12.0, theme.accent);
            p.icon('\u{E711}', cancel, 12.0, theme.subtext);
            hits.push(HitRegion { rect: save, action: Action::Clip(ClipAction::SaveGroup), drag: false });
            hits.push(HitRegion { rect: cancel, action: Action::Clip(ClipAction::CancelGroup), drag: false });
            return;
        }
        let mut x = r.x;
        for (label, kind) in TABS {
            let label = tr(label);
            let on = self.tab == kind;
            let st = TextStyle {
                size: 11.5,
                weight: 600,
                color: if on { theme.text } else { theme.subtext },
                align: Align::Center,
                ..TextStyle::default()
            };
            let w = 12.0 + p.text_width(label, &st).ceil();
            let pill = RectF { x, y: r.y, w, h: r.h };
            if on {
                p.round_rect(pill, r.h / 2.0, faint(theme.text, 0x1F));
            }
            p.text(label, pill, &st);
            hits.push(HitRegion { rect: pill, action: Action::Clip(ClipAction::Tab(kind)), drag: false });
            x += w + 2.0;
        }
        // Right side: pause, clear, search.
        let right = r.x + r.w;
        let armed = clear_confirmed(self.clear_armed, tick_ms());
        let clear = if armed {
            let st = TextStyle { size: 11.0, weight: 600, color: DANGER, align: Align::Center, ..TextStyle::default() };
            let words = tr("Clear unpinned?");
            let w = (p.text_width(words, &st).ceil() + 20.0).max(104.0);
            let c = RectF { x: right - w, y: r.y, w, h: r.h };
            p.round_rect(c, r.h / 2.0, faint(DANGER, 0x33));
            p.text(words, c, &st);
            c
        } else {
            let c = RectF { x: right - 24.0, y: r.y, w: 24.0, h: r.h };
            p.icon(GLYPH_DELETE, c, 12.0, theme.subtext);
            c
        };
        hits.push(HitRegion { rect: clear, action: Action::Clip(ClipAction::ClearUnpinned), drag: false });
        let pause = RectF { x: clear.x - 26.0, w: 24.0, ..clear };
        let (g, c) = if self.paused { (GLYPH_RECORD, theme.accent) } else { (GLYPH_PAUSE, theme.subtext) };
        p.icon(g, pause, 12.0, c);
        hits.push(HitRegion { rect: pause, action: Action::Clip(ClipAction::TogglePause), drag: false });
        let search_w=(pause.x-6.0-x-56.0).clamp(72.0,SEARCH_W);
        let search = RectF { x: pause.x - 6.0 - search_w, y: r.y, w: search_w, h: r.h };
        p.round_rect(search, r.h / 2.0, faint(theme.text, if self.search.active() { 0x24 } else { 0x14 }));
        p.icon(GLYPH_SEARCH, RectF { x: search.x + 6.0, w: 18.0, ..search }, 11.0, theme.subtext);
        let field = RectF { x: search.x + 26.0, w: search.w - 32.0, ..search };
        self.search.draw(p, field, tr("Search"), 12.0);
        hits.push(HitRegion { rect: search, action: Action::Clip(ClipAction::FocusSearch), drag: false });
        // Only add the pin filter when it fits. The is:pinned search
        // qualifier remains available at narrow widths.
        if search.x - x >= 28.0 {
            let pin = RectF { x, y: r.y, w: 24.0, h: r.h };
            if self.pinned_only { p.round_rect(pin, r.h / 2.0, faint(theme.accent, 0x33)); }
            p.icon(if self.pinned_only { GLYPH_PINNED } else { GLYPH_PIN }, pin, 12.0,
                if self.pinned_only { theme.accent } else { theme.subtext });
            hits.push(HitRegion { rect: pin, action: Action::Clip(ClipAction::TogglePinned), drag: false });
            x += 28.0;
        }
        if search.x - x >= 28.0 {
            let star = RectF { x, y: r.y, w: 24.0, h: r.h };
            if self.favorites_only { p.round_rect(star, r.h / 2.0, faint(theme.accent, 0x33)); }
            p.icon(if self.favorites_only { '\u{E735}' } else { '\u{E734}' }, star, 12.0,
                if self.favorites_only { theme.accent } else { theme.subtext });
            hits.push(HitRegion { rect: star, action: Action::Clip(ClipAction::ToggleFavorites), drag: false });
            x += 28.0;
        }
        if self.paused && search.x - x >= 52.0 {
            let note = RectF { x: x + 6.0, w: search.x - x - 12.0, ..r };
            p.text(tr("Paused"), note, &TextStyle { size: 11.0, weight: 600, color: theme.accent, ..TextStyle::default() });
        }
    }

    fn draw_card(&self, p: &mut Painter, r: RectF, it: &ClipItem, now: i64, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.round_rect(r, CARD_R, faint(theme.text, 0x12));
        let group = it.group.as_deref().filter(|_| !it.private);
        let inset = if group.is_some() { 18.0 } else { 0.0 };
        if let Some(group) = group {
            p.text(group, RectF { x: r.x+8.0, y:r.y+3.0,w:r.w-16.0,h:18.0 }, &TextStyle { size:10.0,color:theme.accent,..Default::default() });
        }
        let body = RectF { x: r.x + 10.0, y: r.y + 10.0 + inset, w: r.w - 20.0, h: (r.h - FOOT_H - 12.0 - inset).max(1.0) };
        hits.push(HitRegion { rect: RectF { h: r.h - FOOT_H, ..r }, action: Action::Clip(ClipAction::Copy(it.id)), drag: false });
        match it.kind {
            ClipKind::Image if !it.private => match self.thumbs.get(&it.id) {
                Some(b) => p.image(b, RectF { x: r.x + 4.0, y: r.y + 4.0 + inset, w: r.w - 8.0, h: (r.h - FOOT_H - 6.0 - inset).max(1.0) }, CARD_R - 4.0),
                None => p.icon(GLYPH_IMAGE, body, 22.0, theme.subtext),
            },
            _ if it.private => {
                p.icon(GLYPH_LOCK, RectF { w: 20.0, h: 20.0, ..body }, 14.0, theme.accent);
                let dots = TextStyle { size: 16.0, weight: 700, color: theme.text, ..TextStyle::default() };
                p.text(&"\u{2022}".repeat(8), RectF { y: body.y + 28.0, h: 22.0, ..body }, &dots);
                let st = TextStyle { size: 11.0, color: theme.subtext, ellipsis: false, ..TextStyle::default() };
                p.text(tr("Hidden (password). Click to copy it again."), RectF { y: body.y + 54.0, h: body.h - 54.0, ..body }, &st);
            }
            ClipKind::Text => {
                let st = TextStyle { size: 12.0, color: theme.text, ellipsis: false, ..TextStyle::default() };
                let t: String = it.text.as_deref().unwrap_or("").chars().take(400).collect();
                p.text(t.trim(), body, &st);
            }
            ClipKind::Link => {
                let url = it.text.as_deref().unwrap_or("").trim();
                p.icon(GLYPH_LINK, RectF { w: 20.0, h: 20.0, ..body }, 14.0, theme.accent);
                let host = TextStyle { size: 13.0, weight: 700, color: theme.text, ..TextStyle::default() };
                p.text(link_host(url), RectF { y: body.y + 24.0, h: 20.0, ..body }, &host);
                let st = TextStyle { size: 11.0, color: theme.accent, ellipsis: false, ..TextStyle::default() };
                p.text(url, RectF { y: body.y + 46.0, h: body.h - 46.0, ..body }, &st);
            }
            ClipKind::Image => p.icon(GLYPH_LOCK, body, 22.0, theme.accent),
            ClipKind::Files => {
                let icon = RectF { x: body.x, y: body.y, w: 32.0, h: 32.0 };
                match self.thumbs.get(&it.id) {
                    Some(b) => p.image(b, icon, 0.0),
                    None => p.icon(GLYPH_FILES, icon, 22.0, theme.accent),
                }
                let first = it.files.first().map_or("", |f| file_name(f));
                let name = TextStyle { size: 12.0, weight: 600, color: theme.text, ellipsis: false, ..TextStyle::default() };
                p.text(first, RectF { y: body.y + 38.0, h: 34.0, ..body }, &name);
                if it.files.len() > 1 {
                    let more = trf("+{} more", &[&(it.files.len() - 1)]);
                    let st = TextStyle { size: 11.0, color: theme.subtext, ..TextStyle::default() };
                    p.text(&more, RectF { y: body.y + 74.0, h: 16.0, ..body }, &st);
                }
            }
        }
        if it.kind==ClipKind::Image && !it.private {
            let r=RectF { x:body.x+body.w-66.0,y:body.y,w:66.0,h:18.0 };
            let label=if self.ocr_pending==Some(it.id) {"Reading…"} else if self.ocr_error==Some(it.id) {"Retry OCR"} else if it.ocr_text.is_some() {"Indexed"} else {"OCR"};
            p.round_rect(r,5.0,Rgba(0,0,0,0xE8));
            p.text(label,r,&TextStyle {size:10.0,weight:600,color:theme.accent,align:Align::Center,..Default::default()});
            if self.ocr_pending.is_none() && it.ocr_text.is_none() {
                hits.push(HitRegion {rect:r,action:Action::Clip(ClipAction::IndexImage(it.id)),drag:false});
            }
        }
        // Footer: kind + age, pin and delete.
        let foot = RectF { x: r.x + 10.0, y: r.y + r.h - FOOT_H, w: r.w - 14.0, h: FOOT_H - 4.0 };
        let glyph = match it.kind {
            ClipKind::Text => GLYPH_TEXT,
            ClipKind::Link => GLYPH_LINK,
            ClipKind::Image => GLYPH_IMAGE,
            ClipKind::Files => GLYPH_FILES,
        };
        let age = TextStyle { size: 10.0, weight: 600, color: theme.subtext, ..TextStyle::default() };
        let del = RectF { x: foot.x + foot.w - 18.0, w: 18.0, ..foot };
        p.text(&relative_time(now, it.at_ms), RectF { w: 26.0, ..foot }, &age);
        if it.private { p.icon(glyph, RectF { x:foot.x+28.0,w:14.0,..foot },10.0,theme.subtext); }
        p.icon(GLYPH_DELETE, del, 11.0, theme.subtext);
        hits.push(HitRegion { rect: del, action: Action::Clip(ClipAction::Delete(it.id)), drag: false });
        let pin = RectF { x: del.x - 18.0, ..del };
        let (g, c) = if it.pinned { (GLYPH_PINNED, theme.accent) } else { (GLYPH_PIN, theme.subtext) };
        p.icon(g, pin, 11.0, c);
        hits.push(HitRegion { rect: pin, action: Action::Clip(ClipAction::Pin(it.id, !it.pinned)), drag: false });
        let mut left = pin.x;
        if !it.private {
            let star = RectF { x:left-18.0,..pin };
            p.icon(if it.favorite { '\u{E735}' } else { '\u{E734}' },star,11.0,if it.favorite {theme.accent}else{theme.subtext});
            hits.push(HitRegion {rect:star,action:Action::Clip(ClipAction::Favorite(it.id,!it.favorite)),drag:false});
            let group = RectF {x:star.x-18.0,..star};
            p.icon('\u{E8B7}',group,11.0,if it.group.is_some(){theme.accent}else{theme.subtext});
            hits.push(HitRegion {rect:group,action:Action::Clip(ClipAction::EditGroup(it.id)),drag:false});
            left=group.x;
        }
        if it.app.is_some() {
            let skip = RectF { x: left - 18.0, ..pin };
            p.icon(GLYPH_SKIP_APP, skip, 11.0, theme.subtext);
            hits.push(HitRegion { rect: skip, action: Action::Clip(ClipAction::SkipApp(it.id)), drag: false });
        }
    }

    fn draw_empty(&self, p: &mut Painter, r: RectF) {
        let theme = p.theme.clone();
        let mid = r.y + r.h / 2.0;
        p.icon(GLYPH_EMPTY, RectF { y: mid - 46.0, h: 30.0, ..r }, 22.0, theme.subtext);
        let (title, sub) = if self.search.text.is_empty() && !self.pinned_only && !self.favorites_only {
            (tr("Nothing copied yet"), tr("Copy text, links, pictures or files and they show up here"))
        } else {
            (tr("No matches"), tr("Try another word, or another tab"))
        };
        let t = TextStyle { size: 14.0, weight: 700, color: theme.text, align: Align::Center, ..TextStyle::default() };
        p.text(title, RectF { y: mid - 10.0, h: 20.0, ..r }, &t);
        let s = TextStyle { size: 12.0, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
        p.text(sub, RectF { y: mid + 12.0, h: 18.0, ..r }, &s);
    }
}

impl Panel for ClipPanel {
    fn id(&self) -> PanelId {
        PanelId::Clipboard
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.apply_retention(ctx.cfg.clipboard.retention_days, true);
        let ids: Vec<u64> = self.store.items.iter().take(MAX_THUMBS).map(|i| i.id).collect();
        for id in ids {
            self.load_thumb(id, ctx.dev);
        }
    }

    fn on_close(&mut self, ctx: &mut Ctx) {
        self.apply_retention(ctx.cfg.clipboard.retention_days, true);
        self.search.release();
        self.group_field.release();
        self.group_edit = None;
        self.clear_armed = None;
        self.save(true);
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let head = RectF { h: HEAD_H, ..area };
        self.draw_head(p, head, hits);
        let strip = RectF { y: area.y + HEAD_H + 10.0, h: area.h - HEAD_H - 12.0, ..area };
        let shown: Vec<&ClipItem> = self.store.search(&self.search.text, self.tab).into_iter()
            .filter(|item| (!self.pinned_only || item.pinned) && (!self.favorites_only || (item.favorite && !item.private))).collect();
        if shown.is_empty() {
            self.draw_empty(p, strip);
            return;
        }
        self.scroll = clamp_scroll(self.scroll, shown.len(), CARD_W, CARD_GAP, strip.w);
        crate::ui::scroll::report(strip, self.scroll, shown.len() as f32 * (CARD_W + CARD_GAP) - CARD_GAP, true);
        let now = now_unix_ms();
        p.push_clip(strip);
        for (i, it) in shown.iter().enumerate() {
            let x = strip.x + i as f32 * (CARD_W + CARD_GAP) - self.scroll;
            if x + CARD_W < strip.x || x > strip.x + strip.w {
                continue;
            }
            self.draw_card(p, RectF { x, w: CARD_W, ..strip }, it, now, hits);
        }
        p.pop_clip();
        // Clip the interactive/hover regions too, not only the artwork.
        hits.retain_mut(|hit| {
            if !matches!(hit.action,Action::Clip(_))||hit.rect.y<strip.y{return true}
            let r=hit.rect;
            let x=r.x.max(strip.x);let y=r.y.max(strip.y);
            let w=(r.x+r.w).min(strip.x+strip.w)-x;
            let h=(r.y+r.h).min(strip.y+strip.h)-y;
            if w<=0.0||h<=0.0{return false}
            hit.rect=RectF{x,y,w,h};true
        });
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Clip(a) = a else { return false };
        if self.group_edit.is_some() && !matches!(a, ClipAction::SaveGroup | ClipAction::CancelGroup) { return true; }
        match a {
            ClipAction::SaveGroup => self.finish_group(true),
            ClipAction::CancelGroup => self.finish_group(false),
            ClipAction::ToggleFavorites => { self.favorites_only = !self.favorites_only; self.scroll = 0.0; }
            ClipAction::Favorite(id,on) => { self.store.favorite(*id,*on); self.dirty=true; self.save(false); }
            ClipAction::EditGroup(id) => {
                let Some(item) = self.store.items.iter().find(|i|i.id==*id && !i.private) else{return true};
                self.group_field = Field::default();
                self.group_field.text = item.group.clone().unwrap_or_default();
                self.search.release();
                self.group_edit = Some(*id);
                self.group_field.focus(ctx.hwnd);
            }
            ClipAction::Tab(k) => {
                self.tab = *k;
                self.scroll = 0.0;
            }
            ClipAction::FocusSearch => self.search.focus(ctx.hwnd),
            ClipAction::TogglePinned => {
                self.pinned_only = !self.pinned_only;
                self.scroll = 0.0;
            }
            ClipAction::IndexImage(id) => {
                if self.ocr_pending.is_some() { return true; }
                let Some(file)=self.store.items.iter().find(|i| i.id==*id && !i.private && i.kind==ClipKind::Image)
                    .and_then(|i|i.image_file.as_ref()).filter(|f|safe_image_name(f)) else { return true; };
                match crate::tools::ocr::start_clipboard(*id,dir().join("images").join(file),ctx.tx.clone()) {
                    Ok(())=>{self.ocr_pending=Some(*id);self.ocr_error=None;}
                    Err(_)=>self.ocr_error=Some(*id),
                }
            }
            ClipAction::Copy(id) => {
                self.search.release();
                if self.copy_back(*id, ctx.hwnd, ctx.cfg.clipboard.paste_plain_text || !ctx.cfg.clipboard.keep_formatting) {
                    let (fg, class) = watch::foreground();
                    if watch::should_paste(ctx.cfg.clipboard.paste_on_click, class.as_deref(), fg == ctx.hwnd) {
                        watch::send_paste();
                    }
                }
            }
            ClipAction::SkipApp(id) => {
                let Some(app) = self.store.items.iter().find(|i| i.id == *id).and_then(|i| i.app.clone()) else { return true };
                let mut skip = ctx.cfg.clipboard.skip_apps.clone();
                if !skip.contains(&app) {
                    skip.push(app.clone());
                }
                if let Err(e) = crate::settings::edit::save_key("clipboard", "skip_apps", &crate::settings::edit::toml_array(&skip)) {
                    log::debug(&format!("clipboard: {e}"));
                }
                // Its copies that aren't pinned go too.
                let gone: Vec<u64> = self.store.items.iter().filter(|i| !i.pinned && i.app.as_deref() == Some(&app)).map(|i| i.id).collect();
                for id in gone {
                    let f = self.store.remove(id);
                    self.delete_files(f.into_iter().collect());
                    self.thumbs.remove(&id);
                }
                self.dirty = true;
                self.save(false);
            }
            ClipAction::Pin(id, on) => {
                self.store.pin(*id, *on);
                self.dirty = true;
                self.save(false);
            }
            ClipAction::Delete(id) => {
                let f = self.store.remove(*id);
                self.delete_files(f.into_iter().collect());
                self.thumbs.remove(id);
                self.dirty = true;
                self.save(false);
            }
            ClipAction::ClearUnpinned => {
                if !clear_confirmed(self.clear_armed, tick_ms()) {
                    self.clear_armed = Some(tick_ms());
                    return true;
                }
                self.clear_armed = None;
                let files = self.store.clear_unpinned();
                self.delete_files(files);
                self.thumbs.retain(|_, _| false);
                self.dirty = true;
                self.save(true);
            }
            ClipAction::TogglePause => self.paused = !self.paused,
            ClipAction::DragStart(id) => self.drag_out(*id),
        }
        true
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        if let AppEvent::ClipboardOcrResult { id,result }=e {
            if self.ocr_pending != Some(*id) { return false; }
            self.ocr_pending=None;
            if ctx.cfg.clipboard.enabled && result.as_ref().is_ok_and(|text|self.store.set_ocr(*id,text.clone())) {
                self.ocr_error=None;
                self.dirty=true;
                self.save(true);
            } else { self.ocr_error=Some(*id); }
            return true;
        }
        if !matches!(e, AppEvent::ClipboardChanged) || !ctx.cfg.clipboard.enabled {
            return false;
        }
        self.apply_retention(ctx.cfg.clipboard.retention_days, false);
        if self.max_items != ctx.cfg.clipboard.max_items {
            self.max_items = ctx.cfg.clipboard.max_items;
            let dropped = self.store.set_max(self.max_items);
            self.delete_files(dropped);
            self.thumbs.retain(|id, _| self.store.items.iter().any(|item| item.id == *id));
            self.dirty = true;
        }
        match watch::read(ctx.hwnd, self.paused, ctx.cfg.clipboard.capture_private, &ctx.cfg.clipboard.skip_apps, ctx.cfg.clipboard.keep_formatting) {
            Some((c, private, app)) => {
                self.capture(c, private, app, ctx.dev);
                true
            }
            None => {
                self.save(false);
                false
            }
        }
    }

    fn on_char(&mut self, c: char, _ctx: &mut Ctx) -> bool {
        if self.group_edit.is_some() {
            match c {
                '\r' => self.finish_group(true),
                '\u{1b}' => self.finish_group(false),
                _ => {
                    let before=self.group_field.text.clone();
                    self.group_field.type_char(c);
                    if self.group_field.text.chars().count()>40 {self.group_field.text=before;}
                }
            }
            return true;
        }
        if !self.search.active() {
            return false;
        }
        if c == '\u{1b}' && self.search.text.is_empty() {
            self.search.release();
            return true;
        }
        self.search.type_char(c);
        self.scroll = 0.0;
        true
    }

    fn smooth_wheel(&self) -> bool {
        true
    }

    fn set_scroll(&mut self, v: f32) {
        self.scroll = v;
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        self.scroll -= delta as f32 / 120.0 * WHEEL_STEP;
        true
    }
}

impl Drop for ClipPanel {
    fn drop(&mut self) {
        self.save(true);
    }
}

fn overlaps(a: RectF, b: RectF) -> bool {
    a.x < b.x + b.w && a.x + a.w > b.x
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_times_read_naturally() {
        let now = 10_000_000;
        assert_eq!(relative_time(now, now - 5_000), "now");
        assert_eq!(relative_time(now, now - 3 * 60_000), "3m");
        assert_eq!(relative_time(now, now - 5 * 3_600_000), "5h");
        assert_eq!(relative_time(now + 3 * 86_400_000, now), "3d");
        assert_eq!(relative_time(now, now + 1_000), "now", "clock skew");
    }

    #[test]
    fn scroll_stays_within_the_strip() {
        // 5 cards of 100 + 10 gap = 540 wide content; 300 view.
        assert_eq!(clamp_scroll(-50.0, 5, 100.0, 10.0, 300.0), 0.0);
        assert_eq!(clamp_scroll(1000.0, 5, 100.0, 10.0, 300.0), 240.0);
        assert_eq!(clamp_scroll(100.0, 5, 100.0, 10.0, 300.0), 100.0);
        assert_eq!(clamp_scroll(100.0, 2, 100.0, 10.0, 300.0), 0.0, "fits: no scroll");
    }

    #[test]
    fn clear_needs_a_second_click_soon_after_the_first() {
        assert!(!clear_confirmed(None, 5_000));
        assert!(clear_confirmed(Some(5_000), 6_000));
        assert!(!clear_confirmed(Some(5_000), 5_000 + CLEAR_CONFIRM_MS + 1));
    }

    #[test]
    fn link_host_strips_scheme_path_and_www() {
        assert_eq!(link_host("https://www.example.com/a/b?c"), "example.com");
        assert_eq!(link_host("http://x.y:8080"), "x.y:8080");
        assert_eq!(link_host("https://sub.site.io"), "sub.site.io");
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_clipboard() {
        use crate::ui::painter::shot;
        let now = now_unix_ms();
        let item = |id: u64, kind, text: &str, ago: i64, pinned| ClipItem { id, kind, text: Some(text.into()), files: Vec::new(), image_file: None, pinned, at_ms: now - ago * 60_000, private: false , app: None, group: None, favorite: false, image_fingerprint: None, html: None, ocr_text: None };
        let mut c = ClipPanel::new();
        c.store = ClipStore::new(50);
        c.store.items = vec![
            item(1, ClipKind::Text, "Bread, olive oil, tomatoes and two lemons for Friday", 1, false),
            ClipItem { text: None, image_file: Some("x".into()), ..item(2, ClipKind::Image, "", 6, false) },
            item(3, ClipKind::Link, "https://github.com/Rover1218/PixelPerch", 14, true),
            ClipItem { text: None, files: vec!["D:\\Trip\\Plan.pdf".into()], ..item(4, ClipKind::Files, "", 50, false) },
            item(5, ClipKind::Text, "The train leaves at 9:42 from platform 3", 200, false),
        ];
        shot::tab(PanelId::Clipboard, |p, area, hits| {
            c.thumbs.insert(2, shot::landscape(p, 320, 200, 1));
            c.draw(p, area, hits);
        });
    }
}
