//! Snapshot inspector for ordinary, transparent, hidden and cloaked windows.
use gpui_kit::*;
use gpui_kit::gpui_base::StyledExt as _;
use gpui_kit::component::{h_flex,v_flex,WindowExt as _,Sizable as _};
use gpui_kit::component::button::{Button,ButtonVariants as _};
use std::collections::HashMap;
use std::time::Duration;

#[derive(Clone,Debug)]
struct Entry{
    pid:u32, handle:usize, title:String, class:String,
    bounds:[i32;4], frame:Option<[i32;4]>, visible:bool, minimized:bool, cloaked:bool,
}
fn contains(r:[i32;4],x:i32,y:i32)->bool{x>=r[0]&&x<r[2]&&y>=r[1]&&y<r[3]}
fn area(r:[i32;4])->i64{i64::from(r[2].saturating_sub(r[0]).max(0))*i64::from(r[3].saturating_sub(r[1]).max(0))}
fn scan(point:bool)->(Option<(i32,i32)>,Vec<Entry>){
    #[cfg(windows)] {
        use windows::Win32::Foundation::{HWND,LPARAM,RECT,POINT};
        use windows::Win32::UI::WindowsAndMessaging::*;
        use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute,DWMWA_CLOAKED,DWMWA_EXTENDED_FRAME_BOUNDS};
        use windows::core::BOOL;
        unsafe extern "system" fn visit(hwnd:HWND,param:LPARAM)->BOOL{
            unsafe{
                let rows=&mut *(param.0 as *mut Vec<Entry>);
                let mut rect=RECT::default();
                if GetWindowRect(hwnd,&mut rect).is_err(){return BOOL(1)}
                let bounds=[rect.left,rect.top,rect.right,rect.bottom];
                if area(bounds)==0{return BOOL(1)}
                let mut pid=0u32;
                GetWindowThreadProcessId(hwnd,Some(&mut pid));
                if pid==0{return BOOL(1)}
                let mut title=[0u16;512];let mut class=[0u16;256];
                let t=GetWindowTextW(hwnd,&mut title).max(0) as usize;
                let c=GetClassNameW(hwnd,&mut class).max(0) as usize;
                let mut frame=RECT::default();
                let frame=DwmGetWindowAttribute(hwnd,DWMWA_EXTENDED_FRAME_BOUNDS,
                    (&mut frame as *mut RECT).cast(),std::mem::size_of::<RECT>() as u32).ok()
                    .map(|_|[frame.left,frame.top,frame.right,frame.bottom]).filter(|r|area(*r)>0);
                let mut cloaked=0u32;
                let _=DwmGetWindowAttribute(hwnd,DWMWA_CLOAKED,(&mut cloaked as *mut u32).cast(),4);
                rows.push(Entry{pid,handle:hwnd.0 as usize,title:String::from_utf16_lossy(&title[..t]),
                    class:String::from_utf16_lossy(&class[..c]),bounds,frame,
                    visible:IsWindowVisible(hwnd).as_bool(),minimized:IsIconic(hwnd).as_bool(),cloaked:cloaked!=0});
                BOOL(1)
            }
        }
        let cursor=if point {
            std::thread::sleep(Duration::from_secs(3));
            let mut p=POINT::default();
            unsafe{GetCursorPos(&mut p)}.ok().map(|_|(p.x,p.y))
        }else{None};
        let mut rows:Vec<Entry>=Vec::new();
        let _=unsafe{EnumWindows(Some(visit),LPARAM(&mut rows as *mut Vec<Entry> as isize))};
        if let Some((x,y))=cursor{rows.retain(|e|contains(e.bounds,x,y)||e.frame.is_some_and(|r|contains(r,x,y)));}
        rows.sort_by_key(|e|(area(e.frame.unwrap_or(e.bounds)),e.pid,e.handle));
        (cursor,rows)
    }
    #[cfg(not(windows))] {let _=point;(None,Vec::new())}
}

struct Inspector{
    names:HashMap<u32,String>,
    rows:Vec<Entry>,
    cursor:Option<(i32,i32)>,
    busy:bool,
    picking:bool,
}
impl Inspector{
    fn refresh(&mut self,pick:bool,window:&mut Window,cx:&mut Context<Self>){
        if self.busy{return}
        self.busy=true;self.picking=pick;cx.notify();
        let job=crate::blocking::run("nexus-window-inspector",move||scan(pick));
        cx.spawn_in(window,async move |this,cx|{
            let result=job.await;
            let _=this.update_in(cx,|this,_,cx|{
                this.busy=false;
                if let Some((cursor,rows))=result{this.cursor=cursor;this.rows=rows;}
                cx.notify();
            });
        }).detach();
    }
}
impl Render for Inspector{
    fn render(&mut self,_:&mut Window,cx:&mut Context<Self>)->impl IntoElement{
        let mut body=v_flex().gap_2()
            .child(h_flex().gap_2()
                .child(Button::new("scan-all").label("Refresh all").small().on_click(cx.listener(|this,_,window,cx|this.refresh(false,window,cx))))
                .child(Button::new("scan-point").label("Pick point (3 sec)").small().on_click(cx.listener(|this,_,window,cx|this.refresh(true,window,cx)))))
            .child(div().text_sm().child(if self.busy{
                if self.picking{"Move your pointer over the suspicious window now…".into()}else{"Reading windows…".into()}
            }else if let Some((x,y))=self.cursor{format!("{} candidate windows at ({x}, {y}). Hidden windows are included.",self.rows.len())}
            else{format!("{} top-level windows, including hidden windows. Pick a point to narrow the results.",self.rows.len())}));
        if self.busy{return body}
        let mut list=v_flex().id("window-scan-list").h(px(420.)).overflow_y_scroll().gap_1();
        for row in &self.rows{
            let pid=row.pid;
            let name=self.names.get(&pid).map(String::as_str).unwrap_or("Unknown process");
            let r=row.bounds;
            let frame=row.frame.map(|b|format!(" · frame {}, {}  {}×{}",b[0],b[1],b[2]-b[0],b[3]-b[1])).unwrap_or_default();
            let state=if row.minimized{"Minimized"}else if row.cloaked{"Cloaked"}else if row.visible{"Visible"}else{"Hidden"};
            list=list.child(v_flex().p_2().gap_1().rounded_md()
                .child(h_flex().justify_between()
                    .child(div().font_bold().child(format!("{name} · PID {pid} · {state}")))
                    .child(Button::new(SharedString::from(format!("copy-window-pid-{:X}",row.handle))).label("Copy PID").ghost().small()
                        .on_click(move|_,_,cx|cx.write_to_clipboard(ClipboardItem::new_string(pid.to_string())))))
                .child(div().text_sm().child(if row.title.is_empty(){format!("Untitled · {}",row.class)}else{format!("{} · {}",row.title,row.class)}))
                .child(div().text_xs().child(format!("0x{:X} · {}, {}  {}×{}{}",row.handle,r[0],r[1],r[2]-r[0],r[3]-r[1],frame))));
        }
        body=body.child(list).child(div().text_xs().child("A matching rectangle is a candidate, not proof of ownership of a rendering artifact. Use the Processes table to inspect or end a confirmed process."));
        body
    }
}
pub fn open(names:HashMap<u32,String>,window:&mut Window,cx:&mut App){
    let view=cx.new(|_|Inspector{names,rows:Vec::new(),cursor:None,busy:false,picking:false});
    let content=view.clone();
    window.open_dialog(cx,move|d,_,_|d.title("Window inspector").w(px(760.)).child(content.clone()));
    view.update(cx,|this,cx|this.refresh(false,window,cx));
}
#[cfg(test)]
mod tests{
    #[test]fn point_bounds_and_area(){
        assert!(super::contains([100,100,300,200],150,150));
        assert!(!super::contains([100,100,300,200],300,150));
        assert_eq!(super::area([-100,0,100,100]),20000);
    }
}
