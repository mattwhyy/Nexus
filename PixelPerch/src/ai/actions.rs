//! Allowlisted, typed local operations. The UI confirms every read/write
//! except the current clock; model text is never executable.
use std::sync::{Arc, atomic::{AtomicU8,Ordering},mpsc};
use std::time::Duration;
use chrono::{Datelike,Local,LocalResult,NaiveDate,NaiveDateTime,TimeZone,Timelike};
use serde::Deserialize;
use serde_json::{Value,json};
use crate::calendar::{dates::Day,remind,words::DAY_MIN};
use crate::events::{AppEvent,EventSender};
use crate::panels::PanelId;

#[derive(Clone,Debug)]
pub(crate) enum LocalAction {
    CreateReminder { what:String,at:i64 },
    ListReminders { day:Day },
    CreateNote { text:String },
    StartTimer { minutes:u32 },
}
impl LocalAction {
    pub fn panel(&self)->PanelId {
        match self { Self::CreateReminder{..}|Self::ListReminders{..}=>PanelId::Calendar,Self::CreateNote{..}=>PanelId::Notes,Self::StartTimer{..}=>PanelId::Widgets }
    }
    pub fn description(&self)->String {
        match self {
            Self::CreateReminder{what,at}=>format!("Create reminder\n{}\n{}",what,format_local(*at)),
            Self::ListReminders{day}=>format!("Share Nexus reminders for {:04}-{:02}-{:02} with ChatGPT",day.year,day.month,day.day),
            Self::CreateNote{text}=>format!("Create note\n{text}"),
            Self::StartTimer{minutes}=>format!("Start a {minutes}-minute timer"),
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReminderArgs{title:String,local_datetime:String}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DateArgs{date:String}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoteArgs{text:String}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TimerArgs{minutes:u32}

fn tool(name:&str,description:&str,properties:Value,required:Value)->Value {
    json!({"type":"function","name":name,"description":description,"strict":true,
        "parameters":{"type":"object","properties":properties,"required":required,"additionalProperties":false}})
}
pub fn tools(enabled:bool)->Value {
    let mut list=vec![tool("get_local_time","Read PC local date/time and UTC offset before resolving relative times.",json!({}),json!([]))];
    if enabled {
        list.extend([
            tool("create_reminder","Create a one-time local Nexus reminder. Explicit user request and future local date/time required.",json!({"title":{"type":"string"},"local_datetime":{"type":"string","description":"YYYY-MM-DDTHH:MM local 24-hour time, no timezone suffix"}}),json!(["title","local_datetime"])),
            tool("list_reminders","Read local Nexus reminders on a date, after local consent.",json!({"date":{"type":"string","description":"YYYY-MM-DD"}}),json!(["date"])),
            tool("create_note","Create a new local Nexus note, only when requested.",json!({"text":{"type":"string"}}),json!(["text"])),
            tool("start_timer","Start the Nexus Widgets timer; whole minutes, 1 to 1440. Never replace an active timer.",json!({"minutes":{"type":"integer"}}),json!(["minutes"])),
        ]);
    }
    json!([{"type":"namespace","name":"nexus","description":"Local Nexus desktop features","tools":list}])
}
fn day(d:NaiveDate)->Result<Day,String>{
    if !(1700..=2500).contains(&d.year()){return Err("Date outside calendar range.".into())}
    Ok(Day{year:d.year(),month:d.month() as u8,day:d.day() as u8})
}
fn date(s:&str)->Result<Day,String>{
    let d=NaiveDate::parse_from_str(s,"%Y-%m-%d").map_err(|_|"Invalid local date.".to_string())?;
    if d.format("%Y-%m-%d").to_string()!=s{return Err("Use YYYY-MM-DD.".into())}
    day(d)
}
pub fn format_local(at:i64)->String{
    let d=Day::from_number(at.div_euclid(DAY_MIN));
    let m=at.rem_euclid(DAY_MIN);
    format!("{:04}-{:02}-{:02}T{:02}:{:02}",d.year,d.month,d.day,m/60,m%60)
}
fn decode<T:serde::de::DeserializeOwned>(s:&str)->Result<T,String>{
    if s.len()>8192{return Err("Action too large.".into())}
    serde_json::from_str(s).map_err(|_|"Invalid action arguments.".to_string())
}
pub enum Call{Time,Action(LocalAction)}
pub fn parse(name:&str,args:&str,enabled:bool)->Result<Call,String>{
    if name=="get_local_time"{let _:Empty=decode(args)?;return Ok(Call::Time)}
    if !enabled{return Err("Nexus actions are disabled.".into())}
    Ok(Call::Action(match name{
        "create_reminder"=>{
            let a:ReminderArgs=decode(args)?;
            let what=a.title.trim();
            if what.is_empty()||what.chars().count()>300||what.chars().any(char::is_control){return Err("Reminder title must contain 1–300 printable characters.".into())}
            let t=NaiveDateTime::parse_from_str(&a.local_datetime,"%Y-%m-%dT%H:%M").map_err(|_|"Invalid local time.".to_string())?;
            if t.format("%Y-%m-%dT%H:%M").to_string()!=a.local_datetime||!matches!(Local.from_local_datetime(&t),LocalResult::Single(_)){return Err("Use an unambiguous local date and time.".into())}
            let at=day(t.date())?.number()*DAY_MIN+i64::from(t.hour())*60+i64::from(t.minute());
            if at<=remind::now(){return Err("Reminder must be in the future.".into())}
            LocalAction::CreateReminder{what:what.into(),at}
        }
        "list_reminders"=>{let a:DateArgs=decode(args)?;LocalAction::ListReminders{day:date(&a.date)?}}
        "create_note"=>{let a:NoteArgs=decode(args)?;let text=a.text.trim();
            if text.is_empty()||text.chars().count()>1000||text.chars().any(|c|c.is_control()&&c!='\n'&&c!='\t'){return Err("Note must contain 1–1000 characters.".into())}
            LocalAction::CreateNote{text:text.into()}
        }
        "start_timer"=>{let a:TimerArgs=decode(args)?;if !(1..=1440).contains(&a.minutes){return Err("Timer must be 1–1440 whole minutes.".into())}LocalAction::StartTimer{minutes:a.minutes}}
        _=>return Err("Unknown Nexus action.".into()),
    }))
}
pub fn begin(ticket:&AtomicU8)->bool{ticket.compare_exchange(0,1,Ordering::AcqRel,Ordering::Acquire).is_ok()}
pub fn dispatch(tx:&EventSender,action:LocalAction)->Result<Value,String>{
    let ticket=Arc::new(AtomicU8::new(0));
    let (reply,rx)=mpsc::channel();
    tx.send(AppEvent::NexusAction{action,ticket:ticket.clone(),reply});
    match rx.recv_timeout(Duration::from_secs(8)){
        Ok(r)=>r,
        Err(_)=>if ticket.compare_exchange(0,2,Ordering::AcqRel,Ordering::Acquire).is_ok(){Err("Local action expired without running.".into())}else{Err("Action result unknown. Check Nexus before repeating.".into())},
    }
}
pub fn result(r:Result<Value,String>)->Value{
    match r{Ok(v)=>json!({"ok":true,"result":v}),Err(e)=>json!({"ok":false,"error":e})}
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn date_validation(){assert!(date("2026-02-29").is_err());assert!(date("2028-2-29").is_err());let d=date("2028-02-29").unwrap();assert_eq!(format_local(d.number()*1440+1080),"2028-02-29T18:00");}
    #[test]fn denied_or_invalid_actions(){assert!(parse("start_timer",r#"{"minutes":5}"#,false).is_err());assert!(parse("start_timer",r#"{"minutes":0}"#,true).is_err());assert!(parse("create_note",r#"{"text":" "}"#,true).is_err());assert!(parse("create_reminder",r#"{"title":"Test","local_datetime":"2000-01-02T18:00"}"#,true).is_err());assert!(parse("shell","{}",true).is_err());}
    #[test]fn only_once(){let t=AtomicU8::new(0);assert!(begin(&t));assert!(!begin(&t));assert!(!begin(&AtomicU8::new(2)));}
}
