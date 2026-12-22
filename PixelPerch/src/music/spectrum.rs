//! Read-only per-process WASAPI spectrum. Runs only while the music panel
//! is open and playing, with no Cloudtap protocol, file or API dependency.
//! Raw samples are held in a short in-memory ring and never written/sent.
use std::sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}};
use windows::Win32::Foundation::{HANDLE,CloseHandle,WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{BLOB,COINIT_MULTITHREADED,CoInitializeEx,CoUninitialize};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Threading::{CreateEventW,SetEvent,WaitForSingleObject};
use windows::Win32::System::Variant::VT_BLOB;
use windows::core::{Interface,implement};

pub const BANDS:usize=88;
const N:usize=2048;
const RATE:u32=48000;
const CHANNELS:u16=2;

struct State{stop:AtomicBool,levels:Mutex<[f32;BANDS]>}
pub struct Capture(Arc<State>);
impl Capture{
    pub fn start(id:String,path:Option<String>)->Self{
        let state=Arc::new(State{stop:AtomicBool::new(false),levels:Mutex::new([0.0;BANDS])});
        let worker=state.clone();
        let _=std::thread::Builder::new().name("nexus-music-spectrum".into()).spawn(move||{
            if let Some(pid)=player_pid(&id,path.as_deref()){
                if let Err(e)=run(pid,&worker){crate::log::debug(&format!("Music visualization unavailable: {e}"));}
            }
            if let Ok(mut l)=worker.levels.lock(){l.fill(0.0);}
        });
        Self(state)
    }
    pub fn levels(&self)->[f32;BANDS]{
        self.0.levels.try_lock().map(|l|*l).unwrap_or([0.0;BANDS])
    }
}
impl Drop for Capture{fn drop(&mut self){self.0.stop.store(true,Ordering::Release);}}

fn player_pid(id:&str,path:Option<&str>)->Option<u32>{
    if !super::session::music_source(id){return None}
    use crate::taskmgr::sys::{ProcReader,exe_path};
    let name=id.rsplit(['\\','/']).next()?.to_ascii_lowercase();
    let stem=name.strip_suffix(".exe").unwrap_or(&name);
    let matches=|exe:&str|{
        if let Some(path)=path{return exe.eq_ignore_ascii_case(path)}
        std::path::Path::new(exe).file_stem().is_some_and(|s|s.eq_ignore_ascii_case(stem))
    };
    // A window owner is usually the root of a multi-process music player.
    for w in crate::taskbar::winwatch::enum_tasks(){
        if matches(&w.exe){
            let (pid,_)=crate::taskbar::winwatch::process_of(windows::Win32::Foundation::HWND(w.hwnd as *mut _));
            if pid!=0{return Some(pid)}
        }
    }
    // A minimized-to-tray portable player may have no task window.
    let mut pids=ProcReader::default().read().into_iter()
        .filter(|p|path.map_or_else(||p.image.eq_ignore_ascii_case(&format!("{stem}.exe")),|path|std::path::Path::new(path).file_name().is_some_and(|n|n.eq_ignore_ascii_case(&p.image))))
        .filter(|p|exe_path(p.id.pid).is_some_and(|p|matches(&p)))
        .map(|p|p.id.pid);
    let one=pids.next()?;
    pids.next().is_none().then_some(one)
}

// Windows event handles can be signaled from any thread. Keep activation's
// event alive even if the async completion arrives after our timeout.
struct Event(HANDLE);
unsafe impl Send for Event{}
unsafe impl Sync for Event{}
impl Event{
    fn new()->windows::core::Result<Self>{unsafe{CreateEventW(None,false,false,None).map(Self)}}
}
impl Drop for Event{fn drop(&mut self){unsafe{let _=CloseHandle(self.0);}}}
#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Done(Arc<Event>);
impl IActivateAudioInterfaceCompletionHandler_Impl for Done_Impl{
    fn ActivateCompleted(&self,_op:windows::core::Ref<IActivateAudioInterfaceAsyncOperation>)->windows::core::Result<()>{
        unsafe{SetEvent(self.0.0)}
    }
}
struct Com;
impl Drop for Com{fn drop(&mut self){unsafe{CoUninitialize()}}}

fn run(pid:u32,state:&State)->Result<(),String>{
    let err=|e:windows::core::Error|e.message();
    unsafe{
        CoInitializeEx(None,COINIT_MULTITHREADED).ok().map_err(err)?;
        let _com=Com;
        if state.stop.load(Ordering::Acquire){return Ok(())}
        let params=AUDIOCLIENT_ACTIVATION_PARAMS{
            ActivationType:AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous:AUDIOCLIENT_ACTIVATION_PARAMS_0{
                ProcessLoopbackParams:AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS{
                    TargetProcessId:pid,ProcessLoopbackMode:PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE
                }
            }
        };
        let mut pv=std::mem::ManuallyDrop::new(PROPVARIANT::default());
        let inner=&mut *pv.Anonymous.Anonymous;
        inner.vt=VT_BLOB;
        inner.Anonymous.blob=BLOB{cbSize:size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,pBlobData:&params as *const _ as *mut u8};
        let done=Arc::new(Event::new().map_err(err)?);
        let handler:IActivateAudioInterfaceCompletionHandler=Done(done.clone()).into();
        let op=ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,&IAudioClient::IID,Some(&*pv as *const PROPVARIANT),&handler).map_err(err)?;
        let start=std::time::Instant::now();
        loop{
            if WaitForSingleObject(done.0,100)==WAIT_OBJECT_0{break}
            if state.stop.load(Ordering::Acquire){return Ok(())}
            if start.elapsed().as_secs()>=5{return Err("Activation timed out".into())}
        }
        if state.stop.load(Ordering::Acquire){return Ok(())}
        let(mut hr,mut unk)=(windows::core::HRESULT(0),None);
        op.GetActivateResult(&mut hr,&mut unk).map_err(err)?;
        hr.ok().map_err(err)?;
        let client:IAudioClient=unk.ok_or("No audio client")?.cast().map_err(err)?;
        let block=CHANNELS*4;
        let fmt=WAVEFORMATEX{wFormatTag:3,nChannels:CHANNELS,nSamplesPerSec:RATE,nAvgBytesPerSec:RATE*block as u32,nBlockAlign:block,wBitsPerSample:32,cbSize:0};
        let flags=AUDCLNT_STREAMFLAGS_LOOPBACK|AUDCLNT_STREAMFLAGS_EVENTCALLBACK|AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED,flags,200_000,0,&fmt,None).map_err(err)?;
        let ready=Event::new().map_err(err)?;
        client.SetEventHandle(ready.0).map_err(err)?;
        let cap:IAudioCaptureClient=client.GetService().map_err(err)?;
        client.Start().map_err(err)?;
        let result=(||->Result<(),String>{
            let mut ring=[0.0;N];let mut at=0usize;
            let mut last=std::time::Instant::now();
            let mut last_packet=last;
            while !state.stop.load(Ordering::Acquire){
                WaitForSingleObject(ready.0,50);
                while cap.GetNextPacketSize().map_err(err)?>0{
                    let(mut data,mut frames,mut flags)=(std::ptr::null_mut(),0u32,0u32);
                    cap.GetBuffer(&mut data,&mut frames,&mut flags,None,None).map_err(err)?;
                    if flags&AUDCLNT_BUFFERFLAGS_SILENT.0 as u32!=0||data.is_null(){
                        for _ in 0..frames{ring[at]=0.0;at=(at+1)%N;}
                    }else{
                        for pair in std::slice::from_raw_parts(data as *const f32,frames as usize*2).chunks_exact(2){
                            let v=(pair[0]+pair[1])*0.5;
                            ring[at]=if v.is_finite(){v}else{0.0};at=(at+1)%N;
                        }
                    }
                    cap.ReleaseBuffer(frames).map_err(err)?;
                    last_packet=std::time::Instant::now();
                    if state.stop.load(Ordering::Acquire){break}
                }
                if last.elapsed().as_millis()>=33{
                    if last_packet.elapsed().as_millis()>150{ring.fill(0.0);}
                    let x=std::array::from_fn(|i|ring[(at+i)%N]);
                    let levels=bands(&x);
                    if let Ok(mut l)=state.levels.lock(){*l=levels;}
                    last=std::time::Instant::now();
                }
            }
            Ok(())
        })();
        let _=client.Stop();
        result
    }
}

// Hann-windowed radix-2 FFT, no new Cargo dependencies or per-frame plans.
// Log-frequency bars use the same 40 Hz–16 kHz, -60 dBFS scale as Cloudtap.
fn bands(samples:&[f32;N])->[f32;BANDS]{
    use std::f32::consts::TAU;
    let mut re=[0.0f32;N];let mut im=[0.0f32;N];
    for (i,&s) in samples.iter().enumerate(){
        let j=i.reverse_bits()>>(usize::BITS-N.trailing_zeros());
        re[j]=s*(0.5-0.5*(TAU*i as f32/N as f32).cos());
    }
    let mut len=2;
    while len<=N{
        let angle=-TAU/len as f32;
        let (si,co)=angle.sin_cos();
        for start in (0..N).step_by(len){
            let(mut wr,mut wi)=(1.0,0.0);
            for j in start..start+len/2{
                let k=j+len/2;
                let tr=wr*re[k]-wi*im[k];let ti=wr*im[k]+wi*re[k];
                re[k]=re[j]-tr;im[k]=im[j]-ti;re[j]+=tr;im[j]+=ti;
                (wr,wi)=(wr*co-wi*si,wr*si+wi*co);
            }
        }
        len*=2;
    }
    let bin=|hz:f32|((hz*N as f32/RATE as f32) as usize).clamp(1,N/2-1);
    std::array::from_fn(|i|{
        let a=bin(40.0*400f32.powf(i as f32/BANDS as f32));
        let b=bin(40.0*400f32.powf((i+1) as f32/BANDS as f32)).max(a+1);
        let power=(a..b).map(|k|re[k]*re[k]+im[k]*im[k]).fold(0.0f32,f32::max);
        ((10.0*(power/(N as f32*N as f32/16.0)+1e-12).log10()+60.0)/60.0).clamp(0.0,1.0)
    })
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn silence_has_no_bars(){assert!(bands(&[0.0;N]).iter().all(|&x|x==0.0));}
    #[test]fn a_tone_has_a_real_frequency_peak(){
        let x=std::array::from_fn(|i|0.5*(std::f32::consts::TAU*1000.0*i as f32/RATE as f32).sin());
        let b=bands(&x);let k=(BANDS as f32*(1000f32/40.0).ln()/400f32.ln()) as usize;
        assert!(b[k]>0.75&&b[0]<0.2&&b[BANDS-1]<0.2);
    }
}
