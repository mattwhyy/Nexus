//! Experimental one-shot local Glimpse Speech dictation. Explicitly
//! provisioned executable/model only; no downloads, daemon or cloud route.
//! The existing SAPI command grammar remains the default.
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Component, Path, PathBuf, Prefix};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows::core::PSTR;
use windows::Win32::Media::Audio::{
    CALLBACK_NULL, HWAVEIN, WAVEFORMATEX, WAVEHDR, WAVE_FORMAT_PCM, WAVE_MAPPER,
    waveInAddBuffer, waveInClose, waveInOpen, waveInPrepareHeader, waveInReset,
    waveInStart, waveInUnprepareHeader,
};

const SAMPLE_RATE:u32=16_000;
pub(super) const RECORD_SECONDS:u64=8;
const RECORD_LIMIT:usize=(SAMPLE_RATE as usize)*2*(RECORD_SECONDS as usize+1);
const HEADER_SIZE:u32=std::mem::size_of::<WAVEHDR>() as u32;
const MAX_REPLY:u64=64*1024;
const INFERENCE_LIMIT:Duration=Duration::from_secs(60);

pub(super) fn requested(cfg:&crate::config::SpeechCfg)->bool{
    cfg.recognition.enabled(!cfg.glimpse_exe.is_empty()||!cfg.glimpse_model.is_empty()||
        std::env::var_os("NEXUS_GLIMPSE_EXE").is_some()||std::env::var_os("NEXUS_GLIMPSE_MODEL").is_some())
}
fn local_path(path:&Path)->bool{
    path.is_absolute() && matches!(path.components().next(),
        Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)))
}
fn installed(var:&str,configured:&str)->Result<PathBuf,String>{
    let path=if configured.is_empty(){PathBuf::from(std::env::var_os(var).ok_or("Configure both local speech paths.")?)}else{PathBuf::from(configured)};
    if !local_path(&path){return Err("Speech paths must be absolute local drive paths.".into())}
    let path=path.canonicalize().map_err(|_|"Local speech file not found.")?;
    if !local_path(&path)||!path.is_file(){return Err("Local speech file not found.".into())}
    Ok(path)
}
pub(super) struct Engine{exe:PathBuf,model:PathBuf,language:Option<String>}
impl Engine{
    pub fn from_cfg(cfg:&crate::config::SpeechCfg)->Result<Self,String>{
        let exe=installed("NEXUS_GLIMPSE_EXE",&cfg.glimpse_exe)?;
        let model=installed("NEXUS_GLIMPSE_MODEL",&cfg.glimpse_model)?;
        if !exe.file_name().and_then(|s|s.to_str()).is_some_and(|s|s.eq_ignore_ascii_case("glimpse-speech.exe")){
            return Err("Select the installed glimpse-speech.exe CLI.".into())
        }
        if !model.extension().and_then(|s|s.to_str()).is_some_and(|s|s.eq_ignore_ascii_case("bin")||s.eq_ignore_ascii_case("gguf")){
            return Err("Select a local .bin or .gguf speech model.".into())
        }
        let legacy=std::env::var("NEXUS_GLIMPSE_LANGUAGE").ok();
        let selected=if cfg.recognition==crate::config::SpeechBackend::Auto&&cfg.glimpse_language=="auto"&&cfg.glimpse_exe.is_empty()&&cfg.glimpse_model.is_empty(){legacy.as_deref()}else{Some(cfg.glimpse_language.as_str())};
        let language=match selected{
            None|Some("")|Some("auto")=>None,
            Some("en")=>Some("en".to_owned()),
            Some("sk")=>Some("sk".to_owned()),
            _=>return Err("Speech language must be auto, en or sk.".into()),
        };
        Ok(Self{exe,model,language})
    }
    pub fn record(&self,stop:&AtomicBool,on_ready:impl FnOnce())->Result<Option<Vec<u8>>,String>{
        record(stop,on_ready)
    }
    pub fn transcribe(&self,pcm:&[u8],id:u64,stop:&AtomicBool)->Result<Option<String>,String>{
        if stop.load(Ordering::Acquire){return Ok(None)}
        let wav=Scratch::new(id,pcm)?;
        let mut cmd=Command::new(&self.exe);
        cmd.arg("transcribe").arg(&wav.path).arg("--model").arg(&self.model)
            .args(["--response-format","json","--engine","whisper"]);
        if let Some(language)=&self.language{cmd.arg("--language").arg(language);}
        // Never start 'serve' or a remote provider; only the one-shot CLI.
        // An explicitly provisioned executable is trusted local software.
        cmd.env_remove("GLIMPSE_SPEECH_API_KEY").env_remove("GLIMPSE_SPEECH_REMOTE_API_KEY")
            .creation_flags(0x08000000).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        let child=cmd.spawn().map_err(|_|"Could not start the local speech engine.")?;
        let mut child=OwnedChild(child);
        let output=child.0.stdout.take().ok_or("Local speech output is unavailable.")?;
        let (send,recv)=mpsc::sync_channel(1);
        std::thread::Builder::new().name("nexus-glimpse-output".into()).spawn(move||{
            let mut data=Vec::new();
            let result=output.take(MAX_REPLY+1).read_to_end(&mut data).map(|_|data);
            let _=send.send(result);
        }).map_err(|_|"Could not read the local speech result.")?;
        let started=Instant::now();
        loop{
            if stop.load(Ordering::Acquire){return Ok(None)}
            if started.elapsed()>=INFERENCE_LIMIT{return Err("Local speech timed out. Try a smaller model.".into())}
            if let Some(status)=child.0.try_wait().map_err(|_|"Local speech engine failed.")?{
                if !status.success(){return Err("Local speech engine failed. Check the model and engine installation.".into())}
                let bytes=recv.recv_timeout(Duration::from_secs(2)).map_err(|_|"No local speech output.")?
                    .map_err(|_|"Could not read the local speech result.")?;
                if stop.load(Ordering::Acquire){return Ok(None)}
                return parse_reply(&bytes).map(Some);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
struct OwnedChild(Child);
impl Drop for OwnedChild{
    fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}
}

// The device keeps raw pointers until a successful unprepare. The buffer
// and header never move while prepared; on an exceptional driver cleanup
// failure, leak the bounded allocation rather than free memory still in use.
struct Capture{
    handle:HWAVEIN,
    header:Option<Box<WAVEHDR>>,
    bytes:Option<Vec<u8>>,
    prepared:bool,
}
impl Capture{
    fn open()->Result<Self,String>{
        let mut handle=HWAVEIN::default();
        let fmt=WAVEFORMATEX{
            wFormatTag:WAVE_FORMAT_PCM as u16,nChannels:1,nSamplesPerSec:SAMPLE_RATE,
            nAvgBytesPerSec:SAMPLE_RATE*2,nBlockAlign:2,wBitsPerSample:16,cbSize:0,
        };
        let rc=unsafe{waveInOpen(Some(&mut handle),WAVE_MAPPER,&fmt,None,None,CALLBACK_NULL)};
        if rc!=0{return Err("Cannot open the default microphone for local dictation.".into())}
        let mut bytes=vec![0u8;RECORD_LIMIT];
        let header=Box::new(WAVEHDR{lpData:PSTR(bytes.as_mut_ptr()),dwBufferLength:bytes.len() as u32,..Default::default()});
        let mut capture=Self{handle,header:Some(header),bytes:Some(bytes),prepared:false};
        let h=capture.header.as_deref_mut().unwrap() as *mut WAVEHDR;
        if unsafe{waveInPrepareHeader(handle,h,HEADER_SIZE)}!=0{return Err("Could not prepare microphone recording.".into())}
        capture.prepared=true;
        if unsafe{waveInAddBuffer(handle,h,HEADER_SIZE)}!=0||unsafe{waveInStart(handle)}!=0{
            return Err("Could not start microphone recording.".into())
        }
        Ok(capture)
    }
    fn finish(&mut self)->Result<Vec<u8>,String>{
        let h=self.header.as_deref_mut().unwrap() as *mut WAVEHDR;
        if unsafe{waveInReset(self.handle)}!=0||
           unsafe{waveInUnprepareHeader(self.handle,h,HEADER_SIZE)}!=0{
            return Err("Could not finish microphone recording.".into())
        }
        self.prepared=false;
        let size=self.header.as_ref().unwrap().dwBytesRecorded as usize;
        let mut bytes=self.bytes.take().unwrap();
        if size>bytes.len()||size%2!=0{return Err("Invalid microphone recording.".into())}
        bytes.truncate(size);
        Ok(bytes)
    }
}
impl Drop for Capture{
    fn drop(&mut self){
        if self.prepared{
            let _=unsafe{waveInReset(self.handle)};
            if let Some(h)=self.header.as_deref_mut(){
                if unsafe{waveInUnprepareHeader(self.handle,h,HEADER_SIZE)}!=0{
                    if let Some(h)=self.header.take(){let _=Box::into_raw(h);}
                    if let Some(b)=self.bytes.take(){std::mem::forget(b);}
                }
            }
        }
        let _=unsafe{waveInClose(self.handle)};
    }
}
fn record(stop:&AtomicBool,on_ready:impl FnOnce())->Result<Option<Vec<u8>>,String>{
    if stop.load(Ordering::Acquire){return Ok(None)}
    let mut capture=Capture::open()?;
    on_ready();
    let start=Instant::now();
    while start.elapsed()<Duration::from_secs(RECORD_SECONDS){
        if stop.load(Ordering::Acquire){return Ok(None)}
        std::thread::sleep(Duration::from_millis(50));
    }
    let bytes=capture.finish()?;
    drop(capture);
    if stop.load(Ordering::Acquire){return Ok(None)}
    // Silence should not be passed to a model that might hallucinate text.
    if bytes.len()<(SAMPLE_RATE as usize)/2||
       !bytes.chunks_exact(2).any(|s|i16::from_le_bytes([s[0],s[1]]).unsigned_abs()>=128){
        return Err("No clear microphone input was recorded.".into())
    }
    Ok(Some(bytes))
}
fn wav_header(len:usize)->Option<Vec<u8>>{
    if len==0||len>RECORD_LIMIT||len%2!=0{return None}
    let n=u32::try_from(len).ok()?;
    let mut v=Vec::with_capacity(44);
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36+n).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    v.extend_from_slice(&(SAMPLE_RATE*2).to_le_bytes());
    v.extend_from_slice(&2u16.to_le_bytes());
    v.extend_from_slice(&16u16.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&n.to_le_bytes());
    Some(v)
}
struct Scratch{path:PathBuf}
impl Scratch{
    fn new(id:u64,pcm:&[u8])->Result<Self,String>{
        let header=wav_header(pcm.len()).ok_or("Invalid microphone audio.")?;
        let dir=crate::config::data_dir().join("speech").join("scratch");
        std::fs::create_dir_all(&dir).map_err(|_|"Cannot create the local speech scratch directory.")?;
        let path=dir.join(format!("voice-{}-{id}.wav",std::process::id()));
        let mut f=std::fs::OpenOptions::new().write(true).create_new(true).open(&path)
            .map_err(|_|"Cannot create the temporary microphone recording.")?;
        let scratch=Self{path};
        let result=f.write_all(&header).and_then(|_|f.write_all(pcm));
        drop(f);
        result.map_err(|_|"Cannot write the temporary microphone recording.")?;
        Ok(scratch)
    }
}
impl Drop for Scratch{
    fn drop(&mut self){let _=std::fs::remove_file(&self.path);}
}
fn parse_reply(bytes:&[u8])->Result<String,String>{
    if bytes.len() as u64>MAX_REPLY{return Err("Local speech output is too large.".into())}
    let v:serde_json::Value=serde_json::from_slice(bytes).map_err(|_|"Invalid local speech output.")?;
    let text=v["text"].as_str().ok_or("No local speech text.")?.trim();
    if text.is_empty()||text.len()>4000||text.chars().any(|c|c.is_control()&&!c.is_whitespace()){
        return Err("No usable local speech text.".into())
    }
    Ok(text.to_owned())
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn local_paths_reject_relative_and_unc(){
        assert!(local_path(Path::new(r"C:\Models\model.bin")));
        assert!(!local_path(Path::new(r"\\server\share\model.bin")));
        assert!(!local_path(Path::new(r"models\model.bin")));
    }
    #[test]fn wav_header_is_mono_pcm_and_bounded(){
        let h=wav_header(32000).unwrap();
        assert_eq!(h.len(),44);
        assert_eq!(&h[..4],b"RIFF");
        assert_eq!(u32::from_le_bytes(h[24..28].try_into().unwrap()),16000);
        assert_eq!(u32::from_le_bytes(h[40..44].try_into().unwrap()),32000);
        assert!(wav_header(3).is_none());
        assert!(wav_header(RECORD_LIMIT+2).is_none());
    }
    #[test]fn only_bounded_nonempty_transcripts_become_drafts(){
        assert_eq!(parse_reply(br#"{"text":"  hello world  "}"#).unwrap(),"hello world");
        assert!(parse_reply(br#"{"text":""}"#).is_err());
        assert!(parse_reply(br#"{"text":"bad\u0000text"}"#).is_err());
        assert!(parse_reply(br#"{"error":"unavailable"}"#).is_err());
        assert!(parse_reply(&vec![0;(MAX_REPLY+1) as usize]).is_err());
    }
}
