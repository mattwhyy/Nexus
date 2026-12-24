//! The music panel: art, title, artist, seek bar and transport buttons, plus
//! the closed island's live activity (art + equaliser) while playing.

use crate::i18n::tr;
use std::collections::VecDeque;
use std::sync::Arc;

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::SystemInformation::GetTickCount64;

#[path="transport_icons.rs"]
mod transport_icons;
use transport_icons::{Icon,Icons};
use super::lyrics::{LyricLine, TrackQuery, current_line, fetch};
use super::session::MusicService;
use super::timeline::{estimate_position, steady_position};
use super::{MediaSnapshot, MusicAction, empty};
use crate::config::Rgba;
use crate::controls::audio::AppVolume;
use crate::events::{AppEvent, EventSender};
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Live, Panel, PanelId};
use crate::render::image::decode_art;
use crate::ui::brand::Brands;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};

const ART: f32 = 88.0;
const ART_RADIUS: f32 = 16.0;
/// Decoded art size (px); big enough for the panel at 200 % scaling.
const ART_DECODE_PX: u32 = 192;
const GLYPH_MUSIC: char = '\u{E8D6}';

/// Redraw interval while the wave moves or a button press fades (~30 fps).
const FRAME_MS: u32 = 33;
/// How long a pressed button's glow takes to fade.
const PRESS_MS: u64 = 260;
/// Time for the seek wave to travel one wavelength.
const WAVE_PERIOD_MS: u64 = 1400;
const WAVE_LEN: f32 = 17.0;
const WAVE_AMP: f32 = 3.2;
const BUTTON_R: f32 = 22.0;

const SEEK_GAP: f32 = 27.0;
/// The buttons' column, and their centres from its right edge.
const CONTROLS_W: f32 = if cfg!(feature="nexus"){182.0}else{156.0};
const PREV_FROM_RIGHT: f32 = 120.0;
const PLAY_FROM_RIGHT: f32 = 72.0;
const NEXT_FROM_RIGHT: f32 = 24.0;
/// The filled play/pause circle.
const PLAY_R: f32 = 19.0;
/// Clear space between the titles and the first button.
const TEXT_GAP: f32 = 16.0;
const CHIP_H: f32 = 18.0;
const CHIP_PAD: f32 = 7.0;
/// The badge's bars while paused.
const EQ_REST: f32 = 0.55;
/// The art's glow while playing.
const GLOW_ALPHA: u8 = 0x48;
/// How much the art darkens while paused.
const PAUSED_SHADE: u8 = 0x5C;
const LYRIC_H: f32 = 64.0;
/// The play buttons' centre, from the top of the controls column; the
/// volume row sits under them.
const CONTROLS_CY: f32 = 34.0;
const NO_LYRICS: &str = k!("No lyrics for this track");

/// The note shown in place of lyrics once a lookup found none.
fn draw_screen_lyrics_toggle(p:&mut Painter,r:RectF,hits:&mut Vec<HitRegion>){
    let on=super::screen_lyrics::enabled();
    let t=p.theme.clone();
    if on{p.round_rect(r,8.0,Rgba(t.accent.0,t.accent.1,t.accent.2,0x24));}
    // Caption icon: compact, distinct from transport and the seek times.
    let color=if on{t.accent}else{t.subtext};
    p.icon('\u{E8BA}',r,16.0,color);
    p.light_as(r,8.0);
    hits.push(HitRegion{rect:r,action:Action::MusicLyrics,drag:false});
}
fn lyric_note(on: bool, lines: Option<&Vec<LyricLine>>) -> Option<&'static str> {
    (on && lines.is_some_and(|l| l.is_empty())).then_some(NO_LYRICS)
}
const ON_ACCENT: Rgba = Rgba(0x10, 0x10, 0x12, 0xFF);

fn v(x: f32, y: f32) -> windows::Foundation::Numerics::Vector2 {
    windows::Foundation::Numerics::Vector2 { x, y }
}

/// How often the open panel must redraw: every frame while the wave moves
/// or a press glow fades, otherwise never.
fn frame_interval(moving: bool, press_age_ms: Option<u64>) -> Option<u32> {
    let fading = press_age_ms.is_some_and(|a| a <= PRESS_MS);
    (moving || fading).then_some(FRAME_MS)
}

/// The pressed button's glow strength, 1 at the press down to nothing.
fn press_glow(age_ms: u64) -> Option<f32> {
    (age_ms < PRESS_MS).then(|| 1.0 - age_ms as f32 / PRESS_MS as f32)
}

/// Where the travelling wave is at `now_ms`, in radians.
fn wave_phase(now_ms: u64) -> f32 {
    (now_ms % WAVE_PERIOD_MS) as f32 / WAVE_PERIOD_MS as f32 * std::f32::consts::TAU
}

/// Optimistic local change after a button press, so the panel reacts
/// before the app reports back; the next snapshot replaces it.
fn local_update(s: &mut MediaSnapshot, a: MusicAction, now: u64) {
    match a {
        MusicAction::PlayPause => {
            s.position_ms = estimate_position(s, now);
            s.updated_at_ms = now;
            s.playing = !s.playing;
        }
        MusicAction::Seek(f) => {
            s.position_ms = (f.clamp(0.0, 1.0) as f64 * s.duration_ms as f64) as u64;
            s.updated_at_ms = now;
        }
        MusicAction::Next | MusicAction::Prev => {
            s.position_ms = 0;
            s.updated_at_ms = now;
        }
    }
}

/// Where the art, the titles and the buttons go in a row at `top`: the
/// titles end `TEXT_GAP` before the first button, however long they are.
fn row_boxes(area: RectF, top: f32) -> (RectF, RectF, RectF) {
    let art = RectF { x: area.x, y: top, w: ART, h: ART };
    let ctl = RectF { x: area.x + area.w - CONTROLS_W, y: top, w: CONTROLS_W, h: ART };
    let tx = art.x + ART + 18.0;
    let first_button = ctl.x + ctl.w - PREV_FROM_RIGHT - BUTTON_R;
    (art, RectF { x: tx, y: top, w: first_button - TEXT_GAP - tx, h: ART }, ctl)
}

/// The three bars on the art's badge (heights, 0.25 to 1): moving with the
/// wave's `phase` while playing, low and still while paused.
fn eq_bars(phase: Option<f32>) -> [f32; 3] {
    let Some(ph) = phase else { return [EQ_REST; 3] };
    // Whole multiples of the phase: each bar is back where it was every round.
    [(1.0, 0.0), (2.0, 1.9), (3.0, 4.1)].map(|(k, off): (f32, f32)| 0.25 + 0.75 * (0.5 + 0.5 * (ph * k + off).sin()))
}

/// Dark on a light colour, white on a dark one: what reads on `c`.
fn ink_on(c: Rgba) -> Rgba {
    let lum = 0.299 * f32::from(c.0) + 0.587 * f32::from(c.1) + 0.114 * f32::from(c.2);
    if lum >= 140.0 { ON_ACCENT } else { Rgba(0xFF, 0xFF, 0xFF, 0xFF) }
}

/// A small rounded label; returns how wide it is.
fn chip(p: &mut Painter, x: f32, y: f32, label: &str, fg: Rgba, bg: Rgba) -> f32 {
    let st = TextStyle { size: 10.5, weight: 600, color: fg, align: Align::Center, ..TextStyle::default() };
    let w = p.text_width(label, &st).ceil() + 2.0 * CHIP_PAD;
    let r = RectF { x, y, w, h: CHIP_H };
    p.round_rect(r, CHIP_H / 2.0, bg);
    p.text(label, r, &st);
    w
}

/// The album art, title and artist are enough; transport shows play state.
fn draw_titles(p:&mut Painter,r:RectF,s:&MediaSnapshot,accent:Rgba,_playing:bool){
    let theme=p.theme.clone();
    let mid=r.y+r.h/2.0;
    let title=TextStyle{size:18.0,weight:700,color:theme.text,..TextStyle::default()};
    let name=if s.title.is_empty(){tr("Unknown title")}else{s.title.as_str()};
    p.text(name,RectF{y:mid-23.0,h:26.0,..r},&title);
    let artist=TextStyle{size:13.5,weight:600,color:accent,..TextStyle::default()};
    p.text(&s.artist,RectF{y:mid+4.0,h:20.0,..r},&artist);
}

/// Previous, play/pause (a filled circle in the accent) and next, at the
/// right of `r`.
fn draw_controls(
    p: &mut Painter,
    r: RectF,
    playing: bool,
    accent: Rgba,
    glow: Option<(MusicAction, f32)>,
    icons: &mut Icons,
    hits: &mut Vec<HitRegion>,
) {
    let theme = p.theme.clone();
    let c = theme.text;
    let cy = r.y + CONTROLS_CY;
    let right = r.x + r.w;
    let (prev, play, next) = (right - PREV_FROM_RIGHT, right - PLAY_FROM_RIGHT, right - NEXT_FROM_RIGHT);
    let press=|action|glow.filter(|(a,_)|*a==action).map_or(0.0,|(_,k)|k);
    for (x,a,icon) in [(prev,MusicAction::Prev,Icon::Prev),(play,MusicAction::PlayPause,if playing{Icon::Pause}else{Icon::Play}),(next,MusicAction::Next,Icon::Next)]{
        let primary=a==MusicAction::PlayPause;
        let k=press(a);
        let half=if primary{20.0}else{14.0};
        let button=RectF{x:x-half,y:cy-half,w:2.0*half,h:2.0*half};
        if primary{
            p.circle(x,cy,PLAY_R-k,accent);
            p.light_as(button,20.0);
        }else{
            if k>0.0{p.round_rect(button,8.0,Rgba(c.0,c.1,c.2,(k*44.0) as u8));}
            p.light_as(button,8.0);
        }
        icons.draw(p,icon,x,cy,20.0,if primary{ink_on(accent)}else{theme.subtext});
        // Keep generous nonoverlapping hit targets while painting the exact
        // Cloudtap 28/40-point controls.
        hits.push(HitRegion{rect:RectF{x:x-BUTTON_R,y:cy-BUTTON_R,w:2.0*BUTTON_R,h:2.0*BUTTON_R},action:Action::Music(a),drag:false});
    }
}

/// Cloudtap's native timeline treatment: a real spectrum behind a
/// straight progress rail, with a circular thumb. No travelling sine wave.
fn draw_seek(p:&mut Painter,r:RectF,frac:f32,bands:&[f32],accent:Rgba){
    let theme=p.theme.clone();
    let (x0,x1,y)=(r.x,r.x+r.w,r.y);
    let thumb=x0+(x1-x0)*frac.clamp(0.0,1.0);
    if !bands.is_empty(){
        let step=(x1-x0)/bands.len() as f32;
        let width=(step*0.6).clamp(1.0,4.0);
        for (i,&level) in bands.iter().enumerate(){
            if level<0.02{continue}
            let x=x0+(i as f32+0.5)*step;
            let h=3.0+(r.h-3.0)*level.clamp(0.0,1.0);
            let col=if x<=thumb{Rgba(accent.0,accent.1,accent.2,0x88)}
                else{Rgba(theme.text.0,theme.text.1,theme.text.2,0x42)};
            p.round_rect(RectF{x:x-width/2.0,y:y-h/2.0,w:width,h},1.0,col);
        }
    }
    p.round_rect(RectF{x:x0,y:y-1.5,w:x1-x0,h:3.0},2.0,Rgba(theme.text.0,theme.text.1,theme.text.2,0x30));
    if thumb>x0{p.round_rect(RectF{x:x0,y:y-1.5,w:thumb-x0,h:3.0},2.0,accent);}
    p.circle(thumb,y,5.25,Rgba(theme.tint.0,theme.tint.1,theme.tint.2,255));
    p.circle(thumb,y,4.0,accent);
}

/// Lyrics kept for this many recent tracks.
const LYRICS_CACHE: usize = 20;

type TrackKey = (String, String);

/// What is left, counted in whole seconds: it changes together with the time
/// that has passed, not a moment later.
fn left_ms(duration: u64, shown: u64) -> u64 {
    (duration / 1000).saturating_sub(shown / 1000) * 1000
}

pub fn fmt_time(ms: u64) -> String {
    let s = ms / 1000;
    let (h, m, s) = (s / 3600, (s / 60) % 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// A short name for the app behind a media session (its AppUserModelID).
pub fn app_name(app_id: &str) -> String {
    let lower = app_id.to_ascii_lowercase();
    let known = [
        ("spotify", "Spotify"),
        ("chrome", "Chrome"),
        ("msedge", "Edge"),
        ("opera", "Opera"),
        ("brave", "Brave"),
        ("vivaldi", "Vivaldi"),
        ("308046b0af4a39cb", "Firefox"),
        ("firefox", "Firefox"),
        ("zunemusic", "Media Player"),
        ("applemusic", "Apple Music"),
        ("youtube", "YouTube"),
    ];
    if let Some((_, name)) = known.iter().find(|(k, _)| lower.contains(k)) {
        return (*name).to_string();
    }
    let last = app_id.rsplit(['!', '\\', '/']).next().unwrap_or(app_id);
    let stem = last.strip_suffix(".exe").or_else(|| last.strip_suffix(".EXE")).unwrap_or(last);
    let mut c = stem.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c.flat_map(|ch| ch.to_lowercase())).collect(),
        None => String::new(),
    }
}

/// The audio row of the player behind a media session, matched by program
/// name: the session's AppUserModelID names it ("Spotify.exe", "Chrome",
/// "SpotifyAB.SpotifyMusic_...!Spotify"), while a row's key is its exe path.
/// None when nothing matches or several paths are ambiguous.
pub(super) fn player_row<'a>(apps: &'a [AppVolume], app_id: &str) -> Option<&'a AppVolume> {
    let id = app_id.to_ascii_lowercase();
    // Firefox publishes a hash of its install path instead of its name.
    let id = if id == "308046b0af4a39cb" { "firefox".to_string() } else { id };
    let tokens: Vec<&str> = id.split(|c: char| !c.is_ascii_alphanumeric()).filter(|t| !t.is_empty()).collect();
    let exact = id == "cloudtap" || id == "cloudtap.exe";
    let mut matched = apps.iter().filter(|a| {
        let exe = a.key.rsplit(['\\', '/']).next().unwrap_or(&a.key).to_ascii_lowercase();
        let stem = exe.strip_suffix(".exe").unwrap_or(&exe);
        if exact { return stem == "cloudtap"; }
        !stem.is_empty() && tokens.iter().any(|t| *t == stem || (stem.len() >= 4 && t.starts_with(stem)))
    });
    let row = matched.next()?;
    matched.next().is_none().then_some(row)
}

fn now_ms() -> u64 {
    unsafe { GetTickCount64() }
}

pub struct MusicPanel {
    svc: MusicService,
    snap: Option<MediaSnapshot>,
    art_src: Option<Arc<Vec<u8>>>,
    art: Option<ID2D1Bitmap1>,
    art_accent: Option<Rgba>,
    /// Seek fraction while the user drags the bar.
    drag: Option<f32>,
    lyrics_on: bool,
    /// Recent tracks' lyrics (empty = looked up, none found).
    lyrics: VecDeque<(TrackKey, Vec<LyricLine>)>,
    lyrics_pending: Option<TrackKey>,
    lyric_words: super::screen_lyrics::WordRenderer,
    /// The last button pressed and when, for its fading glow.
    pressed: Option<(MusicAction, u64)>,
    /// The position last shown, for the track it belongs to.
    shown_pos: Option<(TrackKey, u64)>,
    /// Per-player Windows mixer worker, alive only while this tab is open.
    mixer: Option<super::volume::Mixer>,
    mixer_app: Option<String>,
    companion: Option<super::cloudtap::Client>,
    companion_ready: bool,
    companion_bands: Vec<f32>,
    volume: Option<(f32, bool)>,
    volume_key: Option<String>,
    /// For while nothing plays.
    last: Option<empty::Last>,
    places: Vec<empty::Place>,
    brands: Brands,
    icons: Icons,
    open: bool,
    capture: Option<super::spectrum::Capture>,
    capture_app: Option<String>,
    spectrum: [f32;super::spectrum::BANDS],
}

impl MusicPanel {
    pub fn new(tx: EventSender) -> Self {
        MusicPanel {
            svc: MusicService::start(tx),
            snap: None,
            art_src: None,
            art: None,
            art_accent: None,
            drag: None,
            lyrics_on: false,
            lyrics: VecDeque::new(),
            lyrics_pending: None,
            lyric_words: Default::default(),
            pressed: None,
            shown_pos: None,
            mixer: None,
            mixer_app: None,
            companion: None,
            companion_ready: false,
            companion_bands: Vec::new(),
            volume: None,
            volume_key: None,
            last: None,
            places: Vec::new(),
            brands: Brands::default(),
            icons: Icons::default(),
            open:false,
            capture:None,
            capture_app:None,
            spectrum:[0.0;super::spectrum::BANDS],
        }
    }

    fn sync_capture(&mut self){
        let want=self.snap.as_ref().filter(|s|self.open&&s.playing&&!super::cloudtap::is_cloudtap(&s.app_id))
            .map(|s|s.app_id.clone());
        if self.capture_app==want{return}
        self.capture=None;self.capture_app=want.clone();
        if let Some(id)=want{self.capture=Some(super::spectrum::Capture::start(id,self.volume_key.clone()));}
    }

    fn sync_volume(&mut self) {
        let want = self.snap.as_ref().filter(|_| self.open).map(|s| s.app_id.clone());
        if self.mixer_app != want {
            self.mixer = None;
            self.companion = None;
            self.companion_ready = false;
            self.companion_bands.clear();
            self.mixer_app = want.clone();
            self.volume = None;
            self.volume_key = None;
            if let Some(id) = want {
                if super::cloudtap::is_cloudtap(&id) {
                    self.companion = super::cloudtap::Client::start();
                } else {
                    self.mixer = super::volume::Mixer::start(id);
                }
            }
        }
        if let Some(client) = &self.companion {
            if let Some(report) = client.report() {
                self.companion_ready = report.is_some();
                if let Some(r) = report {
                    self.volume = Some((r.volume,r.muted));
                    self.companion_bands = r.bands;
                } else {
                    self.volume = None;
                    self.companion_bands.clear();
                }
            }
        }
        if let Some(report) = self.mixer.as_ref().and_then(|m| m.report()) {
            self.volume_key = report.as_ref().map(|r| r.key.clone());
            self.volume = report.map(|r| (r.level, r.muted));
        }
    }

    /// The volume row under the play buttons: a mute button and a bar.
    fn draw_volume(&mut self, p: &mut Painter, r: RectF, accent: Rgba, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let y = r.y + r.h - 10.0;
        let direct = self.companion.is_some();
        // Secondary music actions belong together, away from the timeline.
        let lyric_w = if cfg!(feature="nexus") {26.0}else{0.0};
        let eq_w = (if direct { 26.0 } else { 0.0 }) + lyric_w;
        if lyric_w > 0.0 {
            draw_screen_lyrics_toggle(p,RectF{x:r.x+r.w-24.0,y:y-12.0,w:24.0,h:24.0},hits);
        }
        if direct {
            let eq = RectF { x:r.x+r.w-24.0-lyric_w, y:y-12.0, w:24.0, h:24.0 };
            self.icons.draw(p,Icon::Eq,eq.x+12.0,y,18.0,if self.companion_ready{theme.subtext}else{Rgba(theme.subtext.0,theme.subtext.1,theme.subtext.2,0x70)});
            if self.companion_ready {
                p.light_as(eq,8.0);
                hits.push(HitRegion{rect:eq,action:Action::MusicEqualizer,drag:false});
            }
        }
        let Some((level, muted)) = self.volume else {
            // Reserve the same row while resolving the Windows audio
            // session. Do not offer a misleading system-volume slider.
            self.icons.draw(p,Icon::Volume,r.x+14.0,y,16.0,Rgba(theme.subtext.0,theme.subtext.1,theme.subtext.2,0x70));
            p.text(if direct{"Connect Cloudtap"}else{"Volume unavailable"},RectF{x:r.x+32.0,y:y-10.0,w:r.w-36.0-eq_w,h:20.0},
                &TextStyle{size:10.5,color:theme.subtext,..Default::default()});
            return;
        };
        let icon = RectF { x: r.x + 4.0, y: y - 10.0, w: 20.0, h: 20.0 };
        self.icons.draw(p,if muted||level<=0.0{Icon::VolumeMuted}else if level<0.5{Icon::VolumeLow}else{Icon::Volume},icon.x+10.0,y,16.0,theme.subtext);
        p.light_as(icon,8.0);
        hits.push(HitRegion { rect: icon, action: Action::ToggleMute, drag: false });
        let x = icon.x + icon.w + 8.0;
        let bar = RectF { x, y: y - 6.0, w: (r.x + r.w - 10.0 - x - eq_w).max(1.0), h: 12.0 };
        let color=if muted{theme.subtext}else{accent};
        let x1=bar.x+bar.w;
        let at=bar.x+bar.w*level.clamp(0.0,1.0);
        p.stroke(&[v(bar.x,y),v(x1,y)],3.0,Rgba(theme.text.0,theme.text.1,theme.text.2,0x30));
        if at>bar.x{p.stroke(&[v(bar.x,y),v(at,y)],3.0,color);}
        p.circle(at,y,5.25,theme.tint);
        p.circle(at,y,4.0,color);
        // A taller grab area than the bar; x and width must match the bar.
        hits.push(HitRegion { rect: RectF { y: bar.y - 5.0, h: bar.h + 10.0, ..bar }, action: Action::VolumeBar, drag: true });
    }

    fn lines_for(&self, key: &TrackKey) -> Option<&Vec<LyricLine>> {
        self.lyrics.iter().find(|(k, _)| k == key).map(|(_, l)| l)
    }

    /// Asks LRCLIB once per track, only when lyrics are turned on.
    fn maybe_fetch_lyrics(&mut self, ctx: &Ctx) {
        self.lyrics_on = if cfg!(feature="nexus"){super::screen_lyrics::enabled()}else{ctx.cfg.music.lyrics};
        let Some(s) = &self.snap else { return };
        // The overlay is the single Nexus fetch owner, including while
        // expanded. Its events feed this panel too.
        if cfg!(feature="nexus"){return}
        if !self.lyrics_on || s.title.is_empty() {
            return;
        }
        let key = (s.title.clone(), s.artist.clone());
        if self.lines_for(&key).is_some() || self.lyrics_pending.as_ref() == Some(&key) {
            return;
        }
        self.lyrics_pending = Some(key.clone());
        fetch(ctx.tx.clone(), TrackQuery { key, album: s.album.clone(), duration_ms: s.duration_ms, cloudtap: super::cloudtap::is_cloudtap(&s.app_id) });
    }

    /// The current and next lyric lines, when lyrics are on and known.
    fn lyric_pair(&self, s: &MediaSnapshot, pos_ms: u64) -> Option<(Option<super::screen_lyrics::Frame>, String)> {
        if !self.lyrics_on || cfg!(feature="nexus")&&!super::cloudtap::is_cloudtap(&s.app_id) {
            return None;
        }
        let lines = self.lines_for(&(s.title.clone(), s.artist.clone()))?;
        let i = current_line(lines, pos_ms)?;
        let next = lines.get(i + 1).map(|l| l.text.clone()).unwrap_or_default();
        Some((super::screen_lyrics::frame_at(lines,pos_ms), next))
    }

    fn accent(&self, theme_accent: Rgba) -> Rgba {
        self.art_accent.unwrap_or(theme_accent)
    }

    fn update_art(&mut self, ctx: &Ctx) {
        let src = self.snap.as_ref().and_then(|s| s.art.clone());
        let same = match (&src, &self.art_src) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.art = None;
        self.art_accent = None;
        if let Some(bytes) = &src {
            match decode_art(ctx.dev, bytes, ART_DECODE_PX) {
                Ok(a) => {
                    self.art = Some(a.bitmap);
                    self.art_accent = a.accent;
                }
                Err(e) => log::debug(&format!("album art decode failed: {e}")),
            }
        }
        self.art_src = src;
    }

    /// Optimistic local update so buttons feel instant; the next snapshot
    /// from the session replaces it.
    fn apply_local(&mut self, a: MusicAction) {
        let now = now_ms();
        if !matches!(a, MusicAction::Seek(_)) {
            self.pressed = Some((a, now));
        }
        if let Some(s) = &mut self.snap {
            local_update(s, a, now);
        }
        // A seek or track change is a real jump: don't hold the old time.
        self.shown_pos = None;
    }

    /// Album art (or a placeholder): glowing in the accent while playing,
    /// darker while paused, with a badge of bars on its corner that move
    /// with the music (`phase`).
    fn draw_art(&self, p: &mut Painter, art: RectF, accent: Rgba, phase: Option<f32>) {
        let theme = p.theme.clone();
        if phase.is_some() {
            p.glow(art.x + art.w / 2.0, art.y + art.h / 2.0, art.w * 0.9, Rgba(accent.0, accent.1, accent.2, GLOW_ALPHA));
        }
        match &self.art {
            Some(bmp) => p.image(bmp, art, ART_RADIUS),
            _ => {
                p.round_rect(art, ART_RADIUS, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x14));
                p.icon(GLYPH_MUSIC, art, 28.0, theme.subtext);
            }
        }
        if phase.is_none() {
            p.round_rect(art, ART_RADIUS, Rgba(0, 0, 0, PAUSED_SHADE));
        }

    }
}

impl Panel for MusicPanel {
    fn id(&self) -> PanelId {
        PanelId::Music
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.open=true;
        self.sync_volume();
        self.sync_capture();
        if self.snap.is_none() {
            self.places = empty::places(ctx.dev, &ctx.cfg.music.player, ctx.cfg.taskbar.pinned.as_deref().unwrap_or_default(), ctx.cfg.music.icons_only);
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.open=false;
        self.sync_volume();
        self.sync_capture();
        self.spectrum.fill(0.0);
        self.drag = None;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        if cfg!(feature="nexus"){self.lyrics_on=super::screen_lyrics::enabled();}
        let theme = p.theme.clone();
        let Some(s) = self.snap.clone() else {
            empty::draw(p, area, self.last.as_ref(), &self.places, &mut self.brands, hits);
            return;
        };
        self.sync_volume();
        let accent = self.accent(theme.accent);
        let now = now_ms();
        let key = (s.title.clone(), s.artist.clone());
        let last = self.shown_pos.as_ref().filter(|(k, _)| *k == key).map(|(_, p)| *p);
        let pos = super::cloudtap::clock_position(&s).map(|(pos,_)|pos).unwrap_or_else(||steady_position(last, estimate_position(&s, now), s.playing));
        let lyric = self.lyric_pair(&s, pos);
        let note = if cfg!(feature="nexus")&&self.lyrics_on&&!super::cloudtap::is_cloudtap(&s.app_id){Some("Lyrics are supplied by Cloudtap")}else{lyric_note(self.lyrics_on, self.lines_for(&key))};
        self.shown_pos = Some((key, pos));
        let block = ART + SEEK_GAP + 26.0 + if lyric.is_some() || note.is_some() { LYRIC_H } else { 0.0 };
        let top = (area.y + (area.h - block) / 2.0).max(area.y).round();
        let (art, text, ctl) = row_boxes(area, top);
        let phase = s.playing.then(|| wave_phase(now));
        self.draw_art(p, art, accent, phase);
        draw_titles(p, text, &s, accent, s.playing);
        let glow = self.pressed.and_then(|(a, at)| press_glow(now.saturating_sub(at)).map(|k| (a, k)));
        draw_controls(p, ctl, s.playing, accent, glow, &mut self.icons, hits);
        self.draw_volume(p, ctl, accent, hits);

        let duration = s.duration_ms;
        let frac = match (self.drag, duration) {
            (Some(f), _) => f,
            (None, 0) => 0.0,
            (None, d) => pos as f32 / d as f32,
        };
        let seek_y = art.y + ART + SEEK_GAP;
        if let Some(client)=&self.companion{
            // Same density and FFT source as Cloudtap's 20-DIP timeline.
            let n=((area.w/5.0) as usize).clamp(16,160);
            client.set_bands(n);
            draw_seek(p,RectF{x:area.x,y:seek_y,w:area.w,h:20.0},frac,&self.companion_bands,accent);
        }else{
            let live=self.capture.as_ref().map(|c|c.levels()).unwrap_or([0.0;super::spectrum::BANDS]);
            for (s,l) in self.spectrum.iter_mut().zip(live){
                *s=if l>*s{l}else{*s*0.82};
            }
            draw_seek(p,RectF{x:area.x,y:seek_y,w:area.w,h:20.0},frac,&self.spectrum,accent);
        }
        if duration > 0 {
            hits.push(HitRegion {
                rect: RectF { x: area.x, y: seek_y - 12.0, w: area.w, h: 24.0 },
                action: Action::Music(MusicAction::Seek(0.0)),
                drag: true,
            });
        }
        let shown_ms = (frac.clamp(0.0, 1.0) as f64 * duration as f64) as u64;
        let times = RectF { x: area.x, y: seek_y + 9.0, w: area.w, h: 18.0 };
        let mono = TextStyle { size: 12.5, weight: 600, color: theme.subtext, mono: true, ..TextStyle::default() };
        p.text(&fmt_time(shown_ms), times, &mono);
        let rem = format!("-{}", fmt_time(left_ms(duration, shown_ms)));
        p.text(&rem, times, &TextStyle { align: Align::Right, ..mono });

        if let Some((cur, next)) = lyric {
            let y = times.y + 24.0;
            if let Some(frame)=cur.as_ref(){
                self.lyric_words.draw(p,RectF{x:area.x,y,w:area.w,h:42.0},frame,accent,16.0);
            }
            let nx = TextStyle { size: 12.0, weight: 400, color: theme.subtext, align:Align::Center,..Default::default() };
            p.text(&next, RectF { x: area.x, y: y + 42.0, w: area.w, h: 18.0 }, &nx);
        } else if let Some(n) = note {
            let st = TextStyle { size: 12.0, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
            p.text(tr(n), RectF { x: area.x, y: times.y + 32.0, w: area.w, h: 18.0 }, &st);
        }
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        match a {
            Action::Listen(i) => {
                if let Some(place) = self.places.get(*i) {
                    crate::controls::system::open(&place.target);
                    ctx.tx.send(AppEvent::CloseIsland);
                }
                false
            }
            Action::Music(m) => {
                self.drag = None;
                self.svc.act(*m);
                self.apply_local(*m);
                true
            }
            Action::SeekPreview(f) => {
                self.drag = Some(f.clamp(0.0, 1.0));
                true
            }
            Action::MusicEqualizer => {
                if self.companion_ready {
                    if let Some(client)=&self.companion{client.equalizer();}
                }
                true
            }
            Action::SetVolume(f) => {
                if let (Some(client),Some(v))=(&self.companion,&mut self.volume){
                    let f=f.clamp(0.0,1.0);
                    client.change(Some(f),Some(f<=0.0));
                    *v=(f,f<=0.0);
                }else if let (Some(mixer), Some(v)) = (&self.mixer, &mut self.volume) {
                    let f = f.clamp(0.0, 1.0);
                    // The drag handler only queues a coalesced request;
                    // Core Audio enumeration and writes run off the UI thread.
                    mixer.change(Some(f), f <= 0.0);
                    *v = (f, f <= 0.0);
                }
                true
            }
            Action::ToggleMute => {
                if let (Some(client),Some(v))=(&self.companion,&mut self.volume){
                    v.1=!v.1;
                    client.change(None,Some(v.1));
                }else if let (Some(mixer), Some(v)) = (&self.mixer, &mut self.volume) {
                    let m = !v.1;
                    mixer.change(None, m);
                    v.1 = m;
                }
                true
            }
            _ => false,
        }
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::Media(snap) => {
                let before = std::mem::replace(&mut self.snap, snap.clone());
                if let (Some(s), None) = (before, snap) {
                    self.last = Some(empty::Last { title: s.title, artist: s.artist, art: self.art.clone() });
                    self.places = empty::places(ctx.dev, &ctx.cfg.music.player, ctx.cfg.taskbar.pinned.as_deref().unwrap_or_default(), ctx.cfg.music.icons_only);
                }
                self.update_art(ctx);
                self.maybe_fetch_lyrics(ctx);
                self.sync_volume();
                self.sync_capture();
                true
            }
            // Speaker events belong to Quick Controls, not this slider.
            AppEvent::Volume { .. } => false,
            AppEvent::Lyrics { key, lines } => {
                if self.lyrics_pending.as_ref() == Some(key) {
                    self.lyrics_pending = None;
                }
                self.lyrics.retain(|(old,_)|old!=key);
                if self.lyrics.len() >= LYRICS_CACHE {
                    self.lyrics.pop_front();
                }
                self.lyrics.push_back((key.clone(), lines.clone()));
                true
            }
            _ => false,
        }
    }

    fn tick_ms(&self) -> Option<u32> {
        let moving = self.snap.as_ref().is_some_and(|s| s.playing) || self.spectrum.iter().chain(&self.companion_bands).any(|&v|v>0.02);
        let age = self.pressed.map(|(_, at)| now_ms().saturating_sub(at));
        frame_interval(moving, age).or_else(|| (self.open && self.snap.is_some()).then_some(300))
    }

    fn music_accent(&self)->Option<Rgba>{self.art_accent}

    fn live(&self) -> Option<Live> {
        let s = self.snap.as_ref()?;
        if !s.playing {
            return None;
        }
        Some(Live {
            art: self.art.clone(),
            color: self.art_accent.unwrap_or(Rgba(0xFF, 0xFF, 0xFF, 0xFF)),
            playing: true,
            title: s.title.clone(),
            artist: s.artist.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::painter::shot;

    #[test]
    fn no_lyrics_note_shows_only_after_a_lookup_found_none() {
        let line = LyricLine { at_ms: 0, text: "la".into(),words:Vec::new() };
        assert_eq!(lyric_note(true, Some(&Vec::new())), Some(NO_LYRICS));
        assert_eq!(lyric_note(true, Some(&vec![line])), None);
        assert_eq!(lyric_note(true, None), None);
        assert_eq!(lyric_note(false, Some(&Vec::new())), None);
    }

    #[test]
    fn redraws_fast_only_while_playing_or_a_press_fades() {
        assert_eq!(frame_interval(true, None), Some(FRAME_MS));
        assert_eq!(frame_interval(false, None), None);
        assert_eq!(frame_interval(false, Some(50)), Some(FRAME_MS));
        assert_eq!(frame_interval(false, Some(PRESS_MS + 1)), None);
    }

    #[test]
    fn press_glow_fades_out() {
        assert_eq!(press_glow(0), Some(1.0));
        let mid = press_glow(PRESS_MS / 2).unwrap();
        assert!(mid > 0.0 && mid < 1.0);
        assert_eq!(press_glow(PRESS_MS), None);
    }

    #[test]
    fn wave_phase_advances_with_time() {
        assert!(wave_phase(100) != wave_phase(400));
        assert!((0.0..std::f32::consts::TAU).contains(&wave_phase(123_456)));
    }

    #[test]
    fn skipping_restarts_the_bar_at_once() {
        for a in [MusicAction::Next, MusicAction::Prev] {
            let mut s = MediaSnapshot {
                playing: true,
                position_ms: 90_000,
                duration_ms: 200_000,
                updated_at_ms: 1_000,
                rate: 1.0,
                ..Default::default()
            };
            local_update(&mut s, a, 5_000);
            assert_eq!(estimate_position(&s, 5_000), 0);
        }
    }

    #[test]
    fn time_formats_as_minutes_and_hours() {
        // Both change at the same moment.
        assert_eq!((left_ms(10_700, 2_999), left_ms(10_700, 3_000), left_ms(0, 5)), (8_000, 7_000, 0));
        assert_eq!(fmt_time(0), "0:00");
        assert_eq!(fmt_time(187_400), "3:07");
        assert_eq!(fmt_time(3_725_000), "1:02:05");
    }

    #[test]
    fn app_names_are_friendly() {
        assert_eq!(app_name("Spotify.exe"), "Spotify");
        assert_eq!(app_name("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), "Spotify");
        assert_eq!(app_name("Chrome"), "Chrome");
        assert_eq!(app_name("Opera.exe"), "Opera");
        assert_eq!(app_name("MSEdge"), "Edge");
        assert_eq!(app_name("308046B0AF4A39CB"), "Firefox");
        assert_eq!(app_name("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"), "Media Player");
        assert_eq!(app_name("vlc.exe"), "Vlc");
    }

    #[test]
    fn the_player_row_is_found_by_program_name() {
        let app = |key: &str| AppVolume { key: key.into(), name: String::new(), level: 0.5, muted: false };
        let apps = vec![app(r"c:\apps\Spotify.exe"), app(r"c:\apps\chrome.exe"), app(r"c:\apps\msedge.exe"), app(r"c:\apps\firefox.exe")];
        let key = |id| player_row(&apps, id).map(|r| r.key.as_str());
        assert_eq!(key("Spotify.exe"), Some(r"c:\apps\Spotify.exe"));
        assert_eq!(key("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), Some(r"c:\apps\Spotify.exe"));
        assert_eq!(key("Chrome"), Some(r"c:\apps\chrome.exe"));
        assert_eq!(key("MSEdge"), Some(r"c:\apps\msedge.exe"));
        assert_eq!(key("308046B0AF4A39CB"), Some(r"c:\apps\firefox.exe"));
        assert_eq!(key("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"), None);
        assert_eq!(key(""), None);
        let cloudtap = vec![app(r"c:\apps\cloud.exe"), app(r"c:\apps\Cloudtap.exe"), app(r"c:\apps\cloudtap-helper.exe")];
        assert_eq!(player_row(&cloudtap,"cloudtap").map(|r|r.key.as_str()),Some(r"c:\apps\Cloudtap.exe"));
        let ambiguous = vec![app(r"c:\apps\Cloudtap.exe"),app(r"d:\dev\Cloudtap.exe")];
        assert!(player_row(&ambiguous,"cloudtap").is_none());
    }

    fn playing() -> MusicPanel {
        let (tx, _rx) = EventSender::new(Default::default());
        let mut m = MusicPanel::new(tx);
        m.snap = Some(MediaSnapshot {
            app_id: String::new(),
            title: "Evening over the hills".into(),
            artist: "The Paper Lanterns".into(),
            album: "Slow Roads".into(),
            playing: true,
            position_ms: 83_000,
            duration_ms: 214_000,
            updated_at_ms: now_ms(),
            rate: 1.0,
            art: None,
        });
        m.art_accent = Some(Rgba(0xFF, 0xA8, 0x8C, 0xFF));
        m.volume = Some((0.62, false));
        m.lyrics_on = true;
        let line = |at_ms, text: &str| LyricLine { at_ms, text: text.into(),words:Vec::new() };
        m.lyrics.push_back((("Evening over the hills".into(), "The Paper Lanterns".into()), vec![line(80_000, "And the lights come on below"), line(88_000, "One by one by one")]));
        m
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_music() {
        let mut m = playing();
        shot::tab(PanelId::Music, |p, area, hits| {
            m.art = Some(shot::landscape(p, 320, 320, 0));
            m.draw(p, area, hits);
        });
    }

    #[test]
    fn the_title_ends_well_before_the_buttons_at_any_width() {
        for w in [488.0, 504.0, 640.0, 760.0] {
            let area = RectF { x: 16.0, y: 46.0, w, h: 200.0 };
            let (art, text, ctl) = row_boxes(area, 60.0);
            let first_button = ctl.x + ctl.w - PREV_FROM_RIGHT - BUTTON_R;
            assert!(text.x + text.w + TEXT_GAP <= first_button, "{w}");
            assert!(text.x >= art.x + art.w + 16.0 && ctl.x + ctl.w <= area.x + area.w, "{w}");
        }
    }

    #[test]
    fn the_play_button_icon_reads_on_light_and_dark_colours() {
        assert_eq!(ink_on(Rgba(0xFF, 0xA8, 0x8C, 0xFF)), ON_ACCENT);
        assert_eq!(ink_on(Rgba(0x2B, 0xE4, 0xEA, 0xFF)), ON_ACCENT);
        assert_eq!(ink_on(Rgba(0x5A, 0x2D, 0x82, 0xFF)), Rgba(0xFF, 0xFF, 0xFF, 0xFF));
    }

    #[test]
    fn the_badge_bars_move_while_playing_and_rest_when_paused() {
        let rest = eq_bars(None);
        assert!(rest.iter().all(|h| *h == rest[0]));
        let (a, b) = (eq_bars(Some(0.4)), eq_bars(Some(2.1)));
        assert_ne!(a, b);
        assert!(a.iter().chain(&b).all(|h| (0.25..=1.0).contains(h)));
    }

    #[test]
    #[ignore = "a picture to look at"]
    fn picture_music_long_title_paused() {
        let mut m = playing();
        if let Some(s) = m.snap.as_mut() {
            s.title = "Evening over the hills (the long version, live)".into();
            s.playing = false;
            s.app_id = "Spotify.exe".into();
        }
        shot::tab_as("tab-music-paused", PanelId::Music, |p, area, hits| {
            m.art = Some(shot::landscape(p, 320, 320, 0));
            m.draw(p, area, hits);
        });
    }

    /// The wave once round, a picture every 40 ms. It goes by the clock, so
    /// each waits a whole round and those 40 ms.
    #[test]
    #[ignore = "for scripts/film.py; takes a minute"]
    fn film_music() {
        // As in the app: the music service needs COM on the thread that drops it.
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
        let mut m = playing();
        let start = std::time::Instant::now();
        for i in 0..(WAVE_PERIOD_MS / 40) {
            let at = std::time::Duration::from_millis(i * (WAVE_PERIOD_MS + 40));
            std::thread::sleep(at.saturating_sub(start.elapsed()));
            shot::tab_as(&format!("film-music-{i:03}"), PanelId::Music, |p, area, hits| {
                m.art = Some(shot::landscape(p, 320, 320, 0));
                m.snap.as_mut().unwrap().updated_at_ms = now_ms();
                m.draw(p, area, hits);
            });
        }
    }
}
