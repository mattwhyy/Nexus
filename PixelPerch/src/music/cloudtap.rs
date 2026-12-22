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
#[derive(Serialize)]
struct Request<'a>{version:u32,token:&'a str,bands:usize,command:Option<Command>}
#[derive(Clone,Deserialize)]
pub(super) struct Report {version:u32,pub volume:f32,pub muted:bool,playing:bool,ack:u64,pub bands:Vec<f32>,#[serde(default)] saved:bool}
#[derive(Default)]
struct State {
    pending:Option<(Command,Instant)>,
    report:Option<Option<Report>>,
    smoothed:Vec<f32>,
}
struct Shared {
    stop:AtomicBool,
    bands:AtomicUsize,
    state:Mutex<State>,
}
pub(super) struct Client(Arc<Shared>);
impl Client {
    pub fn start()->Option<Self>{
        let shared=Arc::new(Shared{stop:AtomicBool::new(false),bands:AtomicUsize::new(88),state:Mutex::new(State::default())});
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
    let addr=SocketAddr::from((Ipv4Addr::LOCALHOST,e.port));
    let mut socket=TcpStream::connect_timeout(&addr,Duration::from_millis(100)).ok()?;
    socket.set_read_timeout(Some(Duration::from_millis(180))).ok()?;
    socket.set_write_timeout(Some(Duration::from_millis(100))).ok()?;
    let mut request=serde_json::to_vec(&Request{version:1,token:&e.token,bands:n,command:cmd}).ok()?;
    request.push(b'\n');socket.write_all(&request).ok()?;
    let mut line=Vec::new();
    BufReader::new(&socket).take(8192).read_until(b'\n',&mut line).ok()?;
    if line.last()!=Some(&b'\n'){return None}
    let r:Report=serde_json::from_slice(&line).ok()?;
    (r.version==1&&(0.0..=1.0).contains(&r.volume)&&r.bands.len()==n&&r.bands.iter().all(|v|(0.0..=1.0).contains(v))).then_some(r)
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
        let report=ep.as_ref().and_then(|e|poll(e,n,cmd));
        let delay=if report.as_ref().is_some_and(|r|r.playing)||cmd.is_some(){33}else{150};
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
    #[test]fn only_cloudtap_gets_direct_controls(){
        assert!(super::is_cloudtap("cloudtap"));
        assert!(super::is_cloudtap(r"C:\Apps\Cloudtap.exe"));
        assert!(!super::is_cloudtap("cloudtap-helper.exe"));
        assert!(!super::is_cloudtap("Spotify"));
    }
}
