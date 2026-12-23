//! Optional, click-through synced lyrics. The shell's UI thread owns the
//! window and playback state; no extra process, capture, or audio analysis.
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};
use crate::config::{Backdrop,Rgba,Theme};
use crate::events::EventSender;
use crate::layout::{RectF,RectI};
use crate::monitors::{self,MonitorInfo};
use crate::render::{device::RenderDevice,island::IslandVisual};
use crate::ui::painter::{Align,TextCache,TextStyle,draw_on};
use super::{MediaSnapshot,lyrics::{self,LyricLine,TrackQuery},timeline::estimate_position};

static ENABLED:AtomicBool=AtomicBool::new(false);
pub fn enabled()->bool{ENABLED.load(Ordering::Acquire)}
type Key=(String,String);
const CLASS:PCWSTR=w!("NexusScreenLyrics");
const CACHE:usize=20;
pub const INTERVAL_MS:u32=50;

#[derive(Default)]
pub struct Overlay{
    snap:Option<MediaSnapshot>,
    cache:VecDeque<(Key,Vec<LyricLine>)>,
    pending:Option<Key>,
    window:Option<Window>,
    failed:bool,
}
impl Overlay{
    pub fn set(&mut self,on:bool){
        ENABLED.store(on,Ordering::Release);
        self.failed=false;
        if !on {self.window=None;}
    }
    pub fn invalidate_geometry(&mut self){
        if let Some(window)=&mut self.window { window.geometry=None; }
    }
    pub fn media(&mut self,snap:&Option<MediaSnapshot>){
        let before=self.snap.as_ref().map(key);
        self.snap=snap.clone().map(|mut s|{s.art=None;s});
        if before!=self.snap.as_ref().map(key){self.window=None;self.failed=false;}
    }
    pub fn accept(&mut self,k:&Key,lines:&[LyricLine]){
        if self.pending.as_ref()==Some(k){self.pending=None;}
        self.cache.retain(|(old,_)|old!=k);
        if self.cache.len()>=CACHE{self.cache.pop_front();}
        self.cache.push_back((k.clone(),lines.to_vec()));
    }
    pub fn refresh(&mut self,allowed:bool,tx:&EventSender,dev:&RenderDevice,mon:&MonitorInfo,theme:&Theme,now:u64)->Option<u32>{
        if !enabled()||!allowed||self.failed {
            self.window=None;return None
        }
        let Some(s)=self.snap.as_ref().filter(|s|s.playing&&!s.title.is_empty())else{
            self.window=None;return None
        };
        let k=key(s);
        let Some((_,lines))=self.cache.iter().find(|(old,_)|old==&k)else{
            self.window=None;
            if self.pending.as_ref()!=Some(&k){
                self.pending=Some(k.clone());
                lyrics::fetch(tx.clone(),TrackQuery{key:k,album:s.album.clone(),duration_ms:s.duration_ms});
            }
            return None
        };
        if lines.is_empty(){self.window=None;return None}
        let pos=estimate_position(s,now);
        if s.duration_ms>0&&pos>=s.duration_ms{self.window=None;return None}
        let Some(frame)=frame_at(lines,pos)else{
            // Don't retain a caption during an instrumental gap. A future
            // line still needs a clock; after the last line there is no work.
            if let Some(w)=&mut self.window{w.hide();}
            let next=lines.iter().find(|l|u64::from(l.at_ms)>pos&&!l.text.trim().is_empty())?;
            let rate=if s.rate.is_finite()&&s.rate>0.0{s.rate}else{1.0};
            // No frame loop during a long intro or instrumental break.
            return Some(((u64::from(next.at_ms)-pos) as f64/rate).ceil().clamp(20.0,1000.0) as u32)
        };
        let result=if let Some(w)=&mut self.window{w.show(dev,mon,theme,&frame)}
        else{Window::new(dev).and_then(|mut w|{w.show(dev,mon,theme,&frame)?;self.window=Some(w);Ok(())})};
        if let Err(e)=result{
            crate::log::debug(&format!("screen lyrics unavailable: {e}"));
            self.window=None;self.failed=true;return None
        }
        Some(INTERVAL_MS)
    }
}
fn key(s:&MediaSnapshot)->Key{(s.title.clone(),s.artist.clone())}

#[derive(Clone,Debug,PartialEq,Eq)]
struct Frame{line:String,active:usize,phase:u8,rise:u8}
/// LRCLIB normally supplies line timings. Estimate the individual word
/// positions from character counts, never claim they are provider word times.
fn frame_at(lines:&[LyricLine],pos:u64)->Option<Frame>{
    let i=lyrics::current_line(lines,pos)?;
    let line=&lines[i];
    let start=u64::from(line.at_ms);
    let elapsed=pos.saturating_sub(start);
    let words:Vec<&str>=line.text.split_whitespace().collect();
    if words.is_empty(){return None}
    let units=words.iter().map(|w|w.chars().count().max(1) as u64).sum::<u64>().max(1);
    let natural=(units*105+500).clamp(1000,8000);
    let end=lines.get(i+1).map(|l|u64::from(l.at_ms)).unwrap_or(start+natural);
    let length=end.saturating_sub(start).clamp(1,10000).min(natural.max(3500));
    if elapsed>=length{return None}
    let cursor=elapsed as f64/length as f64*units as f64;
    let mut left=0u64;
    let mut active=0;
    let mut phase=0;
    for (idx,word) in words.iter().enumerate(){
        let n=word.chars().count().max(1) as u64;
        if cursor<(left+n) as f64||idx+1==words.len(){
            active=idx;
            phase=(((cursor-left as f64)/n as f64).clamp(0.0,1.0)*8.0) as u8;
            break
        }
        left+=n;
    }
    Some(Frame{line:line.text.clone(),active,phase,rise:(elapsed/50).min(4) as u8})
}
unsafe extern "system" fn wndproc(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM)->LRESULT{
    match msg{
        WM_MOUSEACTIVATE=>LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST=>LRESULT(HTTRANSPARENT as isize),
        _=>unsafe{DefWindowProcW(hwnd,msg,wp,lp)}
    }
}
struct Window{
    hwnd:HWND,visual:IslandVisual,text:TextCache,
    geometry:Option<(RectI,u32)>,theme:Option<Theme>,last:Option<Frame>,
    size:(f32,f32),visible:bool,motion:bool,
    words:Option<WordLayout>,
}
impl Window{
    fn new(dev:&RenderDevice)->Result<Self>{
        unsafe{
            let instance=GetModuleHandleW(None)?;
            let wc=WNDCLASSEXW{cbSize:size_of::<WNDCLASSEXW>() as u32,lpfnWndProc:Some(wndproc),
                hInstance:instance.into(),lpszClassName:CLASS,..Default::default()};
            RegisterClassExW(&wc);
            // The same layered + transparent combination as the island's
            // click-through mode, with no keyboard activation or taskbar icon.
            let hwnd=CreateWindowExW(WS_EX_TOOLWINDOW|WS_EX_TOPMOST|WS_EX_NOACTIVATE|WS_EX_NOREDIRECTIONBITMAP|WS_EX_LAYERED|WS_EX_TRANSPARENT,
                CLASS,w!("Nexus Lyrics"),WS_POPUP,0,0,1,1,None,None,Some(instance.into()),None)?;
            if let Err(e)=SetLayeredWindowAttributes(hwnd,COLORREF(0),255,LWA_ALPHA){let _=DestroyWindow(hwnd);return Err(e)}
            let visual=IslandVisual::new(dev,hwnd).inspect_err(|_|{let _=DestroyWindow(hwnd);})?;
            Ok(Self{hwnd,visual,text:TextCache::default(),geometry:None,theme:None,last:None,
                size:(0.0,0.0),visible:false,motion:crate::ui::hover::animations_on(),words:None})
        }
    }
    fn hide(&mut self){
        if self.visible{unsafe{let _=ShowWindow(self.hwnd,SW_HIDE);}self.visible=false;}
        self.last=None;
    }
    fn show(&mut self,dev:&RenderDevice,mon:&MonitorInfo,theme:&Theme,frame:&Frame)->Result<()>{
        let scale=mon.scale.max(0.5);
        let geom=(mon.rect,(scale*1000.0).round() as u32);
        let geometry_changed=self.geometry!=Some(geom);
        if geometry_changed{
            let work=monitors::work_area(mon.rect).unwrap_or(mon.rect);
            let width=(work.width() as f32/scale*0.68).min(700.0).max(1.0);
            let height=96.0f32.min(work.height() as f32/scale*0.25).max(1.0);
            let (w,h)=((width*scale).round().max(1.0),(height*scale).round().max(1.0));
            self.size=(width,height);
            self.words=None;
            self.visual.resize_content(dev,w,h)?;
            self.visual.set_shape(Vector2{x:w,y:h},Vector2{x:0.0,y:0.0},18.0*scale,None,0.0,false)?;
            unsafe{SetWindowPos(self.hwnd,Some(HWND_TOPMOST),work.left+(work.width()-w as i32)/2,
                (work.bottom-h as i32-(24.0*scale) as i32).max(work.top),w as i32,h as i32,SWP_NOACTIVATE)?;}
            self.geometry=Some(geom);
        }
        let mut dense=theme.clone();
        dense.backdrop=Backdrop::Solid;
        dense.tint.3=246;
        dense.text.3=255;
        let theme_changed=self.theme.as_ref()!=Some(&dense);
        if theme_changed{self.visual.set_theme(&dense)?;self.theme=Some(dense.clone());}
        let mut frame=frame.clone();
        if !self.motion{frame.phase=4;frame.rise=4;}
        if geometry_changed||theme_changed||self.last.as_ref()!=Some(&frame){
            let (w,h)=self.size;
            let words=&mut self.words;
            draw_on(self.visual.content_surface(),&dev.dwrite,&self.text,&dense,scale,|p|{
                if words.as_ref().is_none_or(|layout|layout.line!=frame.line){
                    *words=Some(WordLayout::measure(p,w,&frame.line));
                }
                draw_words(p,w,h,&frame,&dense,words.as_ref().expect("layout measured"));
            })?;
            self.last=Some(frame);
        }
        if !self.visible{unsafe{let _=ShowWindow(self.hwnd,SW_SHOWNOACTIVATE);}self.visible=true;}
        Ok(())
    }
}
impl Drop for Window{fn drop(&mut self){unsafe{let _=DestroyWindow(self.hwnd);}}}

// Word measurements are expensive DirectWrite layouts. Do them once
// per sung line or display geometry change, not at every shimmer frame.
struct WordLayout {
    line:String,
    space:f32,
    rows:Vec<Vec<(usize,String,f32)>>,
    fallback:bool,
}
impl WordLayout {
    fn measure(p:&crate::ui::painter::Painter,w:f32,line:&str)->Self{
        let st=TextStyle{size:20.0,weight:700,align:Align::Left,..Default::default()};
        let space=p.text_width(" ",&st).max(5.0);
        let room=(w-32.0).max(1.0);
        let mut rows:Vec<Vec<(usize,String,f32)>>=vec![Vec::new()];
        let mut used=0.0;
        // Let DirectWrite shape complete RTL lines instead of laying out
        // their independently measured words in left-to-right order.
        let mut fallback=line.chars().any(|c|matches!(c,'\u{0590}'..='\u{08ff}'|'\u{fb1d}'..='\u{feff}'));
        if !fallback {
            for (idx,word) in line.split_whitespace().enumerate(){
                let width=p.text_width(word,&st).ceil()+2.0;
                if width>room {fallback=true;break}
                if used>0.0&&used+space+width>room {rows.push(Vec::new());used=0.0;}
                if used>0.0{used+=space;}
                rows.last_mut().unwrap().push((idx,word.to_owned(),width));used+=width;
            }
        }
        fallback|=rows.len()>3;
        Self{line:line.to_owned(),space,rows,fallback}
    }
}
fn draw_words(p:&mut crate::ui::painter::Painter,w:f32,h:f32,frame:&Frame,t:&Theme,layout:&WordLayout){
    let st=TextStyle{size:20.0,weight:700,color:t.text,align:Align::Left,..Default::default()};
    if layout.fallback{
        p.text(&frame.line,RectF{x:16.0,y:4.0,w:(w-32.0).max(1.0),h:(h-8.0).max(1.0)},&TextStyle{size:16.0,align:Align::Center,ellipsis:false,..st});
        return
    }
    let rows=&layout.rows;
    let space=layout.space;
    // A restrained accent-to-text shimmer, never a blurred glyph or saturated
    // dark purple. Keep the text weight and position steady within the word.
    let mix=0.28+0.12*(1.0-(frame.phase as f32/4.0-1.0).abs());
    let channel=|base:u8,accent:u8| (base as f32*(1.0-mix)+accent as f32*mix).round() as u8;
    let lit=Rgba(channel(t.text.0,t.accent.0),channel(t.text.1,t.accent.1),channel(t.text.2,t.accent.2),255);
    let line_h=26.0;
    let y=(h-rows.len() as f32*line_h)/2.0+(4-frame.rise) as f32*1.5;
    for (r,row) in rows.iter().enumerate(){
        let total=row.iter().map(|(_,_,w)|*w).sum::<f32>()+space*row.len().saturating_sub(1) as f32;
        let mut x=(w-total)/2.0;
        for (idx,word,width) in row{
            p.text(word,RectF{x,y:y+r as f32*line_h,w:*width,h:line_h},&TextStyle{color:if *idx==frame.active{lit}else{t.text},..st});
            x+=*width+space;
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn captions_follow_seeks_and_hide_during_gaps(){
        let lines=lyrics::parse_lrc("[00:05]one two\n[00:20]three four\n[00:22]\n");
        assert!(frame_at(&lines,4999).is_none());
        assert_eq!(frame_at(&lines,5000).unwrap().active,0);
        assert_eq!(frame_at(&lines,7900).unwrap().active,1);
        assert!(frame_at(&lines,15000).is_none());
        assert_eq!(frame_at(&lines,20000).unwrap().line,"three four");
        assert!(frame_at(&lines,22000).is_none());
        assert_eq!(frame_at(&lines,5000).unwrap().line,"one two");
    }
}
