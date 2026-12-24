//! Native island chat. Optional DPAPI-protected Groq key; no persistent transcript.
//! OAuth runs only after clicking Sign in; the local worker owns credentials.
use std::sync::{Arc,atomic::{AtomicBool,Ordering},mpsc};
use serde_json::{Value,json};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::Graphics::DirectWrite::{IDWriteTextLayout,DWRITE_TEXT_METRICS,DWRITE_TEXT_RANGE,DWRITE_FONT_WEIGHT,DWRITE_FONT_STYLE_ITALIC};
use windows::Foundation::Numerics::Vector2;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState,VIRTUAL_KEY,VK_SHIFT};
use super::bridge::{self,Kind,Notice,Operation};
use super::actions::LocalAction;
use super::usage::{self,Provider,ExternalSnapshot};
use super::voice::{self,Mode as VoiceMode,Notice as VoiceNotice};
use crate::config::Rgba;
use crate::events::AppEvent;
use crate::layout::RectF;
use crate::panels::Ctx;
use crate::ui::hit::{Action,HitRegion};
use crate::ui::painter::{Align,Painter,TextStyle};
use crate::ui::textbox::TextBox;

const SETUP:usize=0;
const REFRESH:usize=1;
const USAGE:usize=3;
const NEW:usize=5;
const INPUT:usize=6;
const SEND:usize=7;
const CAPTURE:usize=8;
const REMOVE_IMAGE:usize=9;
const STOP:usize=10;
const APPROVE:usize=11;
const DENY:usize=12;
const DISCONNECT:usize=14;
const COPY:usize=16;
const EDIT:usize=17;
const REGENERATE:usize=18;
const USAGE_DETAILS:usize=19;
const PEN:usize=20;
const HIGHLIGHT:usize=21;
const UNDO_MARK:usize=22;
const VOICE_WAKE:usize=23;
const VOICE_ONCE:usize=24;
const VOICE_DICTATE:usize=25;
const USAGE_GROQ:usize=26;
const USAGE_CODEX:usize=27;
const USAGE_CLAUDE:usize=28;
const USAGE_REFRESH:usize=29;

struct Active{id:u64,cancel:Arc<AtomicBool>,local:bool}
struct Approval{action:LocalAction,reply:mpsc::Sender<bool>}
struct Attachment{png:Vec<u8>,pixels:Vec<u8>,bitmap:Option<ID2D1Bitmap1>,width:u32,height:u32,strokes:Vec<Mark>}
struct Mark{points:Vec<(f32,f32)>,highlight:bool}
struct Model{slug:String,label:String}

#[derive(Default)]
pub(super) struct NativeAssistant{
    checked:bool,
    runtime_ready:bool,
    sharing:bool,
    account:String,
    models:Vec<Model>,
    selected:Option<usize>,
    active:Option<Active>,
    approval:Option<Approval>,
    input:TextBox,
    history:Vec<Value>,
    transcript:Vec<String>,
    partial:String,
    status:String,
    attachment:Option<Attachment>,
    scroll:f32,
    scroll_max:f32,
    desired_height:f32,
    last_prompt:String,
    last_answer:String,
    replayable:bool,
    usage_details:bool,
    annotation:RectF,
    pen:Option<bool>,
    marking:bool,
    last_usage:String,
    quota:Option<super::usage::Snapshot>,
    usage_provider:Provider,
    codex_usage:Option<ExternalSnapshot>,
    claude_usage:Option<ExternalSnapshot>,
    usage_pending:Option<Provider>,
    usage_error:Option<(Provider,String)>,
    usage_last_refresh:Option<u64>,
    voice:Option<voice::Session>,
    voice_status:String,
    voice_ready:bool,
    voice_armed:bool,
    voice_turn:bool,
    voice_speaking:bool,
    voice_resume:bool,
    voice_result_until:u64,
    voice_replies_off:bool,
    voice_popup:Option<crate::popups::PopupKind>,
}

impl Drop for NativeAssistant{
    fn drop(&mut self){
        if let Some(active)=&self.active{active.cancel.store(true,Ordering::Release)}
        if let Some(p)=self.approval.take(){let _=p.reply.send(false);}
    }
}

fn faint(c:Rgba,a:u8)->Rgba{Rgba(c.0,c.1,c.2,a)}
fn style(color:Rgba,size:f32)->TextStyle{TextStyle{color,size,..Default::default()}}
fn button(p:&mut Painter,r:RectF,label:&str,id:usize,primary:bool,enabled:bool,hits:&mut Vec<HitRegion>){
    let t=p.theme.clone();
    p.round_rect(r,8.0,faint(if primary{t.accent}else{t.text},if enabled{if primary{0x60}else{0x18}}else{0x08}));
    p.text(label,r,&TextStyle{color:if enabled{t.text}else{t.subtext},size:11.0,weight:600,align:Align::Center,..Default::default()});
    if enabled{hits.push(HitRegion{rect:r,action:Action::Ai(id),drag:false})}
}
impl NativeAssistant{
    pub fn on_open(&mut self,ctx:&mut Ctx){
        if !self.checked&&self.active.is_none(){self.refresh(ctx)}

    }
    pub fn on_close(&mut self){
        self.input.keys.release();
        self.marking=false;
        if self.voice.as_ref().is_some_and(|s|s.mode!=VoiceMode::Wake){self.stop_voice();}
        // Leaving the tab never approves a pending write/read.
        if let Some(p)=self.approval.take(){let _=p.reply.send(false);}
    }
    fn begin(&mut self,op:Operation,ctx:&Ctx){
        if self.active.is_some(){return}
        let local=matches!(&op,Operation::Local{..}|Operation::LaunchApp{..}|Operation::Quick{..});
        let (id,cancel,kind)=bridge::start(op,ctx.tx.clone(),true);
        self.active=Some(Active{id,cancel,local});
        self.status=match kind{
            Kind::Session=>"Checking connection…",Kind::SignIn=>"Complete sign-in in your browser…",
            Kind::Models=>"Loading your models…",Kind::Disconnect=>"Disconnecting…",Kind::Turn=>"Thinking…",
        }.into();
        if local{self.status="Working locally…".into();}
    }
    fn refresh(&mut self,ctx:&Ctx){
        if self.active.is_some(){return}
        self.checked=true;
        self.quota=None;
        self.last_usage.clear();
        self.runtime_ready=bridge::groq_runtime().is_some();
        if !self.runtime_ready{
            self.sharing=false;self.status="Groq needs Node.js 22.12+. Install it and restart Nexus.".into();
        }else{self.begin(Operation::Session,ctx)}
    }
    fn clear(&mut self){
        self.history.clear();self.transcript.clear();self.partial.clear();self.input.set("");self.attachment=None;self.scroll=0.0;self.desired_height=0.0;self.last_prompt.clear();self.last_answer.clear();self.replayable=false;self.pen=None;self.marking=false;
    }
    fn session(&mut self,value:&Value,ctx:&Ctx){
        self.quota=None;
        self.last_usage.clear();
        self.sharing=value["sharing"].as_bool().unwrap_or(false)&&value["status"]=="connected";
        self.account=value["identity"]["email"].as_str().or_else(||value["identity"]["name"].as_str()).unwrap_or("Groq").to_string();
        self.models.clear();self.selected=None;
        if self.sharing{self.begin(Operation::Models,ctx)}
        else{
            self.status=value["error"]["message"].as_str().unwrap_or("Connect a Groq Free-plan API key.").to_string();
        }
    }
    /// Typed and recognised commands share the exact same local-only route.
    fn local_operation(text:&str)->Option<Operation>{
        if let Some(action)=super::actions::offline_timer(text){return Some(Operation::Local{action})}
        if let Some(action)=super::actions::offline_quick(text){return Some(Operation::Quick{action})}
        super::actions::offline_app(text).map(|name|Operation::LaunchApp{name:name.to_string()})
    }
    fn submit_local(&mut self,text:&str,op:Operation,ctx:&Ctx){
        self.last_prompt=text.to_string();self.replayable=false;self.last_answer.clear();
        // Keep local command receipts visible without adding them to provider history.
        self.transcript.push(format!("You\n{text}"));
        self.partial.clear();self.scroll=0.0;
        self.begin(op,ctx);
    }
    fn stop_voice(&mut self){
        self.voice=None;
        self.voice_ready=false;
        self.voice_armed=false;self.voice_turn=false;self.voice_speaking=false;self.voice_resume=false;
        self.voice_status.clear();
    }
    pub fn on_visibility(&mut self,visible:bool){
        if !visible&&self.voice.is_some(){self.stop_voice();}
    }
    pub fn voice_active(&self)->bool{self.voice.is_some()&&self.voice_ready}
    fn feedback(&mut self,title:&str,detail:&str,duration_ms:u64,animated:bool){
        self.voice_popup=Some(crate::popups::PopupKind::Voice{
            title:title.chars().take(100).collect(),detail:detail.chars().take(180).collect(),duration_ms,animated
        });
    }
    pub fn take_popups(&mut self)->Vec<crate::popups::PopupKind>{self.voice_popup.take().into_iter().collect()}
    fn start_voice(&mut self,mode:VoiceMode,ctx:&Ctx){
        self.voice_ready=false;
        self.voice_status="Starting Windows microphone…".into();
        match voice::start(mode,ctx.tx.clone(),ctx.cfg.speech.clone()){Ok(s)=>self.voice=Some(s),Err(e)=>self.voice_status=e}
    }
    fn toggle_voice(&mut self,mode:VoiceMode,ctx:&Ctx){
        if self.voice.is_some(){
            self.stop_voice();
            return
        }
        self.start_voice(mode,ctx);
    }
    fn send(&mut self,ctx:&Ctx){
        if self.active.is_some(){return}
        let text=self.input.text().trim().to_owned();
        if text.is_empty(){return}
        if self.attachment.is_none() && let Some(op)=Self::local_operation(&text){
            self.input.set("");
            self.submit_local(&text,op,ctx);
            return
        }
        if !self.sharing{return}
        let Some(model)=self.selected.and_then(|i|self.models.get(i)).map(|m|m.slug.clone())else{self.status="Select an eligible model first.".into();return};
        if text.len()>4000 {self.status="Message too long.".into();return}
        if self.attachment.is_some()&&!model.starts_with("qwen/"){self.status="Select Qwen to send screenshots.".into();return}
        if self.history.len()>10{let drop=self.history.len()-10;self.history.drain(..drop);}
        let content=if let Some(a)=self.attachment.as_ref(){
            let png=match a.annotated_png(){Ok(p)=>p,Err(e)=>{self.status=e;return}};
            json!([{"type":"input_text","text":text},{"type":"input_image","image_url":bridge::image_url(&png)}])
        }else{json!(text)};
        self.last_prompt=text.clone();self.last_answer.clear();self.replayable=content.is_string();self.attachment=None;self.pen=None;self.marking=false;
        self.transcript.push(format!("You\n{text}{}",if content.is_array(){"\n[Selected screenshot attached]"}else{""}));
        self.history.push(json!({"role":"user","content":content}));
        self.input.set("");self.partial.clear();self.scroll=0.0;
        self.begin(Operation::Turn{model,messages:self.history.clone(),allow_actions:true},ctx);
    }
    fn stop(&mut self){
        if let Some(a)=&self.active{a.cancel.store(true,Ordering::Release);self.status="Stopping…".into()}
        if let Some(p)=self.approval.take(){let _=p.reply.send(false);}
    }
    pub fn on_event(&mut self,e:&AppEvent,ctx:&mut Ctx)->bool{
        match e{
            AppEvent::AssistantUsage{provider,result}=>{
                if self.usage_pending!=Some(*provider){return false}
                self.usage_pending=None;
                match result{
                    Ok(snapshot)=>{
                        match provider{Provider::Codex=>self.codex_usage=Some(snapshot.clone()),Provider::Claude=>self.claude_usage=Some(snapshot.clone()),_=>{}}
                        self.usage_error=None;
                    }
                    Err(message)=>self.usage_error=Some((*provider,message.clone())),
                }
                true
            }
            AppEvent::AssistantVoice{id,notice}=>{
                if !self.voice.as_ref().is_some_and(|s|s.id==*id){return false}
                match notice{
                    VoiceNotice::Ready=>{
                        self.voice_ready=true;
                        self.voice_status=match self.voice.as_ref().map(|s|s.mode){
                            Some(VoiceMode::Wake)=>"",
                            Some(VoiceMode::Dictate)=>"Speak a question · review before sending",
                            _=>"Listening · say a command",
                        }.into();
                    }
                    VoiceNotice::LocalRecording=>{
                        self.voice_ready=true;
                        self.voice_status="Local recording · speak for up to 8 seconds".into();
                    }
                    VoiceNotice::Transcribing=>{
                        self.voice_status="Transcribing locally · no AI requests".into();
                    }
                    VoiceNotice::Wake=>{
                        self.voice_armed=true;
                        self.voice_status="Listening…".into();
                        self.feedback("Listening…","",8500,true);
                    }
                    VoiceNotice::WakeExpired=>{
                        self.voice_armed=false;
                        if !self.voice_speaking{self.voice_status.clear();self.feedback("Nexus","Listening ended",650,false);}
                    }
                    VoiceNotice::Spoken=>{
                        self.voice_speaking=false;
                        self.voice_status.clear();
                        let text=self.last_answer.clone();
                        if !text.is_empty(){self.feedback("Nexus",&text,3500,false);}
                    }
                    VoiceNotice::Command{heard,command:text}=>{
                        self.voice_armed=false;
                        if text=="dictate a question"&&self.active.is_none(){
                            if self.attachment.is_some()||!self.input.text().trim().is_empty(){
                                self.voice_status="Clear the message and attachment before dictating.".into();
                                return true
                            }
                            self.voice=None;
                            self.voice_resume=true;
                            self.start_voice(VoiceMode::Dictate,ctx);
                            return true
                        }
                        if text=="turn off voice replies"||text=="turn on voice replies"{
                            self.voice_replies_off=text=="turn off voice replies";
                            self.voice_status=if self.voice_replies_off{"Voice replies off"}else{"Voice replies on"}.into();
                            let status=self.voice_status.clone();
                            self.feedback("Nexus",&status,3000,false);
                            return true
                        }
                        let once=self.voice.as_ref().is_some_and(|s|s.mode==VoiceMode::Once);
                        if once{self.stop_voice();}
                        if self.active.is_some(){self.voice_status="Assistant busy".into();self.feedback("Nexus","Busy",2500,false);}
                        else if let Some(op)=Self::local_operation(text){
                            // Display recognized wording; route only the verified
                            // canonical action. Never send this command to Groq.
                            self.submit_local(heard,op,ctx);
                            self.voice_turn=true;
                            self.voice_status="Working…".into();
                            self.feedback(heard,"Working…",12000,true);
                        }else{self.feedback("Nexus","Command not available",3000,false);}
                    }
                    VoiceNotice::Draft(text)=>{
                        if !self.voice.as_ref().is_some_and(|s|s.mode==VoiceMode::Dictate){return false}
                        let resume=self.voice_resume;
                        self.stop_voice();
                        if resume{self.start_voice(VoiceMode::Wake,ctx);}
                        if self.input.text().trim().is_empty(){
                            self.input.set(text);
                            self.status="Voice draft ready. Review it, then press Send.".into();
                        }else{
                            self.status="Voice draft discarded because the input changed.".into();
                        }
                    }
                    VoiceNotice::Ended(message)=>{
                        let resume=self.voice_resume;
                        self.stop_voice();
                        if resume{self.start_voice(VoiceMode::Wake,ctx);}else{self.voice_status=message.clone();}
                    }
                }
                true
            }
            AppEvent::AssistantImage(image)=>{
                match crate::render::image::upload_pbgra(ctx.dev,image.width,image.height,&image.pixels) {
                    Ok(bitmap)=>{
                        self.attachment=Some(Attachment{png:image.png.clone(),pixels:image.pixels.clone(),bitmap:Some(bitmap),width:image.width,height:image.height,strokes:Vec::new()});self.pen=None;
                        self.status="Screenshot ready. It is sent only when you press Send.".into();
                    }
                    Err(_)=>self.status="Could not preview the screenshot; it was not attached.".into(),
                }
                true
            }
            AppEvent::AssistantNotice{id,notice}=>{
                if !self.active.as_ref().is_some_and(|a|a.id==*id){return false}
                let was_local=self.active.as_ref().is_some_and(|a|a.local);
                match notice{
                    Notice::Delta(s)=>{if self.partial.len()<128_000{self.partial.push_str(s)}}
                    Notice::Quota(value)=>{if !was_local{self.quota=super::usage::Snapshot::parse(value,unsafe{GetTickCount64()});}}
                    Notice::Approve{action,reply}=>{
                        if self.active.as_ref().is_some_and(|a|a.cancel.load(Ordering::Acquire)){let _=reply.send(false);}
                        else{self.approval=Some(Approval{action:action.clone(),reply:reply.clone()});self.scroll=0.0;self.status="Review the local action (30 seconds).".into();}
                    }
                    Notice::ApprovalEnded=>{self.approval=None;self.scroll=0.0;}
                    Notice::ActionResult{description,result}=>{
                        self.partial.clear();self.replayable=false;
                        let actual=if result["ok"]==true{
                            if result["result"]["already_exists"]==true{"Already exists; nothing duplicated.".to_string()}
                            else if result["result"]["reminders"].is_array(){format!("Read {} reminder(s).",result["result"]["reminders"].as_array().map_or(0,Vec::len))}
                            else if let Some(app)=result["result"]["app"].as_str(){format!("Launch requested for {app}.")}
                            else{"Completed in Nexus.".to_string()}
                        }else{result["error"].as_str().unwrap_or("Local action failed.").to_string()};
                        let role=if result["ok"]==true{"Nexus action"}else{"Action failed"};
                        let detail=if was_local&&result["ok"]==true&&result["result"]["app"].is_null(){description.clone()}else if description==&actual{actual}else{format!("{description}\n{actual}")};
                        self.transcript.push(format!("{role}\n{detail}"));self.status.clear();self.scroll=0.0;
                    }
                    Notice::Done{kind,value}=>{
                        self.active=None;self.approval=None;
                        match kind{
                            Kind::Session|Kind::SignIn|Kind::Disconnect=>self.session(value,ctx),
                            Kind::Models=>{
                                self.models=value.as_array().into_iter().flatten().filter_map(|m|{
                                    let slug=m["slug"].as_str()?;let label=m["displayName"].as_str()?;
                                    if slug!="qwen/qwen3.8-27b"{return None}
                                    Some(Model{slug:slug.into(),label:label.into()})
                                }).collect();
                                self.selected=if !self.models.is_empty(){Some(0)}else{None};
                                self.status=if self.models.is_empty(){"Qwen is unavailable."}else{""}.into();
                            }
                            Kind::Turn=>{
                                let text=value["text"].as_str().unwrap_or("").trim();
                                if !text.is_empty(){
                                    self.last_answer=text.to_string();
                                    self.replayable &= value["toolCalls"].as_u64()==Some(0);
                                    if !was_local{self.history.push(json!({"role":"assistant","content":text}));}
                                    // Local operations already have a verified receipt. Avoid
                                    // presenting the same outcome as a second chat bubble.
                                    let local_receipt=value["local"]==true && self.transcript.last().is_some_and(|s|s.starts_with("Nexus action\n")||s.starts_with("Action failed\n"));
                                    if !local_receipt{
                                        self.transcript.push(format!("Assistant\n{text}"));
                                    }
                                    if value["toolCalls"].as_u64()==Some(0) && self.last_prompt.to_ascii_lowercase().contains("reminder"){
                                        self.transcript.push("Nexus · No local actions executed.".into());
                                    }
                                }else{if !was_local{self.history.pop();}self.transcript.push("Assistant\nNo final text. Check the actual Nexus action results above.".into());}
                                self.partial.clear();
                                {
                                    // Do not retain or resend a previously submitted image.
                                    for m in &mut self.history{
                                        if let Some(parts)=m["content"].as_array(){
                                            let text=parts.iter().filter_map(|p|p["text"].as_str()).collect::<Vec<_>>().join("\n");
                                            m["content"]=json!(format!("{text}\n[Earlier screenshot omitted]"));
                                        }
                                    }
                                    self.status.clear();
                                    if value["local"]!=true{self.last_usage=format!("Last completed turn · {} tokens · {} requests",value["tokens"].as_u64().unwrap_or(0),value["requests"].as_u64().unwrap_or(0));}
                                }
                                if self.voice_turn{
                                    self.voice_turn=false;
                                    self.voice_result_until=unsafe{GetTickCount64()}+2200;
                                    self.voice_speaking=!self.voice_replies_off&&self.voice.as_ref().is_some_and(|s|voice::speak(s,text,ctx.tx.clone(),ctx.cfg.speech.clone()));
                                    self.voice_status=if self.voice_speaking{"Speaking…"}else{""}.into();
                                    self.feedback("Nexus",text,if self.voice_speaking{12000}else{4000},self.voice_speaking);
                                }
                                self.scroll=0.0;
                            }
                        }
                    }
                    Notice::Failed{kind,message}=>{
                        self.active=None;self.approval=None;
                        if self.voice_turn{self.feedback("Nexus",message,4000,false);}
                        self.voice_turn=false;
                        if *kind==Kind::Turn{
                            self.replayable=false;
                            // Do not feed a failed action request back into another turn.
                            if !was_local{self.history.pop();}
                            if !self.partial.is_empty(){self.transcript.push(format!("Assistant (partial)\n{}",self.partial))}
                            self.partial.clear();
                            self.transcript.push(format!("Request stopped\n{message}"));
                        }
                        if *kind==Kind::Turn{self.status.clear();}else{self.status=message.clone();}self.scroll=0.0;
                    }
                }
                true
            }
            _=>false,
        }
    }
    pub fn on_action(&mut self,id:usize,ctx:&mut Ctx)->bool{
        let idle=self.active.is_none();
        match id{
            SETUP if idle=>{self.status=match bridge::launch_setup(true){Ok(())=>"Finish setup in PowerShell, then click Refresh.".into(),Err(e)=>e}}
            REFRESH if idle=>self.refresh(ctx),
            USAGE=>crate::controls::system::open("https://console.groq.com/settings/limits"),
            NEW if idle=>{self.clear();self.status="New chat · previous conversation cleared".into();self.input.keys.focus(ctx.hwnd)}
            COPY if !self.last_answer.is_empty()=>{let _=crate::clipboard::watch::write(ctx.hwnd,crate::clipboard::watch::Payload::Text(&self.last_answer));self.status="Copied response".into();}
            EDIT if idle&&!self.last_prompt.is_empty()=>{self.input.set(&self.last_prompt);self.input.keys.focus(ctx.hwnd);self.status="Edit and send as a new message".into();}
            REGENERATE if idle&&self.replayable&&self.sharing=>{
                if let Some(model)=self.selected.and_then(|i|self.models.get(i)).map(|m|m.slug.clone()){
                    if self.history.last().is_some_and(|m|m["role"]=="assistant"){self.history.pop();}
                    if self.transcript.last().is_some_and(|m|m.starts_with("Assistant\n")){self.transcript.pop();}
                    self.partial.clear();self.scroll=0.0;self.replayable=true;
                    self.begin(Operation::Turn{model,messages:self.history.clone(),allow_actions:false},ctx);
                }
            }
            USAGE_DETAILS=>self.usage_details=!self.usage_details,
            USAGE_GROQ=>self.usage_provider=Provider::Groq,
            USAGE_CODEX=>self.usage_provider=Provider::Codex,
            USAGE_CLAUDE=>self.usage_provider=Provider::Claude,
            USAGE_REFRESH=>{
                let provider=self.usage_provider;
                let now=unsafe{GetTickCount64()};
                if provider!=Provider::Groq&&self.usage_pending.is_none()&&self.usage_last_refresh.is_none_or(|t|now.saturating_sub(t)>=30_000){
                    self.usage_last_refresh=Some(now);
                    self.usage_error=None;
                    match usage::start_external(provider,ctx.tx.clone()){
                        Ok(())=>self.usage_pending=Some(provider),
                        Err(e)=>self.usage_error=Some((provider,e)),
                    }
                }
            }
            VOICE_WAKE=>self.toggle_voice(VoiceMode::Wake,ctx),
            VOICE_ONCE=>{
                let dictate=self.voice.is_none()&&idle&&self.input.text().trim().is_empty()&&self.attachment.is_none()&&unsafe{GetKeyState(VK_SHIFT.0 as i32)}<0;
                self.toggle_voice(if dictate{VoiceMode::Dictate}else{VoiceMode::Wake},ctx);
            },
            VOICE_DICTATE if idle&&self.voice.is_none()&&self.input.text().trim().is_empty()&&self.attachment.is_none()=>self.toggle_voice(VoiceMode::Dictate,ctx),
            PEN if idle=>self.pen=if self.pen==Some(false){None}else{Some(false)},
            HIGHLIGHT if idle=>self.pen=if self.pen==Some(true){None}else{Some(true)},
            UNDO_MARK if idle=>{if let Some(a)=self.attachment.as_mut(){a.strokes.pop();}}

            INPUT if idle=>self.input.keys.focus(ctx.hwnd),
            SEND if idle=>self.send(ctx),
            CAPTURE if idle=>ctx.tx.send(AppEvent::AssistantScreenshot),
            REMOVE_IMAGE if idle=>{self.attachment=None;self.pen=None;self.marking=false;self.status="Screenshot removed.".into();}
            STOP=>self.stop(),
            APPROVE|DENY=>{
                if let Some(p)=self.approval.take(){let _=p.reply.send(id==APPROVE);self.status=if id==APPROVE{"Executing local action…"}else{"Action denied."}.into();self.scroll=0.0;}
            }
            DISCONNECT if idle=>{self.clear();self.sharing=false;self.models.clear();self.selected=None;self.begin(Operation::Disconnect,ctx)}
            _=>return false,
        }
        true
    }
    pub fn on_char(&mut self,c:char,ctx:&mut Ctx)->bool{
        if self.active.is_some()||!self.input.keys.active(){return false}
        match c{
            '\u{1b}'=>self.input.keys.release(),
            '\r' if unsafe{GetKeyState(VK_SHIFT.0 as i32)}>=0=>self.send(ctx),
            c=>self.input.on_char(c,ctx.hwnd),
        }
        true
    }
    pub fn on_key(&mut self,k:VIRTUAL_KEY)->bool{
        self.active.is_none()&&self.input.keys.active()&&self.input.on_key(k)
    }
    pub fn holds_open(&self)->bool{self.input.keys.has_keyboard()||self.approval.is_some()||self.marking||self.voice_armed||self.voice_turn||self.voice_speaking||unsafe{GetTickCount64()}<self.voice_result_until}
    pub fn preferred_height(&self)->f32{self.desired_height.max(250.0)}
    pub fn tick_ms(&self)->Option<u32>{if self.active.is_some()||self.marking||self.voice_armed||self.voice_speaking||unsafe{GetTickCount64()}<self.voice_result_until{Some(16)}else if self.input.keys.active(){Some(250)}else if self.usage_details{Some(1000)}else{None}}
    pub fn set_scroll(&mut self,offset:f32){self.scroll=if self.approval.is_some(){offset}else{self.scroll_max-offset}.clamp(0.0,self.scroll_max);}
    pub fn on_press(&mut self,x:f32,y:f32,_ctx:&mut Ctx)->bool{
        if self.active.is_some()||!self.annotation.contains(x,y){return false}
        let Some(highlight)=self.pen else{return false};
        let Some(a)=self.attachment.as_mut()else{return false};
        if a.strokes.len()>=32{return false}
        a.strokes.push(Mark{points:vec![((x-self.annotation.x)/self.annotation.w,(y-self.annotation.y)/self.annotation.h)],highlight});self.marking=true;true
    }
    pub fn on_press_move(&mut self,x:f32,y:f32){
        if !self.marking{return}
        if let Some(m)=self.attachment.as_mut().and_then(|a|a.strokes.last_mut()){
            if m.points.len()<300{m.points.push((((x-self.annotation.x)/self.annotation.w).clamp(0.0,1.0),((y-self.annotation.y)/self.annotation.h).clamp(0.0,1.0)));}
        }
    }
    pub fn on_press_end(&mut self,let_go:bool)->bool{let was=std::mem::take(&mut self.marking);if was&&!let_go{if let Some(a)=self.attachment.as_mut(){a.strokes.pop();}}was}
    pub fn on_wheel(&mut self,delta:i32)->bool{
        let direction=if self.approval.is_some(){-1.0}else{1.0};
        self.scroll=(self.scroll+direction*delta as f32/120.0*45.0).clamp(0.0,self.scroll_max);true
    }
    fn draw_transcript(&mut self,p:&mut Painter,r:RectF){
        let t=p.theme.clone();
        // Give the transcript its own gutter, including room for the scrollbar.
        let inner=RectF{x:r.x+6.0,y:r.y+4.0,w:(r.w-18.0).max(0.0),h:(r.h-8.0).max(0.0)};
        if inner.w<=4.0||inner.h<=2.0{return}
        let mut items:Vec<(String,String)>=Vec::new();
        if let Some(a)=&self.approval{
            items.push(("Review action".into(),format!("{}\n\nConfirm before Nexus executes this action.",a.action.description())));
        }else if self.transcript.is_empty()&&self.partial.is_empty(){
            let welcome=if self.sharing{
                "Ask me anything. I can also create calendar reminders, notes and timers.\n\nTry **Open Cloudtap** or **Set a 25-minute timer** .\n\nYour conversation stays here until you start a new chat."
            }else{
                "Connect a **free Groq key** to start chatting. Use Connect key, then Refresh. Local app and timer commands work without an AI account."
            };
            items.push(("Assistant".into(),welcome.into()));
        }else{
            for entry in &self.transcript{
                let (role,body)=entry.split_once('\n').unwrap_or(("Nexus",entry.as_str()));
                items.push((role.into(),body.into()));
            }
            if !self.partial.is_empty(){items.push(("Assistant".into(),self.partial.clone()));}
        }
        let mut measured=Vec::new();
        let mut total=0.0f32;
        for (role,body) in &items{
            let user=role=="You";
            let action=matches!(role.as_str(),"Nexus action"|"Action failed"|"Review action"|"Request stopped");
            let w=(inner.w*if action{1.0}else if user{0.78}else{0.90}).max(4.0);
            let width=(w-if action{38.0}else{24.0}).max(1.0);
            let blocks=markdown(p,body,width,if action{t.subtext}else{t.text});
            let h=blocks.iter().map(|b|b.height+4.0+if b.code{12.0}else{0.0}).sum::<f32>()+if action{21.0}else{31.0};
            measured.push((user,action,role.clone(),blocks,w,h));
            total+=h+if action{6.0}else{12.0};
        }
        let thinking=self.active.is_some()&&self.partial.is_empty()&&self.approval.is_none();
        if thinking{total+=32.0;}
        let previous_max=self.scroll_max;
        self.scroll_max=(total-inner.h).max(0.0);
        if self.approval.is_none()&&self.scroll>0.0{self.scroll+=(self.scroll_max-previous_max).max(0.0);}
        self.scroll=self.scroll.clamp(0.0,self.scroll_max);
        let offset=if self.approval.is_some(){self.scroll}else{self.scroll_max-self.scroll};
        // Native scrollbar uses absolute top offset, while chat scroll follows
        // the bottom by default.
        crate::ui::scroll::report(inner,offset,total,false);
        self.desired_height=(((total+170.0+if self.attachment.is_some(){70.0}else{0.0}+if self.usage_details{102.0}else{0.0}+if self.voice_status.is_empty(){0.0}else{22.0})/24.0).ceil()*24.0).max(250.0);
        p.push_clip(inner);
        let mut y=inner.y-offset;
        for (user,action,role,blocks,w,h) in measured{
            let x=if user{inner.x+inner.w-w-5.0}else{inner.x};
            if y+h>=inner.y&&y<=inner.y+inner.h{
                // Action receipts are inline activity, not speaker messages.
                // Keep the approval/error state explicitly visible without a
                // second bubble or a decorative outline.
                let (left,pad,mut by,color)=if action{
                    let (glyph,label,c)=match role.as_str(){
                        "Nexus action"=>('\u{E73E}',"Action completed",t.accent),
                        "Review action"=>('\u{E946}',"Approval required",t.accent),
                        _=>('\u{E783}',role.as_str(),Rgba(255,132,132,255)),
                    };
                    let r=RectF{x:x+5.0,y:y+2.0,w:18.0,h:18.0};
                    p.icon(glyph,r,13.0,c);
                    p.text(label,RectF{x:x+30.0,y:y+1.0,w:(w-38.0).max(1.0),h:17.0},&TextStyle{size:11.0,weight:600,color:c,..Default::default()});
                    (x+30.0,8.0,y+19.0,t.subtext)
                }else{
                    p.round_rect(RectF{x,y,w,h},14.0,if user{faint(t.accent,0x33)}else{faint(t.text,0x0F)});
                    p.text(if user{"You"}else{"Nexus"},RectF{x:x+12.0,y:y+5.0,w:w-24.0,h:18.0},&TextStyle{size:10.0,weight:600,color:if user{t.accent}else{t.subtext},..Default::default()});
                    (x+12.0,12.0,y+24.0,t.text)
                };
                for block in blocks{
                    if block.code{
                        p.round_rect(RectF{x:left-3.0,y:by,w:(x+w-left-pad+3.0).max(1.0),h:block.height+10.0},6.0,faint(t.text,0x13));
                        p.draw_lines(&block.layout,left+2.0,by+5.0,color);by+=block.height+16.0;
                    }else{
                        p.draw_lines(&block.layout,left,by,color);by+=block.height+4.0;
                    }
                }
            }
            y+=h+if action{6.0}else{12.0};
        }
        if thinking{
            let phase=(unsafe{GetTickCount64()}%1200) as f32/1200.0;
            p.round_rect(RectF{x:inner.x,y,w:70.0,h:26.0},13.0,faint(t.text,0x0F));
            for i in 0..3{
                let pulse=((phase-i as f32*0.16)*std::f32::consts::TAU).sin()*0.5+0.5;
                p.circle(inner.x+21.0+i as f32*14.0,y+13.0,2.4+pulse*1.1,faint(t.accent,(90.0+150.0*pulse) as u8));
            }
        }
        p.pop_clip();
    }
    pub fn draw(&mut self,p:&mut Painter,area:RectF,hits:&mut Vec<HitRegion>){
        let t=p.theme.clone();
        let idle=self.active.is_none();
        let connected=self.sharing;
        self.annotation=RectF::default();
        if area.h<80.0||area.w<200.0{return}
        let head=RectF{h:32.0,..area};
        if self.active.is_some()||self.voice_armed||self.voice_speaking||unsafe{GetTickCount64()}<self.voice_result_until{orb(p,head.x+15.0,head.y+16.0,11.0,t.accent,true)}else{orb_static(p,head.x+15.0,head.y+16.0,11.0,t.accent)}
        // Small icon controls, separate from the provider/model selector.
        let mut right=head.x+head.w;
        let mut icon=|p:&mut Painter,glyph,id,on,enabled,hits:&mut Vec<HitRegion>|{
            right-=29.0;
            icon_button(p,RectF{x:right,y:head.y+2.0,w:27.0,h:27.0},glyph,id,on,enabled,hits);
        };
        icon(p,'\u{E8AC}',DISCONNECT,false,idle&&connected,hits);
        icon(p,'\u{E9D9}',USAGE_DETAILS,self.usage_details,true,hits);
        icon(p,'\u{E710}',NEW,false,idle,hits);
        if !connected{icon(p,'\u{E72C}',REFRESH,false,idle,hits);}
        let mut x=head.x+34.0;
        p.text("AI Assistant",RectF{x,y:head.y+2.0,w:if connected{(right-x-4.0).max(1.0)}else{(right-x-4.0).clamp(1.0,160.0)},h:27.0},&TextStyle{size:12.0,weight:600,color:t.text,..Default::default()});
        if !connected {
            x+= (right-x-4.0).min(160.0);
            let free=(right-x-4.0).max(1.0);
            if free>=50.0 {button(p,RectF{x,y:head.y+2.0,w:free,h:27.0},"Connect key",SETUP,true,idle,hits);}
        }
        let status=RectF{x:area.x+2.0,y:area.y+35.0,w:area.w-4.0,h:17.0};
        if !self.status.is_empty(){p.text(&self.status,status,&style(t.subtext,11.0));}
        let mut top=if self.status.is_empty(){head.y+head.h+8.0}else{status.y+status.h+6.0};
        if !self.voice_status.is_empty(){
            let r=RectF{x:area.x+2.0,y:top,w:area.w-4.0,h:20.0};
            p.text(&self.voice_status,r,&style(if self.voice_ready{t.accent}else{t.subtext},11.0));
            top+=24.0;
        }
        if self.usage_details{
            let expanded=area.y+area.h-36.0-top>=136.0;
            let r=RectF{x:area.x,y:top,w:area.w,h:if expanded{100.0}else{24.0}};
            p.round_rect(r,6.0,faint(t.text,0x0F));
            let tab_width=((r.w-36.0)/3.0).min(88.0).max(1.0);
            for (i,(provider,id)) in [(Provider::Groq,USAGE_GROQ),(Provider::Codex,USAGE_CODEX),(Provider::Claude,USAGE_CLAUDE)].into_iter().enumerate(){
                button(p,RectF{x:r.x+3.0+i as f32*tab_width,y:r.y+2.0,w:(tab_width-3.0).max(1.0),h:20.0},provider.name(),id,provider==self.usage_provider,true,hits);
            }
            let now=unsafe{GetTickCount64()};
            let refresh=self.usage_provider!=Provider::Groq;
            let ready=self.usage_pending.is_none()&&self.usage_last_refresh.is_none_or(|v|now.saturating_sub(v)>=30_000);
            icon_button(p,RectF{x:r.x+r.w-24.0,w:24.0,h:24.0,..r},if refresh{'\u{E72C}'}else{'\u{E8A7}'},if refresh{USAGE_REFRESH}else{USAGE},false,!refresh||ready,hits);
            if expanded{
                let external=match self.usage_provider{Provider::Codex=>self.codex_usage.as_ref(),Provider::Claude=>self.claude_usage.as_ref(),_=>None};
                let status=if !refresh{
                    if self.last_usage.is_empty(){"Last Groq API response".to_owned()}else{self.last_usage.clone()}
                }else if self.usage_pending==Some(self.usage_provider){"Reading provider usage…".into()}
                else if let Some((_,message))=self.usage_error.as_ref().filter(|(provider,_)|*provider==self.usage_provider){message.clone()}
                else if let Some(snapshot)=external{
                    let age=usage::unix_seconds().saturating_sub(snapshot.observed);
                    format!("Snapshot · {}s old{}",age,if age>600{" · stale"}else{""})
                }else{"Opt-in · refresh to read usage".into()};
                p.text(&status,RectF{x:r.x+6.0,y:r.y+24.0,w:(r.w-12.0).max(1.0),h:18.0},&style(t.subtext,10.5));
                for i in 0..2{
                    let row=RectF{x:r.x+6.0,y:r.y+44.0+i as f32*24.0,w:(r.w-12.0).max(1.0),h:17.0};
                    let (text,fraction)=if !refresh{
                        let (label,window)=if i==0{("Requests/day",self.quota.as_ref().and_then(|q|q.requests.as_ref()))}else{("Tokens/min",self.quota.as_ref().and_then(|q|q.tokens.as_ref()))};
                        let age=now.saturating_sub(self.quota.as_ref().map_or(now,|q|q.observed));
                        (usage::line(label,window,age),window.filter(|w|!w.expired(age)).map(|w|w.remaining as f64/w.limit as f64))
                    }else if let Some(w)=external.and_then(|s|s.windows.get(i)){
                        let wall=usage::unix_seconds();
                        (w.line(wall),w.active(wall).then_some((100.0-w.used)/100.0))
                    }else{("Not reported".to_owned(),None)};
                    p.text(&text,row,&style(t.subtext,10.5));
                    let bar=RectF{y:row.y+17.0,h:3.0,..row};
                    p.round_rect(bar,1.5,faint(t.text,0x20));
                    if let Some(fraction)=fraction{
                        let width=bar.w*fraction.clamp(0.0,1.0) as f32;
                        if width>0.0{p.round_rect(RectF{w:width,..bar},1.5,t.accent);}
                    }
                }
            }
            top+=r.h+4.0;
        }
        let footer=RectF{x:area.x,y:area.y+area.h-36.0,w:area.w,h:36.0};
        let controls=idle&&!self.last_prompt.is_empty()&&self.approval.is_none();
        let actions_h=if controls{32.0}else{0.0};
        let mut body=RectF{x:area.x,y:top,w:area.w,h:(footer.y-top-9.0-actions_h).max(1.0)};
        if self.approval.is_some(){
            body.h=(footer.y-top-5.0).max(1.0);
            self.draw_transcript(p,body);
            button(p,RectF{w:footer.w*0.5-3.0,..footer},"Approve action",APPROVE,true,true,hits);
            button(p,RectF{x:footer.x+footer.w*0.5+3.0,w:footer.w*0.5-3.0,..footer},"Deny",DENY,false,true,hits);
            return
        }
        if let Some(a)=&self.attachment{
            let preview_w=(body.w*0.46).clamp(85.0,260.0);
            let preview=RectF{x:body.x+body.w-preview_w,y:body.y,w:preview_w,h:body.h};
            p.round_rect(preview,12.0,faint(t.text,0x10));
            if let Some(b)=&a.bitmap{
                let max_w=(preview.w-10.0).max(1.0);let max_h=(preview.h-36.0).max(1.0);
                let scale=(max_w/a.width as f32).min(max_h/a.height as f32);
                let (w,h)=(a.width as f32*scale,a.height as f32*scale);
                let image=RectF{x:preview.x+(preview.w-w)*0.5,y:preview.y+3.0+(max_h-h)*0.5,w,h};
                self.annotation=image;
                p.scaled_image(b,image);
                p.push_clip(image);
                for m in &a.strokes{
                    let radius=if m.highlight{0.025}else{0.008};
                    let width=(image.w.min(image.h)*radius*2.0).max(1.0);
                    let color=if m.highlight{Rgba(255,215,35,112)}else{Rgba(255,73,92,255)};
                    let pts:Vec<_>=m.points.iter().map(|&(x,y)|Vector2{x:image.x+x*image.w,y:image.y+y*image.h}).collect();
                    if pts.len()==1{p.circle(pts[0].x,pts[0].y,width*0.5,color)}else{p.stroke(&pts,width,color)}
                }
                p.pop_clip();
            }
            let w=((preview.w-8.0)/4.0).max(1.0);
            for (i,(glyph,id,on)) in [('\u{E70F}',PEN,self.pen==Some(false)),('\u{E7E6}',HIGHLIGHT,self.pen==Some(true)),('\u{E7A7}',UNDO_MARK,false),('\u{E711}',REMOVE_IMAGE,false)].into_iter().enumerate(){
                icon_button(p,RectF{x:preview.x+4.0+i as f32*w,y:preview.y+preview.h-28.0,w:w-2.0,h:24.0},glyph,id,on,idle,hits);
            }
            body.w=(body.w-preview_w-7.0).max(1.0);
        }
        self.draw_transcript(p,body);
        if controls{
            let y=footer.y-29.0;
            for (i,(glyph,id,label,enabled)) in [
                ('\u{E8C8}',COPY,"Copy",!self.last_answer.is_empty()),
                ('\u{E70F}',EDIT,"Edit",true),
                ('\u{E72C}',REGENERATE,"Retry",self.replayable&&connected)
            ].into_iter().enumerate(){
                let r=RectF{x:area.x+6.0+i as f32*64.0,y,w:60.0,h:23.0};
                let c=if enabled{t.subtext}else{faint(t.subtext,0x66)};
                p.light_as(r,8.0);
                p.icon(glyph,RectF{w:22.0,..r},12.0,c);
                p.text(label,RectF{x:r.x+24.0,w:36.0,..r},&style(c,11.0));
                if enabled{hits.push(HitRegion{rect:r,action:Action::Ai(id),drag:false});}
            }
        }
        let send=RectF{x:footer.x+footer.w-36.0,w:36.0,..footer};
        let capture=RectF{x:send.x-40.0,w:36.0,..footer};
        let mic=RectF{x:capture.x-40.0,w:36.0,..footer};
        let input=RectF{w:(mic.x-footer.x-5.0).max(1.0),..footer};
        // Match Calendar and To-do's borderless entry fields.
        p.round_rect(input,input.h/2.0,faint(t.text,if self.input.keys.active(){0x2A}else{0x17}));
        self.input.draw(p,input.inset(11.0),if connected{"Message Nexus…"}else{"Type a local command…"},12.5);
        if idle{hits.push(HitRegion{rect:input,action:Action::Ai(INPUT),drag:false});}
        icon_button(p,capture,'\u{E722}',CAPTURE,false,idle,hits);
        let listening=self.voice.is_some();
        p.round_rect(mic,18.0,faint(if listening{t.accent}else{t.text},if listening{0x60}else{0x13}));
        p.icon('\u{E720}',mic,15.0,if listening{t.accent}else{t.subtext});
        if !listening{p.stroke(&[Vector2{x:mic.x+11.0,y:mic.y+25.0},Vector2{x:mic.x+25.0,y:mic.y+11.0}],1.8,t.subtext);}
        hits.push(HitRegion{rect:mic,action:Action::Ai(VOICE_ONCE),drag:false});
        let local=self.attachment.is_none()&&Self::local_operation(self.input.text()).is_some();
        icon_button(p,send,if idle{'\u{E724}'}else{'\u{E71A}'},if idle{SEND}else{STOP},true,!idle||local||(connected&&self.selected.is_some()),hits);
    }
}

fn icon_button(p:&mut Painter,r:RectF,glyph:char,id:usize,primary:bool,enabled:bool,hits:&mut Vec<HitRegion>){
    let t=p.theme.clone();
    p.round_rect(r,r.h.min(r.w)*0.5,faint(if primary{t.accent}else{t.text},if enabled{if primary{0x78}else{0x13}}else{0x06}));
    p.icon(glyph,r,14.0,if enabled{t.text}else{faint(t.subtext,0x66)});
    if enabled{hits.push(HitRegion{rect:r,action:Action::Ai(id),drag:false});}
}

pub(crate) fn orb_static(p:&mut Painter,x:f32,y:f32,r:f32,c:Rgba){
    draw_orb(p,x,y,r,c,0.35,false);
}
pub(crate) fn orb(p:&mut Painter,x:f32,y:f32,r:f32,c:Rgba,active:bool){
    // One 18-second period in both states. All motion is periodic at
    // integer multiples of TAU, so wrapping cannot jump or change speed.
    let phase=(unsafe{GetTickCount64()}%18000) as f32/18000.0*std::f32::consts::TAU;
    draw_orb(p,x,y,r,c,phase,active);
}
fn draw_orb(p:&mut Painter,x:f32,y:f32,r:f32,c:Rgba,phase:f32,active:bool){
    let pulse=0.5+0.5*phase.sin();
    p.circle(x,y,r*1.10,faint(c,12));
    p.circle(x,y,r*0.86,Rgba(c.0/7,c.1/7,c.2/7,245));
    let ring=|p:&mut Painter,tilt:f32,phase:f32,alpha:u8|{
        let (sn,cs)=tilt.sin_cos();
        let pts:Vec<_>=(0..=40).map(|j|{
            let a=j as f32/40.0*std::f32::consts::TAU;
            let u=a.cos()*r*0.92;let v=a.sin()*r*0.39;
            Vector2{x:x+u*cs-v*sn,y:y+u*sn+v*cs}
        }).collect();
        p.stroke(&pts,(r*0.095).max(0.65),faint(c,alpha));
        let u=phase.cos()*r*0.92;let v=phase.sin()*r*0.39;
        p.circle(x+u*cs-v*sn,y+u*sn+v*cs,r*0.105,Rgba(226,237,255,190));
    };
    ring(p,0.65+0.38*phase.sin()+0.22*(phase*2.0).cos(),phase,if active{210}else{155});
    ring(p,-0.65+0.38*phase.cos()-0.22*(phase*2.0).sin(),-phase,if active{190}else{135});
    p.circle(x,y,r*(0.16+0.025*pulse),faint(c,230));
    p.circle(x,y,r*0.075,Rgba(238,240,255,220));
}

struct Block{layout:IDWriteTextLayout,height:f32,code:bool}
#[derive(Clone,Copy)]
enum Markup{Bold,Italic,Mono}
fn inline(s:&str)->(String,Vec<(Markup,DWRITE_TEXT_RANGE)>){
    let mut output=String::new();let mut runs=Vec::new();let mut rest=s;
    while !rest.is_empty(){
        let mut found=false;
        for (marker,kind) in [("**",Markup::Bold),("__",Markup::Bold),("\x60",Markup::Mono),("*",Markup::Italic),("_",Markup::Italic)]{
            if let Some(tail)=rest.strip_prefix(marker){
                if let Some(end)=tail.find(marker){
                    if end>0{
                        let text=&tail[..end];let start=output.encode_utf16().count() as u32;
                        let len=text.encode_utf16().count() as u32;
                        output.push_str(text);runs.push((kind,DWRITE_TEXT_RANGE{startPosition:start,length:len}));rest=&tail[end+marker.len()..];found=true;break
                    }
                }
            }
        }
        if found{continue}
        if let Some(tail)=rest.strip_prefix('['){
            if let Some(end)=tail.find("]("){
                let after=&tail[end+2..];
                if let Some(close)=after.find(')'){
                    let text=&tail[..end];let start=output.encode_utf16().count() as u32;
                    output.push_str(text);runs.push((Markup::Bold,DWRITE_TEXT_RANGE{startPosition:start,length:text.encode_utf16().count() as u32}));
                    rest=&after[close+1..];continue
                }
            }
        }
        let Some(ch)=rest.chars().next()else{break};output.push(ch);rest=&rest[ch.len_utf8()..];
    }
    (output,runs)
}
fn markdown(p:&Painter,text:&str,width:f32,color:Rgba)->Vec<Block>{
    let mut blocks=Vec::new();
    let mut fenced=false;let mut code=String::new();
    let mut push=|s:&str,mono:bool,heading:bool,quote:bool|{
        if s.trim().is_empty(){return}
        let (plain,runs)=if mono{(s.to_string(),Vec::new())}else{inline(s)};
        let st=TextStyle{size:if heading{15.0}else if mono{11.0}else{12.5},weight:if heading{650}else{400},mono,color,ellipsis:false,..Default::default()};
        if let Some(layout)=p.lines(&plain,(width-if mono{12.0}else{0.0}).max(1.0),&st){
            unsafe{
                if quote{let _=layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC,DWRITE_TEXT_RANGE{startPosition:0,length:plain.encode_utf16().count() as u32});}
                for (kind,range) in runs{
                    match kind{
                        Markup::Bold=>{let _=layout.SetFontWeight(DWRITE_FONT_WEIGHT(700),range);}
                        Markup::Italic=>{let _=layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC,range);}
                        Markup::Mono=>{let _=layout.SetFontFamilyName(windows::core::w!("Consolas"),range);}
                    }
                }
            }
            let mut metrics=DWRITE_TEXT_METRICS::default();
            let height=unsafe{layout.GetMetrics(&mut metrics)}.map_or(16.0,|_|metrics.height.max(1.0));
            blocks.push(Block{layout,height,code:mono});
        }
    };
    for line in text.lines(){
        let line=line.trim_end();
        if line.trim_start().starts_with("\x60\x60\x60")||line.trim_start().starts_with("~~~"){
            if fenced{push(&code,true,false,false);code.clear();}
            fenced=!fenced;continue
        }
        if fenced{code.push_str(line);code.push('\n');continue}
        if let Some(s)=line.trim_start().strip_prefix("### ").or_else(||line.trim_start().strip_prefix("## ")).or_else(||line.trim_start().strip_prefix("# ")){push(s,false,true,false);}
        else if let Some(s)=line.trim_start().strip_prefix("> "){push(s,false,false,true);}
        else if let Some(s)=line.trim_start().strip_prefix("- ").or_else(||line.trim_start().strip_prefix("* ")){push(&format!("•  {s}"),false,false,false);}
        else if line.trim_start().starts_with('|'){push(line,true,false,false);}
        else{push(line,false,false,false);}
    }
    if fenced&&!code.is_empty(){push(&code,true,false,false);}
    blocks
}

impl Attachment{
    /// Rasterize the exact preview marks into the selected screenshot. No
    /// temporary file, clipboard write or network activity until Send.
    fn annotated_png(&self)->Result<Vec<u8>,String>{
        if self.strokes.is_empty(){return Ok(self.png.clone())}
        let mut px=self.pixels.clone();
        let (w,h)=(self.width as usize,self.height as usize);
        if w==0||h==0||px.len()!=w*h*4{return Err("Invalid screenshot.".into())}
        let mut marks=vec![0u8;w*h];
        for (i,m) in self.strokes.iter().enumerate(){
            let id=(i+1) as u8;
            let radius=((w.min(h) as f32)*if m.highlight{0.025}else{0.008}).clamp(1.0,80.0);
            let c=if m.highlight{[35u32,215,255,112]}else{[92u32,73,255,255]};
            let mut stamp=|x:f32,y:f32|{
                let left=((x-radius).floor() as i32).max(0);
                let right=((x+radius).ceil() as i32).min(w as i32-1);
                let top=((y-radius).floor() as i32).max(0);
                let bottom=((y+radius).ceil() as i32).min(h as i32-1);
                for yy in top..=bottom{for xx in left..=right{
                    let dx=xx as f32-x;let dy=yy as f32-y;
                    if dx*dx+dy*dy>radius*radius{continue}
                    let j=yy as usize*w+xx as usize;
                    if marks[j]==id{continue}marks[j]=id;
                    for k in 0..3{px[j*4+k]=((px[j*4+k] as u32*(255-c[3])+c[k]*c[3])/255) as u8;}
                }}
            };
            let point=|&(x,y):&(f32,f32)|(x*(w-1) as f32,y*(h-1) as f32);
            if let Some(first)=m.points.first(){let (x,y)=point(first);stamp(x,y);}
            for pair in m.points.windows(2){
                let (x,y)=point(&pair[0]);let (xx,yy)=point(&pair[1]);
                let steps=(((xx-x).hypot(yy-y)/(radius*0.6).max(1.0)).ceil() as usize).max(1);
                for n in 1..=steps{let f=n as f32/steps as f32;stamp(x+(xx-x)*f,y+(yy-y)*f);}
            }
        }
        use crate::render::picture::{self,Format};
        let png=picture::factory().and_then(|wic|picture::encode(&wic,self.width,self.height,&px,Format::Png)).map_err(|_|"Could not encode marked screenshot.".to_string())?;
        if png.len()>8*1024*1024{return Err("Marked screenshot exceeds 8 MB; select a smaller region.".into())}
        Ok(png)
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn markdown_inline_markers(){
        let (s,r)=inline("**Bold** and *italic* with \x60code\x60");
        assert_eq!(s,"Bold and italic with code");assert_eq!(r.len(),3);
    }
}
