//! Manual, explicit scrolling capture. Nothing records between hotkeys.
//! Strict exact overlap avoids silently stitching uncertain or changing pages.
use std::hash::{Hash,Hasher,DefaultHasher};
use windows::Win32::Foundation::{HWND,RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey,UnregisterHotKey,MOD_CONTROL,MOD_ALT,MOD_NOREPEAT,VK_F9,VK_F10,VK_F11};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow,GetWindowRect,IsWindow,IsIconic};
use crate::layout::RectI;
use super::capture::{self,Shot};

pub const ADD:usize=71;
pub const SAVE:usize=72;
pub const CANCEL:usize=73;
pub const TIMEOUT_MS:u32=120_000;
const MIN_OVERLAP:usize=48;
const MAX_FRAME_PIXELS:usize=2_000_000;
const MAX_OUTPUT_PIXELS:usize=12_000_000;
const MAX_HEIGHT:usize=16_384;
const MAX_FRAMES:usize=16;

fn dimensions(shot:&Shot)->Result<(usize,usize),String>{
    let w=usize::try_from(shot.at.width()).unwrap_or(0);
    let h=usize::try_from(shot.at.height()).unwrap_or(0);
    if w<32||h<MIN_OVERLAP*2||w>2560||h>2048||w*h>MAX_FRAME_PIXELS||w*h*4!=shot.px.len(){
        return Err("Select a smaller content region, at least 32 × 96 pixels.".into())
    }
    Ok((w,h))
}
fn hashes(bytes:&[u8],stride:usize)->Vec<u64>{
    bytes.chunks_exact(stride).map(|row|{
        let mut h=DefaultHasher::new();
        row.hash(&mut h);h.finish()
    }).collect()
}
/// KMP: find the prefix of next that is also a suffix of the previous frame.
/// Exact bytes are checked after the hashes; ambiguous repeating rows fail.
fn overlap(old:&[u8],next:&[u8],stride:usize)->Result<usize,String>{
    if old==next{return Ok(next.len()/stride)}
    let a=hashes(old,stride);let b=hashes(next,stride);
    let mut pi=vec![0usize;b.len()];
    for i in 1..b.len(){
        let mut k=pi[i-1];
        while k>0&&b[k]!=b[i]{k=pi[k-1]}
        if b[k]==b[i]{k+=1}
        pi[i]=k;
    }
    let mut k=0;
    for x in a{
        while k>0&&(k==b.len()||b[k]!=x){k=pi[k-1]}
        if k<b.len()&&b[k]==x{k+=1}
    }
    let fail=||"No unique matching overlap. Scroll less, keep the same region and wait for the page to settle.".to_owned();
    if k<MIN_OVERLAP||k>=b.len()||pi[k-1]>=MIN_OVERLAP{return Err(fail())}
    if b[..k].iter().copied().collect::<std::collections::HashSet<_>>().len()<4{return Err(fail())}
    let bytes=k*stride;
    if old[old.len()-bytes..]!=next[..bytes]{return Err(fail())}
    Ok(k)
}
#[derive(Debug,PartialEq,Eq)]
pub enum Added{Unchanged,Appended{frames:usize,height:usize}}
struct Stitch{
    at:RectI,
    pixels:Vec<u8>,
    width:usize,
    frame_height:usize,
    frames:usize,
}
impl Stitch{
    fn new(shot:Shot)->Result<Self,String>{
        let(w,h)=dimensions(&shot)?;
        Ok(Self{at:shot.at,pixels:shot.px,width:w,frame_height:h,frames:1})
    }
    fn append(&mut self,shot:Shot)->Result<Added,String>{
        if shot.at!=self.at{return Err("The capture region changed.".into())}
        let(w,h)=dimensions(&shot)?;
        if w!=self.width||h!=self.frame_height{return Err("The capture size changed.".into())}
        let stride=w*4;
        let old=&self.pixels[self.pixels.len()-h*stride..];
        let n=overlap(old,&shot.px,stride)?;
        if n==h{return Ok(Added::Unchanged)}
        let height=self.pixels.len()/stride+h-n;
        if self.frames>=MAX_FRAMES||height>MAX_HEIGHT||height*w>MAX_OUTPUT_PIXELS{
            return Err("Image limit reached. Save this capture and start another.".into())
        }
        self.pixels.extend_from_slice(&shot.px[n*stride..]);
        self.frames+=1;
        Ok(Added::Appended{frames:self.frames,height})
    }
    fn finish(self)->Shot{
        let height=self.pixels.len()/(self.width*4);
        Shot{at:RectI{left:0,top:0,right:self.width as i32,bottom:height as i32},px:self.pixels}
    }
}
pub(super) fn window_rect(hwnd:HWND)->Option<RectI>{
    unsafe{
        if !IsWindow(Some(hwnd)).as_bool()||IsIconic(hwnd).as_bool(){return None}
        let mut rect=RECT::default();
        GetWindowRect(hwnd,&mut rect).ok()?;
        Some(RectI{left:rect.left,top:rect.top,right:rect.right,bottom:rect.bottom})
    }
}
pub(super) fn contains(outer:RectI,inner:RectI)->bool{
    outer.left<=inner.left&&outer.top<=inner.top&&outer.right>=inner.right&&outer.bottom>=inner.bottom
}
struct Keys{hwnd:HWND,ids:Vec<i32>}
impl Keys{
    fn register(hwnd:HWND)->Result<Self,String>{
        let mut keys=Self{hwnd,ids:Vec::new()};
        for (id,key) in [(ADD,VK_F9),(SAVE,VK_F10),(CANCEL,VK_F11)]{
            unsafe{RegisterHotKey(Some(hwnd),id as i32,MOD_CONTROL|MOD_ALT|MOD_NOREPEAT,u32::from(key.0))}
                .map_err(|_|"Scrolling capture shortcuts are already in use.".to_owned())?;
            keys.ids.push(id as i32);
        }
        Ok(keys)
    }
}
impl Drop for Keys{
    fn drop(&mut self){
        for id in self.ids.drain(..){unsafe{let _=UnregisterHotKey(Some(self.hwnd),id);}}
    }
}
pub struct Session{
    stitch:Stitch,
    target:HWND,
    target_rect:RectI,
    _keys:Keys,
}
impl Session{
    pub fn start(shot:Shot,owner:HWND)->Result<Self,String>{
        let target=unsafe{GetForegroundWindow()};
        let target_rect=window_rect(target).filter(|r|target!=owner&&contains(*r,shot.at))
            .ok_or("Select a region within the active window.")?;
        let stitch=Stitch::new(shot)?;
        let keys=Keys::register(owner)?;
        Ok(Self{stitch,target,target_rect,_keys:keys})
    }
    pub fn append(&mut self)->Result<Added,String>{
        if unsafe{GetForegroundWindow()}!=self.target||window_rect(self.target)!=Some(self.target_rect){
            return Err("Return to the original window without moving or resizing it.".into())
        }
        if !contains(capture::whole(),self.stitch.at){return Err("Display layout changed.".into())}
        let shot=capture::grab(self.stitch.at).map_err(|_|"Could not capture the region.".to_owned())?;
        self.stitch.append(shot)
    }
    pub fn ready(&self)->bool{self.stitch.frames>1}
    pub fn finish(self)->Shot{self.stitch.finish()}
}
#[cfg(test)]
mod tests{
    use super::*;
    fn frame(start:usize)->Shot{
        let(w,h)=(64,128);
        let mut px=Vec::new();
        for y in start..start+h{for x in 0..w{
            px.extend_from_slice(&[(y%251)as u8,(y/251)as u8,x as u8,255]);
        }}
        Shot{at:RectI{left:-64,top:100,right:0,bottom:228},px}
    }
    #[test]fn stitches_exact_rows_and_does_not_duplicate(){
        let mut s=Stitch::new(frame(0)).unwrap();
        assert_eq!(s.append(frame(0)).unwrap(),Added::Unchanged);
        assert_eq!(s.append(frame(60)).unwrap(),Added::Appended{frames:2,height:188});
        assert_eq!(s.append(frame(120)).unwrap(),Added::Appended{frames:3,height:248});
        let shot=s.finish();
        assert_eq!(shot.at.height(),248);
        for y in 0..248{assert_eq!(shot.px[y*64*4],y as u8)}
    }
    #[test]fn rejects_gaps_and_keeps_previous_capture(){
        let mut s=Stitch::new(frame(0)).unwrap();
        let before=s.pixels.len();
        assert!(s.append(frame(100)).is_err());
        assert_eq!(s.pixels.len(),before);
        let mut wrong=frame(60);wrong.at.left+=1;
        assert!(s.append(wrong).is_err());
    }
    #[test]fn rejects_ambiguous_repeating_patterns(){
        let a=(0..128).map(|y| (y%8)as u8).collect::<Vec<_>>();
        let mut b=a.clone();b[127]=99;
        assert!(overlap(&a,&b,1).is_err());
    }
}
