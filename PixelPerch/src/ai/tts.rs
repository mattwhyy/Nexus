//! Optional local neural speech through a user-provisioned Piper CLI.
//! Explicit setup may install a local voice in the data directory. No persistent
//! service, network request during synthesis, or model bundled with Nexus.
use std::io::{Read,Write};
use std::os::windows::process::CommandExt;
use std::path::{Component,Path,PathBuf,Prefix};
use std::process::{Child,Command,Stdio};
use std::sync::atomic::{AtomicBool,AtomicU64,Ordering};
use std::time::{Duration,Instant,SystemTime,UNIX_EPOCH};
use windows::core::PSTR;
use windows::Win32::Media::Audio::{CALLBACK_NULL,HWAVEOUT,WAVEFORMATEX,WAVEHDR,WAVE_FORMAT_PCM,WAVE_MAPPER,WHDR_DONE,waveOutOpen,waveOutPrepareHeader,waveOutWrite,waveOutReset,waveOutUnprepareHeader,waveOutClose};

const MAX_WAV:usize=4*1024*1024;
const MAX_MODEL:u64=200*1024*1024;
const MAX_CONFIG:u64=1024*1024;
const SYNTH_TIMEOUT:Duration=Duration::from_secs(20);
const MAX_SECONDS:u32=20;
const HEADER:u32=std::mem::size_of::<WAVEHDR>()as u32;
static NEXT:AtomicU64=AtomicU64::new(1);

fn managed_root()->PathBuf{crate::config::data_dir().join("speech").join("piper")}
fn managed_paths()->(PathBuf,PathBuf){
    let root=managed_root();
    (root.join("engine").join("piper.exe"),root.join("voice").join("en_US-lessac-medium.onnx"))
}
pub(crate) fn managed_ready()->bool{
    let (exe,model)=managed_paths();
    exe.is_file()&&model.is_file()&&config_file(&model).is_file()
}
pub(super) fn requested(cfg:&crate::config::SpeechCfg)->bool{
    cfg.replies.enabled(!cfg.piper_exe.is_empty()||!cfg.piper_model.is_empty()||
        std::env::var_os("NEXUS_PIPER_EXE").is_some()||std::env::var_os("NEXUS_PIPER_MODEL").is_some()||managed_ready())
}
pub(crate) fn install_voice()->Result<(),String>{
    let exe=std::env::current_exe().map_err(|_|"Cannot locate Nexus.")?;
    let script=exe.parent().ok_or("Cannot locate Nexus.")?.join("assistant").join("Install-NeuralVoice.ps1");
    if !script.is_file(){return Err("Voice setup script is missing. Update Nexus first.".into())}
    let ps=crate::controls::system::system32(r"WindowsPowerShell\v1.0\powershell.exe").ok_or("PowerShell unavailable.")?;
    Command::new(ps).args(["-NoProfile","-ExecutionPolicy","Bypass","-File"]).arg(script)
        .arg("-DataDir").arg(crate::config::data_dir())
        .creation_flags(0x00000010) // CREATE_NEW_CONSOLE: show confirmation and progress.
        .spawn().map_err(|_|"Could not open voice setup.".to_string())?;
    Ok(())
}
fn local(path:&Path)->bool{
    path.is_absolute()&&matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)))
}
fn installed(var:&str,configured:&str,managed:PathBuf)->Result<PathBuf,String>{
    let p=if configured.is_empty(){std::env::var_os(var).map(PathBuf::from).unwrap_or(managed)}else{PathBuf::from(configured)};
    if !local(&p){return Err("Speech paths must be local absolute paths.".into())}
    let p=p.canonicalize().map_err(|_|"Local speech file not found.")?;
    if !local(&p)||!p.is_file(){return Err("Local speech file not found.".into())}
    Ok(p)
}
fn config_file(model:&Path)->PathBuf{
    let mut name=model.as_os_str().to_os_string();name.push(".json");PathBuf::from(name)
}
fn config_ok(bytes:&[u8])->bool{
    let Ok(v)=serde_json::from_slice::<serde_json::Value>(bytes)else{return false};
    // espeak models have no additional remote phonemizer assets.
    v["phoneme_type"].as_str()==Some("espeak")&&v["audio"]["sample_rate"].as_u64().is_some_and(|r|(8000..=48000).contains(&r))
}
struct Engine{exe:PathBuf,model:PathBuf}
impl Engine{
    fn from_cfg(cfg:&crate::config::SpeechCfg)->Result<Self,String>{
        let (default_exe,default_model)=managed_paths();
        let exe=installed("NEXUS_PIPER_EXE",&cfg.piper_exe,default_exe)?;
        let model=installed("NEXUS_PIPER_MODEL",&cfg.piper_model,default_model)?;
        if !exe.file_name().and_then(|v|v.to_str()).is_some_and(|v|v.eq_ignore_ascii_case("piper.exe")){
            return Err("Select the installed piper.exe CLI.".into())
        }
        if !model.extension().and_then(|v|v.to_str()).is_some_and(|v|v.eq_ignore_ascii_case("onnx"))||
            model.metadata().map_or(true,|m|m.len()==0||m.len()>MAX_MODEL){
            return Err("Select a local Piper ONNX voice below 200 MiB.".into())
        }
        let config=config_file(&model).canonicalize().map_err(|_|"The Piper voice JSON config is missing.")?;
        if !local(&config)||!config.is_file(){return Err("Invalid voice config path.".into())}
        let mut bytes=Vec::new();
        std::fs::File::open(config).and_then(|f|f.take(MAX_CONFIG+1).read_to_end(&mut bytes)).map_err(|_|"Cannot read the voice config.")?;
        if bytes.len()as u64>MAX_CONFIG||!config_ok(&bytes){return Err("Use a supported local espeak Piper voice.".into())}
        Ok(Self{exe,model})
    }
}
struct Scratch{dir:PathBuf,path:PathBuf}
impl Scratch{
    fn new()->Result<Self,String>{
        let root=crate::config::data_dir().join("speech").join("tts");
        std::fs::create_dir_all(&root).map_err(|_|"Cannot create speech scratch directory.")?;
        let now=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let dir=root.join(format!("reply-{}-{now}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
        std::fs::create_dir(&dir).map_err(|_|"Cannot create temporary speech directory.")?;
        let path=dir.join("reply.wav");
        Ok(Self{dir,path})
    }
}
impl Drop for Scratch{fn drop(&mut self){let _=std::fs::remove_file(&self.path);let _=std::fs::remove_dir(&self.dir);}}
struct Owned(Child);
impl Drop for Owned{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}

#[derive(Debug)]
struct Pcm{rate:u32,data:Vec<u8>}
fn parse_wav(bytes:&[u8])->Option<Pcm>{
    if bytes.len()<44||bytes.len()>MAX_WAV||bytes.get(..4)?!=b"RIFF"||bytes.get(8..12)?!=b"WAVE"{return None}
    let u16at=|s:&[u8],i:usize|Some(u16::from_le_bytes(s.get(i..i+2)?.try_into().ok()?));
    let u32at=|s:&[u8],i:usize|Some(u32::from_le_bytes(s.get(i..i+4)?.try_into().ok()?));
    let end=(u32at(bytes,4)?as usize).checked_add(8)?;
    if end!=bytes.len(){return None}
    let mut i=12usize;let mut rate=None;let mut data=None;
    while i.checked_add(8)?<=end{
        let tag=bytes.get(i..i+4)?;
        let n=u32at(bytes,i+4)?as usize;
        let start=i+8;let next=start.checked_add(n)?;
        let chunk=bytes.get(start..next)?;
        if tag==b"fmt "{
            if rate.is_some()||n<16||u16at(chunk,0)?!=1||u16at(chunk,2)?!=1||u16at(chunk,12)?!=2||u16at(chunk,14)?!=16{return None}
            let hz=u32at(chunk,4)?;
            if !(8000..=48000).contains(&hz)||u32at(chunk,8)?!=hz*2{return None}
            rate=Some(hz);
        }else if tag==b"data"{
            if data.is_some()||n==0||n%2!=0{return None}
            data=Some(chunk);
        }
        i=next.checked_add(n%2)?;
    }
    let rate=rate?;let data=data?;
    if i!=end||data.len()>rate as usize*2*MAX_SECONDS as usize{return None}
    Some(Pcm{rate,data:data.to_vec()})
}
struct Output{handle:HWAVEOUT,header:Option<Box<WAVEHDR>>,data:Option<Vec<u8>>,prepared:bool}
impl Drop for Output{
    fn drop(&mut self){
        if self.prepared{
            let _=unsafe{waveOutReset(self.handle)};
            if let Some(h)=self.header.as_deref_mut(){
                if unsafe{waveOutUnprepareHeader(self.handle,h,HEADER)}!=0{
                    // If the driver still owns the buffers, do not free them.
                    if let Some(h)=self.header.take(){let _=Box::into_raw(h);}
                    if let Some(d)=self.data.take(){std::mem::forget(d);}
                }
            }
        }
        let _=unsafe{waveOutClose(self.handle)};
    }
}
fn play(mut pcm:Pcm,stop:&AtomicBool)->Result<(),String>{
    if stop.load(Ordering::Acquire){return Ok(())}
    let format=WAVEFORMATEX{wFormatTag:WAVE_FORMAT_PCM as u16,nChannels:1,nSamplesPerSec:pcm.rate,nAvgBytesPerSec:pcm.rate*2,nBlockAlign:2,wBitsPerSample:16,cbSize:0};
    let mut handle=HWAVEOUT::default();
    if unsafe{waveOutOpen(Some(&mut handle),WAVE_MAPPER,&format,None,None,CALLBACK_NULL)}!=0{return Err("Cannot open the speech playback device.".into())}
    let header=Box::new(WAVEHDR{lpData:PSTR(pcm.data.as_mut_ptr()),dwBufferLength:pcm.data.len()as u32,..Default::default()});
    let duration=Duration::from_secs_f64(pcm.data.len()as f64/(pcm.rate as f64*2.0))+Duration::from_secs(2);
    let mut out=Output{handle,header:Some(header),data:Some(pcm.data),prepared:false};
    let h=out.header.as_deref_mut().unwrap()as *mut WAVEHDR;
    if unsafe{waveOutPrepareHeader(handle,h,HEADER)}!=0{return Err("Cannot prepare speech playback.".into())}
    out.prepared=true;
    if stop.load(Ordering::Acquire){return Ok(())}
    if unsafe{waveOutWrite(handle,h,HEADER)}!=0{return Err("Cannot play synthesized speech.".into())}
    let start=Instant::now();
    loop{
        if stop.load(Ordering::Acquire){return Ok(())}
        if unsafe{std::ptr::read_volatile(std::ptr::addr_of!((*h).dwFlags))}&WHDR_DONE!=0{return Ok(())}
        if start.elapsed()>duration{return Err("Speech playback timed out.".into())}
        std::thread::sleep(Duration::from_millis(40));
    }
}
/// True when the configured backend has handled the reply (including cancel).
/// The caller may use SAPI only for synthesis failures before playback begins.
pub(super) fn speak(text:&str,stop:&AtomicBool,cfg:&crate::config::SpeechCfg)->Result<(),String>{
    if stop.load(Ordering::Acquire){return Ok(())}
    let engine=Engine::from_cfg(cfg)?;
    let scratch=Scratch::new()?;
    let work=engine.exe.parent().ok_or("Invalid Piper directory.")?.to_owned();
    let mut child=Owned(Command::new(engine.exe).current_dir(work).arg("-m").arg(engine.model).arg("-f").arg(&scratch.path)
        .creation_flags(0x08000000).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().map_err(|_|"Cannot start local Piper.")?);
    let mut input=child.0.stdin.take().ok_or("Piper input is unavailable.")?;
    writeln!(input,"{text}").map_err(|_|"Cannot send speech text to Piper.")?;
    drop(input);
    let start=Instant::now();
    loop{
        if stop.load(Ordering::Acquire){return Ok(())}
        if start.elapsed()>SYNTH_TIMEOUT{return Err("Local speech synthesis timed out.".into())}
        if let Some(status)=child.0.try_wait().map_err(|_|"Local speech synthesis failed.")?{
            if !status.success(){return Err("Piper could not synthesize this reply.".into())}
            break
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut bytes=Vec::new();
    std::fs::File::open(&scratch.path).and_then(|f|f.take(MAX_WAV as u64+1).read_to_end(&mut bytes))
        .map_err(|_|"Cannot read synthesized audio.")?;
    let pcm=parse_wav(&bytes).ok_or("Invalid or oversized speech audio.")?;
    drop(scratch);
    // Do not replay a partly spoken answer using the fallback.
    if let Err(e)=play(pcm,stop){crate::log::debug(&format!("Local speech playback: {e}"));}
    Ok(())
}
#[cfg(test)]
mod tests{
    use super::*;
    fn wav()->Vec<u8>{
        let mut w=b"RIFF".to_vec();w.extend_from_slice(&40u32.to_le_bytes());w.extend_from_slice(b"WAVEfmt ");
        w.extend_from_slice(&16u32.to_le_bytes());
        w.extend_from_slice(&1u16.to_le_bytes());w.extend_from_slice(&1u16.to_le_bytes());
        w.extend_from_slice(&22050u32.to_le_bytes());w.extend_from_slice(&44100u32.to_le_bytes());
        w.extend_from_slice(&2u16.to_le_bytes());w.extend_from_slice(&16u16.to_le_bytes());
        w.extend_from_slice(b"data");w.extend_from_slice(&4u32.to_le_bytes());w.extend_from_slice(&[0,0,1,0]);w
    }
    #[test]fn accepts_only_bounded_mono_pcm(){
        let w=wav();let p=parse_wav(&w).unwrap();
        assert_eq!(p.rate,22050);assert_eq!(p.data,[0,0,1,0]);
        let mut bad=w.clone();bad[22]=2;assert!(parse_wav(&bad).is_none());
        let mut bad=w.clone();bad[40]=255;assert!(parse_wav(&bad).is_none());
        assert!(parse_wav(&w[..43]).is_none());
    }
    #[test]fn restricts_local_voice_config(){
        assert!(config_ok(br#"{"phoneme_type":"espeak","audio":{"sample_rate":22050}}"#));
        assert!(!config_ok(br#"{"phoneme_type":"text","audio":{"sample_rate":22050}}"#));
        assert!(!config_ok(br#"{"phoneme_type":"espeak","audio":{"sample_rate":999999}}"#));
        assert!(!local(Path::new(r"\\server\share\piper.exe")));
        assert!(!local(Path::new("piper.exe")));
    }
}
