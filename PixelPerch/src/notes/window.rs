//! The full-size Notes window uses the shell's renderer and the very same
//! NotesPanel model. Only one owner can edit or persist the notebook.
use std::cell::RefCell;
use windows::Foundation::Numerics::Vector2;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionDrawingSurface,CompositionStretch,SpriteVisual};
use windows::Win32::Foundation::{HWND,LPARAM,LRESULT,RECT,WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute,DWMWA_USE_IMMERSIVE_DARK_MODE,DWMWA_CAPTION_COLOR,DWMWA_TEXT_COLOR};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture,SetCapture,VIRTUAL_KEY};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL,Interface,PCWSTR,Result,w};
use crate::{config::{Config,Rgba,Theme},events::{AppEvent,EventSender},layout::RectF,panels::{Ctx,Panel},render::device::RenderDevice,ui::{hit::HitRegion,painter::{draw_on,TextCache,TextStyle}}};
use super::panel::NotesPanel;

const CLASS:PCWSTR=w!("NexusNotesWindow");
const SAVE_TIMER:usize=1;
thread_local!{
    static OPEN:RefCell<Option<Win>>=const{RefCell::new(None)};
    static RETURNED:RefCell<Option<NotesPanel>>=const{RefCell::new(None)};
}
pub fn is_open()->bool{OPEN.with(|v|v.try_borrow().map_or(true,|v|v.is_some()))}
pub(super) fn take_returned()->Option<NotesPanel>{RETURNED.with(|v|v.borrow_mut().take())}
pub fn route(e:&AppEvent)->bool{
    OPEN.with(|slot|{
        let Ok(mut slot)=slot.try_borrow_mut()else{return false};
        let Some(win)=slot.as_mut()else{return false};
        let mut ctx=Ctx{cfg:&win.cfg,tx:&win.tx,hwnd:win.hwnd,dev:&win.dev};
        let changed=win.panel.on_event(e,&mut ctx);
        if changed{win.redraw();}
        changed
    })
}
pub fn open(panel:&mut NotesPanel,ctx:&Ctx)->Result<()>{
    let existing=OPEN.with(|v|v.borrow().as_ref().map(|win|win.hwnd));
    if let Some(hwnd)=existing{
        unsafe{if IsIconic(hwnd).as_bool(){let _=ShowWindow(hwnd,SW_RESTORE);}}
        crate::settings::window::raise(hwnd);
        return Ok(())
    }
    unsafe{
        let instance=GetModuleHandleW(None)?;
        let wc=WNDCLASSEXW{cbSize:size_of::<WNDCLASSEXW>()as u32,style:CS_HREDRAW|CS_VREDRAW,lpfnWndProc:Some(wndproc),
            hInstance:instance.into(),hCursor:LoadCursorW(None,IDC_ARROW)?,
            hIcon:LoadIconW(Some(instance.into()),PCWSTR(1 as _)).unwrap_or_default(),lpszClassName:CLASS,..Default::default()};
        RegisterClassExW(&wc);
        let hwnd=CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP,CLASS,w!("Nexus Notes"),WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,CW_USEDEFAULT,960,680,None,None,Some(instance.into()),None)?;
        let dark=BOOL(1);
        let _=DwmSetWindowAttribute(hwnd,DWMWA_USE_IMMERSIVE_DARK_MODE,(&dark as *const BOOL).cast(),size_of::<BOOL>()as u32);
        for (attr,color) in [(DWMWA_CAPTION_COLOR,0u32),(DWMWA_TEXT_COLOR,0x00ffffffu32)]{
            let _=DwmSetWindowAttribute(hwnd,attr,(&color as *const u32).cast(),4);
        }
        let scale=(GetDpiForWindow(hwnd)as f32/96.0).max(1.0);
        let mut win=match Win::new(hwnd,ctx.dev.clone(),ctx.cfg.clone(),ctx.tx.clone(),scale){
            Ok(win)=>win,Err(e)=>{let _=DestroyWindow(hwnd);return Err(e)}
        };
        // Creation succeeded. Preserve even unsaved text, caret and selection.
        win.panel=std::mem::take(panel);
        win.panel.full_size=true;
        OPEN.with(|slot|*slot.borrow_mut()=Some(win));
        let _=SetWindowPos(hwnd,None,0,0,(960.0*scale)as i32,(680.0*scale)as i32,SWP_NOMOVE|SWP_NOZORDER|SWP_NOACTIVATE);
        let _=ShowWindow(hwnd,SW_SHOWNORMAL);
        crate::settings::window::raise(hwnd);
        OPEN.with(|slot|{if let Some(win)=slot.borrow_mut().as_mut(){win.layout();}});
    }
    Ok(())
}
struct Win{
    hwnd:HWND,dev:RenderDevice,cfg:Config,tx:EventSender,
    _target:DesktopWindowTarget,content:SpriteVisual,surface:CompositionDrawingSurface,
    text:TextCache,panel:NotesPanel,hits:Vec<HitRegion>,scale:f32,size:(f32,f32),
    dragging:bool,half:Option<u16>,
}
impl Win{
    fn new(hwnd:HWND,dev:RenderDevice,cfg:Config,tx:EventSender,scale:f32)->Result<Self>{
        let c=&dev.compositor;
        let interop:ICompositorDesktopInterop=c.cast()?;
        let target=unsafe{interop.CreateDesktopWindowTarget(hwnd,false)?};
        let root=c.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2{x:1.0,y:1.0})?;
        target.SetRoot(&root)?;
        let content=c.CreateSpriteVisual()?;
        root.Children()?.InsertAtTop(&content)?;
        let surface=dev.create_surface(1.0,1.0)?;
        Ok(Self{hwnd,dev,cfg,tx,_target:target,content,surface,text:TextCache::default(),panel:NotesPanel::new(),hits:Vec::new(),scale,size:(0.0,0.0),dragging:false,half:None})
    }
    fn layout(&mut self){
        let mut rect=RECT::default();
        if unsafe{GetClientRect(self.hwnd,&mut rect)}.is_err(){return}
        let(w,h)=((rect.right-rect.left).max(1)as f32,(rect.bottom-rect.top).max(1)as f32);
        if let Err(e)=self.resize(w,h){crate::log::debug(&format!("Notes resize: {e}"));return}
        self.size=(w/self.scale,h/self.scale);
        self.redraw();
    }
    fn resize(&mut self,w:f32,h:f32)->Result<()>{
        self.surface=self.dev.create_surface(w,h)?;
        let brush=self.dev.compositor.CreateSurfaceBrushWithSurface(&self.surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        brush.SetHorizontalAlignmentRatio(0.0)?;
        brush.SetVerticalAlignmentRatio(0.0)?;
        self.content.SetBrush(&brush)?;
        self.content.SetSize(Vector2{x:w,y:h})
    }
    fn redraw(&mut self){
        let(w,h)=self.size;
        if w<100.0||h<100.0{return}
        let theme=Theme{text:Rgba(255,255,255,255),subtext:Rgba(158,158,158,255),accent:self.cfg.active_theme().accent,..Theme::default()};
        let mut hits=Vec::new();
        let panel=&mut self.panel;
        let result=draw_on(&self.surface,&self.dev.dwrite,&self.text,&theme,self.scale,|p|{
            p.round_rect(RectF{x:0.0,y:0.0,w,h},0.0,Rgba(0,0,0,255));
            p.text("Notes",RectF{x:24.0,y:12.0,w:w-48.0,h:34.0},&TextStyle{size:23.0,weight:600,color:theme.text,..Default::default()});
            p.text("Local notebook · shared with the island",RectF{x:24.0,y:46.0,w:w-48.0,h:22.0},&TextStyle{size:12.0,color:theme.subtext,..Default::default()});
            panel.draw(p,RectF{x:24.0,y:82.0,w:w-48.0,h:h-106.0},&mut hits);
        });
        if let Err(e)=result{crate::log::debug(&format!("Notes draw: {e}"));}
        self.hits=hits;
        unsafe{
            if self.panel.tick_ms().is_some(){SetTimer(Some(self.hwnd),SAVE_TIMER,500,None);}
            else{let _=KillTimer(Some(self.hwnd),SAVE_TIMER);}
        }
    }
    fn dip(&self,lp:LPARAM)->(f32,f32){
        ((lp.0&0xffff)as i16 as f32/self.scale,((lp.0>>16)&0xffff)as i16 as f32/self.scale)
    }
    fn input(&mut self,msg:u32,wp:WPARAM,lp:LPARAM)->bool{
        let(x,y)=self.dip(lp);
        let mut ctx=Ctx{cfg:&self.cfg,tx:&self.tx,hwnd:self.hwnd,dev:&self.dev};
        match msg{
            WM_LBUTTONDOWN=>{
                if let Some(action)=self.hits.iter().rev().find(|h|h.rect.contains(x,y)).map(|h|h.action.clone()){
                    self.panel.on_action(&action,&mut ctx);
                }else if self.panel.on_press(x,y,&mut ctx){
                    self.dragging=true;unsafe{SetCapture(self.hwnd);}
                }
            }
            WM_LBUTTONUP=>{self.dragging=false;unsafe{let _=ReleaseCapture();}}
            WM_CAPTURECHANGED=>self.dragging=false,
            WM_MOUSEMOVE=>{
                self.panel.on_hover(x,y);
                if self.dragging{self.panel.on_press_move(x,y)}else{return false}
            }
            WM_MOUSEWHEEL=>{self.panel.on_wheel(((wp.0>>16)&0xffff)as i16 as i32);}
            WM_KEYDOWN=>{self.panel.on_key(VIRTUAL_KEY(wp.0 as u16),&mut ctx);}
            WM_CHAR=>{
                let u=wp.0 as u16;
                if (0xd800..=0xdbff).contains(&u){self.half=Some(u);return true}
                let c=if let Some(first)=self.half.take(){char::decode_utf16([first,u]).last().and_then(|c|c.ok())}
                    else{char::from_u32(u as u32)};
                if let Some(c)=c{self.panel.on_char(c,&mut ctx);}
            }
            _=>return false,
        }
        true
    }
}
extern "system" fn wndproc(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM)->LRESULT{
    if msg==WM_GETMINMAXINFO{
        let scale=(unsafe{GetDpiForWindow(hwnd)}as f32/96.0).max(1.0);
        if let Some(info)=unsafe{(lp.0 as *mut MINMAXINFO).as_mut()}{
            info.ptMinTrackSize.x=(640.0*scale)as i32;info.ptMinTrackSize.y=(420.0*scale)as i32;
        }
        return LRESULT(0)
    }
    if msg==WM_NCDESTROY{
        let win=OPEN.with(|slot|{
            let Ok(mut slot)=slot.try_borrow_mut()else{return None};
            if slot.as_ref().is_some_and(|win|win.hwnd==hwnd){slot.take()}else{None}
        });
        if let Some(mut win)=win{
            let mut panel=std::mem::take(&mut win.panel);
            panel.full_size=false;
            RETURNED.with(|slot|*slot.borrow_mut()=Some(panel));
            win.tx.send(AppEvent::NotesWindowClosed);
        }
        return unsafe{DefWindowProcW(hwnd,msg,wp,lp)}
    }
    if msg==WM_CLOSE{
        let close=OPEN.with(|slot|{
            let Ok(mut slot)=slot.try_borrow_mut()else{return false};
            let Some(win)=slot.as_mut().filter(|w|w.hwnd==hwnd)else{return true};
            if win.panel.prepare_close(){true}else{win.redraw();false}
        });
        if close{unsafe{let _=DestroyWindow(hwnd);}}
        return LRESULT(0)
    }
    // SetWindowPos may synchronously send WM_SIZE. Do not retain the state
    // borrow over that call.
    if msg==WM_DPICHANGED{
        OPEN.with(|slot|{if let Ok(mut slot)=slot.try_borrow_mut(){
            if let Some(win)=slot.as_mut().filter(|w|w.hwnd==hwnd){win.scale=((wp.0&0xffff)as f32/96.0).max(1.0);}
        }});
        if let Some(r)=unsafe{(lp.0 as *const RECT).as_ref()}{
            unsafe{let _=SetWindowPos(hwnd,None,r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER|SWP_NOACTIVATE);}
        }
        return LRESULT(0)
    }
    let handled=OPEN.with(|slot|{
        let Ok(mut slot)=slot.try_borrow_mut()else{return false};
        let Some(win)=slot.as_mut().filter(|w|w.hwnd==hwnd)else{return false};
        match msg{
            WM_SIZE=>{win.layout();true}
            WM_TIMER if wp.0==SAVE_TIMER=>{win.redraw();true}
            WM_ACTIVATE=>{
                if let Ok(text)=std::fs::read_to_string(crate::config::config_path()){
                    if let Ok(cfg)=crate::config::parse_live(&text){win.cfg=cfg;}
                }
                win.redraw();false
            }
            _=>{if win.input(msg,wp,lp){win.redraw();true}else{false}}
        }
    });
    if handled{LRESULT(0)}else{unsafe{DefWindowProcW(hwnd,msg,wp,lp)}}
}
