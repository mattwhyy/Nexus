//! Read-only, in-memory Groq quota snapshots. No polling, inference or credentials.
use serde_json::Value;

#[derive(Debug)]
pub(super) struct Window {
    pub limit:u64,
    pub remaining:u64,
    reset_ms:Option<u64>,
}
impl Window {
    fn parse(value:&Value)->Option<Self>{
        let limit=value["limit"].as_u64()?;
        let remaining=value["remaining"].as_u64()?;
        if limit==0||limit>999_999_999_999_999||remaining>limit{return None}
        let reset_ms=value["resetMs"].as_u64().filter(|v|*v<=7*86_400_000);
        Some(Self{limit,remaining,reset_ms})
    }
    pub fn expired(&self,age:u64)->bool{self.reset_ms.is_some_and(|ms|age>=ms)}
}

#[derive(Debug)]
pub(super) struct Snapshot{
    pub observed:u64,
    pub requests:Option<Window>,
    pub tokens:Option<Window>,
}
impl Snapshot{
    pub fn parse(value:&Value,observed:u64)->Option<Self>{
        let requests=Window::parse(&value["requests"]);
        let tokens=Window::parse(&value["tokens"]);
        if requests.is_none()&&tokens.is_none(){return None}
        Some(Self{observed,requests,tokens})
    }
}
pub(super) fn line(label:&str,window:Option<&Window>,age:u64)->String{
    let Some(w)=window else{return format!("{label} · not reported")};
    if w.expired(age){return format!("{label} · window elapsed; stale snapshot")}
    let age_text=if age<60_000{"<1m".to_owned()}else if age<3_600_000{format!("{}m",age/60_000)}else{format!("{}h",age/3_600_000)};
    let timing=w.reset_ms.map(|ms|format!("reset in {}",duration(ms.saturating_sub(age)/1000)))
        .unwrap_or_else(||format!("{age_text} old"));
    format!("{label} · {}/{} left · {}",w.remaining,w.limit,timing)
}

fn duration(seconds:u64)->String{
    if seconds>=86_400{format!("{}d {}h",seconds/86_400,seconds%86_400/3600)}
    else if seconds>=3600{format!("{}h {}m",seconds/3600,seconds%3600/60)}
    else if seconds>=60{format!("{}m {}s",seconds/60,seconds%60)}
    else{format!("{seconds}s")}
}

/// Other providers are read-only and opt-in. The assistant still uses Groq.
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub(crate) enum Provider { #[default] Groq, Codex, Claude }
impl Provider {
    pub fn name(self)->&'static str{match self{Self::Groq=>"Groq",Self::Codex=>"Codex",Self::Claude=>"Claude Code"}}
}
#[derive(Clone,Debug)]
pub(crate) struct ExternalWindow{
    pub label:String,
    pub used:f64,
    pub reset:Option<u64>,
}
impl ExternalWindow{
    pub fn active(&self,now:u64)->bool{self.reset.is_none_or(|r|r>now)}
    pub fn line(&self,now:u64)->String{
        if !self.active(now){return format!("{} · expired; refresh",self.label)}
        let reset=self.reset.map(|r|format!(" · reset in {}",duration(r.saturating_sub(now)))).unwrap_or_default();
        format!("{} · {:.0}% used{}",self.label,self.used,reset)
    }
}
#[derive(Clone,Debug)]
pub(crate) struct ExternalSnapshot{pub observed:u64,pub windows:Vec<ExternalWindow>}
pub(crate) fn unix_seconds()->u64{std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0,|d|d.as_secs())}
fn checked_window(label:String,used:Option<f64>,reset:Option<u64>)->Option<ExternalWindow>{
    let used=used.filter(|v|v.is_finite()&&(0.0..=100.0).contains(v))?;
    Some(ExternalWindow{label,used,reset:reset.filter(|v|*v>0)})
}
fn codex_windows(result:&Value,observed:u64)->Option<ExternalSnapshot>{
    // Prefer the actual codex bucket, not an arbitrary additional model.
    let rate=result.get("rateLimitsByLimitId").and_then(|v|v.get("codex"))
        .or_else(||result.get("rateLimits"))?;
    let windows=["primary","secondary"].into_iter().filter_map(|key|{
        let v=rate.get(key)?;
        let label=v["windowDurationMins"].as_u64().filter(|m|*m>0&&*m<=525600)
            .map(|m|duration(m*60)).unwrap_or_else(||key.to_owned());
        checked_window(label,v["usedPercent"].as_f64(),v["resetsAt"].as_u64())
    }).collect::<Vec<_>>();
    (!windows.is_empty()).then_some(ExternalSnapshot{observed,windows})
}
fn claude_windows(value:&Value,now:u64)->Option<ExternalSnapshot>{
    if value["version"]!=1{return None}
    let observed=value["observed"].as_u64()?;
    if observed==0||observed>now.saturating_add(60){return None}
    let windows=[("five_hour","5h"),("seven_day","7d")].into_iter().filter_map(|(key,label)|{
        let v=&value["rate_limits"][key];
        checked_window(label.to_owned(),v["used_percentage"].as_f64(),v["resets_at"].as_u64())
    }).collect::<Vec<_>>();
    (!windows.is_empty()).then_some(ExternalSnapshot{observed,windows})
}
fn local_file(var:&str)->Result<std::path::PathBuf,String>{
    use std::path::{Component,Prefix,PathBuf};
    let local=|p:&std::path::Path|p.is_absolute()&&matches!(p.components().next(),Some(Component::Prefix(prefix)) if matches!(prefix.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)));
    let p=PathBuf::from(std::env::var_os(var).ok_or_else(||format!("Set {var} to enable"))?);
    if !local(&p){return Err("Use an absolute local file path.".into())}
    let p=p.canonicalize().map_err(|_|"Configured local file not found.".to_owned())?;
    if !local(&p)||!p.is_file(){return Err("Configured local file not found.".into())}
    Ok(p)
}
fn read_claude()->Result<ExternalSnapshot,String>{
    use std::io::Read;
    let path=local_file("NEXUS_CLAUDE_USAGE_FILE")?;
    let mut bytes=Vec::new();
    std::fs::File::open(path).and_then(|f|f.take(16_385).read_to_end(&mut bytes))
        .map_err(|_|"Could not read the exported Claude usage.".to_owned())?;
    if bytes.len()>16_384{return Err("Claude usage export is too large.".into())}
    let value:Value=serde_json::from_slice(&bytes).map_err(|_|"Invalid Claude usage export.".to_owned())?;
    claude_windows(&value,unix_seconds()).ok_or_else(||"No Claude Code quota reported.".into())
}
struct ChildGuard(std::process::Child);
impl Drop for ChildGuard{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
fn read_codex()->Result<ExternalSnapshot,String>{
    use std::io::{BufRead,BufReader,Read,Write};
    use std::os::windows::process::CommandExt;
    use std::process::{Command,Stdio};
    use std::sync::mpsc;
    use std::time::{Duration,Instant};
    let exe=local_file("NEXUS_CODEX_EXE")?;
    if !exe.file_name().and_then(|n|n.to_str()).is_some_and(|n|n.eq_ignore_ascii_case("codex.exe")){
        return Err("Select the installed official codex.exe.".into())
    }
    // Official stdio app-server, no auth-file reads, no login, no turn,
    // no reset-credit consumption and no shell execution.
    let mut child=ChildGuard(Command::new(exe).args(["app-server","--listen","stdio://"])
        .env_remove("OPENAI_API_KEY").env_remove("CODEX_API_KEY")
        .creation_flags(0x08000000).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().map_err(|_|"Could not start Codex usage service.".to_owned())?);
    let mut input=child.0.stdin.take().ok_or("Codex stdin unavailable.")?;
    let output=child.0.stdout.take().ok_or("Codex stdout unavailable.")?;
    let (send,recv)=mpsc::sync_channel(16);
    std::thread::Builder::new().name("nexus-codex-usage-reader".into()).spawn(move||{
        let mut reader=BufReader::new(output.take(256*1024));
        loop {
            let mut line=Vec::new();
            if !matches!(reader.read_until(b'\n',&mut line),Ok(n) if n>0){break}
            if let Ok(value)=serde_json::from_slice::<Value>(&line){
                // Only forward the two requested responses, not unsolicited
                // notifications, account identity or conversation events.
                if matches!(value["id"].as_u64(),Some(1|2)) && send.send(value).is_err(){break}
            }
        }
    }).map_err(|_|"Could not read Codex usage.".to_owned())?;
    let write=|input:&mut std::process::ChildStdin,v:Value|->Result<(),String>{
        writeln!(input,"{v}").and_then(|_|input.flush()).map_err(|_|"Codex usage service disconnected.".into())
    };
    write(&mut input,serde_json::json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"nexus_usage","title":"Nexus Usage","version":"1.0"}}}))?;
    let deadline=Instant::now()+Duration::from_secs(12);
    let wait=|id:u64|->Result<Value,String>{
        loop{
            let value=recv.recv_timeout(deadline.saturating_duration_since(Instant::now())).map_err(|_|"Codex usage unavailable or timed out.".to_owned())?;
            if value["id"].as_u64()!=Some(id){continue}
            if value.get("error").is_some(){return Err("Codex did not report usage. Check CLI login.".into())}
            return value.get("result").cloned().ok_or_else(||"Invalid Codex usage response.".into())
        }
    };
    wait(1)?;
    write(&mut input,serde_json::json!({"method":"initialized","params":{}}))?;
    write(&mut input,serde_json::json!({"id":2,"method":"account/rateLimits/read"}))?;
    let result=wait(2)?;
    codex_windows(&result,unix_seconds()).ok_or_else(||"Codex did not report a quota window.".into())
}
pub(crate) fn start_external(provider:Provider,tx:crate::events::EventSender)->Result<(),String>{
    if provider==Provider::Groq{return Err("Groq usage updates after API responses.".into())}
    std::thread::Builder::new().name("nexus-external-usage".into()).spawn(move||{
        let result=match provider{Provider::Codex=>read_codex(),Provider::Claude=>read_claude(),_=>unreachable!()};
        tx.send(crate::events::AppEvent::AssistantUsage{provider,result});
    }).map(|_|()).map_err(|_|"Could not start usage refresh.".into())
}

#[cfg(test)]
mod tests{
    use super::*;
    use serde_json::json;
    #[test]fn separates_windows_and_never_guesses(){
        let q=Snapshot::parse(&json!({"requests":{"limit":100,"remaining":87,"resetMs":1000},"tokens":{"limit":8000,"remaining":5000,"resetMs":100}}),0).unwrap();
        assert!(line("Requests/day",q.requests.as_ref(),50).contains("87/100"));
        assert!(line("Tokens/min",q.tokens.as_ref(),100).contains("stale"));
        assert!(line("Requests/day",q.requests.as_ref(),100).contains("87/100"));
        assert!(line("Tokens/min",None,0).contains("not reported"));
    }
    #[test]fn external_windows_preserve_scope_and_expiry(){
        let q=codex_windows(&json!({"rateLimitsByLimitId":{"codex":{"primary":{"usedPercent":23,"windowDurationMins":300,"resetsAt":200}}},"rateLimits":{"primary":{"usedPercent":99}}}),100).unwrap();
        assert_eq!(q.windows[0].used,23.0);
        assert!(q.windows[0].line(150).contains("reset in 50s"));
        assert!(!q.windows[0].active(200));
        assert!(claude_windows(&json!({"version":1,"observed":100,"rate_limits":{"five_hour":{"used_percentage":101}}}),100).is_none());
        let c=claude_windows(&json!({"version":1,"observed":100,"rate_limits":{"seven_day":{"used_percentage":41.2,"resets_at":200}}}),150).unwrap();
        assert_eq!(c.windows[0].label,"7d");
        assert!(claude_windows(&json!({"version":1,"observed":500}),100).is_none());
    }
    #[test]fn rejects_invalid_data(){
        assert!(Snapshot::parse(&json!({"requests":{"limit":0,"remaining":0},"tokens":{"limit":100,"remaining":101}}),0).is_none());
        assert!(Snapshot::parse(&json!({"requests":{"limit":"100","remaining":5}}),0).is_none());
    }
}
