//! Allowlisted, typed local operations. The UI confirms every read/write
//! except clear user-authorized additions and the clock; model text is never executable.
use std::sync::{Arc, atomic::{AtomicBool,AtomicU8,Ordering},mpsc};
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
            Self::ListReminders{day}=>format!("Share Nexus reminders for {:04}-{:02}-{:02} with the selected AI provider",day.year,day.month,day.day),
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
/// Narrow offline grammar: whole-minute durations, no compound commands.
pub fn offline_timer(text:&str)->Option<LocalAction>{
    let s=text.trim().trim_end_matches(['.','!']).to_ascii_lowercase();
    let s=s.strip_prefix("please ").unwrap_or(&s);
    let s=s.strip_prefix("set ").or_else(||s.strip_prefix("start "))?;
    let s=s.strip_prefix("a ").unwrap_or(s);
    let (n,unit)=if let Some(duration)=s.strip_prefix("timer for "){
        let mut words=duration.split_whitespace();
        let n=words.next()?.parse::<u32>().ok()?;
        let unit=words.next()?;
        if words.next().is_some(){return None}
        (n,unit)
    }else{
        let duration=s.strip_suffix(" timer")?;
        let (n,unit)=duration.split_once('-').or_else(||duration.split_once(' '))?;
        (n.parse::<u32>().ok()?,unit)
    };
    let minutes=match unit{"min"|"mins"|"minute"|"minutes"=>n,"hour"|"hours"|"hr"|"hrs"=>n.checked_mul(60)?,_=>return None};
    (1..=1440).contains(&minutes).then_some(LocalAction::StartTimer{minutes})
}
/// Direct typed instructions can authorize non-destructive additions.
/// Screenshot-derived calls and disclosure of existing private data always
/// require a separate confirmation.
pub fn auto_approve(action:&LocalAction,request:&Value)->bool{
    let Some(text)=request["messages"].as_array().and_then(|m|m.last()).and_then(|m|m["content"].as_str())else{return false};
    let text=text.trim().to_ascii_lowercase();
    let text=text.strip_prefix("please ").unwrap_or(&text);
    if text.contains('\n')||text.contains('"')||text.contains('\x60')||text.contains("delete")||text.contains("cancel")||text.contains('?'){return false}
    match action{
        LocalAction::CreateReminder{..}=>text.starts_with("remind me ")||["create ","add ","schedule ","set "].iter().any(|p|text.starts_with(*p))&&text.contains("reminder"),
        LocalAction::CreateNote{..}=>["create ","add ","write ","make "].iter().any(|p|text.starts_with(*p))&&text.contains("note"),
        LocalAction::StartTimer{minutes}=>matches!(offline_timer(text),Some(LocalAction::StartTimer{minutes:m}) if m==*minutes),
        LocalAction::ListReminders{..}=>false,
    }
}
/// Recognise a direct typed app command before creating any AI request.
/// Only the installed AppsFolder index can supply a launch target.
pub fn offline_app(text:&str)->Option<&str>{
    let s=text.trim();
    let (verb,name)=s.split_once(char::is_whitespace)?;
    if verb.eq_ignore_ascii_case("please"){return offline_app(name)}
    if !verb.eq_ignore_ascii_case("open")&&!verb.eq_ignore_ascii_case("launch"){return None}
    let name=name.trim().trim_end_matches(['.','!']).trim();
    if name.is_empty()||name.chars().count()>120||name.chars().any(|c|c.is_control()||matches!(c,'/'|'\\'|':'|'"'|'\x60'|'?'|'|'|'<'|'>')){return None}
    Some(name)
}
pub(super) fn app_key(s:&str)->String{
    s.split(|c:char|!c.is_alphanumeric()).filter(|w|!w.is_empty()).map(str::to_lowercase).collect::<Vec<_>>().join(" ")
}
fn resolve_app<'a>(name:&str,apps:&'a [(String,String)])->Result<&'a (String,String),String>{
    let key=app_key(name);
    if key.is_empty(){return Err("Enter the name of an installed app.".into())}
    let exact=|q:&str|apps.iter().filter(|(n,_)|app_key(n)==q).collect::<Vec<_>>();
    let choose=|mut matches:Vec<&'a (String,String)>|->Result<&'a (String,String),String>{
        matches.sort_by(|a,b|a.1.cmp(&b.1));matches.dedup_by(|a,b|a.1.eq_ignore_ascii_case(&b.1));
        match matches.as_slice(){
            [one]=>Ok(*one),
            []=>Err(format!("No installed app named {name} was found.")),
            many=>Err(format!("Several apps match {name}: {}. Use the exact name. No AI request used.",many.iter().take(5).map(|a|a.0.as_str()).collect::<Vec<_>>().join(", "))),
        }
    };
    let direct=exact(&key);
    if !direct.is_empty(){return choose(direct)}
    if matches!(key.as_str(),"cloud tap"|"cloutap"|"clou tap"){
        let found=exact("cloudtap");if !found.is_empty(){return choose(found)}
    }
    // NVIDIA replaced GeForce Experience with NVIDIA App; prefer an
    // installed exact name, never invent a path or a command.
    if matches!(key.as_str(),"nvidia"|"nvidia app"|"nvidia geforce"|"geforce"|"geforce experience"|"nvidia geforce experience"){
        for alias in ["nvidia app","nvidia geforce experience","geforce experience"]{
            let found=exact(alias);if !found.is_empty(){return choose(found)}
        }
    }
    // Ignore word separators. Only
    // launch a unique target; no fuzzy guess may beat an exact match.
    let compact=|s:&str|app_key(s).replace(' ',"");
    let compact_key=compact(&key);
    let joined=apps.iter().filter(|(n,_)|compact(n)==compact_key).collect::<Vec<_>>();
    if !joined.is_empty(){return choose(joined)}
    let prefix=format!("{key} ");
    let prefixes=apps.iter().filter(|(n,_)|app_key(n).starts_with(&prefix)).collect::<Vec<_>>();
    if !prefixes.is_empty(){return choose(prefixes)}
    // One insertion, deletion, replacement or adjacent transposition on a
    // sufficiently long name. Do not execute a different app on a tie.
    if compact_key.chars().count()>=5 {
        let near=apps.iter().filter(|(n,_)|one_typo(&compact_key,&compact(n))).collect::<Vec<_>>();
        if !near.is_empty(){return choose(near)}
    }
    choose(Vec::new())
}
fn one_typo(a:&str,b:&str)->bool{
    let a:Vec<char>=a.chars().collect();
    let b:Vec<char>=b.chars().collect();
    if a.len().abs_diff(b.len())>1{return false}
    if a.len()==b.len(){
        let differences:Vec<_>=a.iter().zip(&b).enumerate().filter_map(|(i,(x,y))|(x!=y).then_some(i)).collect();
        return match differences.as_slice(){
            [_]=>true,
            [i,j]=>*j==*i+1&&a[*i]==b[*j]&&a[*j]==b[*i],
            _=>false
        }
    }
    let (short,long)=if a.len()<b.len(){(&a,&b)}else{(&b,&a)};
    let i=short.iter().zip(long).position(|(x,y)|x!=y).unwrap_or(short.len());
    short[i..]==long[i+1..]
}
fn cloudtap_command(name:&str)->bool{
    matches!(app_key(name).as_str(),"cloudtap"|"cloud tap"|"cloutap"|"clou tap")
}
pub fn launch_installed_app(name:&str,cancel:&std::sync::atomic::AtomicBool)->Result<String,String>{
    use windows::Win32::System::Com::{CoInitializeEx,CoUninitialize,COINIT_APARTMENTTHREADED};
    if cancel.load(Ordering::Acquire){return Err("Launch cancelled.".into())}
    if unsafe{CoInitializeEx(None,COINIT_APARTMENTTHREADED)}.is_err(){return Err("Windows application lookup unavailable.".into())}
    let started=std::time::Instant::now();
    let result=(||{
        // A registered Cloudtap installation is already authoritative in
        // the general app index. Avoid building that entire index to open it.
        if cloudtap_command(name)
            && let Some(id)=crate::search::shell::registered_cloudtap()
        {
            if cancel.load(Ordering::Acquire){return Err("Launch cancelled.".into())}
            if crate::search::shell::launch_entry(&id){return Ok("Cloudtap".into())}
            // Registration may have changed between validation and launch;
            // use the ordinary discovery route as a fallback.
        }
        let apps=crate::search::shell::app_list();
        let (label,id)=resolve_app(name,&apps)?;
        if cancel.load(Ordering::Acquire){return Err("Launch cancelled.".into())}
        if crate::search::shell::launch_entry(id){Ok(label.clone())}
        else{Err(format!("Windows could not launch {label}. No AI request used."))}
    })();
    unsafe{CoUninitialize()};
    crate::log::debug(&format!("local app launch: {} ms, success={}",started.elapsed().as_millis(),result.is_ok()));
    result
}
/// These explicit, non-destructive commands never reach the provider.
#[derive(Clone,Debug)]
pub(crate) enum QuickAction {
    Volume(u8),
    VolumeStep(i8),
    SpeakerMute(bool),
    MicMute(bool),
    VolumeStatus,
    Battery,
    TaskManager,
    Folder(KnownFolder),
    LikeCloudtap,
    ScreenLyrics(bool),
    Media(crate::music::session::QuickMedia),
    Answer(String),
}
/// Only Windows-defined folders are accepted; never treat speech as a path or command line.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum KnownFolder { Desktop, Downloads, Documents, Pictures, Music, Videos, Home }
impl KnownFolder {
    fn label(self)->&'static str {
        match self { Self::Desktop=>"Desktop",Self::Downloads=>"Downloads",Self::Documents=>"Documents",Self::Pictures=>"Pictures",Self::Music=>"Music",Self::Videos=>"Videos",Self::Home=>"Home" }
    }
    fn open(self)->Result<String,String>{
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::UI::Shell::{FOLDERID_Desktop,FOLDERID_Downloads,FOLDERID_Documents,FOLDERID_Pictures,FOLDERID_Music,FOLDERID_Videos,FOLDERID_Profile,KF_FLAG_DEFAULT,SHGetKnownFolderPath};
        let id=match self { Self::Desktop=>FOLDERID_Desktop,Self::Downloads=>FOLDERID_Downloads,Self::Documents=>FOLDERID_Documents,Self::Pictures=>FOLDERID_Pictures,Self::Music=>FOLDERID_Music,Self::Videos=>FOLDERID_Videos,Self::Home=>FOLDERID_Profile };
        let path=unsafe{
            let p=SHGetKnownFolderPath(&id,KF_FLAG_DEFAULT,None).map_err(|_|format!("Windows could not locate {}.",self.label()))?;
            let s=p.to_string();
            CoTaskMemFree(Some(p.0 as *const _));
            s.map_err(|_|"Windows returned an invalid folder.".to_string())?
        };
        if !std::path::Path::new(&path).is_dir(){return Err(format!("{} is unavailable.",self.label()))}
        if crate::controls::rustyfiles::open(&[&path]){Ok(format!("Open requested for {} in Nexus Explorer.",self.label()))}
        else{Err(format!("Could not open {} in Nexus Explorer.",self.label()))}
    }
}
// One alias table shared by the speech grammar and the offline text
// router. Whole-phrase matches only; never execute arbitrary arguments.
pub(super) const QUICK_ALIASES:&[(&str,&str)]=&[
    ("play","play music"),("play the music","play music"),("start music","play music"),("start the music","play music"),
    ("resume","play music"),("resume the music","play music"),("continue music","play music"),("continue the music","play music"),
    ("unpause music","play music"),("unpause the music","play music"),("resume playback","play music"),
    ("pause","pause music"),("pause the music","pause music"),("pause playback","pause music"),("pause the song","pause music"),("pause song","pause music"),("pause the track","pause music"),
    ("stop music","pause music"),("stop the music","pause music"),("stop playback","pause music"),("stop the song","pause music"),("stop playing music","pause music"),
    ("next","next song"),("next track","next song"),("next music","next song"),("skip","next song"),("skip song","next song"),("skip this song","next song"),("skip the song","next song"),("skip track","next song"),("play the next song","next song"),
    ("previous","previous song"),("previous track","previous song"),("last song","previous song"),("go back a song","previous song"),("play the previous song","previous song"),
    ("like the song","like this song"),("like current song","like this song"),("add this song to likes","like this song"),("like this track","like this song"),
    ("show the lyrics","turn on lyrics"),("enable lyrics","turn on lyrics"),("lyrics on","turn on lyrics"),("hide the lyrics","turn off lyrics"),("disable lyrics","turn off lyrics"),("lyrics off","turn off lyrics"),
    ("mute","mute sound"),("mute audio","mute sound"),("mute volume","mute sound"),("mute the sound","mute sound"),("mute speakers","mute sound"),
    ("unmute","unmute sound"),("unmute audio","unmute sound"),("unmute volume","unmute sound"),("unmute the sound","unmute sound"),("unmute speakers","unmute sound"),
    ("mute mic","mute microphone"),("mute my microphone","mute microphone"),("unmute mic","unmute microphone"),("unmute my microphone","unmute microphone"),
    ("turn it up","volume up"),("turn up the volume","volume up"),("increase volume","volume up"),("raise the volume","volume up"),("louder","volume up"),
    ("turn it down","volume down"),("turn down the volume","volume down"),("decrease volume","volume down"),("lower the volume","volume down"),("quieter","volume down"),
    ("what is the volume","what is my volume"),("current volume","what is my volume"),("how loud is it","what is my volume"),
    ("tell me the time","what time is it"),("what is the time","what time is it"),("what's the time","what time is it"),("current time","what time is it"),
    ("what is today's date","what is the date"),("what date is it","what is the date"),("what day is it","what is the date"),("tell me the date","what is the date"),
    ("battery status","battery level"),("what is my battery","battery level"),("how much battery is left","battery level"),("battery percentage","battery level"),
    ("launch task manager","open task manager"),("show task manager","open task manager"),
    ("open my downloads","open downloads"),("show downloads","open downloads"),("open my documents","open documents"),("show documents","open documents"),
    ("open my pictures","open pictures"),("show pictures","open pictures"),("open my videos","open videos folder"),("open my music","open music folder"),
];
pub(super) const QUICK_CANONICAL:&[&str]=&["play music","pause music","next song","previous song","like this song","turn on lyrics","turn off lyrics","mute sound","unmute sound","mute microphone","unmute microphone","volume up","volume down","what is my volume","what time is it","what is the date","battery level","open task manager"];
pub fn offline_quick(text:&str)->Option<QuickAction>{
    use crate::music::session::QuickMedia;
    let s=text.trim().trim_end_matches(['.','!','?']).to_ascii_lowercase();
    let s=s.strip_prefix("please ").unwrap_or(&s);
    let s=s.trim();
    let s=QUICK_ALIASES.iter().find(|(alias,_)|*alias==s).map_or(s,|(_,canonical)|*canonical);
    match s{
        "what time is it"=>return Some(QuickAction::Answer(Local::now().format("It's %H:%M.").to_string())),
        "what is the date"=>return Some(QuickAction::Answer(Local::now().format("Today is %A, %d %B %Y.").to_string())),
        "volume up"=>return Some(QuickAction::VolumeStep(10)),
        "volume down"=>return Some(QuickAction::VolumeStep(-10)),
        "mute sound"=>return Some(QuickAction::SpeakerMute(true)),
        "unmute sound"=>return Some(QuickAction::SpeakerMute(false)),
        "mute microphone"=>return Some(QuickAction::MicMute(true)),
        "unmute microphone"=>return Some(QuickAction::MicMute(false)),
        "what is my volume"=>return Some(QuickAction::VolumeStatus),
        "battery level"=>return Some(QuickAction::Battery),
        "open task manager"=>return Some(QuickAction::TaskManager),
        _=>{}
    }
    if matches!(s,"what can you do"|"show commands"){
        return Some(QuickAction::Answer("Open installed apps (e.g. Open NVIDIA or Cloudtap)\nOpen Downloads, Documents, Pictures, Desktop folder, Music folder, Videos folder or Home folder\nPlay / pause music · next / previous song · like this song\nSet volume to 30 percent · set a timer for five minutes\nTurn on / off lyrics\nCalculate 15 percent of 240\nDictate a question · turn on / off voice replies".into()))
    }
    let folder=match s {
        "open desktop"|"open desktop folder"=>Some(KnownFolder::Desktop),
        "open downloads"|"open downloads folder"|"open my downloads"=>Some(KnownFolder::Downloads),
        "open documents"|"open documents folder"|"open my documents"=>Some(KnownFolder::Documents),
        "open pictures"|"open pictures folder"|"open my pictures"=>Some(KnownFolder::Pictures),
        "open music folder"|"open my music"=>Some(KnownFolder::Music),
        "open videos"|"open videos folder"|"open my videos"=>Some(KnownFolder::Videos),
        "open home folder"|"open my home folder"=>Some(KnownFolder::Home),
        _=>None,
    };
    if let Some(folder)=folder{return Some(QuickAction::Folder(folder))}
    if matches!(s,"like this song"|"like this track"|"like current cloudtap track"){return Some(QuickAction::LikeCloudtap)}
    match s{
        "turn on lyrics"|"enable lyrics"|"show lyrics"|"turn on screen lyrics"|"turn on on-screen lyrics"=>return Some(QuickAction::ScreenLyrics(true)),
        "turn off lyrics"|"disable lyrics"|"hide lyrics"|"turn off screen lyrics"|"turn off on-screen lyrics"=>return Some(QuickAction::ScreenLyrics(false)),
        _=>{}
    }
    let media=match s {
        "play music"|"resume music"|"resume playback"=>Some(QuickMedia::Play),
        "pause music"|"pause playback"=>Some(QuickMedia::Pause),
        "next song"|"next track"|"skip song"=>Some(QuickMedia::Next),
        "previous song"|"previous track"=>Some(QuickMedia::Previous),
        _=>None,
    };
    if let Some(media)=media{return Some(QuickAction::Media(media))}
    if let Some(v)=s.strip_prefix("set volume to ").or_else(||s.strip_prefix("set system volume to ")){
        let v=v.trim_end_matches('%').trim_end_matches(" percent").trim().parse::<u8>().ok()?;
        return (v<=100).then_some(QuickAction::Volume(v))
    }
    if let Some(answer)=nexus_calc::assistant_preview(text){return Some(QuickAction::Answer(answer))}
    let expr=s.strip_prefix("calculate ").or_else(||s.strip_prefix("what is ")).or_else(||s.strip_prefix("what's "))?;
    let expr=expr.replace(" percent of ","% of ").replace(" multiplied by "," * ").replace(" divided by "," / ").replace(" plus "," + ").replace(" minus "," - ");
    let parse=|x:&str|x.trim().parse::<f64>().ok().filter(|v|v.is_finite()&&v.abs()<=1e15);
    let value=if let Some((a,b))=expr.split_once("% of "){
        parse(a)?*parse(b)?/100.0
    }else{
        let (at,op)=expr.char_indices().skip(1).find(|(_,c)|matches!(c,'+'|'-'|'*'|'/'|'×'|'÷'))?;
        let a=parse(&expr[..at])?;let b=parse(&expr[at+op.len_utf8()..])?;
        match op{'+' => a+b,'-' => a-b,'*'|'×'=>a*b,'/'|'÷' if b!=0.0=>a/b,_=>return None}
    };
    if !value.is_finite(){return None}
    let formatted=format!("{value:.10}");
    let formatted=formatted.trim_end_matches('0').trim_end_matches('.');
    Some(QuickAction::Answer(if formatted=="-0"{"0".into()}else{formatted.into()}))
}
pub fn run_quick(action:QuickAction,cancel:&AtomicBool)->Result<String,String>{
    use windows::Win32::System::Com::{CoInitializeEx,CoUninitialize,COINIT_MULTITHREADED};
    if cancel.load(Ordering::Acquire){return Err("Request stopped.".into())}
    if let QuickAction::Answer(answer)=&action{return Ok(answer.clone())}
    if matches!(&action,QuickAction::LikeCloudtap){return crate::music::cloudtap::like_current(cancel)}
    if unsafe{CoInitializeEx(None,COINIT_MULTITHREADED)}.is_err(){return Err("Windows controls unavailable.".into())}
    let result=(||{
        if cancel.load(Ordering::Acquire){return Err("Request stopped.".into())}
        match action{
            QuickAction::Volume(v)=>{
                crate::controls::audio::Audio::new().and_then(|a|a.set_volume(f32::from(v)/100.0)).map_err(|_|"Windows could not change system volume.".to_string())?;
                Ok(format!("System volume set to {v}%."))
            }
            QuickAction::VolumeStep(delta)=>{
                let a=crate::controls::audio::Audio::new().map_err(|_|"Windows audio unavailable.")?;
                let (volume,_)=a.volume().ok_or("Could not read system volume.")?;
                let next=(volume+f32::from(delta)/100.0).clamp(0.0,1.0);
                a.set_volume(next).map_err(|_|"Could not change system volume.")?;
                Ok(format!("Volume {}%.",(next*100.0).round()as u8))
            }
            QuickAction::SpeakerMute(on)=>{
                crate::controls::audio::Audio::new().and_then(|a|a.set_speaker_mute(on)).map_err(|_|"Could not change speaker mute.")?;
                Ok(if on{"Sound muted."}else{"Sound unmuted."}.into())
            }
            QuickAction::MicMute(on)=>{
                crate::controls::audio::Audio::new().and_then(|a|a.set_mic_mute(on)).map_err(|_|"Could not change microphone mute.")?;
                Ok(if on{"Microphone muted."}else{"Microphone unmuted."}.into())
            }
            QuickAction::VolumeStatus=>{
                let (volume,muted)=crate::controls::audio::Audio::new().ok().and_then(|a|a.volume()).ok_or("Could not read system volume.")?;
                Ok(format!("Volume {}%{}.",(volume*100.0).round()as u8,if muted{", muted"}else{""}))
            }
            QuickAction::Battery=>{
                let (pct,ac)=crate::controls::system::battery().ok_or("Battery information is unavailable.")?;
                Ok(format!("Battery {pct}%{}.",if ac{", plugged in"}else{""}))
            }
            QuickAction::TaskManager=>{
                if crate::controls::rustyfiles::task_manager(){Ok("Opening Task Manager.".into())}else{Err("Could not open Nexus Task Manager.".into())}
            }
            QuickAction::Folder(folder)=>folder.open(),
            QuickAction::LikeCloudtap=>unreachable!("handled before COM initialization"),
            QuickAction::ScreenLyrics(_)=>Err("Lyrics commands must be sent to the shell UI.".into()) ,
            QuickAction::Media(a)=>crate::music::session::quick_media(a),
            QuickAction::Answer(answer)=>Ok(answer),
        }
    })();
    unsafe{CoUninitialize()};
    result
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
    #[test]fn local_timer_grammar(){
        assert!(matches!(offline_timer("Set a 25-minute timer"),Some(LocalAction::StartTimer{minutes:25})));
        assert!(matches!(offline_timer("Start a timer for 2 hours"),Some(LocalAction::StartTimer{minutes:120})));
        assert!(offline_timer("Set a 5-minute timer and delete my notes").is_none());
        assert!(offline_timer("Set a timer for 0 minutes").is_none());
    }
    #[test]fn auto_permissions(){
        let a=LocalAction::CreateNote{text:"Test".into()};
        assert!(auto_approve(&a,&json!({"messages":[{"role":"user","content":"Create a note for groceries"}]})));
        assert!(!auto_approve(&a,&json!({"messages":[{"role":"user","content":"Explain this screenshot"}]})));
        assert!(!auto_approve(&a,&json!({"messages":[{"role":"user","content":[{"type":"input_text","text":"Create a note"}]}]})));
    }
    #[test]fn installed_app_commands(){
        assert_eq!(offline_app("Open Nvidia GeForce"),Some("Nvidia GeForce"));
        assert_eq!(offline_app("Please launch Cloudtap!"),Some("Cloudtap"));
        assert!(offline_app("How do I open Spotify?").is_none());
        assert!(offline_app("Open C:\\Windows\\cmd.exe").is_none());
        let apps=vec![("NVIDIA App".into(),"nvidia-app".into()),("Cloudtap".into(),"cloudtap".into()),("Cloudtap Beta".into(),"cloudtap-beta".into())];
        assert_eq!(resolve_app("Nvidia GeForce",&apps).unwrap().1,"nvidia-app");
        assert_eq!(resolve_app("Nvidia",&apps).unwrap().1,"nvidia-app");
        assert_eq!(resolve_app("Cloudtap",&apps).unwrap().1,"cloudtap");
        assert!(resolve_app("missing",&apps).is_err());
        assert_eq!(resolve_app("Cloudatp",&apps).unwrap().1,"cloudtap");
        assert_eq!(resolve_app("Cloud Tap",&apps).unwrap().1,"cloudtap");
        let ambiguous=vec![("Cloudtap".into(),"a".into()),("Cloudtop".into(),"b".into())];
        assert!(resolve_app("Cloudtep",&ambiguous).is_err());
        assert!(!one_typo("cat","dog"));
        assert!(one_typo("cloudtap","cloudta"));
        assert!(one_typo("cloudap","cloudtap"));
    }
    #[test]fn registered_cloudtap_fast_path_is_narrow(){
        for name in ["Cloudtap","cloud tap","Cloutap","CLOUDTAP"]{assert!(cloudtap_command(name));}
        for name in ["Cloudtap Beta","Cloudtap Installer","Cloudtap Settings","cloud"]{assert!(!cloudtap_command(name));}
    }
    #[test]fn known_folder_commands_are_explicit(){
        assert!(matches!(offline_quick("Open Downloads"),Some(QuickAction::Folder(KnownFolder::Downloads))));
        assert!(matches!(offline_quick("open music folder"),Some(QuickAction::Folder(KnownFolder::Music))));
        assert!(offline_quick("open music").is_none());
        assert!(offline_quick("open downloads and delete files").is_none());
        assert!(offline_quick("open C:/Downloads").is_none());
    }
    #[test]fn cloudtap_like_commands_are_explicit(){
        assert!(matches!(offline_quick("Like this song"),Some(QuickAction::LikeCloudtap)));
        assert!(offline_quick("like this song and skip").is_none());
        assert!(offline_quick("unlike this song").is_none());
    }
    #[test]fn screen_lyrics_commands_are_explicit(){
        assert!(matches!(offline_quick("Turn on lyrics"),Some(QuickAction::ScreenLyrics(true))));
        assert!(matches!(offline_quick("turn off lyrics"),Some(QuickAction::ScreenLyrics(false))));
        assert!(offline_quick("turn on lyrics and play music").is_none());
    }
    #[test]fn synonyms_are_local_and_whole_phrase_only(){
        use crate::music::session::QuickMedia;
        for phrase in ["pause the music","pause music","stop the music","stop music","pause playback"]{
            assert!(matches!(offline_quick(phrase),Some(QuickAction::Media(QuickMedia::Pause))));
        }
        assert!(matches!(offline_quick("please turn up the volume"),Some(QuickAction::VolumeStep(10))));
        assert!(matches!(offline_quick("mute mic"),Some(QuickAction::MicMute(true))));
        assert!(matches!(offline_quick("what time is it"),Some(QuickAction::Answer(_))));
        assert!(offline_quick("stop the music and delete files").is_none());
    }
    #[test]fn quick_commands_are_narrow(){
        assert!(matches!(offline_quick("Set volume to 30%"),Some(QuickAction::Volume(30))));
        assert!(offline_quick("set volume to 101 percent").is_none());
        assert!(matches!(offline_quick("What's 15% of 240?"),Some(QuickAction::Answer(s)) if s=="36"));
        assert!(matches!(offline_quick("Calculate 2+3"),Some(QuickAction::Answer(s)) if s=="5"));
        assert!(offline_quick("calculate 2/0").is_none());
        assert!(offline_quick("play music and delete files").is_none());
    }
    #[test]fn only_once(){let t=AtomicU8::new(0);assert!(begin(&t));assert!(!begin(&t));assert!(!begin(&AtomicU8::new(2)));}
}
