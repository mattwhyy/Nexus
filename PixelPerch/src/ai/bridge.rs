//! The native island talks to a local, on-demand DevKit child over stdio.
//! Credentials stay in the local worker; Groq and ChatGPT never share credentials.
use std::io::{BufRead,BufReader,Write};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child,ChildStdin,Command,Stdio};
use std::sync::{Arc,atomic::{AtomicBool,AtomicU64,Ordering},mpsc};
use std::time::{Duration,Instant};
use serde_json::{Value,json};
use crate::ai::actions::{self,Call,LocalAction};
use crate::events::{AppEvent,EventSender};

const REVISION:&str="0a36fefeb913055c8c7a1a29b63d82b96b2e841a-nexus1";
const MAX_LINE:usize=25*1024*1024;
static NEXT:AtomicU64=AtomicU64::new(1);

pub struct Image{
    pub width:u32,pub height:u32,pub png:Vec<u8>,pub pixels:Vec<u8>,
}
impl std::fmt::Debug for Image{
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{write!(f,"Selected image {}x{}",self.width,self.height)}
}
impl Image{
    pub fn from_shot(shot:crate::tools::capture::Shot)->Result<Self,String>{
        use crate::render::picture::{self,Format};
        let (w,h)=(shot.at.width() as u32,shot.at.height() as u32);
        if w==0||h==0||u64::from(w)*u64::from(h)>16_000_000{return Err("Select a smaller screen region.".into())}
        let png=picture::factory().and_then(|wic|picture::encode(&wic,w,h,&shot.px,Format::Png)).map_err(|_|"Could not encode screenshot.".to_string())?;
        if png.len()>8*1024*1024{return Err("Screenshot exceeds 8 MB; select a smaller region.".into())}
        Ok(Self{width:w,height:h,png,pixels:shot.px})
    }
}
pub fn image_url(data:&[u8])->String{
    const ALPHABET:&[u8;64]=b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s=String::with_capacity(22+data.len().div_ceil(3)*4);
    s.push_str("data:image/png;base64,");
    for c in data.chunks(3){
        let a=c[0] as usize;let b=*c.get(1).unwrap_or(&0) as usize;let d=*c.get(2).unwrap_or(&0) as usize;
        s.push(ALPHABET[a>>2] as char);s.push(ALPHABET[((a&3)<<4)|(b>>4)] as char);
        s.push(if c.len()>1{ALPHABET[((b&15)<<2)|(d>>6)] as char}else{'='});
        s.push(if c.len()>2{ALPHABET[d&63] as char}else{'='});
    }
    s
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Kind{Session,SignIn,Models,Disconnect,Turn}
pub enum Operation{
    Session,SignIn,Models,Disconnect,
    Local{action:LocalAction},
    LaunchApp{name:String},
    Quick{action:actions::QuickAction},
    Turn{model:String,messages:Vec<Value>,allow_actions:bool},
}
#[derive(Debug)]
pub enum Notice{
    Delta(String),
    Quota(Value),
    Approve{action:LocalAction,reply:mpsc::Sender<bool>},
    ApprovalEnded,
    ActionResult{description:String,result:Value},
    Done{kind:Kind,value:Value},
    Failed{kind:Kind,message:String},
}
fn emit(tx:&EventSender,id:u64,notice:Notice){tx.send(AppEvent::AssistantNotice{id,notice})}
pub fn runtime()->Option<(PathBuf,PathBuf,PathBuf)>{
    let dir=PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Nexus").join("assistant-runtime").join(REVISION);
    let node=PathBuf::from(std::fs::read_to_string(dir.join("node-path.txt")).ok()?.trim());
    let worker=dir.join("packages").join("local").join("dist").join("nexus-worker.mjs");
    (node.is_absolute()&&node.is_file()&&worker.is_file()).then_some((dir,node,worker))
}
pub fn launch_setup(groq:bool)->Result<(),String>{
    let script=std::env::current_exe().ok().and_then(|p|p.parent().map(|d|d.join("assistant").join(if groq {"Connect-Groq.ps1"} else {"Install-AssistantRuntime.ps1"}))).ok_or("Assistant setup files not found.")?;
    if !script.is_file(){return Err("Assistant setup files missing; install the complete Nexus update.".into())}
    let ps=crate::controls::system::system32(r"WindowsPowerShell\v1.0\powershell.exe").ok_or("Windows PowerShell not found.")?;
    Command::new(ps).args(["-NoLogo","-NoProfile","-NoExit","-ExecutionPolicy","Bypass","-File"]).arg(script)
        .creation_flags(0x00000010).spawn().map(|_|()).map_err(|_|"Could not start assistant setup.".into())
}
/// Groq only needs Node, not the DevKit. Reuse an existing installation when available.
pub fn groq_runtime()->Option<(PathBuf,PathBuf,PathBuf)>{
    let dir=std::env::current_exe().ok()?.parent()?.join("assistant").join("runtime");
    let worker=dir.join("groq-worker.mjs");
    if !worker.is_file(){return None}
    let node=runtime().map(|(_,node,_)|node).or_else(|| {
        ["ProgramFiles","ProgramW6432","ProgramFiles(x86)"].iter().filter_map(|v|std::env::var_os(*v)).map(|d|PathBuf::from(d).join("nodejs").join("node.exe")).find(|p|p.is_file())
    }).or_else(|| std::env::var_os("PATH").and_then(|p|std::env::split_paths(&p).filter(|d|d.is_absolute()).map(|d|d.join("node.exe")).find(|p|p.is_file())))?;
    Some((dir,node,worker))
}
pub fn start(op:Operation,tx:EventSender,groq:bool)->(u64,Arc<AtomicBool>,Kind){
    let id=NEXT.fetch_add(1,Ordering::Relaxed);
    let cancel=Arc::new(AtomicBool::new(false));
    let c=cancel.clone();
    if let Operation::LaunchApp{name}= &op {
        let name=name.clone();let tx2=tx.clone();
        let kind=Kind::Turn;
        if std::thread::Builder::new().name("nexus-local-launch".into()).spawn(move||{
            let result=actions::launch_installed_app(&name,&c);
            let text=match &result {
                Ok(name)=>format!("Launch requested for {name}."),
                Err(e)=>e.clone(),
            };
            let result=actions::result(result.map(|name|json!({"app":name,"launched":true})));
            emit(&tx2,id,Notice::ActionResult{description:format!("Open {name}"),result});
            emit(&tx2,id,Notice::Done{kind,value:json!({"text":text,"toolCalls":1,"requests":0,"tokens":0,"local":true})});
        }).is_err(){emit(&tx,id,Notice::Failed{kind,message:"Could not start local app lookup.".into()});}
        return(id,cancel,kind);
    }
    if let Operation::Quick{action}= &op {
        let action=action.clone();let tx2=tx.clone();let kind=Kind::Turn;
        if std::thread::Builder::new().name("nexus-quick-command".into()).spawn(move||{
            let result=match action{
                actions::QuickAction::ScreenLyrics(on)=>{
                    let (reply,rx)=std::sync::mpsc::channel();
                    if c.load(Ordering::Acquire){Err("Request stopped.".into())}
                    else{
                        tx2.send(AppEvent::SetScreenLyrics{on,cancel:c.clone(),reply});
                        rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap_or_else(|_|{
                            c.store(true,Ordering::Release);
                            Err("Nexus did not confirm the lyrics setting.".into())
                        })
                    }
                }
                other=>actions::run_quick(other,&c),
            };
            let text=match &result{Ok(text)=>text.clone(),Err(e)=>e.clone()};
            emit(&tx2,id,Notice::ActionResult{description:text.clone(),result:actions::result(result.map(|_|json!({})))});
            emit(&tx2,id,Notice::Done{kind,value:json!({"text":text,"toolCalls":1,"requests":0,"tokens":0,"local":true})});
        }).is_err(){emit(&tx,id,Notice::Failed{kind,message:"Could not start local command.".into()});}
        return(id,cancel,kind);
    }
    if let Operation::Local{action}= &op {
        let action=action.clone();let tx2=tx.clone();
        let kind=Kind::Turn;
        if std::thread::Builder::new().name("nexus-local-action".into()).spawn(move||{
            let desc=action.description();
            let result=actions::result(if c.load(Ordering::Acquire){Err("Request stopped.".into())}else{actions::dispatch(&tx2,action)});
            let text=if result["ok"]==true{"Timer started."}else{result["error"].as_str().unwrap_or("Local action failed.")};
            emit(&tx2,id,Notice::ActionResult{description:desc,result:result.clone()});
            emit(&tx2,id,Notice::Done{kind,value:json!({"text":text,"toolCalls":1,"requests":0,"tokens":0,"local":true})});
        }).is_err(){emit(&tx,id,Notice::Failed{kind,message:"Could not start local action.".into()});}
        return(id,cancel,kind);
    }
    let (kind,request,allowed,seconds)=match op{
        Operation::Local{..}|Operation::LaunchApp{..}|Operation::Quick{..}=>unreachable!(),
        Operation::Session=>(Kind::Session,json!({"op":"session"}),false,30),
        Operation::SignIn=>(Kind::SignIn,json!({"op":"sign_in","reconsent":true}),false,610),
        Operation::Models=>(Kind::Models,json!({"op":"models"}),false,60),
        Operation::Disconnect=>(Kind::Disconnect,json!({"op":"disconnect"}),false,60),
        Operation::Turn{model,messages,allow_actions}=>(Kind::Turn,json!({"op":"turn","model":model,"messages":messages,"tools":actions::tools(allow_actions)}),allow_actions,190),
    };
    let reply=tx.clone();
    if std::thread::Builder::new().name("nexus-assistant".into()).spawn(move||{
        let result=run(&request,&tx,id,&c,allowed,seconds,groq);
        emit(&tx,id,match result{Ok(value)=>Notice::Done{kind,value},Err(message)=>Notice::Failed{kind,message}});
    }).is_err(){emit(&reply,id,Notice::Failed{kind,message:"Could not start assistant thread.".into()});}
    (id,cancel,kind)
}
struct Process(Child);
impl Drop for Process{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
fn write(out:&mut ChildStdin,value:&Value)->Result<(),String>{
    let encoded=serde_json::to_vec(value).map_err(|_|"Invalid local request.".to_string())?;
    if encoded.len()>MAX_LINE{return Err("Assistant request too large; start a new chat.".into())}
    out.write_all(&encoded).and_then(|_|out.write_all(b"\n")).and_then(|_|out.flush()).map_err(|_|"Assistant runtime closed.".into())
}
fn approved(tx:&EventSender,id:u64,cancel:&AtomicBool,action:&LocalAction)->bool{
    let (reply,rx)=mpsc::channel();
    emit(tx,id,Notice::Approve{action:action.clone(),reply});
    let start=Instant::now();
    let allow=loop{
        if cancel.load(Ordering::Acquire)||start.elapsed()>=Duration::from_secs(30){break false}
        match rx.recv_timeout(Duration::from_millis(100)){Ok(v)=>break v,Err(mpsc::RecvTimeoutError::Timeout)=>{},Err(_)=>break false}
    };
    emit(tx,id,Notice::ApprovalEnded);
    allow&&!cancel.load(Ordering::Acquire)
}
fn run(request:&Value,tx:&EventSender,id:u64,cancel:&AtomicBool,allowed:bool,seconds:u64,groq:bool)->Result<Value,String>{
    let (dir,node,worker)=if groq {groq_runtime()}else{runtime()}.ok_or("Assistant runtime unavailable. Install Node.js 22.12+ and restart Nexus.")?;
    if cancel.load(Ordering::Acquire){return Err("Request stopped.".into())}
    let mut command=Command::new(node);
    command.arg(worker).current_dir(dir).creation_flags(0x08000000).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    for (name,_) in std::env::vars_os(){
        let key=name.to_string_lossy().to_ascii_uppercase();
        if key.starts_with("OPENAI_")||matches!(key.as_str(),"ACCESS_TOKEN"|"NODE_OPTIONS"|"NODE_PATH"|"GROQ_API_KEY"){command.env_remove(name);}
    }
    let mut child=Process(command.spawn().map_err(|_|"Could not start local assistant runtime.")?);
    let mut input=child.0.stdin.take().ok_or("Assistant input unavailable.")?;
    let stdout=child.0.stdout.take().ok_or("Assistant output unavailable.")?;
    let (line_tx,line_rx)=mpsc::sync_channel::<Result<String,()>>(64);
    std::thread::spawn(move||{
        let mut reader=BufReader::new(stdout);
        loop{
            let mut line=Vec::new();
            let read=std::io::Read::take(&mut reader,(MAX_LINE+1) as u64).read_until(b'\n',&mut line);
            match read{
                Ok(0)=>break,
                Ok(_) if line.len()<=MAX_LINE&&line.last()==Some(&b'\n')=>{if line_tx.send(String::from_utf8(line).map_err(|_|())).is_err(){break}}
                _=>{let _=line_tx.send(Err(()));break}
            }
        }
    });
    write(&mut input,request)?;
    let start=Instant::now();
    let mut seen=std::collections::HashSet::new();
    let mut action_started=false;
    let stopped=|started|if started{"Request stopped; check Nexus for completed actions before repeating."}else{"Request stopped."};
    loop{
        if cancel.load(Ordering::Acquire)||start.elapsed()>=Duration::from_secs(seconds){
            let _=write(&mut input,&json!({"type":"cancel"}));return Err(stopped(action_started).into())
        }
        let line=match line_rx.recv_timeout(Duration::from_millis(100)){
            Ok(Ok(line))=>line,
            Err(mpsc::RecvTimeoutError::Timeout)=>continue,
            _=>return Err(if action_started{"Assistant closed after a local action; check Nexus."}else{"Assistant runtime closed before completion."}.into()),
        };
        let event:Value=serde_json::from_str(&line).map_err(|_|"Invalid assistant event.")?;
        match event["type"].as_str(){
            Some("delta")=>if let Some(s)=event["text"].as_str(){emit(tx,id,Notice::Delta(s.into()))},
            Some("quota")=>emit(tx,id,Notice::Quota(event["quota"].clone())),
            Some("tool")=>{
                let (Some(call_id),Some(name),Some(args))=(event["call_id"].as_str(),event["name"].as_str(),event["arguments"].as_str())else{return Err("Invalid local call.".into())};
                if event["namespace"]!="nexus"||call_id.is_empty()||call_id.len()>64||seen.len()>=4||!seen.insert(call_id.to_string()){return Err("Duplicate or unknown local action.".into())}
                let result=match actions::parse(name,args,allowed){
                    Ok(Call::Time)=>actions::result(Ok(json!({"local_datetime":chrono::Local::now().to_rfc3339()}))),
                    Ok(Call::Action(action))=>{
                        let desc=action.description();
                        let result=if (actions::auto_approve(&action,request)||approved(tx,id,cancel,&action))&&!cancel.load(Ordering::Acquire)&&start.elapsed()<Duration::from_secs(seconds.saturating_sub(10)){
                            action_started=true;actions::dispatch(tx,action)
                        }else{Err("Local action not approved.".into())};
                        let result=actions::result(result);
                        emit(tx,id,Notice::ActionResult{description:desc,result:result.clone()});
                        result
                    }
                    Err(e)=>actions::result(Err(e)),
                };
                write(&mut input,&json!({"type":"tool_result","call_id":call_id,"result":result}))?;
            }
            Some("done")=>return Ok(event["result"].clone()),
            Some("error")=>return Err(event["message"].as_str().unwrap_or("ChatGPT request failed.").chars().take(500).collect()),
            _=>return Err("Unknown assistant event.".into()),
        }
    }
}
#[cfg(test)]
mod tests{
    #[test]fn base64_padding(){
        assert_eq!(super::image_url(b"a"),"data:image/png;base64,YQ==");
        assert_eq!(super::image_url(b"ab"),"data:image/png;base64,YWI=");
        assert_eq!(super::image_url(b"abc"),"data:image/png;base64,YWJj");
    }
}
