//! Independent, per-player Windows mixer. No Cloudtap IPC, shared config,
//! or provider call. The UI never waits for COM enumeration or a slider write.
use crate::controls::audio::{AppVolume, Audio};
use std::sync::{Arc,Condvar,Mutex};
use std::time::Duration;
use windows::Win32::System::Com::{CoInitializeEx,CoUninitialize,COINIT_MULTITHREADED};

#[derive(Clone,Copy,Debug,PartialEq)]
struct Change { level: Option<f32>, muted: bool }
#[derive(Default)]
struct State {
    stop: bool,
    serial: u64,
    pending: Option<Change>,
    report: Option<(u64,Option<AppVolume>)>,
}
impl State {
    fn queue(&mut self,level:Option<f32>,muted:bool){
        self.serial=self.serial.wrapping_add(1);
        // Keep the latest desired value, including a mute click immediately
        // after a slider drag; never build a backlog of obsolete positions.
        self.pending=Some(Change{level:level.or(self.pending.and_then(|c|c.level)),muted});
    }
}
type Shared=(Mutex<State>,Condvar);
pub(super) struct Mixer(Arc<Shared>);
impl Mixer {
    pub fn start(id:String)->Option<Self>{
        let shared=Arc::new((Mutex::new(State::default()),Condvar::new()));
        let thread=shared.clone();
        std::thread::Builder::new().name("nexus-player-volume".into()).spawn(move||run(id,thread)).ok()?;
        Some(Self(shared))
    }
    pub fn change(&self,level:Option<f32>,muted:bool){
        if let Ok(mut s)=self.0.0.lock(){s.queue(level,muted);self.0.1.notify_one();}
    }
    /// None means no current report (keep the optimistic UI during a drag).
    /// Some(None) means Windows confirmed no controllable player session.
    pub fn report(&self)->Option<Option<AppVolume>>{
        let s=self.0.0.try_lock().ok()?;
        let (serial,value)=s.report.as_ref()?;
        (*serial==s.serial).then(||value.clone())
    }
}
impl Drop for Mixer {
    fn drop(&mut self){
        if let Ok(mut s)=self.0.0.lock(){s.stop=true;self.0.1.notify_one();}
    }
}
struct Com;
impl Drop for Com{fn drop(&mut self){unsafe{CoUninitialize()}}}

fn run(id:String,shared:Arc<Shared>){
    if unsafe{CoInitializeEx(None,COINIT_MULTITHREADED)}.is_err(){return}
    let _com=Com;
    let (lock,wake)=&*shared;
    let mut audio=None;
    loop{
        let (serial,change,stop)={
            let Ok(mut s)=lock.lock()else{return};
            let stop=s.stop;
            let change=s.pending.take();
            if stop&&change.is_none(){return}
            (s.serial,change,stop)
        };
        if audio.is_none(){audio=Audio::new().ok();}
        let report=audio.as_ref().and_then(|audio|{
            let select=|rows:&[AppVolume]|super::panel::player_row(rows,&id).map(|r|r.key.clone());
            match audio.music_volume(select,change.map(|c|(c.level,c.muted))){
                Ok(row)=>row,
                Err(e)=>{
                    if change.is_some(){crate::log::debug(&format!("Music mixer write failed: {e}"));}
                    None
                }
            }
        });
        let Ok(mut s)=lock.lock()else{return};
        if s.serial==serial{s.report=Some((serial,report));}
        if stop{return}
        if s.stop&&s.pending.is_none(){return}
        // Poll while open, including paused playback and external mixer
        // changes. Coalesce very rapid pointer events between writes.
        if s.pending.is_none(){
            if wake.wait_timeout(s,Duration::from_millis(300)).is_err(){return}
        }else{
            drop(s);
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn rapid_changes_keep_latest_and_mute(){
        let mut s=State::default();
        s.queue(Some(0.1),false);
        s.queue(Some(0.8),false);
        s.queue(None,true);
        assert_eq!(s.pending,Some(Change{level:Some(0.8),muted:true}));
        s.queue(Some(0.4),false);
        assert_eq!(s.pending,Some(Change{level:Some(0.4),muted:false}));
        assert_eq!(s.serial,4);
    }
    #[test]fn stale_reports_are_not_shown_during_drag(){
        let m=Mixer(Arc::new((Mutex::new(State::default()),Condvar::new())));
        m.0.0.lock().unwrap().report=Some((0,None));
        assert_eq!(m.report(),Some(None));
        m.change(Some(0.6),false);
        assert_eq!(m.report(),None);
        m.0.0.lock().unwrap().report=Some((1,None));
        assert_eq!(m.report(),Some(None));
    }
}
