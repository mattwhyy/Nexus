//! Windows SAPI command recognition. No audio leaves Windows, no model
//! download, and no microphone access until opt-in. Dictation is a separate,
//! explicit draft-only mode; the wake grammar never enables dictation.
//! The .NET Framework System.Speech host is an invisible, owned helper;
//! it exits when disabled or when the Nexus process dies.
use std::collections::BTreeMap;
use std::io::{BufRead,BufReader,Write};
use std::os::windows::process::CommandExt;
use std::process::{Child,Command,Stdio};
use std::sync::{Arc,atomic::{AtomicBool,AtomicU64,Ordering},mpsc};
use std::time::{Duration,Instant};
use crate::events::{AppEvent,EventSender};

static NEXT:AtomicU64=AtomicU64::new(1);
static ACTIVE:AtomicU64=AtomicU64::new(0);
static MIC:std::sync::Mutex<()>=std::sync::Mutex::new(());
pub fn current(id:u64)->bool{ACTIVE.load(Ordering::Acquire)==id}
const CONFIDENCE:f64=0.72;
const MAX_APPS:usize=250;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Mode { Once, Wake, Dictate }
#[derive(Debug)]
pub enum Notice { Ready, LocalRecording, Transcribing, Wake, WakeExpired, Command{heard:String,command:String}, Draft(String), Spoken, Ended(String) }

pub struct Session { pub id:u64, pub mode:Mode, stop:Arc<AtomicBool>, speaking:Arc<AtomicBool> }
impl Drop for Session { fn drop(&mut self){self.stop.store(true,Ordering::Release);let _=ACTIVE.compare_exchange(self.id,0,Ordering::AcqRel,Ordering::Acquire);} }

const HOST:&str=r#"
$ErrorActionPreference='Stop'
[Console]::InputEncoding=[Text.UTF8Encoding]::new($false)
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
$engine=$null
function Emit($message) {
    [Console]::WriteLine(($message | ConvertTo-Json -Compress))
    [Console]::Out.Flush()
}
try {
    $request=[Console]::ReadLine() | ConvertFrom-Json
    $parent=[Diagnostics.Process]::GetProcessById([int]$request.parent)
    Add-Type -AssemblyName System.Speech
    $engines=@([System.Speech.Recognition.SpeechRecognitionEngine]::InstalledRecognizers())
    $info=$engines | Where-Object {$_.Culture.Name -eq 'en-US'} | Select-Object -First 1
    if (-not $info) {$info=$engines | Where-Object {$_.Culture.TwoLetterISOLanguageName -eq 'en'} | Select-Object -First 1}
    if (-not $info) {Emit @{error='Install an English Windows speech recognition language in Settings.'};exit 2}
    $engine=[System.Speech.Recognition.SpeechRecognitionEngine]::new($info)
    if ($request.dictate) {
        $engine.LoadGrammar([System.Speech.Recognition.DictationGrammar]::new())
    } else {
        $choices=[System.Speech.Recognition.Choices]::new()
        $choices.Add([string[]]$request.phrases)
        $builder=[System.Speech.Recognition.GrammarBuilder]::new()
        $builder.Culture=$info.Culture
        $builder.Append($choices)
        $engine.LoadGrammar([System.Speech.Recognition.Grammar]::new($builder))
        # Compositional grammar, not tens of millions of expanded phrases.
        $numbers=[System.Speech.Recognition.Choices]::new()
        $numbers.Add([string[]]$request.numbers)
        $operators=[System.Speech.Recognition.Choices]::new()
        $operators.Add([string[]]@('plus','minus','times','divided by','percent of'))
        $prefix=[System.Speech.Recognition.Choices]::new()
        $prefix.Add([string[]]@('what is','calculate'))
        $math=[System.Speech.Recognition.GrammarBuilder]::new()
        $math.Culture=$info.Culture
        if ($request.wake) {$math.Append('hey nexus')}
        $math.Append($prefix)
        $math.Append($numbers)
        $math.Append($operators)
        $math.Append($numbers)
        $engine.LoadGrammar([System.Speech.Recognition.Grammar]::new($math))
        if ($request.wake) {
            $bare=[System.Speech.Recognition.GrammarBuilder]::new()
            $bare.Culture=$info.Culture
            $bare.Append($prefix)
            $bare.Append($numbers)
            $bare.Append($operators)
            $bare.Append($numbers)
            $engine.LoadGrammar([System.Speech.Recognition.Grammar]::new($bare))
        }
    }
    $engine.BabbleTimeout=[TimeSpan]::FromSeconds(2)
    $engine.EndSilenceTimeout=[TimeSpan]::FromMilliseconds(350)
    $engine.EndSilenceTimeoutAmbiguous=[TimeSpan]::FromMilliseconds(550)
    $engine.SetInputToDefaultAudioDevice()
    Emit @{ready=$true}
    $clock=[Diagnostics.Stopwatch]::StartNew()
    while (-not $parent.HasExited -and ($request.wake -or $clock.Elapsed.TotalSeconds -lt 12)) {
        $recognized=$engine.Recognize([TimeSpan]::FromMilliseconds(2500))
        if ($recognized -and $recognized.Confidence -ge 0.72) {
            Emit @{text=$recognized.Text;confidence=$recognized.Confidence}
            if (-not $request.wake) {break}
        }
    }
} catch {
    Emit @{error='Windows speech recognition is unavailable. Check microphone privacy, the default input and installed speech language.'}
    exit 1
} finally {
    if ($engine) {$engine.Dispose()}
}
"#;

fn number(n:u16)->String{
    const SMALL:[&str;20]=["zero","one","two","three","four","five","six","seven","eight","nine","ten","eleven","twelve","thirteen","fourteen","fifteen","sixteen","seventeen","eighteen","nineteen"];
    const TENS:[&str;10]=["","","twenty","thirty","forty","fifty","sixty","seventy","eighty","ninety"];
    match n{0..=19=>SMALL[n as usize].into(),100..=999 if n%100==0=>format!("{} hundred",SMALL[(n/100) as usize]),100..=999=>format!("{} hundred {}",SMALL[(n/100) as usize],number(n%100)),1000=>"one thousand".into(),20..=99 if n%10==0=>TENS[(n/10)as usize].into(),20..=99=>format!("{} {}",TENS[(n/10)as usize],SMALL[(n%10)as usize]),_=>n.to_string()}
}
fn spoken_number(text:&str)->Option<u16>{
    let s=text.trim();
    if let Ok(n)=s.parse::<u16>(){return (n<=1000).then_some(n)}
    let s=s.replace(" and "," ");
    static NUMBERS:std::sync::LazyLock<BTreeMap<String,u16>>=std::sync::LazyLock::new(||(0..=1000).map(|n|(number(n),n)).collect());
    NUMBERS.get(&s).copied()
}
fn spoken_math(text:&str,mode:Mode)->Option<String>{
    let s=super::actions::app_key(text);
    let s=if mode==Mode::Wake{s.strip_prefix("hey nexus ")?}else{s.as_str()};
    let s=s.strip_prefix("what is ").or_else(||s.strip_prefix("calculate "))?;
    for (spoken,op) in [(" plus ","+"),(" minus ","-"),(" times ","*"),(" divided by ","/"),(" percent of ","% of ")]{
        if let Some((a,b))=s.split_once(spoken){
            let cmd=format!("calculate {}{op}{}",spoken_number(a)?,spoken_number(b)?);
            return super::actions::offline_quick(&cmd).is_some().then_some(cmd)
        }
    }
    None
}
fn spoken_control(text:&str,mode:Mode)->Option<String>{
    let s=super::actions::app_key(text);
    let s=if mode==Mode::Wake{s.strip_prefix("hey nexus ")?}else{s.as_str()};
    if let Some(v)=s.strip_prefix("set volume to ").and_then(|v|spoken_number(v.strip_suffix(" percent").unwrap_or(v))){
        return (v<=100).then(||format!("set volume to {v}%"))
    }
    let n=if let Some(v)=s.strip_prefix("set a timer for "){
        v.strip_suffix(" minutes").or_else(||v.strip_suffix(" minute"))
    }else if let Some(v)=s.strip_prefix("set a "){v.strip_suffix(" minute timer")}else{None};
    let n=spoken_number(n?)?;
    (1..=60).contains(&n).then(||format!("set a timer for {n} {}",if n==1{"minute"}else{"minutes"}))
}
fn grammar(apps:&[(String,String)],mode:Mode)->BTreeMap<String,String>{
    let mut phrases=BTreeMap::new();
    let mut add=|spoken:&str,command:&str|{
        let spoken=super::actions::app_key(spoken);
        let spoken=if mode==Mode::Wake{format!("hey nexus {spoken}")}else{spoken};
        // Explicit commands and aliases take precedence over generated app names.
        phrases.entry(spoken).or_insert_with(||command.to_string());
    };
    for (spoken,command) in [
        ("turn on voice replies","turn on voice replies"),("turn off voice replies","turn off voice replies"),("what can you do","what can you do"),("show commands","what can you do"),("dictate a question","dictate a question"),("open cloudtap","open Cloudtap"),("open cloud tap","open Cloudtap"),("open cloutap","open Cloudtap"),
        ("open nvidia","open Nvidia GeForce"),("open nvidia app","open Nvidia GeForce"),("open nvidia geforce","open Nvidia GeForce"),("open geforce","open Nvidia GeForce"),
        ("play music","play music"),("resume music","play music"),("pause music","pause music"),
        ("next song","next song"),("next track","next song"),("previous song","previous song"),
        ("previous track","previous song"),
        ("like this song","like this song"),("like this track","like this song"),
        ("turn on lyrics","turn on lyrics"),("show lyrics","turn on lyrics"),
        ("turn off lyrics","turn off lyrics"),("hide lyrics","turn off lyrics"),
        ("open desktop folder","open desktop folder"),
        ("open downloads","open downloads"),("open downloads folder","open downloads"),
        ("open documents","open documents"),("open documents folder","open documents"),
        ("open pictures","open pictures"),("open pictures folder","open pictures"),
        ("open music folder","open music folder"),("open videos folder","open videos folder"),
        ("open home folder","open home folder"),
    ] {add(spoken,command)}
    for &command in super::actions::QUICK_CANONICAL{add(command,command);}
    for &(alias,command) in super::actions::QUICK_ALIASES{add(alias,command);}
    for (name,_) in apps.iter().take(MAX_APPS){
        let key=super::actions::app_key(name);
        if key.is_empty()||key.len()>80||!key.chars().all(|c|c.is_ascii_alphanumeric()||c==' '){continue}
        add(&format!("open {key}"),&format!("open {name}"));
        add(&format!("launch {key}"),&format!("open {name}"));
        add(&format!("start {key}"),&format!("open {name}"));
        // Keep launch targets in the existing installed-app resolver.
    }
    for n in 0..=100{
        let text=number(n);
        add(&format!("set volume to {text} percent"),&format!("set volume to {n}%"));
        if n>0&&n<=60{
            let unit=if n==1{"minute"}else{"minutes"};
            add(&format!("set a timer for {text} {unit}"),&format!("set a timer for {n} {unit}"));
            add(&format!("set a {text} minute timer"),&format!("set a timer for {n} {unit}"));
        }
    }
    phrases
}
fn app_names()->Vec<(String,String)>{
    use windows::Win32::System::Com::{CoInitializeEx,CoUninitialize,COINIT_APARTMENTTHREADED};
    if unsafe{CoInitializeEx(None,COINIT_APARTMENTTHREADED)}.is_err(){return Vec::new()}
    let apps=crate::search::shell::app_list();
    unsafe{CoUninitialize()};
    apps
}
fn emit(tx:&EventSender,id:u64,notice:Notice){tx.send(AppEvent::AssistantVoice{id,notice})}
pub fn start(mode:Mode,tx:EventSender,cfg:crate::config::SpeechCfg)->Result<Session,String>{
    let id=NEXT.fetch_add(1,Ordering::Relaxed);
    let stop=Arc::new(AtomicBool::new(false));let cancel=stop.clone();
    let speaking=Arc::new(AtomicBool::new(false));let feedback=speaking.clone();
    ACTIVE.store(id,Ordering::Release);
    if std::thread::Builder::new().name("nexus-voice".into()).spawn(move||{
        let outcome=run(mode,id,&tx,&cancel,&feedback,&cfg);
        if !cancel.load(Ordering::Acquire){
            emit(&tx,id,Notice::Ended(outcome.err().unwrap_or_else(||"Voice listening ended.".into())));
        }
    }).is_err(){
        let _=ACTIVE.compare_exchange(id,0,Ordering::AcqRel,Ordering::Acquire);
        return Err("Could not start speech recognition.".into())
    }
    Ok(Session{id,mode,stop,speaking})
}
struct OwnedChild(Child);
impl Drop for OwnedChild{
    fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}
}
fn run(mode:Mode,id:u64,tx:&EventSender,stop:&AtomicBool,speaking:&AtomicBool,cfg:&crate::config::SpeechCfg)->Result<(),String>{
    // A previous wake session may still be releasing the microphone.
    // Wait only on the worker; never start two recording engines together.
    let waiting=Instant::now();
    let _mic=loop{
        if stop.load(Ordering::Acquire){return Ok(())}
        match MIC.try_lock(){
            Ok(guard)=>break guard,
            Err(std::sync::TryLockError::Poisoned(e))=>break e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock)=>{
                if waiting.elapsed()>=Duration::from_secs(3){return Err("The previous voice session has not stopped.".into())}
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    };
    if mode==Mode::Dictate&&super::glimpse::requested(cfg){
        let engine=super::glimpse::Engine::from_cfg(cfg)?;
        let Some(pcm)=engine.record(stop,||emit(tx,id,Notice::LocalRecording))?else{return Ok(())};
        emit(tx,id,Notice::Transcribing);
        if let Some(text)=engine.transcribe(&pcm,id,stop)?{
            if !stop.load(Ordering::Acquire){emit(tx,id,Notice::Draft(text));}
        }
        return Ok(())
    }
    let apps=if mode==Mode::Dictate{Vec::new()}else{app_names()};
    let phrases=if mode==Mode::Dictate{BTreeMap::new()}else{grammar(&apps,mode)};
    let bare=if mode==Mode::Wake{grammar(&apps,Mode::Once)}else{BTreeMap::new()};
    if stop.load(Ordering::Acquire){return Ok(())}
    let ps=crate::controls::system::system32(r"WindowsPowerShell\v1.0\powershell.exe").ok_or("Windows speech host not found.")?;
    // Pass only the fixed program as EncodedCommand; dynamic phrases are JSON data over stdin.
    let utf16:Vec<u8>=HOST.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let encoded=super::bridge::image_url(&utf16);
    let encoded=encoded.strip_prefix("data:image/png;base64,").ok_or("Could not encode speech host.")?;
    let child=Command::new(ps).args(["-NoLogo","-NoProfile","-NonInteractive","-EncodedCommand",encoded])
        .creation_flags(0x08000000).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().map_err(|_|"Could not start the Windows speech host.")?;
    let mut child=OwnedChild(child);
    let mut input=child.0.stdin.take().ok_or("Speech input channel unavailable.")?;
    let output=child.0.stdout.take().ok_or("Speech output channel unavailable.")?;
    let mut keys:Vec<_>=phrases.keys().cloned().chain(bare.keys().cloned()).collect();
    if mode==Mode::Wake{keys.push("hey nexus".into());}
    keys.sort();keys.dedup();
    let numbers:Vec<_>=if mode==Mode::Dictate{Vec::new()}else{(0..=1000).map(number).collect()};
    let request=serde_json::json!({"parent":std::process::id(),"wake":mode==Mode::Wake,"dictate":mode==Mode::Dictate,"phrases":keys,"numbers":numbers});
    writeln!(input,"{request}").map_err(|_|"Could not configure Windows speech recognition.")?;
    drop(input);
    let (sender,receiver)=mpsc::channel();
    std::thread::Builder::new().name("nexus-voice-reader".into()).spawn(move||{
        for line in BufReader::new(output).lines(){
            let Ok(line)=line else{break};
            if line.len()>4096||sender.send(line).is_err(){break}
        }
    }).map_err(|_|"Could not read Windows speech recognition.")?;
    let started=Instant::now();let mut ready=false;let mut last=None::<Instant>;let mut armed=None::<Instant>;
    loop{
        if armed.is_some_and(|until|Instant::now()>=until){armed=None;emit(tx,id,Notice::WakeExpired);}
        if stop.load(Ordering::Acquire){return Ok(())}
        match receiver.recv_timeout(Duration::from_millis(100)){
            Ok(line)=>{
                let Ok(v)=serde_json::from_str::<serde_json::Value>(&line)else{continue};
                if let Some(error)=v["error"].as_str(){return Err(error.to_string())}
                if v["ready"]==true{ready=true;emit(tx,id,Notice::Ready);continue}
                if v["confidence"].as_f64().is_some_and(|c|c>=CONFIDENCE)
                    && let Some(text)=v["text"].as_str()
                    && text.len()<=4000
                    && last.is_none_or(|t|t.elapsed()>Duration::from_millis(1200))
                    && !stop.load(Ordering::Acquire)
                    && !speaking.load(Ordering::Acquire)
                {
                    if mode==Mode::Dictate{
                        let text=text.trim();
                        if !text.is_empty(){emit(tx,id,Notice::Draft(text.to_owned()));return Ok(())}
                    }else if mode==Mode::Wake&&super::actions::app_key(text)=="hey nexus"{
                        armed=Some(Instant::now()+Duration::from_secs(8));emit(tx,id,Notice::Wake);
                    }else if let Some(command)=phrases.get(&super::actions::app_key(text)).cloned().or_else(||spoken_math(text,mode)).or_else(||spoken_control(text,mode))
                        .or_else(||armed.filter(|until|Instant::now()<*until).and_then(|_|bare.get(&super::actions::app_key(text)).cloned().or_else(||spoken_math(text,Mode::Once)).or_else(||spoken_control(text,Mode::Once)))){
                        // Display recognizer text, not the normalized action.
                        // Preserve the words it actually returned, including
                        // articles and synonyms; remove only the wake prefix.
                        let heard=text.trim();
                        let heard=heard.get(..9).filter(|p|p.eq_ignore_ascii_case("hey nexus"))
                            .and_then(|_|heard.get(9..)).map(|s|s.trim_start_matches(|c:char|c.is_whitespace()||matches!(c,','|':'))).unwrap_or(heard).to_owned();
                        armed=None;last=Some(Instant::now());emit(tx,id,Notice::Command{heard,command});
                        if mode==Mode::Once{return Ok(())}
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected)=>return if ready{Ok(())}else{Err("Windows speech recognition did not start.".into())},
            Err(mpsc::RecvTimeoutError::Timeout)=>{}
        }
        if !ready&&started.elapsed()>Duration::from_secs(25){return Err("Windows speech recognition took too long to start.".into())}
        if mode!=Mode::Wake&&started.elapsed()>Duration::from_secs(40){return Ok(())}
    }
}
/// Short native Windows speech replies. No external API or helper process.
/// Ignore recognizer results while speaking and briefly after playback.
pub fn speak(session:&Session,text:&str,tx:EventSender,cfg:crate::config::SpeechCfg)->bool{
    if session.mode!=Mode::Wake||session.speaking.swap(true,Ordering::AcqRel){return false}
    let id=session.id;let stop=session.stop.clone();let speaking=session.speaking.clone();
    let text=text.split('\n').next().unwrap_or("").chars().take(180).filter(|c|*c!='\0').collect::<String>();
    if text.trim().is_empty(){session.speaking.store(false,Ordering::Release);return false}
    let worker=std::thread::Builder::new().name("nexus-voice-reply".into()).spawn(move||{
        let handled=if super::tts::requested(&cfg){
            match super::tts::speak(&text,&stop,&cfg){
                Ok(())=>true,
                Err(message)=>{crate::log::debug(&format!("Neural speech unavailable: {message}; falling back to Windows voice"));false}
            }
        }else{false};
        if !handled&&!stop.load(Ordering::Acquire){
        use windows::Win32::Media::Speech::{ISpVoice,SpVoice,SPF_ASYNC,SPF_IS_NOT_XML,SPF_PURGEBEFORESPEAK};
        use windows::Win32::System::Com::{CoCreateInstance,CoInitializeEx,CoUninitialize,COINIT_MULTITHREADED,CLSCTX_INPROC_SERVER};
        use windows::Win32::System::Threading::WaitForSingleObject;
        use windows::Win32::Foundation::WAIT_OBJECT_0;
        use windows::core::PCWSTR;
        if unsafe{CoInitializeEx(None,COINIT_MULTITHREADED)}.is_ok(){
            unsafe{
                let speech:windows::core::Result<ISpVoice>=CoCreateInstance(&SpVoice,None,CLSCTX_INPROC_SERVER);
                if let Ok(voice)=speech{
                    let wide:Vec<u16>=text.encode_utf16().chain(Some(0)).collect();
                    let _=voice.SetRate(0);
                    if !stop.load(Ordering::Acquire)&&voice.Speak(PCWSTR(wide.as_ptr()),(SPF_ASYNC.0|SPF_IS_NOT_XML.0) as u32,None).is_ok(){
                        let start=Instant::now();
                        let done=voice.SpeakCompleteEvent();
                        while !stop.load(Ordering::Acquire)&&start.elapsed()<Duration::from_secs(12){
                            if WaitForSingleObject(done,80)==WAIT_OBJECT_0{break}
                        }
                        if stop.load(Ordering::Acquire)||start.elapsed()>=Duration::from_secs(12){
                            let _=voice.Speak(PCWSTR::null(),(SPF_ASYNC.0|SPF_PURGEBEFORESPEAK.0) as u32,None);
                        }
                    }
                }
                CoUninitialize();
            }
        }
        }
        std::thread::sleep(Duration::from_millis(350));
        speaking.store(false,Ordering::Release);
        if !stop.load(Ordering::Acquire){emit(&tx,id,Notice::Spoken);}
    });
    if worker.is_err(){session.speaking.store(false,Ordering::Release);return false}
    true
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn wake_grammar_does_not_accept_bare_or_compound_commands(){
        let apps=vec![("Cloudtap".into(),"cloudtap".into()),("NVIDIA App".into(),"nvidia".into())];
        let g=grammar(&apps,Mode::Wake);
        assert!(g.contains_key("hey nexus open cloudtap"));
        for phrase in ["pause the music","stop music","stop the music","pause music"]{
            assert_eq!(g.get(&format!("hey nexus {phrase}")).map(String::as_str),Some("pause music"));
        }
        assert_eq!(g.get("hey nexus turn up the volume").map(String::as_str),Some("volume up"));
        assert_eq!(g.get("hey nexus turn on lyrics").map(String::as_str),Some("turn on lyrics"));
        assert_eq!(g.get("hey nexus turn off lyrics").map(String::as_str),Some("turn off lyrics"));
        assert!(!g.contains_key("turn on lyrics"));
        assert_eq!(g.get("hey nexus open downloads").map(String::as_str),Some("open downloads"));
        assert_eq!(g.get("hey nexus open music folder").map(String::as_str),Some("open music folder"));
        assert!(!g.contains_key("open cloudtap"));
        assert!(!g.contains_key("hey nexus open cloudtap and delete files"));
        assert_eq!(g.get("hey nexus set volume to thirty percent").map(String::as_str),Some("set volume to 30%"));
        assert_eq!(g.get("hey nexus set a timer for twenty five minutes").map(String::as_str),Some("set a timer for 25 minutes"));
    }
    #[test]fn spoken_controls_are_normalized_and_bounded(){
        assert_eq!(spoken_control("hey nexus set volume to 30 percent",Mode::Wake).as_deref(),Some("set volume to 30%"));
        assert_eq!(spoken_control("set a five minute timer",Mode::Once).as_deref(),Some("set a timer for 5 minutes"));
        assert!(spoken_control("set volume to 101 percent",Mode::Once).is_none());
        assert!(spoken_control("set a timer for five minutes",Mode::Wake).is_none());
    }
    #[test]fn spoken_math_is_local_and_bounded(){
        assert_eq!(spoken_math("hey nexus what is fifteen percent of two hundred forty",Mode::Wake).as_deref(),Some("calculate 15% of 240"));
        assert_eq!(spoken_math("calculate twenty times three",Mode::Once).as_deref(),Some("calculate 20*3"));
        assert!(spoken_math("calculate one divided by zero",Mode::Once).is_none());
        assert!(spoken_math("calculate one plus two and open cloudtap",Mode::Once).is_none());
        assert!(spoken_math("what is one plus two",Mode::Wake).is_none());
    }
    #[test]fn one_shot_does_not_require_wake_words(){
        let g=grammar(&[],Mode::Once);
        assert_eq!(g.get("open cloud tap").map(String::as_str),Some("open Cloudtap"));
        assert!(!g.contains_key("hey nexus open cloud tap"));
    }
}
