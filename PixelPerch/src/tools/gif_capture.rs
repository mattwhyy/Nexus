//! Short, explicitly initiated region recordings. No idle worker, audio,
//! temporary video files or network. A foreground change cancels the clip.
use std::io::{self,Write};
use std::sync::{Arc,atomic::{AtomicU8,AtomicBool,AtomicU64,Ordering}};
use std::time::{Duration,Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey,UnregisterHotKey,MOD_CONTROL,MOD_ALT,MOD_NOREPEAT,VK_F10,VK_F11};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use crate::{layout::RectI,events::{AppEvent,EventSender}};
use super::{capture::{self,Shot},scroll_capture::{contains,window_rect}};

pub const STOP:usize=74;
pub const CANCEL:usize=75;
const RUNNING:u8=0;
const SAVE:u8=1;
const DISCARD:u8=2;
const INTERVAL:Duration=Duration::from_millis(200);
const LENGTH:Duration=Duration::from_secs(8);
const MAX_FRAMES:usize=40;
const MAX_INPUT:usize=2_000_000;
const MAX_BYTES:usize=16*1024*1024;
static ACTIVE:AtomicBool=AtomicBool::new(false);
static NEXT:AtomicU64=AtomicU64::new(1);

struct Active;
impl Drop for Active{fn drop(&mut self){ACTIVE.store(false,Ordering::Release)}}

struct Keys{hwnd:HWND,ids:Vec<i32>}
impl Keys{
    fn register(hwnd:HWND)->Result<Self,String>{
        let mut keys=Self{hwnd,ids:Vec::new()};
        for (id,key) in [(STOP,VK_F10),(CANCEL,VK_F11)]{
            unsafe{RegisterHotKey(Some(hwnd),id as i32,MOD_CONTROL|MOD_ALT|MOD_NOREPEAT,u32::from(key.0))}
                .map_err(|_|"Recording shortcuts are already in use.".to_owned())?;
            keys.ids.push(id as i32);
        }
        Ok(keys)
    }
}
impl Drop for Keys{
    fn drop(&mut self){for id in self.ids.drain(..){unsafe{let _=UnregisterHotKey(Some(self.hwnd),id);}}}
}
pub struct Session{pub id:u64,control:Arc<AtomicU8>,_keys:Keys}
impl Session{
    pub fn start(shot:Shot,owner:HWND,tx:EventSender)->Result<Self,String>{
        let(w,h)=dimensions(&shot)?;
        let at=shot.at;
        drop(shot); // The frozen picker image is not recorded.
        let target=unsafe{GetForegroundWindow()};
        let rect=window_rect(target).filter(|r|target!=owner&&contains(*r,at))
            .ok_or("Select a region within the active window.")?;
        let keys=Keys::register(owner)?;
        if ACTIVE.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire).is_err(){
            return Err("The previous recording is still closing.".into())
        }
        let guard=Active;
        let id=NEXT.fetch_add(1,Ordering::Relaxed);
        let control=Arc::new(AtomicU8::new(RUNNING));
        let worker=control.clone();
        let target=target.0 as usize;
        std::thread::Builder::new().name("nexus-gif-capture".into()).spawn(move||{
            let result=record(at,rect,target,w,h,&worker);
            drop(guard);
            tx.send(AppEvent::CaptureGifResult{id,result});
        }).map_err(|_|"Could not start recording.".to_owned())?;
        Ok(Self{id,control,_keys:keys})
    }
    pub fn stop(&self){let _=self.control.compare_exchange(RUNNING,SAVE,Ordering::AcqRel,Ordering::Acquire);}
    pub fn cancelled(&self)->bool{self.control.load(Ordering::Acquire)==DISCARD}
}
impl Drop for Session{fn drop(&mut self){self.control.store(DISCARD,Ordering::Release)}}

pub struct Clip{bytes:Vec<u8>}
impl std::fmt::Debug for Clip{
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{write!(f,"GIF ({} bytes)",self.bytes.len())}
}
impl Clip{
    pub fn save(self)->Result<std::path::PathBuf,String>{
        let folder=capture::folder();
        std::fs::create_dir_all(&folder).map_err(|e|e.to_string())?;
        super::convert::write_new(&folder,"Screen recording","gif",&self.bytes).map_err(|e|e.to_string())
    }
}
fn dimensions(shot:&Shot)->Result<(u16,u16),String>{
    let w=usize::try_from(shot.at.width()).unwrap_or(0);
    let h=usize::try_from(shot.at.height()).unwrap_or(0);
    if w<16||h<16||w>2560||h>2048||w*h>MAX_INPUT||w*h*4!=shot.px.len(){
        return Err("Select a smaller recording region, at least 16 × 16 pixels.".into())
    }
    let scale=(800.0/w as f64).min(450.0/h as f64).min(1.0);
    Ok(((w as f64*scale).round().max(1.0)as u16,(h as f64*scale).round().max(1.0)as u16))
}
fn rgb(shot:&Shot,w:u16,h:u16)->Vec<u8>{
    let sw=shot.at.width()as usize;let sh=shot.at.height()as usize;
    let(w,h)=(w as usize,h as usize);
    let mut out=Vec::with_capacity(w*h*3);
    for y in 0..h{
        for x in 0..w{
            let i=((y*sh/h)*sw+x*sw/w)*4;
            out.extend_from_slice(&[shot.px[i+2],shot.px[i+1],shot.px[i]]);
        }
    }
    out
}
#[derive(Default)]
struct Bounded(Vec<u8>);
impl Write for Bounded{
    fn write(&mut self,buf:&[u8])->io::Result<usize>{
        if self.0.len().saturating_add(buf.len())>MAX_BYTES{return Err(io::Error::other("GIF size limit reached"))}
        self.0.extend_from_slice(buf);Ok(buf.len())
    }
    fn flush(&mut self)->io::Result<()>{Ok(())}
}
struct Encoder{inner:gif::Encoder<Bounded>,w:u16,h:u16,frames:usize}
impl Encoder{
    fn new(w:u16,h:u16)->Result<Self,String>{
        let mut inner=gif::Encoder::new(Bounded::default(),w,h,&[]).map_err(|e|e.to_string())?;
        inner.set_repeat(gif::Repeat::Infinite).map_err(|e|e.to_string())?;
        Ok(Self{inner,w,h,frames:0})
    }
    fn frame(&mut self,rgb:&[u8],delay:Duration)->Result<(),String>{
        if rgb.len()!=self.w as usize*self.h as usize*3{return Err("Invalid recording frame.".into())}
        let mut frame=gif::Frame::from_rgb_speed(self.w,self.h,rgb,20);
        frame.delay=((delay.as_millis()+5)/10).clamp(2,800)as u16;
        self.inner.write_frame(&frame).map_err(|e|e.to_string())?;
        self.frames+=1;Ok(())
    }
    fn finish(self)->Result<Option<Clip>,String>{
        if self.frames<2{return Ok(None)}
        let bytes=self.inner.into_inner().map_err(|e|e.to_string())?.0;
        Ok(Some(Clip{bytes}))
    }
}
fn same_window(target:usize,rect:RectI,at:RectI)->bool{
    let hwnd=HWND(target as _);
    (unsafe{GetForegroundWindow()})==hwnd && window_rect(hwnd)==Some(rect)&&contains(capture::whole(),at)
}
fn record(at:RectI,rect:RectI,target:usize,w:u16,h:u16,control:&AtomicU8)->Result<Option<Clip>,String>{
    // Let the picker close and the explicit recording notice appear.
    let wait=Instant::now();
    while wait.elapsed()<Duration::from_millis(750){
        if control.load(Ordering::Acquire)!=RUNNING{return Ok(None)}
        std::thread::sleep(Duration::from_millis(25));
    }
    let mut encoder=Encoder::new(w,h)?;
    let start=Instant::now();
    let mut previous:Option<(Instant,Vec<u8>)>=None;
    let mut next=Instant::now();
    let mut captured=0usize;
    loop{
        let state=control.load(Ordering::Acquire);
        if state==DISCARD{return Ok(None)}
        if !same_window(target,rect,at){return Err("Recording discarded because the active window or display changed.".into())}
        if state==SAVE||start.elapsed()>=LENGTH||captured>=MAX_FRAMES{break}
        if Instant::now()<next{
            std::thread::sleep(Duration::from_millis(20));continue
        }
        let now=Instant::now();
        let shot=capture::grab(at).map_err(|_|"Could not capture the recording region.".to_owned())?;
        if !same_window(target,rect,at){return Err("Recording discarded because the active window changed.".into())}
        let pixels=rgb(&shot,w,h);
        drop(shot);
        if let Some((then,old))=previous.take(){encoder.frame(&old,now.saturating_duration_since(then))?;}
        previous=Some((now,pixels));
        captured+=1;
        next=now+INTERVAL;
    }
    if control.load(Ordering::Acquire)==DISCARD{return Ok(None)}
    if let Some((then,pixels))=previous{encoder.frame(&pixels,Instant::now().saturating_duration_since(then).max(INTERVAL))?;}
    if control.load(Ordering::Acquire)==DISCARD{return Ok(None)}
    encoder.finish()
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn converts_bgra_and_preserves_aspect(){
        let shot=Shot{at:RectI{left:0,top:0,right:16,bottom:16},px:[10,20,30,255].repeat(256)};
        assert_eq!(dimensions(&shot),Ok((16,16)));
        assert_eq!(&rgb(&shot,8,8)[..3],&[30,20,10]);
        let bad=Shot{at:shot.at,px:vec![0;4]};assert!(dimensions(&bad).is_err());
    }
    #[test]fn creates_decodable_animation_and_keeps_real_frame_delays(){
        let mut encoder=Encoder::new(16,16).unwrap();
        encoder.frame(&[255,0,0].repeat(256),Duration::from_millis(200)).unwrap();
        encoder.frame(&[0,255,0].repeat(256),Duration::from_millis(340)).unwrap();
        let clip=encoder.finish().unwrap().unwrap();
        let mut decoder=gif::DecodeOptions::new().read_info(std::io::Cursor::new(clip.bytes)).unwrap();
        assert_eq!(decoder.read_next_frame().unwrap().unwrap().delay,20);
        assert_eq!(decoder.read_next_frame().unwrap().unwrap().delay,34);
        assert!(decoder.read_next_frame().unwrap().is_none());
    }
    #[test]fn output_budget_and_empty_clips(){
        let mut b=Bounded(vec![0;MAX_BYTES]);assert!(b.write(&[1]).is_err());
        assert!(Encoder::new(16,16).unwrap().finish().unwrap().is_none());
    }
}
