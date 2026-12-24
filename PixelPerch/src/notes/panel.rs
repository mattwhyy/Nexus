//! The notes at the left, the open one at the right, ready to write in.

use std::path::PathBuf;

use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;

use super::{MOST, Note, tidied};
use crate::clipboard::panel::{clear_confirmed, now_unix_ms, relative_time, tick_ms};
use crate::config::{Rgba, data_dir};
use crate::events::AppEvent;
use crate::i18n::{tr, trf};
use crate::kept;
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Panel, PanelId};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::field::Field;
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::textbox::TextBox;

const LIST_W: f32 = 158.0;
const GAP: f32 = 10.0;
const ROW_H: f32 = 30.0;
const ROW_GAP: f32 = 3.0;
const RADIUS: f32 = 14.0;
const PAD: f32 = 12.0;
const FOOT_H: f32 = 22.0;
const TEXT: f32 = 13.5;
const WHEEL_STEP: f32 = 33.0;
/// What was written is kept this long after at the latest.
const SAVE_MS: u64 = 1000;
const DANGER: Rgba = Rgba(0xFF, 0x6B, 0x62, 0xFF);

const GLYPH_NEW: char = '\u{E710}';
const GLYPH_DELETE: char = '\u{E74D}';
const GLYPH_PIN: char = '\u{E718}';
const GLYPH_PINNED: char = '\u{E840}';
const GLYPH_EXPORT: char = '\u{E74E}';

#[derive(Clone, Debug, PartialEq)]
pub enum NoteAction {
    New,
    OpenFull,
    Open(usize),
    Search,
    TogglePin,
    TogglePreview,
    EditFolder,
    EditTags,
    CommitMetadata,
    CancelMetadata,
    Export,
    /// The open one; only the second click does it.
    Delete,
}

#[derive(Default)]
pub struct NotesPanel {
    pub(super) full_size: bool,
    notes: Vec<Note>,
    open: usize,
    text: TextBox,
    search: Field,
    preview_on:bool,
    preview:super::preview::Preview,
    metadata:Option<bool>, // true = tags, false = folder
    meta_field:Field,
    // Failed reads must not turn into destructive empty-history writes.
    storage_error: Option<String>,
    status: String,
    /// Where they are kept, once read.
    file: Option<PathBuf>,
    /// Written in since it was saved.
    dirty: bool,
    saved_at: u64,
    delete_armed: Option<u64>,
    scroll: f32,
    /// The list as drawn last, to know what the wheel is over.
    list: RectF,
    over_list: bool,
}

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

impl NotesPanel {
    pub fn new() -> Self {
        Self::default()
    }

    // The full-size window temporarily owns this very model, not a second
    // file reader/writer. The empty island placeholder cannot save anything.
    fn reclaim(&mut self) {
        if !self.full_size {
            if let Some(panel)=super::window::take_returned(){*self=panel;}
        }
    }

    pub(super) fn prepare_close(&mut self)->bool{
        self.written();
        self.save(true);
        if self.dirty{return false}
        self.search.let_go();
        self.meta_field.let_go();
        self.metadata=None;
        self.text.keys.let_go();
        true
    }

    fn load(&mut self, file: PathBuf) {
        match kept::read(&file) {
            Ok(bytes) => match serde_json::from_slice::<Vec<Note>>(&bytes) {
                Ok(notes) => self.notes = tidied(&notes),
                Err(_) => self.storage_error = Some("Notes could not be read. Original file preserved.".into()),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => self.storage_error = Some("Notes storage is unavailable. Original file preserved.".into()),
        }
        self.file = Some(file);
        self.open_note(0);
    }

    /// There always is an open one: a blank one when there are none.
    fn open_note(&mut self, i: usize) {
        if self.notes.is_empty() {
            self.notes.push(Note::new(String::new(), now_unix_ms()));
        }
        self.open = i.min(self.notes.len() - 1);
        self.text.set(&self.notes[self.open].text);
        self.preview.reset();
        self.metadata=None;
        self.meta_field.let_go();
        self.delete_armed = None;
    }

    /// Takes what is in the text box over into the open note.
    fn written(&mut self) {
        let Some(n) = self.notes.get_mut(self.open) else { return };
        if n.text != self.text.text() {
            n.text = self.text.text().to_string();
            n.at_ms = now_unix_ms();
            self.dirty = true;
        }
    }

    fn save(&mut self, at_once: bool) {
        if self.storage_error.is_some() || !self.dirty || (!at_once && tick_ms().saturating_sub(self.saved_at) < SAVE_MS) {
            return;
        }
        let Some(file) = &self.file else { return };
        self.saved_at = tick_ms();
        match kept::save(file, &tidied(&self.notes)) {
            Ok(()) => { self.dirty = false; if self.status == "Could not save notes." {self.status.clear();} },
            Err(e) => {
                self.status = "Could not save notes.".into();
                log::debug(&format!("keeping the notes failed: {e}"));
            }
        }
    }

    fn new_note(&mut self) {
        if self.notes.iter().filter(|n| !n.is_blank()).count() >= MOST {
            return;
        }
        self.notes.retain(|n| !n.is_blank());
        self.notes.insert(0, Note::new(String::new(), now_unix_ms()));
        self.preview_on=false;
        self.search.text.clear();
        self.status.clear();
        self.scroll = 0.0;
        self.open_note(0);
    }

    fn delete(&mut self) {
        if !clear_confirmed(self.delete_armed, tick_ms()) {
            self.delete_armed = Some(tick_ms());
            return;
        }
        self.notes.remove(self.open);
        self.dirty = true;
        self.open_note(self.open);
        self.save(true);
    }

    fn toggle_pin(&mut self) {
        let Some(n) = self.notes.get_mut(self.open).filter(|n| !n.is_blank()) else { return };
        n.pinned = !n.pinned;
        self.dirty = true;
        // Keep the open note stable; sort only on close, or when rendering.
        self.scroll = 0.0;
        self.save(true);
    }

    fn finish_metadata(&mut self,save:bool){
        if let Some(tags)=self.metadata{
            if save{
                let Some(n)=self.notes.get_mut(self.open)else{return};
                let valid=if tags{n.set_tags(&self.meta_field.text)}else{n.set_folder(&self.meta_field.text)};
                if !valid{self.status="Invalid folder or tags. Use comma-separated single-word tags.".into();return}
                self.dirty=true;
                self.save(true);
            }
            self.metadata=None;
            self.meta_field.let_go();
            self.meta_field=Field::default();
        }
    }
    fn export(&mut self) {
        let Some(note) = self.notes.get(self.open).filter(|n| !n.is_blank()) else { return };
        // Explicit export, never automatic. A fixed safe stem, create-new
        // semantics and original UTF-8 bytes prevent traversal or overwrites.
        let dir = data_dir().join("notes-exports");
        let result = std::fs::create_dir_all(&dir).and_then(|_| {
            crate::tools::convert::write_new(&dir, "Note", "md", note.text.as_bytes())
        });
        match result {
            Ok(_) => {
                self.status = "Markdown exported".into();
                crate::controls::system::open(&dir.to_string_lossy());
            }
            Err(_) => self.status = "Markdown export failed".into(),
        }
    }

    fn draw_list(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let new = RectF { h: ROW_H, w: if self.full_size {r.w}else{(r.w-34.0).max(1.0)}, ..r };
        p.round_rect(new, ROW_H / 2.0, faint(theme.text, 0x1C));
        p.icon(GLYPH_NEW, RectF { x: new.x + 10.0, w: 16.0, ..new }, 11.0, theme.accent);
        let full = self.notes.iter().filter(|n| !n.is_blank()).count() >= MOST;
        p.text(if full { tr("No more fit") } else { tr("New note") }, RectF { x: new.x + 34.0, w: new.w - 40.0, ..new }, &TextStyle { size: 12.5, weight: 600, color: theme.text, ..TextStyle::default() });
        hits.push(HitRegion { rect: new, action: Action::Note(NoteAction::New), drag: false });
        if !self.full_size {
            let open=RectF{x:r.x+r.w-28.0,w:28.0,h:ROW_H,..r};
            p.round_rect(open,8.0,faint(theme.text,0x1C));
            p.icon('\u{E8A7}',open,12.0,theme.accent);
            hits.push(HitRegion{rect:open,action:Action::Note(NoteAction::OpenFull),drag:false});
        }

        let search = RectF { y: new.y + new.h + 6.0, h: 26.0, ..r };
        p.round_rect(search, 8.0, faint(theme.text, 0x14));
        p.icon('\u{E721}',RectF{x:search.x+4.0,w:20.0,..search},12.0,theme.subtext);
        self.search.draw(p, RectF { x: search.x + 26.0, w: search.w - 32.0, ..search }, "Search notes", 11.5);
        hits.push(HitRegion { rect: search, action: Action::Note(NoteAction::Search), drag: false });
        let list = RectF { y: search.y + search.h + 6.0, h: (r.y + r.h - search.y - search.h - 6.0).max(0.0), ..r };
        self.list = list;
        let mut visible: Vec<usize> = self.notes.iter().enumerate()
            .filter(|(_, n)| n.matches(&self.search.text))
            .map(|(i, _)| i).collect();
        visible.sort_by_key(|i| (std::cmp::Reverse(self.notes[*i].pinned), std::cmp::Reverse(self.notes[*i].at_ms)));
        let all = (visible.len() as f32 * (ROW_H + ROW_GAP) - ROW_GAP).max(0.0);
        self.scroll = self.scroll.min(all - list.h).max(0.0);
        crate::ui::scroll::report(list, self.scroll, all, false);
        p.push_clip(list);
        if visible.is_empty() {
            p.text("No matching notes", list, &TextStyle { size: 11.5, color: theme.subtext, align: Align::Center, ..Default::default() });
        }
        for (pos, i) in visible.into_iter().enumerate() {
            let n = &self.notes[i];
            let row = RectF { y: list.y + pos as f32 * (ROW_H + ROW_GAP) - self.scroll, h: ROW_H, ..list };
            if row.y + row.h <= list.y || row.y >= list.y + list.h {
                continue;
            }
            let on = i == self.open;
            if on {
                p.round_rect(row, 9.0, faint(theme.text, 0x1C));
            }
            let color = if on { theme.text } else { theme.subtext };
            if n.pinned { p.icon(GLYPH_PINNED, RectF { x: row.x + 5.0, w: 17.0, ..row }, 10.0, theme.accent); }
            let inset = if n.pinned { 26.0 } else { 12.0 };
            p.text(n.title(), RectF { x: row.x + inset, w: row.w - inset - 8.0, ..row }, &TextStyle { size: 12.5, weight: if on { 600 } else { 400 }, color, ..TextStyle::default() });
            let top = row.y.max(list.y);
            let seen = RectF { y: top, h: (row.y + row.h).min(list.y + list.h) - top, ..row };
            hits.push(HitRegion { rect: seen, action: Action::Note(NoteAction::Open(i)), drag: false });
        }
        p.pop_clip();
    }

    fn draw_note(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.round_rect(r, RADIUS, faint(theme.text, if self.text.keys.active() { 0x1C } else { 0x12 }));
        let foot = RectF { x: r.x + PAD, y: r.y + r.h - FOOT_H - 6.0, w: r.w - 2.0 * PAD, h: FOOT_H };
        let mut area = RectF { x: r.x + PAD, y: r.y + PAD - 2.0, w: r.w - 2.0 * PAD, h: foot.y - r.y - PAD - 2.0 };
        if let Some(error) = &self.storage_error {
            p.text(error, area, &TextStyle { size: TEXT, color: theme.subtext, ellipsis: false, ..Default::default() });
            return;
        }
        if self.full_size{
            let header=RectF{h:28.0,..area};
            if let Some(tags)=self.metadata{
                let save=RectF{x:header.x+header.w-54.0,w:24.0,..header};
                let cancel=RectF{x:save.x+28.0,..save};
                let field=RectF{w:(header.w-60.0).max(1.0),..header};
                p.round_rect(field,6.0,faint(theme.text,0x20));
                self.meta_field.draw(p,RectF{x:field.x+8.0,w:(field.w-16.0).max(1.0),..field},if tags{"tag1, tag2"}else{"Folder name"},12.0);
                p.icon('\u{E73E}',save,12.0,theme.accent);
                p.icon('\u{E711}',cancel,12.0,theme.subtext);
                hits.push(HitRegion{rect:save,action:Action::Note(NoteAction::CommitMetadata),drag:false});
                hits.push(HitRegion{rect:cancel,action:Action::Note(NoteAction::CancelMetadata),drag:false});
            }else{
                let n=self.notes.get(self.open);
                let folder=n.map(|n|n.folder.as_str()).filter(|v|!v.is_empty()).unwrap_or("Folder");
                let tags=n.filter(|n|!n.tags.is_empty()).map(|n|n.tags.join(", ")).unwrap_or_else(||"Tags".into());
                let w=((header.w-100.0)/2.0).max(1.0);
                for (i,(label,action)) in [(folder,NoteAction::EditFolder),(tags.as_str(),NoteAction::EditTags)].into_iter().enumerate(){
                    let r=RectF{x:header.x+i as f32*(w+4.0),w,h:header.h,..header};
                    p.round_rect(r,6.0,faint(theme.text,0x18));
                    p.text(label,RectF{x:r.x+6.0,w:(r.w-12.0).max(1.0),..r},&TextStyle{size:11.5,color:theme.subtext,..Default::default()});
                    hits.push(HitRegion{rect:r,action:Action::Note(action),drag:false});
                }
                let mode=RectF{x:header.x+header.w-88.0,w:88.0,..header};
                p.round_rect(mode,6.0,faint(theme.accent,0x24));
                p.text(if self.preview_on{"Edit"}else{"Preview"},mode,&TextStyle{size:12.0,weight:600,color:theme.accent,align:Align::Center,..Default::default()});
                hits.push(HitRegion{rect:mode,action:Action::Note(NoteAction::TogglePreview),drag:false});
            }
            area.y+=36.0;area.h=(area.h-36.0).max(1.0);
        }
        if self.full_size&&self.preview_on{
            self.preview.draw(p,area,self.text.text());
        }else{
            self.text.draw(p, area, tr("Write something down…"), if self.full_size {16.0}else{TEXT});
        }
        let Some(n) = self.notes.get(self.open).filter(|n| !n.is_blank()) else { return };
        let small = TextStyle { size: 11.0, color: theme.subtext, ..TextStyle::default() };
        let now = now_unix_ms();
        let words = if now - n.at_ms < 60_000 { tr("Saved just now").to_string() } else { trf("Saved {} ago", &[&relative_time(now, n.at_ms)]) };
        let status = if !self.status.is_empty() { &self.status } else if self.dirty { "Saving…" } else { &words };
        p.text(status, RectF { w: (foot.w - 158.0).max(1.0), ..foot }, &small);
        let bin = if clear_confirmed(self.delete_armed, tick_ms()) {
            let b = RectF { x: foot.x + foot.w - 96.0, w: 100.0, ..foot };
            p.round_rect(b, b.h / 2.0, faint(DANGER, 0x33));
            p.text(tr("Delete it?"), b, &TextStyle { weight: 600, color: DANGER, align: Align::Center, ..small });
            b
        } else {
            let b = RectF { x: foot.x + foot.w - 20.0, w: 24.0, ..foot };
            p.icon(GLYPH_DELETE, b, 12.0, theme.subtext);
            b
        };
        hits.push(HitRegion { rect: bin, action: Action::Note(NoteAction::Delete), drag: false });
        if bin.x - foot.x >= 52.0 {
            let pin = RectF { x: bin.x - 24.0, w: 22.0, ..foot };
            let export = RectF { x: pin.x - 24.0, ..pin };
            p.icon(if n.pinned { GLYPH_PINNED } else { GLYPH_PIN }, pin, 12.0, if n.pinned { theme.accent } else { theme.subtext });
            p.icon(GLYPH_EXPORT, export, 12.0, theme.subtext);
            hits.push(HitRegion { rect: pin, action: Action::Note(NoteAction::TogglePin), drag: false });
            hits.push(HitRegion { rect: export, action: Action::Note(NoteAction::Export), drag: false });
        }
    }
}

impl Panel for NotesPanel {
    fn id(&self) -> PanelId {
        PanelId::Notes
    }

    fn on_open(&mut self, _ctx: &mut Ctx) {
        self.reclaim();
        if !self.full_size && super::window::is_open(){return}
        if self.file.is_none() {
            self.load(data_dir().join("notes.json"));
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.reclaim();
        if !self.full_size && super::window::is_open(){return}
        self.search.release();
        self.text.keys.release();
        self.written();
        self.save(true);
        // In order again next time, with the same one open.
        let same = self.notes.get(self.open).cloned();
        self.notes = tidied(&self.notes);
        self.open = same.and_then(|s| self.notes.iter().position(|n| *n == s)).unwrap_or(0);
        self.open_note(self.open);
        self.scroll = 0.0;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.reclaim();
        if !self.full_size && super::window::is_open(){
            let theme=p.theme.clone();
            let button=RectF{x:area.x+(area.w-180.0).max(0.0)/2.0,y:area.y+area.h/2.0-16.0,w:180.0f32.min(area.w),h:32.0};
            p.round_rect(button,10.0,faint(theme.text,0x18));
            p.icon('\u{E8A7}',RectF{x:button.x+10.0,w:20.0,..button},13.0,theme.text);
            p.text("Open Notes window",RectF{x:button.x+30.0,w:button.w-40.0,..button},&TextStyle{size:12.0,color:theme.text,align:Align::Center,..Default::default()});
            hits.push(HitRegion{rect:button,action:Action::Note(NoteAction::OpenFull),drag:false});
            return
        }
        if self.file.is_none(){self.load(data_dir().join("notes.json"));}
        self.save(false);
        self.delete_armed = self.delete_armed.filter(|t| clear_confirmed(Some(*t), tick_ms()));
        let list_w=if self.full_size{(area.w*0.28).clamp(180.0,280.0)}else{LIST_W};
        self.draw_list(p, RectF { w: list_w, ..area }, hits);
        self.draw_note(p, RectF { x: area.x + list_w + GAP, w: area.w - list_w - GAP, ..area }, hits);
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Note(a) = a else { return false };
        self.reclaim();
        if *a==NoteAction::OpenFull{
            if !self.full_size{
                if let Err(e)=super::window::open(self,ctx){self.status=format!("Couldn't open Notes: {e}");}
            }
            return true
        }
        if (!self.full_size&&super::window::is_open())||self.storage_error.is_some(){return true}
        if self.metadata.is_some()&&!matches!(a,NoteAction::CommitMetadata|NoteAction::CancelMetadata){return true}
        self.written();
        self.status.clear();
        match a {
            NoteAction::OpenFull => {},
            NoteAction::TogglePreview=>{
                self.text.keys.let_go();
                self.preview_on=!self.preview_on;
                self.preview.reset();
            }
            NoteAction::EditFolder|NoteAction::EditTags=>{
                let Some(n)=self.notes.get(self.open).filter(|n|!n.is_blank())else{return true};
                let tags=matches!(a,NoteAction::EditTags);
                self.meta_field=Field::default();
                self.meta_field.text=if tags{n.tags.join(", ")}else{n.folder.clone()};
                self.search.let_go();
                self.text.keys.let_go();
                self.metadata=Some(tags);
                self.meta_field.focus(ctx.hwnd);
            }
            NoteAction::CommitMetadata=>self.finish_metadata(true),
            NoteAction::CancelMetadata=>self.finish_metadata(false),
            NoteAction::New => {
                self.search.release();
                self.new_note();
                self.text.keys.focus(ctx.hwnd);
            }
            NoteAction::Open(i) => { self.search.release(); self.open_note(*i); }
            NoteAction::Search => {
                self.text.keys.release();
                self.search.focus(ctx.hwnd);
            }
            NoteAction::TogglePin => self.toggle_pin(),
            NoteAction::Export => self.export(),
            NoteAction::Delete => self.delete(),
        }
        true
    }

    fn on_event(&mut self, e: &AppEvent, _ctx: &mut Ctx) -> bool {
        self.reclaim();
        if matches!(e,AppEvent::NotesWindowClosed){return true}
        use crate::ai::actions::{LocalAction, begin};
        let AppEvent::NexusAction { action: LocalAction::CreateNote { text }, ticket, reply } = e else { return false };
        if !self.full_size&&super::window::is_open(){return super::window::route(e)}
        if !begin(ticket) { return false; }
        if self.file.is_none() { self.load(data_dir().join("notes.json")); }
        self.written();
        let result = (|| {
            if self.storage_error.is_some() { return Err("Notes storage is unavailable.".into()); }
            if self.notes.iter().any(|n| n.text == *text) {
                return Ok(serde_json::json!({"created":false,"already_exists":true}));
            }
            let mut next = tidied(&self.notes);
            if next.len() >= MOST { return Err("The Nexus notes list is full.".into()); }
            next.insert(0, Note::new(text.clone(), now_unix_ms()));
            let file = self.file.as_ref().ok_or_else(|| "Notes storage unavailable.".to_string())?;
            kept::save(file, &next).map_err(|_| "Could not save the note.".to_string())?;
            self.notes = next;
            self.open_note(0);
            self.dirty = false;
            self.saved_at = tick_ms();
            Ok(serde_json::json!({"created":true}))
        })();
        let changed = result.as_ref().is_ok_and(|r| r["created"] == true);
        let _ = reply.send(result);
        changed
    }

    /// Only until what was written is kept, or the question is gone.
    fn tick_ms(&self) -> Option<u32> {
        (self.dirty || self.delete_armed.is_some()).then_some(500)
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if (!self.full_size&&super::window::is_open())||self.storage_error.is_some(){return false}
        if self.metadata.is_some(){
            match c{
                '\r'=>self.finish_metadata(true),
                '\u{1b}'=>self.finish_metadata(false),
                _=>self.meta_field.type_char(c),
            }
            return true
        }
        if self.search.active() {
            if c == '\u{1b}' && self.search.text.is_empty() { self.search.release(); }
            else { self.search.type_char(c); }
            self.scroll = 0.0;
            return true;
        }
        if !self.text.keys.active()||self.full_size&&self.preview_on {
            return false;
        }
        if c == '\u{1b}' {
            self.text.keys.release();
            return true;
        }
        self.text.on_char(c, ctx.hwnd);
        self.written();
        true
    }

    fn on_key(&mut self, key: VIRTUAL_KEY, _ctx: &mut Ctx) -> bool {
        if (!self.full_size&&super::window::is_open())||self.storage_error.is_some()||self.search.active()||self.metadata.is_some()||self.full_size&&self.preview_on{return false}
        let meant = self.text.keys.active() && self.text.on_key(key);
        self.written();
        meant
    }

    fn on_press(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if (!self.full_size&&super::window::is_open())||self.storage_error.is_some()||self.metadata.is_some()||self.full_size&&self.preview_on||!self.text.press(x,y){
            return false;
        }
        self.search.release();
        self.text.keys.focus(ctx.hwnd);
        true
    }

    fn on_press_move(&mut self, x: f32, y: f32) {
        self.text.drag(x, y);
    }

    fn on_hover(&mut self, x: f32, y: f32) {
        self.over_list = self.list.contains(x, y);
    }

    fn holds_open(&self) -> bool {
        self.text.keys.has_keyboard() || self.search.has_keyboard() || self.meta_field.has_keyboard()
    }

    fn smooth_wheel(&self) -> bool {
        true
    }

    fn set_scroll(&mut self, v: f32) {
        self.scroll = v;
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if self.over_list {
            self.scroll -= delta as f32 / 120.0 * WHEEL_STEP;
        } else if self.full_size&&self.preview_on{
            self.preview.wheel(delta);
        } else {
            self.text.on_wheel(delta);
        }
        true
    }
}

impl Drop for NotesPanel {
    fn drop(&mut self) {
        self.written();
        self.save(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::HWND;

    fn panel(name: &str) -> NotesPanel {
        let mut n = NotesPanel::new();
        n.load(kept::test_file(name));
        n
    }

    fn write(n: &mut NotesPanel, s: &str) {
        s.chars().for_each(|c| n.text.on_char(c, HWND::default()));
        n.written();
    }

    fn titles(n: &NotesPanel) -> Vec<&str> {
        n.notes.iter().map(Note::title).collect()
    }

    #[test]
    fn model_handoff_preserves_selection_and_unsaved_text(){
        let mut island=panel("notes-handoff");
        write(&mut island,"First");
        island.new_note();
        write(&mut island,"Second");
        let mut full=std::mem::take(&mut island);
        full.full_size=true;
        assert!(island.file.is_none()&&!island.dirty);
        assert_eq!(full.text.text(),"Second");
        write(&mut full," edited");
        assert!(full.prepare_close());
        full.full_size=false;
        island=full;
        assert_eq!(island.text.text(),"Second edited");
        let file=island.file.clone().unwrap();
        drop(island);
        let _=std::fs::remove_file(file);
    }

    #[test]
    fn what_is_written_is_there_again_next_time() {
        let mut n = panel("notes-again");
        write(&mut n, "Milk");
        n.new_note();
        write(&mut n, "Call\nthe bank");
        drop(n);
        let n = panel("notes-again");
        assert_eq!(titles(&n).len(), 2);
        assert!(titles(&n).contains(&"Call") && titles(&n).contains(&"Milk"));
        std::fs::remove_file(kept::test_file("notes-again")).unwrap();
    }

    #[test]
    fn pin_survives_edit_and_save() {
        let mut n = panel("notes-pin");
        write(&mut n, "A note");
        n.toggle_pin();
        write(&mut n, " edited");
        n.save(true);
        assert!(n.notes[n.open].pinned);
        drop(n);
        let n = panel("notes-pin");
        assert!(n.notes[0].pinned);
        assert_eq!(n.notes[0].text, "A note edited");
        let _ = std::fs::remove_file(kept::test_file("notes-pin"));
    }

    #[test]
    fn unreadable_notes_are_not_overwritten() {
        let file = kept::test_file("notes-damaged");
        std::fs::write(&file, b"{bad").unwrap();
        let mut n = NotesPanel::new();
        n.load(file.clone());
        assert!(n.storage_error.is_some());
        write(&mut n, "new");
        n.save(true);
        drop(n);
        assert_eq!(std::fs::read(&file).unwrap(), b"{bad");
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn new_ones_dont_pile_up_while_blank() {
        let mut n = panel("notes-blank");
        n.new_note();
        n.new_note();
        assert_eq!(n.notes.len(), 1);
        write(&mut n, "a");
        n.new_note();
        assert_eq!((n.notes.len(), n.open), (2, 0));
        n.dirty = false;
    }

    #[test]
    fn deleting_asks_first_and_opens_the_next() {
        let mut n = panel("notes-delete");
        write(&mut n, "a");
        n.new_note();
        write(&mut n, "b");
        n.delete();
        assert_eq!(n.notes.len(), 2);
        n.delete();
        assert_eq!((titles(&n), n.text.text()), (vec!["a"], "a"));
        n.delete();
        n.delete();
        assert_eq!((n.notes.len(), n.text.text()), (1, ""));
        std::fs::remove_file(kept::test_file("notes-delete")).unwrap();
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_notes() {
        let ago = |text: &str, m: i64| Note::new(text.into(), now_unix_ms() - m * 60_000);
        let mut n = NotesPanel::new();
        n.notes = vec![
            ago("Trip to the hills\n\nTickets: coach B, seats 14 and 15\nTake: torch, rain jacket, charger\n\nAsk Mira about the guest house", 2),
            ago("Shopping", 90),
            ago("Books to read", 60 * 26),
            ago("Wi-Fi at the café is slow before noon", 60 * 50),
        ];
        n.open_note(0);
        crate::ui::painter::shot::tab(PanelId::Notes, |p, area, hits| n.draw(p, area, hits));
    }
}
