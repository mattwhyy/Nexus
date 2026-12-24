//! Cloudtap's optional local companion protocol. No remote service,
 //! audio recording, Groq request or Windows master-volume write.
use serde::{Deserialize,Serialize};
use std::io::{BufRead,BufReader,Read,Write};
use std::net::{Ipv4Addr,SocketAddr,TcpStream};
use std::sync::{Arc,Mutex,atomic::{AtomicBool,AtomicUsize,Ordering}};
use std::time::{Duration,Instant,SystemTime,UNIX_EPOCH};

pub(super) fn is_cloudtap(id:&str)->bool{
    let name=id.rsplit(['\\','/','!']).next().unwrap_or(id);
    name.eq_ignore_ascii_case("cloudtap")||name.eq_ignore_ascii_case("cloudtap.exe")
}
#[derive(Deserialize)]
struct Endpoint {version:u32,port:u16,token:String}
#[derive(Clone,Copy,Default,Serialize)]
struct Command {seq:u64,volume:Option<f32>,muted:Option<bool>,equalizer:bool}
#[derive(Clone,Copy,Serialize)]
struct LikeRequest{seq:u64,track:u64}
#[derive(Clone,Copy,Deserialize)]
struct LikeReceipt{seq:u64,success:bool}
fn is_false(v:&bool)->bool{!*v}
#[derive(Serialize)]
struct Request<'a>{version:u32,token:&'a str,bands:usize,command:Option<Command>,#[serde(skip_serializing_if="Option::is_none")] like:Option<LikeRequest>,#[serde(skip_serializing_if="is_false")] lyrics:bool,#[serde(skip_serializing_if="is_false")] clock_only:bool}
#[derive(Clone,Deserialize)]
struct LyricsReply {title:String,artist:String,lines:Vec<(u32,String)>,#[serde(default)] words:Vec<Vec<(u32,u32,String)>>}
#[derive(Clone,Deserialize)]
struct Timeline{title:String,artist:String,position_ms:u64,playing:bool,sample_age_ms:u64}
static CLOCK:std::sync::LazyLock<Mutex<Option<(Timeline,Instant)>>>=std::sync::LazyLock::new(||Mutex::new(None));
/// Clock anchors are authenticated local Cloudtap responses. Reject old
/// anchors and mismatched tracks; never extrapolate a stale reply forever.
pub(super) fn clock_position(s:&super::MediaSnapshot)->Option<(u64,bool)>{
    if !is_cloudtap(&s.app_id){return None}
    let slot=CLOCK.try_lock().ok()?;
    let (t,received)=slot.as_ref()?;
    if received.elapsed()>Duration::from_millis(900)||!t.title.trim().eq_ignore_ascii_case(s.title.trim())||!t.artist.trim().eq_ignore_ascii_case(s.artist.trim()){
        return None
    }
    let pos=t.position_ms.saturating_add(if t.playing{received.elapsed().as_millis()as u64}else{0});
    Some((if s.duration_ms>0{pos.min(s.duration_ms)}else{pos},t.playing))
}
#[derive(Clone,Deserialize)]
pub(super) struct Report {version:u32,pub volume:f32,pub muted:bool,playing:bool,ack:u64,pub bands:Vec<f32>,#[serde(default)] saved:bool,#[serde(default)] like_supported:bool,#[serde(default)] current_track:Option<u64>,#[serde(default)] like_receipt:Option<LikeReceipt>,#[serde(default)] lyrics_supported:bool,#[serde(default)] lyrics:Option<LyricsReply>,#[serde(default)] timeline:Option<Timeline>}
#[derive(Default)]
struct State {
    pending:Option<(Command,Instant)>,
    report:Option<Option<Report>>,
    smoothed:Vec<f32>,
}
struct Shared {
    stop:AtomicBool,
    bands:AtomicUsize,
    clock_only:bool,
    state:Mutex<State>,
}
pub(super) struct Client(Arc<Shared>);
impl Client {
    pub fn start()->Option<Self>{Self::start_mode(false)}
    pub fn clock()->Option<Self>{Self::start_mode(true)}
    fn start_mode(clock_only:bool)->Option<Self>{
        let shared=Arc::new(Shared{stop:AtomicBool::new(false),bands:AtomicUsize::new(if clock_only{16}else{88}),clock_only,state:Mutex::new(State::default())});
        let worker=shared.clone();
        std::thread::Builder::new().name("nexus-cloudtap".into()).spawn(move||run(worker)).ok()?;
        Some(Self(shared))
    }
    pub fn set_bands(&self,n:usize){self.0.bands.store(n.clamp(16,160),Ordering::Relaxed);}
    pub fn report(&self)->Option<Option<Report>>{
        let s=self.0.state.try_lock().ok()?;
        if s.pending.is_some() && s.report.as_ref().is_some_and(Option::is_some){return None}
        s.report.clone()
    }
    pub fn change(&self,volume:Option<f32>,muted:Option<bool>){self.queue(volume,muted,false);}
    pub fn equalizer(&self){self.queue(None,None,true);}
    fn queue(&self,volume:Option<f32>,muted:Option<bool>,equalizer:bool){
        static SEQ:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
        let seed=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_micros() as u64;
        let seq=SEQ.fetch_update(Ordering::AcqRel,Ordering::Acquire,|old|Some(seed.max(old.saturating_add(1)))).unwrap_or(0);
        // fetch_update returns the previous number. Load the newly assigned
        // serial; this method is only called on the island's UI thread.
        let seq=SEQ.load(Ordering::Acquire).max(seq+1);
        if let Ok(mut s)=self.0.state.lock(){
            let old=s.pending.map(|p|p.0).unwrap_or_default();
            s.pending=Some((Command{seq,volume:volume.or(old.volume),muted:muted.or(old.muted),equalizer:equalizer||old.equalizer},Instant::now()));
        }
    }
}
impl Drop for Client{fn drop(&mut self){self.0.stop.store(true,Ordering::Release);}}
fn endpoint()->Option<Endpoint>{
    let p=std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Cloudtap").join("companion").join("endpoint.json");
    if std::fs::metadata(&p).ok()?.len()>4096{return None}
    let e:Endpoint=serde_json::from_slice(&std::fs::read(p).ok()?).ok()?;
    (e.version==1&&e.port!=0&&(16..=128).contains(&e.token.len())).then_some(e)
}
fn poll(e:&Endpoint,n:usize,cmd:Option<Command>)->Option<Report>{
    poll_request(e,n,cmd,None)
}
fn poll_request(e:&Endpoint,n:usize,cmd:Option<Command>,like:Option<LikeRequest>)->Option<Report>{
    poll_inner(e,n,cmd,like,false,false)
}
fn poll_inner(e:&Endpoint,n:usize,cmd:Option<Command>,like:Option<LikeRequest>,lyrics:bool,clock_only:bool)->Option<Report>{
    let addr=SocketAddr::from((Ipv4Addr::LOCALHOST,e.port));
    let mut socket=TcpStream::connect_timeout(&addr,Duration::from_millis(100)).ok()?;
    socket.set_read_timeout(Some(Duration::from_millis(180))).ok()?;
    socket.set_write_timeout(Some(Duration::from_millis(100))).ok()?;
    let mut request=serde_json::to_vec(&Request{version:1,token:&e.token,bands:n,command:cmd,like,lyrics,clock_only}).ok()?;
    request.push(b'\n');socket.write_all(&request).ok()?;
    let mut line=Vec::new();
    BufReader::new(&socket).take(if lyrics {262_144} else {8192}).read_until(b'\n',&mut line).ok()?;
    if line.last()!=Some(&b'\n'){return None}
    let r:Report=serde_json::from_slice(&line).ok()?;
    if !(r.version==1&&(0.0..=1.0).contains(&r.volume)&&r.bands.len()==n&&r.bands.iter().all(|v|(0.0..=1.0).contains(v))){return None}
    if super::screen_lyrics::enabled(){
        if let Some(t)=r.timeline.as_ref().filter(|t|t.sample_age_ms<=900&&t.position_ms<=86_400_000&&t.title.len()<=2048&&t.artist.len()<=2048){
            if let Ok(mut slot)=CLOCK.lock(){*slot=Some((t.clone(),Instant::now()));}
        }
    }
    Some(r)
}
/// Query lyrics only when the user enabled them. Never attach full lyrics
/// to the high-frequency volume and spectrum polling stream.
pub(super) fn synced_lyrics(title:&str,artist:&str)->Option<Vec<super::lyrics::LyricLine>>{
    let ep=endpoint()?;
    let start=Instant::now();
    loop {
        let r=poll_inner(&ep,16,None,None,true,true)?;
        if let Some(reply)=r.lyrics.and_then(|l|checked_lyrics(l,title,artist)){return Some(reply)}
        // Older builds cannot supply selected lyrics. Do not query another
        // provider; wait briefly for the current Cloudtap result.
        if !r.lyrics_supported||start.elapsed()>=Duration::from_secs(5){return None}
        std::thread::sleep(Duration::from_millis(350));
    }
}
fn checked_lyrics(reply:LyricsReply,title:&str,artist:&str)->Option<Vec<super::lyrics::LyricLine>>{
    if !reply.title.trim().eq_ignore_ascii_case(title.trim())||!reply.artist.trim().eq_ignore_ascii_case(artist.trim())
        || reply.lines.is_empty()||reply.lines.len()>2000{return None}
    let mut bytes=0usize;
    let mut lines=Vec::new();
    let mut word_count=0usize;
    let mut word_bytes=0usize;
    let mut timed=reply.words.into_iter();
    for (at_ms,text) in reply.lines{
        bytes=bytes.checked_add(text.len())?;
        if bytes>32*1024||text.len()>2048||at_ms>86_400_000{return None}
        if lines.last().is_some_and(|l:&super::lyrics::LyricLine|l.at_ms>at_ms){return None}
        let words=timed.next().unwrap_or_default();
        let mut last=at_ms;
        for (start,end,word) in &words{
            word_count+=1;
            word_bytes=word_bytes.checked_add(word.len())?;
            if *start<last||*end<*start||*end>86_400_000||word.len()>512||word_count>8000||word_bytes>32*1024{return None}
            last=*start;
        }
        lines.push(super::lyrics::LyricLine{at_ms,text,words});
    }
    lines.iter().any(|l|!l.text.trim().is_empty()).then_some(lines)
}
/// Called from an assistant worker. A positive receipt means SoundCloud
/// accepted the write; old companion versions cannot acknowledge this action.
pub(crate) fn like_current(cancel:&AtomicBool)->Result<String,String>{
    if cancel.load(Ordering::Acquire){return Err("Request stopped.".into())}
    let e=endpoint().ok_or("Cloudtap is not connected.")?;
    let before=poll(&e,16,None).ok_or("Cloudtap did not respond.")?;
    if !before.like_supported{return Err("Update Cloudtap to enable this command.".into())}
    let track=before.current_track.filter(|_|before.playing).ok_or("No song is playing in Cloudtap.")?;
    if cancel.load(Ordering::Acquire){return Err("Request stopped.".into())}
    static NEXT:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
    let seed=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_micros() as u64;
    let previous=NEXT.fetch_update(Ordering::AcqRel,Ordering::Acquire,|n|Some(seed.max(n.saturating_add(1)))).unwrap_or(0);
    let seq=seed.max(previous.saturating_add(1));
    let mut report=poll_request(&e,16,None,Some(LikeRequest{seq,track}));
    let start=Instant::now();
    loop{
        if let Some(receipt)=report.as_ref().and_then(|r|r.like_receipt).filter(|r|r.seq==seq){
            return if receipt.success{Ok("Song liked in Cloudtap.".into())}else{Err("Cloudtap could not confirm the like. The track may have changed.".into())}
        }
        if cancel.load(Ordering::Acquire){return Err("Like requested; confirmation cancelled.".into())}
        if start.elapsed()>=Duration::from_secs(8){return Err("Cloudtap did not confirm the like yet. Check the heart in Cloudtap.".into())}
        std::thread::sleep(Duration::from_millis(200));
        report=poll(&e,16,None);
    }
}
fn run(shared:Arc<Shared>){
    let mut ep=None;
    let mut checked=Instant::now()-Duration::from_secs(2);
    while !shared.stop.load(Ordering::Acquire){
        if checked.elapsed()>=Duration::from_secs(1){ep=endpoint();checked=Instant::now();}
        let n=shared.bands.load(Ordering::Relaxed);
        let cmd={
            let Ok(mut s)=shared.state.lock()else{return};
            if s.pending.is_some_and(|(_,at)|at.elapsed()>Duration::from_secs(2)){s.pending=None;}
            s.pending.map(|p|p.0)
        };
        let report=ep.as_ref().and_then(|e|poll_inner(e,n,cmd,None,false,shared.clock_only));
        let delay=if shared.clock_only{if report.is_some(){250}else{1000}}else if cmd.is_some()||report.as_ref().is_some_and(|r|r.playing){33}else if report.is_some(){150}else{500};
        if let Ok(mut s)=shared.state.lock(){
            match report{
                Some(mut r)=>{
                    if s.pending.is_some_and(|(cmd,_)|cmd.seq==r.ack){s.pending=None;}
                    if s.smoothed.len()!=n{s.smoothed=vec![0.0;n];}
                    // Time-indexed frames must not be smoothed a second time.
                    if r.saved {
                        s.smoothed.clone_from(&r.bands);
                    } else {
                        for (v,l) in s.smoothed.iter_mut().zip(r.bands.iter()){
                            *v=if *l>*v{*l}else{(*v*0.82).max(*l)};
                        }
                        r.bands=s.smoothed.clone();
                    }
                    s.report=Some(Some(r));
                }
                None=>{s.report=Some(None);s.smoothed.clear();}
            }
        }
        std::thread::sleep(Duration::from_millis(delay));
    }
}
#[cfg(test)]
mod tests{
    #[test]fn old_companion_replies_do_not_claim_like_support(){
        let reply:super::Report=serde_json::from_str(r#"{"version":1,"volume":0.5,"muted":false,"playing":true,"ack":0,"bands":[]}"#).unwrap();
        assert!(!reply.like_supported);
        assert!(reply.current_track.is_none());
        assert!(reply.like_receipt.is_none());
    }
    #[test]fn lyrics_are_bound_to_matching_track_and_ordered(){
        let reply=super::LyricsReply{title:"Song".into(),artist:"Artist".into(),lines:vec![(100,"First".into()),(200,"Second".into())],words:vec![vec![(100,200,"First".into())],vec![]]};
        assert!(super::checked_lyrics(reply.clone(),"Song","Other").is_none());
        assert_eq!(super::checked_lyrics(reply.clone(),"Song","Artist").unwrap().len(),2);
        let mut bad=reply;bad.lines.reverse();
        assert!(super::checked_lyrics(bad,"Song","Artist").is_none());
    }
    #[test]fn only_cloudtap_gets_direct_controls(){
        assert!(super::is_cloudtap("cloudtap"));
        assert!(super::is_cloudtap(r"C:\Apps\Cloudtap.exe"));
        assert!(!super::is_cloudtap("cloudtap-helper.exe"));
        assert!(!super::is_cloudtap("Spotify"));
    }
}
