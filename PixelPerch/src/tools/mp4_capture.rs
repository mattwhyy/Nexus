//! On-demand H.264 encoding through Windows Media Foundation.
//! No external binary, audio stream or temporary disk recording.
use std::time::Duration;
use windows::core::{w,GUID,Error,Result};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx,CoUninitialize,COINIT_MULTITHREADED,IStream,STATSTG,STATFLAG_NONAME,STREAM_SEEK_SET};
use windows::Win32::UI::Shell::SHCreateMemStream;

const MAX_BYTES:u64=32*1024*1024;
const FPS:u32=10;
const BITRATE:u32=2_000_000;
struct Platform;
impl Platform{
    fn start()->Result<Self>{
        unsafe{
            CoInitializeEx(None,COINIT_MULTITHREADED).ok()?;
            if let Err(e)=MFStartup(MF_VERSION,MFSTARTUP_FULL){CoUninitialize();return Err(e)}
        }
        Ok(Self)
    }
}
impl Drop for Platform{fn drop(&mut self){unsafe{let _=MFShutdown();CoUninitialize();}}}

fn media_type(w:u16,h:u16,subtype:&GUID)->Result<IMFMediaType>{
    unsafe{
        let t=MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE,&MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE,subtype)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE,(u64::from(w)<<32)|u64::from(h))?;
        t.SetUINT64(&MF_MT_FRAME_RATE,(u64::from(FPS)<<32)|1)?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO,(1u64<<32)|1)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE,MFVideoInterlace_Progressive.0 as u32)?;
        Ok(t)
    }
}
/// Top-down, even-sized RGB to limited-range NV12 (BT.601).
fn nv12(rgb:&[u8],w:usize,h:usize)->Option<Vec<u8>>{
    if w<2||h<2||w%2!=0||h%2!=0||w>1280||h>720||w.checked_mul(h)?.checked_mul(3)?!=rgb.len(){return None}
    let n=w*h;
    let mut out=vec![0;n+n/2];
    let channels=|i:usize|(i32::from(rgb[i]),i32::from(rgb[i+1]),i32::from(rgb[i+2]));
    let byte=|x:i32|x.clamp(0,255)as u8;
    for y in 0..h{for x in 0..w{
        let(r,g,b)=channels((y*w+x)*3);
        out[y*w+x]=byte(((66*r+129*g+25*b+128)>>8)+16);
    }}
    for y in (0..h).step_by(2){for x in (0..w).step_by(2){
        let(mut r,mut g,mut b)=(0,0,0);
        for dy in 0..2{for dx in 0..2{
            let(a,c,d)=channels(((y+dy)*w+x+dx)*3);r+=a;g+=c;b+=d;
        }}
        let i=n+(y/2)*w+x;
        out[i]=byte(((-38*r-74*g+112*b+512)>>10)+128);
        out[i+1]=byte(((112*r-94*g-18*b+512)>>10)+128);
    }}
    Some(out)
}
pub(super) struct Encoder{
    // Fields release their COM interfaces before the platform shuts down.
    sink:IMFSinkWriter,
    stream:IStream,
    index:u32,
    w:u16,h:u16,
    frames:usize,
    timestamp:i64,
    _platform:Platform,
}
impl Encoder{
    pub fn new(w:u16,h:u16)->Result<Self>{
        if w<2||h<2||w%2!=0||h%2!=0||w>1280||h>720{return Err(Error::empty())}
        let platform=Platform::start()?;
        unsafe{
            let stream=SHCreateMemStream(None).ok_or_else(Error::empty)?;
            let bytes=MFCreateMFByteStreamOnStreamEx(&stream)?;
            let mut attributes=None;
            MFCreateAttributes(&mut attributes,2)?;
            let attributes=attributes.ok_or_else(Error::empty)?;
            attributes.SetGUID(&MF_TRANSCODE_CONTAINERTYPE,&MFTranscodeContainerType_MPEG4)?;
            // Permit native hardware encoders if available; Windows chooses.
            attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,1)?;
            let sink=MFCreateSinkWriterFromURL(w!("capture.mp4"),&bytes,&attributes)?;
            let output=media_type(w,h,&MFVideoFormat_H264)?;
            output.SetUINT32(&MF_MT_AVG_BITRATE,BITRATE)?;
            let index=sink.AddStream(&output)?;
            let input=media_type(w,h,&MFVideoFormat_NV12)?;
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE,u32::from(w))?;
            sink.SetInputMediaType(index,&input,None::<&IMFAttributes>)?;
            sink.BeginWriting()?;
            Ok(Self{sink,stream,index,w,h,frames:0,timestamp:0,_platform:platform})
        }
    }
    pub fn frame(&mut self,rgb:&[u8],delay:Duration)->Result<()>{
        let pixels=nv12(rgb,self.w as usize,self.h as usize).ok_or_else(Error::empty)?;
        let duration=(delay.as_nanos()/100).clamp(100_000,20_000_000)as i64;
        unsafe{
            let buffer=MFCreateMemoryBuffer(pixels.len()as u32)?;
            let mut ptr=std::ptr::null_mut();
            buffer.Lock(&mut ptr,None,None)?;
            if ptr.is_null(){let _=buffer.Unlock();return Err(Error::empty())}
            std::ptr::copy_nonoverlapping(pixels.as_ptr(),ptr,pixels.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(pixels.len()as u32)?;
            let sample=MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(self.timestamp)?;
            sample.SetSampleDuration(duration)?;
            self.sink.WriteSample(self.index,&sample)?;
            self.timestamp+=duration;
            self.frames+=1;
            let mut stat=STATSTG::default();
            self.stream.Stat(&mut stat,STATFLAG_NONAME)?;
            if stat.cbSize>MAX_BYTES{return Err(Error::empty())}
        }
        Ok(())
    }
    pub fn finish(self)->Result<Option<Vec<u8>>>{
        if self.frames<2{return Ok(None)}
        unsafe{
            self.sink.Finalize()?;
            let mut stat=STATSTG::default();
            self.stream.Stat(&mut stat,STATFLAG_NONAME)?;
            if stat.cbSize<12||stat.cbSize>MAX_BYTES{return Err(Error::empty())}
            self.stream.Seek(0,STREAM_SEEK_SET,None)?;
            let mut bytes=vec![0;stat.cbSize as usize];
            let mut offset=0;
            while offset<bytes.len(){
                let mut n=0;
                let remaining=bytes.len()-offset;
                self.stream.Read(bytes[offset..].as_mut_ptr().cast(),remaining as u32,Some(&mut n)).ok()?;
                if n==0||n as usize>remaining{return Err(Error::empty())}
                offset+=n as usize;
            }
            if &bytes[4..8]!=b"ftyp"{return Err(Error::empty())}
            Ok(Some(bytes))
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn nv12_layout_and_known_colors(){
        assert_eq!(nv12(&[0;12],2,2).unwrap(),[16,16,16,16,128,128]);
        assert_eq!(nv12(&[255;12],2,2).unwrap(),[235,235,235,235,128,128]);
        assert_eq!(nv12(&[255,0,0].repeat(4),2,2).unwrap(),[82,82,82,82,90,240]);
        assert!(nv12(&[0;9],3,1).is_none());
    }
    // Some CI/Windows N installations have no H.264 transform. Run this
    // explicitly on a supported Windows desktop before release.
    #[test]#[ignore]fn native_encoder_writes_mp4(){
        let mut e=Encoder::new(64,64).unwrap();
        for i in 0..10{e.frame(&[i*20,60,120].repeat(64*64),Duration::from_millis(100)).unwrap();}
        let bytes=e.finish().unwrap().unwrap();
        assert_eq!(&bytes[4..8],b"ftyp");
        assert!(bytes.windows(4).any(|s|s==b"moov"));
    }
}
