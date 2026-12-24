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
    refreshed:Option<(Key,u64)>,
    clock:Option<super::cloudtap::Client>,
    frame:Option<Frame>,
    words:WordRenderer,
}
impl Overlay{
    pub fn set(&mut self,on:bool){
        ENABLED.store(on,Ordering::Release);
        self.refreshed=None;
        if !on {self.frame=None;self.words=WordRenderer::default();self.clock=None;}
        else if let Some(s)=self.snap.as_ref(){let k=key(s);self.cache.retain(|(old,_)|old!=&k);}
    }
    pub fn invalidate_geometry(&mut self){
        self.words=WordRenderer::default();
    }
    pub fn media(&mut self,snap:&Option<MediaSnapshot>){
        let before=self.snap.as_ref().map(key);
        self.snap=snap.clone().map(|mut s|{s.art=None;s});
        if before!=self.snap.as_ref().map(key){self.frame=None;self.refreshed=None;self.words=WordRenderer::default();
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
            self.clock=None;self.frame=None;return None
        }
        let Some(s)=self.snap.as_ref().filter(|s|!s.title.is_empty()&&super::cloudtap::is_cloudtap(&s.app_id))else{
            self.clock=None;self.frame=None;return None
        };
        if self.clock.is_none(){self.clock=super::cloudtap::Client::clock();}
        let k=key(s);
        // Re-read the selected version on a bounded cadence while enabled.
        // This also retries a late result and picks up user lyric corrections.
        if self.pending.as_ref()!=Some(&k)&&self.refreshed.as_ref().is_none_or(|(old,t)|old!=&k||now.saturating_sub(*t)>=5000){
            self.refreshed=Some((k.clone(),now));
            self.pending=Some(k.clone());
            lyrics::fetch(tx.clone(),TrackQuery{key:k.clone(),album:s.album.clone(),duration_ms:s.duration_ms,cloudtap:true});
        }
        let Some((_,lines))=self.cache.iter().find(|(old,_)|old==&k)else{self.frame=None;return Some(1000)};
        let (pos,playing)=super::cloudtap::clock_position(s).unwrap_or_else(||(estimate_position(s,now),s.playing));
        if !playing||lines.is_empty(){self.frame=None;return Some(250)}
        if s.duration_ms>0&&pos>=s.duration_ms{self.frame=None;return Some(1000)}
        let Some(frame)=frame_at(lines,pos)else{
            // Don't retain a caption during an instrumental gap. A future
            // line still needs a clock; after the last line there is no work.
            self.frame=None;
            let Some(next)=lines.iter().find(|l|u64::from(l.at_ms)>pos&&!l.text.trim().is_empty())else{return Some(1000)};
            let rate=if s.rate.is_finite()&&s.rate>0.0{s.rate}else{1.0};
            // No frame loop during a long intro or instrumental break.
            return Some(((u64::from(next.at_ms)-pos) as f64/rate).ceil().clamp(20.0,1000.0) as u32)
        };
        self.frame=Some(frame);
        Some(INTERVAL_MS)
    }
    pub fn showing(&self)->bool{self.frame.is_some()}
    pub fn draw(&mut self,p:&mut Painter,r:RectF,accent:Rgba){
        let Some(frame)=self.frame.as_ref()else{return};
        self.words.draw(p,r,frame,accent,16.0);
    }
}
fn key(s:&MediaSnapshot)->Key{(s.title.clone(),s.artist.clone())}

#[derive(Clone,Debug,PartialEq,Eq)]
pub(super) struct Frame{pub line:String,active:usize,phase:u8,rise:u8}
/// LRCLIB normally supplies line timings. Estimate the individual word
/// positions from character counts, never claim they are provider word times.
pub(super) fn frame_at(lines:&[LyricLine],pos:u64)->Option<Frame>{
    let i=lyrics::current_line(lines,pos)?;
    let line=&lines[i];
    let start=u64::from(line.at_ms);
    let elapsed=pos.saturating_sub(start);
    let words:Vec<&str>=line.text.split_whitespace().collect();
    if words.is_empty(){return None}
    // Prefer the exact word cues supplied by the selected Cloudtap
    // version. Some providers still supply only line timings.
    if line.words.len()==words.len()&&line.words.iter().zip(&words).all(|((_,_,w),expected)|w.trim()==*expected){
        let n=line.words.partition_point(|(start,_,_)|u64::from(*start)<=pos);
        let active=n.checked_sub(1)?;
        let (start,end,_)=&line.words[active];
        let duration=end.saturating_sub(*start).clamp(60,240);
        let phase=((pos.saturating_sub(u64::from(*start))as f64/f64::from(duration)).clamp(0.0,1.0)*60.0).round()as u8;
        if pos>u64::from(line.words.last()?.1).saturating_add(500){return None}
        return Some(Frame{line:line.text.clone(),active,phase,rise:(elapsed/16).min(12)as u8})
    }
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
            let word_duration=length as f64*n as f64/units as f64;
            let word_elapsed=(cursor-left as f64).max(0.0)/n as f64*word_duration;
            // Same short, clock-driven lift/settle as Cloudtap iOS.
            let pop_duration=word_duration.clamp(60.0,240.0);
            phase=((word_elapsed/pop_duration).clamp(0.0,1.0)*60.0).round()as u8;
            break
        }
        left+=n;
    }
    Some(Frame{line:line.text.clone(),active,phase,rise:(elapsed/16).min(12) as u8})
}
// Word measurements are expensive DirectWrite layouts. Do them once
// per sung line or display geometry change, not at every animation frame.
struct WordLayout {
    line:String,
    width:f32,
    size:f32,
    max_rows:usize,
    space:f32,
    rows:Vec<Vec<(usize,String,f32)>>,
    fallback:bool,
}
impl WordLayout {
    fn measure(p:&Painter,w:f32,line:&str,size:f32,max_rows:usize)->Self{
        let st=TextStyle{size,weight:800,align:Align::Center,..Default::default()};
        let space=p.text_width(" ",&st).max(5.0);
        let room=(w-32.0).max(1.0);
        let mut rows:Vec<Vec<(usize,String,f32)>>=vec![Vec::new()];
        let mut used=0.0;
        // Let DirectWrite shape complete RTL lines instead of laying out
        // their independently measured words in left-to-right order.
        let mut fallback=line.chars().any(|c|matches!(c,'\u{0590}'..='\u{08ff}'|'\u{fb1d}'..='\u{feff}'));
        if !fallback {
            for (idx,word) in line.split_whitespace().enumerate(){
                let width=(p.text_width(word,&st)*1.085).ceil()+3.0;
                if width>room {fallback=true;break}
                if used>0.0&&used+space+width>room {rows.push(Vec::new());used=0.0;}
                if used>0.0{used+=space;}
                rows.last_mut().unwrap().push((idx,word.to_owned(),width));used+=width;
            }
        }
        fallback|=rows.len()>max_rows;
        Self{line:line.to_owned(),width:w,size,max_rows,space,rows,fallback}
    }
}
#[derive(Default)]
pub(super) struct WordRenderer{layout:Option<WordLayout>}
impl WordRenderer{
    pub fn draw(&mut self,p:&mut Painter,r:RectF,frame:&Frame,accent:Rgba,size:f32){
        let theme=p.theme.clone();
        let max_rows=(r.h/(size+7.0)).floor().clamp(1.0,3.0)as usize;
        if self.layout.as_ref().is_none_or(|l|l.line!=frame.line||l.width!=r.w||l.size!=size||l.max_rows!=max_rows){
            self.layout=Some(WordLayout::measure(p,r.w,&frame.line,size,max_rows));
        }
        let motion=crate::ui::hover::animations_on();
        p.push_clip(r);
        draw_words(p,r,frame,&theme,accent,self.layout.as_ref().unwrap(),motion);
        p.pop_clip();
    }
}
fn pulse(phase:u8,motion:bool)->f32{
    if !motion||phase>=60{return 0.0}
    (std::f32::consts::PI*(f32::from(phase)/60.0).powf(0.65)).sin().max(0.0)
}
fn word_color(idx:usize,active:usize,text:Rgba,accent:Rgba)->Rgba{
    if idx==active{Rgba(accent.0,accent.1,accent.2,255)}
    else if idx<active{text}
    else{Rgba(text.0,text.1,text.2,110)}
}
fn draw_words(p:&mut Painter,r:RectF,frame:&Frame,t:&Theme,accent:Rgba,layout:&WordLayout,motion:bool){
    let(w,h)=(r.w,r.h);
    let st=TextStyle{size:layout.size,weight:800,color:t.text,align:Align::Center,..Default::default()};
    if layout.fallback{
        p.text(&frame.line,RectF{x:r.x+8.0,y:r.y+2.0,w:(w-16.0).max(1.0),h:(h-4.0).max(1.0)},&TextStyle{ellipsis:false,..st});
        return
    }
    let line_h=layout.size+7.0;
    let rise=if motion{((12-frame.rise)as f32/12.0).powi(3)*4.0}else{0.0};
    let y=r.y+(h-layout.rows.len()as f32*line_h)/2.0+rise;
    for(row_index,row)in layout.rows.iter().enumerate(){
        let total=row.iter().map(|(_,_,w)|*w).sum::<f32>()+layout.space*row.len().saturating_sub(1)as f32;
        let mut x=r.x+(w-total)/2.0;
        for(idx,word,width)in row{
            let pop=if *idx==frame.active{pulse(frame.phase,motion)}else{0.0};
            p.text(word,RectF{x,y:y+row_index as f32*line_h-2.5*pop,w:*width,h:line_h},
                &TextStyle{size:layout.size*(1.0+0.085*pop),color:word_color(*idx,frame.active,t.text,accent),..st});
            x+=*width+layout.space;
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn pop_is_brief_and_colors_follow_the_transport(){
        let lines=lyrics::parse_lrc("[00:01]one two\n[00:04]next");
        let start=frame_at(&lines,1000).unwrap();
        let lift=frame_at(&lines,1070).unwrap();
        let settle=frame_at(&lines,1400).unwrap();
        assert_eq!(pulse(start.phase,true),0.0);
        assert!(pulse(lift.phase,true)>0.0);
        assert_eq!(pulse(settle.phase,true),0.0);
        assert_eq!(pulse(lift.phase,false),0.0);
        let text=Rgba(255,255,255,255);let accent=Rgba(30,220,70,255);
        assert_eq!(word_color(0,1,text,accent),text);
        assert_eq!(word_color(1,1,text,accent),accent);
        assert_eq!(word_color(2,1,text,accent),Rgba(255,255,255,110));
    }
    #[test]fn companion_words_override_estimates(){
        let mut lines=lyrics::parse_lrc("[00:01]one two\n[00:04]next");
        lines[0].words=vec![(1000,1200,"one ".into()),(2800,3400,"two".into())];
        assert_eq!(frame_at(&lines,2500).unwrap().active,0);
        assert_eq!(frame_at(&lines,2810).unwrap().active,1);
        assert!(frame_at(&lines,3950).is_none());
    }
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
