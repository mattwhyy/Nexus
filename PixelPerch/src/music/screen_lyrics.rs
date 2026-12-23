//! Synced lyrics rendered directly inside the closed Nexus island.
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use crate::config::{Rgba,Theme};
use crate::events::EventSender;
use crate::layout::RectF;
use crate::ui::painter::{Align,TextStyle,Painter};
use super::{MediaSnapshot,lyrics::{self,LyricLine,TrackQuery},timeline::estimate_position};

static ENABLED:AtomicBool=AtomicBool::new(false);
pub fn enabled()->bool{ENABLED.load(Ordering::Acquire)}
type Key=(String,String);
const CACHE:usize=20;
pub const INTERVAL_MS:u32=16;
pub const LYRICS_WIDTH:f32=380.0;
pub const LYRICS_HEIGHT:f32=88.0;

#[derive(Default)]
pub struct Overlay{
    snap:Option<MediaSnapshot>,
    cache:VecDeque<(Key,Vec<LyricLine>)>,
    pending:Option<Key>,
    frame:Option<Frame>,
    words:Option<WordLayout>,
}
impl Overlay{
    pub fn set(&mut self,on:bool){
        ENABLED.store(on,Ordering::Release);
        if !on {self.frame=None;self.words=None;}
        else if let Some(s)=self.snap.as_ref(){let k=key(s);self.cache.retain(|(old,_)|old!=&k);}
    }
    pub fn invalidate_geometry(&mut self){
        self.words=None;
    }
    pub fn media(&mut self,snap:&Option<MediaSnapshot>){
        let before=self.snap.as_ref().map(key);
        self.snap=snap.clone().map(|mut s|{s.art=None;s});
        if before!=self.snap.as_ref().map(key){self.frame=None;self.words=None;
            if let Some(s)=self.snap.as_ref(){let k=key(s);self.cache.retain(|(old,lines)|old!=&k||!lines.is_empty());}
        }
    }
    pub fn accept(&mut self,k:&Key,lines:&[LyricLine]){
        if self.pending.as_ref()==Some(k){self.pending=None;}
        self.cache.retain(|(old,_)|old!=k);
        if self.cache.len()>=CACHE{self.cache.pop_front();}
        self.cache.push_back((k.clone(),lines.to_vec()));
    }
    pub fn refresh(&mut self,allowed:bool,tx:&EventSender,now:u64)->Option<u32>{
        if !enabled()||!allowed {
            self.frame=None;return None
        }
        let Some(s)=self.snap.as_ref().filter(|s|s.playing&&!s.title.is_empty())else{
            self.frame=None;return None
        };
        let k=key(s);
        let Some((_,lines))=self.cache.iter().find(|(old,_)|old==&k)else{
            self.frame=None;
            if self.pending.as_ref()!=Some(&k){
                self.pending=Some(k.clone());
                lyrics::fetch(tx.clone(),TrackQuery{key:k,album:s.album.clone(),duration_ms:s.duration_ms,cloudtap:super::cloudtap::is_cloudtap(&s.app_id)});
            }
            return None
        };
        if lines.is_empty(){self.frame=None;return None}
        let pos=estimate_position(s,now);
        if s.duration_ms>0&&pos>=s.duration_ms{self.frame=None;return None}
        let Some(frame)=frame_at(lines,pos)else{
            // Don't retain a caption during an instrumental gap. A future
            // line still needs a clock; after the last line there is no work.
            self.frame=None;
            let next=lines.iter().find(|l|u64::from(l.at_ms)>pos&&!l.text.trim().is_empty())?;
            let rate=if s.rate.is_finite()&&s.rate>0.0{s.rate}else{1.0};
            // No frame loop during a long intro or instrumental break.
            return Some(((u64::from(next.at_ms)-pos) as f64/rate).ceil().clamp(20.0,1000.0) as u32)
        };
        self.frame=Some(frame);
        Some(INTERVAL_MS)
    }
    pub fn showing(&self)->bool{self.frame.is_some()}
    pub fn draw(&mut self,p:&mut Painter,r:RectF){
        let Some(mut frame)=self.frame.clone()else{return};
        if !crate::ui::hover::animations_on(){frame.phase=30;frame.rise=12;}
        let theme=p.theme.clone();
        if self.words.as_ref().is_none_or(|layout|layout.line!=frame.line||layout.width!=r.w){
            self.words=Some(WordLayout::measure(p,r.w,&frame.line));
        }
        p.push_clip(r);
        draw_words(p,r,&frame,&theme,self.words.as_ref().expect("layout measured"));
        p.pop_clip();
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
            phase=(((cursor-left as f64)/n as f64).clamp(0.0,1.0)*60.0) as u8;
            break
        }
        left+=n;
    }
    Some(Frame{line:line.text.clone(),active,phase,rise:(elapsed/16).min(12) as u8})
}
// Word measurements are expensive DirectWrite layouts. Do them once
// per sung line or display geometry change, not at every shimmer frame.
struct WordLayout {
    line:String,
    width:f32,
    space:f32,
    rows:Vec<Vec<(usize,String,f32)>>,
    fallback:bool,
}
impl WordLayout {
    fn measure(p:&crate::ui::painter::Painter,w:f32,line:&str)->Self{
        let st=TextStyle{size:16.0,weight:700,align:Align::Left,..Default::default()};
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
        Self{line:line.to_owned(),width:w,space,rows,fallback}
    }
}
fn draw_words(p:&mut crate::ui::painter::Painter,r:RectF,frame:&Frame,t:&Theme,layout:&WordLayout){
    let (w,h)=(r.w,r.h);
    let st=TextStyle{size:16.0,weight:700,color:t.text,align:Align::Left,..Default::default()};
    if layout.fallback{
        p.text(&frame.line,RectF{x:r.x+16.0,y:r.y+4.0,w:(w-32.0).max(1.0),h:(h-8.0).max(1.0)},&TextStyle{size:16.0,align:Align::Center,ellipsis:false,..st});
        return
    }
    let rows=&layout.rows;
    let space=layout.space;
    // A restrained accent-to-text shimmer, never a blurred glyph or saturated
    // dark purple. Keep the text weight and position steady within the word.
    let mix=0.28+0.12*(1.0-(frame.phase as f32/30.0-1.0).abs());
    let channel=|base:u8,accent:u8| (base as f32*(1.0-mix)+accent as f32*mix).round() as u8;
    let lit=Rgba(channel(t.text.0,t.accent.0),channel(t.text.1,t.accent.1),channel(t.text.2,t.accent.2),255);
    let line_h=22.0;
    let y=r.y+(h-rows.len() as f32*line_h)/2.0+((12-frame.rise) as f32/12.0).powi(3)*6.0;
    for (row_index,row) in rows.iter().enumerate(){
        let total=row.iter().map(|(_,_,w)|*w).sum::<f32>()+space*row.len().saturating_sub(1) as f32;
        let mut x=r.x+(w-total)/2.0;
        for (idx,word,width) in row{
            p.text(word,RectF{x,y:y+row_index as f32*line_h,w:*width,h:line_h},&TextStyle{color:if *idx==frame.active{lit}else{t.text},..st});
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
