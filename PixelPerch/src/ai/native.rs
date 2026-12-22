//! Native island chat. Optional DPAPI-protected Groq key; no persistent transcript.
//! OAuth runs only after clicking Sign in; the local worker owns credentials.
use std::sync::{Arc,atomic::{AtomicBool,Ordering},mpsc};
use serde_json::{Value,json};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState,VIRTUAL_KEY,VK_SHIFT};
use super::bridge::{self,Kind,Notice,Operation};
use super::actions::LocalAction;
use crate::config::Rgba;
use crate::events::AppEvent;
use crate::layout::RectF;
use crate::panels::Ctx;
use crate::ui::hit::{Action,HitRegion};
use crate::ui::painter::{Align,Painter,TextStyle};
use crate::ui::textbox::TextBox;

const SETUP:usize=0;
const REFRESH:usize=1;
const SIGN_IN:usize=2;
const USAGE:usize=3;
const MODEL:usize=4;
const NEW:usize=5;
const INPUT:usize=6;
const SEND:usize=7;
const CAPTURE:usize=8;
const REMOVE_IMAGE:usize=9;
const STOP:usize=10;
const APPROVE:usize=11;
const DENY:usize=12;
const DISCONNECT:usize=14;
const PROVIDER:usize=15;
const COPY:usize=16;
const EDIT:usize=17;
const REGENERATE:usize=18;
const USAGE_DETAILS:usize=19;
const PEN:usize=20;
const HIGHLIGHT:usize=21;
const UNDO_MARK:usize=22;

struct Active{id:u64,cancel:Arc<AtomicBool>}
struct Approval{action:LocalAction,reply:mpsc::Sender<bool>}
struct Attachment{png:Vec<u8>,pixels:Vec<u8>,bitmap:Option<ID2D1Bitmap1>,width:u32,height:u32,strokes:Vec<Mark>}
struct Mark{points:Vec<(f32,f32)>,highlight:bool}
struct Model{slug:String,label:String}

#[derive(Default)]
pub(super) struct NativeAssistant{
    checked:bool,
    chatgpt:bool,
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
        // Leaving the tab never approves a pending write/read.
        if let Some(p)=self.approval.take(){let _=p.reply.send(false);}
    }
    fn begin(&mut self,op:Operation,ctx:&Ctx){
        if self.active.is_some(){return}
        let (id,cancel,kind)=bridge::start(op,ctx.tx.clone(),!self.chatgpt);
        self.active=Some(Active{id,cancel});
        self.status=match kind{
            Kind::Session=>"Checking connection…",Kind::SignIn=>"Complete sign-in in your browser…",
            Kind::Models=>"Loading your models…",Kind::Disconnect=>"Disconnecting…",Kind::Turn=>"Thinking…",
        }.into();
    }
    fn refresh(&mut self,ctx:&Ctx){
        if self.active.is_some(){return}
        self.checked=true;
        self.runtime_ready=if self.chatgpt {bridge::runtime().is_some()} else {bridge::groq_runtime().is_some()};
        if !self.runtime_ready{
            self.sharing=false;self.status=if self.chatgpt {"First-time setup: install Node.js 22.12+ if needed, then select Setup."}else{"Groq needs Node.js 22.12+. Install it and restart Nexus."}.into();
        }else{self.begin(Operation::Session,ctx)}
    }
    fn clear(&mut self){
        self.history.clear();self.transcript.clear();self.partial.clear();self.input.set("");self.attachment=None;self.scroll=0.0;self.desired_height=0.0;self.last_prompt.clear();self.last_answer.clear();self.replayable=false;self.pen=None;self.marking=false;
    }
    fn session(&mut self,value:&Value,ctx:&Ctx){
        self.sharing=value["sharing"].as_bool().unwrap_or(false)&&value["status"]=="connected";
        self.account=value["identity"]["email"].as_str().or_else(||value["identity"]["name"].as_str()).unwrap_or("ChatGPT").to_string();
        self.models.clear();self.selected=None;
        if self.sharing{self.begin(Operation::Models,ctx)}
        else{
            self.status=value["error"]["message"].as_str().unwrap_or("Sign in with ChatGPT and allow plan usage. No API key is needed.").to_string();
        }
    }
    fn send(&mut self,ctx:&Ctx){
        if self.active.is_some(){return}
        let text=self.input.text().trim().to_owned();
        if text.is_empty(){return}
        if self.attachment.is_none() && let Some(action)=super::actions::offline_timer(&text) {
            self.last_prompt=text.clone();self.replayable=false;self.last_answer.clear();
            self.transcript.push(format!("You\n{text}"));
            self.history.push(json!({"role":"user","content":text}));
            self.input.set("");self.partial.clear();self.scroll=0.0;
            self.begin(Operation::Local{action},ctx);
            return
        }
        if !self.sharing{return}
        let Some(model)=self.selected.and_then(|i|self.models.get(i)).map(|m|m.slug.clone())else{self.status="Select an eligible model first.".into();return};
        if text.len()>if self.chatgpt {32_000}else{4000} {self.status="Message too long.".into();return}
        if self.chatgpt&&self.history.len()>=38{self.status="Conversation too long. Start a new chat.".into();return}
        if !self.chatgpt&&self.attachment.is_some()&&!model.starts_with("qwen/"){self.status="Select Qwen to send screenshots.".into();return}
        if !self.chatgpt&&self.history.len()>10{let drop=self.history.len()-10;self.history.drain(..drop);}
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
                match notice{
                    Notice::Delta(s)=>{if self.partial.len()<128_000{self.partial.push_str(s)}}
                    Notice::Approve{action,reply}=>{
                        if self.active.as_ref().is_some_and(|a|a.cancel.load(Ordering::Acquire)){let _=reply.send(false);}
                        else{self.approval=Some(Approval{action:action.clone(),reply:reply.clone()});self.scroll=0.0;self.status="Review the local action (30 seconds).".into();}
                    }
                    Notice::ApprovalEnded=>{self.approval=None;self.scroll=0.0;}
                    Notice::ActionResult{description,result}=>{
                        self.replayable=false;
                        let actual=if result["ok"]==true{
                            if result["result"]["already_exists"]==true{"Already exists; nothing duplicated.".to_string()}
                            else if result["result"]["reminders"].is_array(){format!("Read {} reminder(s).",result["result"]["reminders"].as_array().map_or(0,Vec::len))}
                            else{"Completed in Nexus.".to_string()}
                        }else{result["error"].as_str().unwrap_or("Local action failed.").to_string()};
                        self.transcript.push(format!("Nexus action\n{description}\n{actual}"));self.status=actual;self.scroll=0.0;
                    }
                    Notice::Done{kind,value}=>{
                        self.active=None;self.approval=None;
                        match kind{
                            Kind::Session|Kind::SignIn|Kind::Disconnect=>self.session(value,ctx),
                            Kind::Models=>{
                                self.models=value.as_array().into_iter().flatten().filter_map(|m|{
                                    let slug=m["slug"].as_str()?;let label=m["displayName"].as_str()?;
                                    let identity=format!("{slug} {label}").to_ascii_lowercase();
                                    if identity.contains("astra")||identity.contains("codex"){return None}
                                    Some(Model{slug:slug.into(),label:label.into()})
                                }).collect();
                                self.selected=if !self.chatgpt&&!self.models.is_empty(){Some(0)}else{None};
                                self.status=if self.models.is_empty(){"No supported models available."}else if !self.chatgpt {"Groq · Free-plan key required"}else{"Select a model. Choose a lightweight option to conserve plan usage."}.into();
                            }
                            Kind::Turn=>{
                                let text=value["text"].as_str().unwrap_or("").trim();
                                if !text.is_empty(){
                                    self.last_answer=text.to_string();
                                    self.replayable &= value["toolCalls"].as_u64()==Some(0);
                                    self.history.push(json!({"role":"assistant","content":text}));
                                    self.transcript.push(format!("Assistant\n{text}"));
                                    if value["toolCalls"].as_u64()==Some(0) && self.last_prompt.to_ascii_lowercase().contains("reminder"){
                                        self.transcript.push("Nexus · No local actions executed.".into());
                                    }
                                }else{self.history.pop();self.transcript.push("Assistant\nNo final text. Check the actual Nexus action results above.".into());}
                                self.partial.clear();
                                if !self.chatgpt{
                                    // Do not retain or resend a previously submitted image.
                                    for m in &mut self.history{
                                        if let Some(parts)=m["content"].as_array(){
                                            let text=parts.iter().filter_map(|p|p["text"].as_str()).collect::<Vec<_>>().join("\n");
                                            m["content"]=json!(format!("{text}\n[Earlier screenshot omitted]"));
                                        }
                                    }
                                    self.status=if value["local"]==true {"Local · zero AI requests".into()}else{"Ready".into()};
                                    if value["local"]!=true{self.last_usage=format!("{} tokens · {} requests · {} left",value["tokens"].as_u64().unwrap_or(0),value["requests"].as_u64().unwrap_or(0),value["remaining"].as_u64().map(|n|n.to_string()).unwrap_or_else(||"unknown".into()));}
                                }else{self.status="Ready · ChatGPT plan".into();}
                                self.scroll=0.0;
                            }
                        }
                    }
                    Notice::Failed{kind,message}=>{
                        self.active=None;self.approval=None;
                        if *kind==Kind::Turn{
                            self.replayable=false;
                            // Do not feed a failed action request back into another turn.
                            self.history.pop();
                            if !self.partial.is_empty(){self.transcript.push(format!("Assistant (partial)\n{}",self.partial))}
                            self.partial.clear();
                            self.transcript.push(format!("Request stopped\n{message}"));
                        }
                        self.status=message.clone();self.scroll=0.0;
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
            PROVIDER if idle=>{self.clear();self.chatgpt=!self.chatgpt;self.sharing=false;self.models.clear();self.selected=None;self.refresh(ctx)}
            SETUP if idle=>{self.status=match bridge::launch_setup(!self.chatgpt){Ok(())=>"Finish setup in PowerShell, then click Refresh.".into(),Err(e)=>e}}
            REFRESH if idle=>self.refresh(ctx),
            SIGN_IN if idle&&self.chatgpt&&bridge::runtime().is_some()=>{self.clear();self.sharing=false;self.models.clear();self.selected=None;self.begin(Operation::SignIn,ctx)}
            USAGE=>crate::controls::system::open(if self.chatgpt{"https://chatgpt.com/settings/usage"}else{"https://console.groq.com/settings/limits"}),
            MODEL if idle&&!self.models.is_empty()=>{self.selected=Some(self.selected.map_or(0,|i|(i+1)%self.models.len()));self.status=if self.chatgpt{"Ready · ChatGPT plan. Check usage settings to disable credit use."}else{"Groq · Use a Free-plan key. No automatic fallback."}.into();}
            NEW if idle=>{self.clear();self.status="New temporary local chat.".into();self.input.keys.focus(ctx.hwnd)}
            COPY if !self.last_answer.is_empty()=>{let _=crate::clipboard::watch::write(ctx.hwnd,crate::clipboard::watch::Payload::Text(&self.last_answer));self.status="Copied response".into();}
            EDIT if idle&&!self.last_prompt.is_empty()=>{self.input.set(&self.last_prompt);self.input.keys.focus(ctx.hwnd);self.status="Edit and send as a new message".into();}
            REGENERATE if idle&&self.replayable&&self.sharing=>{
                if let Some(model)=self.selected.and_then(|i|self.models.get(i)).map(|m|m.slug.clone()){
                    if self.history.last().is_some_and(|m|m["role"]=="assistant"){self.history.pop();}
                    if self.transcript.last().is_some_and(|m|m.starts_with("Assistant\n")){self.transcript.pop();}
                    self.partial.clear();self.scroll=0.0;self.replayable=false;
                    self.begin(Operation::Turn{model,messages:self.history.clone(),allow_actions:false},ctx);
                }
            }
            USAGE_DETAILS=>self.usage_details=!self.usage_details,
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
    pub fn holds_open(&self)->bool{self.approval.is_some()||self.marking}
    pub fn preferred_height(&self)->f32{self.desired_height.max(250.0)}
    pub fn tick_ms(&self)->Option<u32>{Some(if self.active.is_some()||self.marking{33}else{100})}
    pub fn set_scroll(&mut self,offset:f32){self.scroll=if self.approval.is_some(){offset}else{self.scroll_max-offset}.clamp(0.0,self.scroll_max);}
    pub fn on_press(&mut self,x:f32,y:f32,_ctx:&mut Ctx)->bool{
        if self.active.is_some()||!self.annotation.contains(x,y){return false}
        let Some(highlight)=self.pen else{return false};
        let Some(a)=self.attachment.as_mut()else{return false};
        if a.strokes.len()>=100{return false}
        a.strokes.push(Mark{points:vec![((x-self.annotation.x)/self.annotation.w,(y-self.annotation.y)/self.annotation.h)],highlight});self.marking=true;true
    }
    pub fn on_press_move(&mut self,x:f32,y:f32){
        if !self.marking{return}
        if let Some(m)=self.attachment.as_mut().and_then(|a|a.strokes.last_mut()){
            if m.points.len()<1500{m.points.push((((x-self.annotation.x)/self.annotation.w).clamp(0.0,1.0),((y-self.annotation.y)/self.annotation.h).clamp(0.0,1.0)));}
        }
    }
    pub fn on_press_end(&mut self,let_go:bool)->bool{let was=std::mem::take(&mut self.marking);if was&&!let_go{if let Some(a)=self.attachment.as_mut(){a.strokes.pop();}}was}
    pub fn on_wheel(&mut self,delta:i32)->bool{
        let direction=if self.approval.is_some(){-1.0}else{1.0};
        self.scroll=(self.scroll+direction*delta as f32/120.0*45.0).clamp(0.0,self.scroll_max);true
    }
    fn draw_transcript(&mut self,p:&mut Painter,r:RectF){
        let t=p.theme.clone();
        let body=if let Some(a)=&self.approval{format!("Approve this Nexus action?\n\n{}\n\nOnly approve the details you requested.",a.action.description())}
        else if !self.sharing{if self.chatgpt {format!("{}\n\nSign in with ChatGPT to use your eligible plan.\nFirst-time setup: install Node.js 22.12+ if needed, select Setup, then Refresh.",self.status)}else{format!("{}\n\nCreate a free Groq account and API key at console.groq.com/keys. Do not upgrade or add payment. Select Connect key and enter it privately, then Refresh. No ChatGPT usage.",self.status)}}
        else if self.transcript.is_empty()&&self.partial.is_empty(){"Ask anything, or request reminders, notes and timers. Nexus actions are always available and require confirmation.\n\nChats are kept in memory only. Attach only the screen region you want to share.".into()}
        else{
            let mut s=self.transcript.join("\n\n");
            if !self.partial.is_empty(){s.push_str("\n\nAssistant\n");s.push_str(&self.partial)}
            s
        };
        let st=TextStyle{ellipsis:false,..style(t.text,12.0)};
        p.round_rect(r,10.0,faint(t.text,0x0B));
        let inner=r.inset(8.0);
        if inner.w<=0.0||inner.h<=0.0{return}
        if let Some(lines)=p.lines(&body,inner.w,&st){
            let mut metrics=DWRITE_TEXT_METRICS::default();
            let height=unsafe{lines.GetMetrics(&mut metrics)}.map_or(inner.h,|_|metrics.height);
            self.scroll_max=(height-inner.h).max(0.0);
            self.scroll=self.scroll.clamp(0.0,self.scroll_max);
            let offset=if self.approval.is_some(){self.scroll}else{self.scroll_max-self.scroll};
            p.push_clip(inner);p.draw_lines(&lines,inner.x,inner.y-offset,t.text);p.pop_clip();
        }
    }
    pub fn draw(&mut self,p:&mut Painter,area:RectF,hits:&mut Vec<HitRegion>){
        let theme=p.theme.clone();
        let idle=self.active.is_none();
        let connected=self.sharing;
        let head=RectF{h:24.0,..area};
        let mut x=area.x;
        let mut top=|p:&mut Painter,w:f32,label:&str,id,primary,enabled,hits:&mut Vec<HitRegion>|{
            button(p,RectF{x,w,..head},label,id,primary,enabled,hits);x+=w+4.0;
        };
        top(p,78.0,if self.chatgpt{"ChatGPT ›"}else{"Groq ›"},PROVIDER,false,idle,hits);
        if !connected{
            top(p,if self.chatgpt{58.0}else{102.0},if self.chatgpt{"Setup"}else{"Connect key"},SETUP,true,idle,hits);
            top(p,58.0,"Refresh",REFRESH,false,idle,hits);
            if self.chatgpt{top(p,132.0,"Sign in with ChatGPT",SIGN_IN,true,idle&&self.runtime_ready,hits);}
            top(p,48.0,"Usage",USAGE,false,true,hits);
            if !idle{top(p,46.0,"Stop",STOP,false,true,hits);}
        }else{
            let model=self.selected.and_then(|i|self.models.get(i)).map_or("Select model",|m|m.label.as_str());
            if self.models.is_empty(){top(p,(area.w-310.0).clamp(72.0,170.0),"Refresh",REFRESH,true,idle,hits);}
            else{top(p,(area.w-310.0).clamp(72.0,170.0),model,MODEL,true,idle,hits);}
            top(p,68.0,"Actions",13,false,false,hits);
            top(p,38.0,"New",NEW,false,idle,hits);
            top(p,46.0,"Usage",USAGE,false,true,hits);
            top(p,if self.chatgpt{58.0}else{64.0},if self.chatgpt{"Sign out"}else{"Forget key"},DISCONNECT,false,idle,hits);
        }
        let status=RectF{x:area.x,y:area.y+26.0,w:area.w,h:17.0};
        let status_text=if connected{format!("{} · {}",self.account,self.status)}else{self.status.clone()};
        p.text(&status_text,status,&style(theme.subtext,10.5));
        let footer=RectF{x:area.x,y:area.y+area.h-32.0,w:area.w,h:32.0};
        let mut body=RectF{x:area.x,y:status.y+status.h+3.0,w:area.w,h:(footer.y-status.y-status.h-7.0).max(1.0)};
        if self.approval.is_some(){
            self.draw_transcript(p,body);
            button(p,RectF{w:footer.w*0.5-3.0,..footer},"Approve action",APPROVE,true,true,hits);
            button(p,RectF{x:footer.x+footer.w*0.5+3.0,w:footer.w*0.5-3.0,..footer},"Deny",DENY,false,true,hits);
            return
        }
        if let Some(a)=&self.attachment{
            let preview_w=body.w.min(124.0);
            let preview=RectF{x:body.x+body.w-preview_w,y:body.y,w:preview_w,h:body.h};
            p.round_rect(preview,10.0,faint(theme.text,0x15));
            if let Some(b)=&a.bitmap{
                let max_w=preview.w-12.0;let max_h=(preview.h-36.0).max(1.0);
                let scale=(max_w/a.width as f32).min(max_h/a.height as f32);
                let (w,h)=(a.width as f32*scale,a.height as f32*scale);
                p.scaled_image(b,RectF{x:preview.x+(preview.w-w)*0.5,y:preview.y+4.0+(max_h-h)*0.5,w,h});
            }
            button(p,RectF{x:preview.x+4.0,y:preview.y+preview.h-26.0,w:preview.w-8.0,h:22.0},"Remove image",REMOVE_IMAGE,false,idle,hits);
            body.w=(body.w-preview_w-6.0).max(1.0);
        }
        self.draw_transcript(p,body);
        let send=RectF{x:footer.x+footer.w-56.0,w:56.0,..footer};
        let capture=RectF{x:send.x-74.0,w:70.0,..footer};
        let input=RectF{w:(capture.x-footer.x-4.0).max(1.0),..footer};
        p.round_rect(input,9.0,faint(theme.text,0x17));
        self.input.draw(p,input.inset(6.0),if connected{"Message Nexus Assistant…"}else{"Connect a provider first"},12.0);
        if idle{hits.push(HitRegion{rect:input,action:Action::Ai(INPUT),drag:false});}
        button(p,capture,"Capture",CAPTURE,false,idle,hits);
        button(p,send,if idle{"Send"}else{"Stop"},if idle{SEND}else{STOP},true,!idle||(connected&&self.selected.is_some()),hits);
    }
}
