//! The apps Windows knows and icons for results, read on a thread of their
//! own; and showing a file in its folder.

use std::sync::mpsc::{Receiver, Sender, channel};

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, IEnumShellItems, IShellItem, SHCreateItemFromParsingName, SHGetIDListFromObject, SHOpenFolderAndSelectItems, SIGDN,
    SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
};
use windows::core::{HSTRING, Result, w};

use super::{AppItem, News};
use crate::events::{AppEvent, EventSender};
use crate::log;
use crate::taskbar::icons::icon_pixels;
use crate::taskbar::pins::valid_app_id;

enum Ask {
    Apps,
    Icon { of: String, px: i32 },
}

/// Answers with `News::Apps` and `News::Icon`.
pub struct Shell(Sender<Ask>);

impl Shell {
    pub fn start(tx: EventSender) -> Shell {
        let (ask, asked) = channel();
        let spawned = std::thread::Builder::new().name("search-shell".into()).spawn(move || run(&asked, &tx));
        if let Err(e) = spawned {
            log::debug(&format!("app search thread failed: {e}"));
        }
        Shell(ask)
    }

    pub fn apps(&self) {
        let _ = self.0.send(Ask::Apps);
    }

    pub fn icon(&self, of: &str, px: i32) {
        let _ = self.0.send(Ask::Icon { of: of.into(), px });
    }
}

fn run(asked: &Receiver<Ask>, tx: &EventSender) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    while let Ok(ask) = asked.recv() {
        match ask {
            Ask::Apps => tx.send(AppEvent::Search(News::Apps(all_apps()))),
            // Without an icon the row keeps its plain glyph.
            Ask::Icon { of, px } => {
                if let Ok((w, h, pixels)) = icon_pixels(&of, px) {
                    tx.send(AppEvent::Search(News::Icon { of, size: (w, h), pixels }));
                }
            }
        }
    }
}

fn name_of(item: &IShellItem, kind: SIGDN) -> Option<String> {
    unsafe {
        let p = item.GetDisplayName(kind).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.filter(|s| !s.is_empty())
    }
}

/// Every app in Windows' Applications folder (what Start lists).
fn apps() -> Result<Vec<AppItem>> {
    let mut out = Vec::new();
    unsafe {
        let folder: IShellItem = SHCreateItemFromParsingName(w!("shell:AppsFolder"), None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut next = [None];
            let mut got = 0;
            items.Next(&mut next, Some(&mut got))?;
            let Some(item) = next[0].take().filter(|_| got == 1) else { break };
            let both = (name_of(&item, SIGDN_NORMALDISPLAY), name_of(&item, SIGDN_PARENTRELATIVEPARSING));
            if let (Some(name), Some(id)) = both {
                if valid_app_id(&id) {
                    out.push(AppItem { name, id });
                }
            }
        }
    }
    Ok(out)
}

/// A local executable discovered from an existing process, never an
/// arbitrary command line. The prefix distinguishes it from an AUMID.
const EXE_PREFIX: &str = "nexus-exe:";
pub fn executable(id: &str) -> Option<&str> {
    let path=id.strip_prefix(EXE_PREFIX)?;
    let p=std::path::Path::new(path);
    (p.is_absolute() && p.extension().is_some_and(|e|e.eq_ignore_ascii_case("exe"))
        && !path.chars().any(|c|c.is_control()||matches!(c,'"'|'<'|'>'|'|'))).then_some(path)
}

/// Prefer the registered Cloudtap installation, even when it is closed.
/// Fall back to the running process, pins and the last known verified path.
/// No scan of source trees and no hard-coded user paths.
/// Resolve the registered executable without enumerating AppsFolder, pins or
/// process metadata. The same validated installation record is used by search.
pub fn registered_cloudtap() -> Option<String> {
    std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .and_then(|p| std::fs::read_to_string(p.join("Cloudtap").join("install-path.txt")).ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| valid_cloudtap_path(s))
        .map(|path| format!("{EXE_PREFIX}{path}"))
}

fn cloudtap_paths() -> Vec<String> {
    // Registration is authoritative even when multiple helper processes exist.
    if let Some(id) = registered_cloudtap() {
        if let Some(path) = executable(&id) { return vec![path.to_owned()]; }
    }
    use crate::taskmgr::sys::{ProcReader,exe_path};
    let mut paths:Vec<String>=ProcReader::default().read().into_iter()
        .filter(|p|p.image.eq_ignore_ascii_case("cloudtap.exe"))
        .filter_map(|p|exe_path(p.id.pid))
        .filter(|p|std::path::Path::new(p).file_name().is_some_and(|n|n.eq_ignore_ascii_case("cloudtap.exe")))
        .collect();
    paths.sort_by_key(|s|s.to_lowercase());paths.dedup_by(|a,b|a.eq_ignore_ascii_case(b));
    let cache=crate::config::data_dir().join("portable-cloudtap.json");
    if paths.len()==1 {
        if crate::kept::load::<Option<String>>(&cache).as_ref()!=paths.first(){
            let _=crate::kept::save(&cache,&paths.first());
        }
    } else if paths.is_empty() {
        if let Some(cfg)=std::fs::read_to_string(crate::config::config_path()).ok().and_then(|s|crate::config::parse_live(&s).ok()) {
            let mut pins:Vec<String>=cfg.taskbar.pinned.unwrap_or_default().iter()
                .filter_map(|p|crate::taskbar::pins::keys_for(p).exe)
                .filter(|p|valid_cloudtap_path(p)).collect();
            pins.sort_by_key(|s|s.to_lowercase());pins.dedup_by(|a,b|a.eq_ignore_ascii_case(b));
            if !pins.is_empty(){return pins;}
        }
        if let Some(path)=crate::kept::load::<Option<String>>(&cache)
            && std::path::Path::new(&path).file_name().is_some_and(|n|n.eq_ignore_ascii_case("cloudtap.exe"))
            && std::path::Path::new(&path).is_file()
            && executable(&format!("{EXE_PREFIX}{path}")).is_some()
        { paths.push(path); }
    }
    paths
}

fn valid_cloudtap_path(path:&str)->bool{
    std::path::Path::new(path).file_name().is_some_and(|n|n.eq_ignore_ascii_case("cloudtap.exe"))
        && std::path::Path::new(path).is_file()
        && executable(&format!("{EXE_PREFIX}{path}")).is_some()
}

fn all_apps() -> Vec<AppItem> {
    let mut list=apps().unwrap_or_else(|e|{log::debug(&format!("listing apps failed: {e}"));Vec::new()});
    // A pinned portable executable may not be registered in AppsFolder.
    if let Some(cfg)=std::fs::read_to_string(crate::config::config_path()).ok().and_then(|s|crate::config::parse_live(&s).ok()){
        for pin in cfg.taskbar.pinned.unwrap_or_default(){
            let Some(path)=crate::taskbar::pins::keys_for(&pin).exe else{continue};
            let id=format!("{EXE_PREFIX}{path}");
            if executable(&id).is_none()||!std::path::Path::new(&path).is_file(){continue}
            let Some(stem)=std::path::Path::new(&path).file_stem().and_then(|s|s.to_str())else{continue};
            let name=crate::taskmgr::sys::file_description(&path).filter(|s|!s.trim().is_empty()).unwrap_or_else(||stem.to_owned());
            if !list.iter().any(|a|a.id.eq_ignore_ascii_case(&id)||a.name.eq_ignore_ascii_case(&name)){
                list.push(AppItem{name,id});
            }
        }
    }
    // Cloudtap can have a media AUMID without an AppsFolder shortcut.
    // Replace that non-launchable entry with its actual local exe.
    let cloudtap=cloudtap_paths();
    if !cloudtap.is_empty(){
        list.retain(|a| !["cloudtap", "cloudtap.exe"].iter().any(|name| a.name.eq_ignore_ascii_case(name) || a.id.eq_ignore_ascii_case(name)));
        for path in cloudtap {list.push(AppItem{name:"Cloudtap".into(),id:format!("{EXE_PREFIX}{path}")});}
    }
    if cfg!(feature="nexus"){
        list.retain(|a| !["File Explorer","Windows Explorer","Task Manager","Windows Task Manager"].iter().any(|name|a.name.eq_ignore_ascii_case(name))
            && !["Microsoft.Windows.Explorer","Microsoft.Windows.TaskManager","Nexus.Explorer","Nexus.TaskManager"].iter().any(|id|a.id.eq_ignore_ascii_case(id)));
        list.push(AppItem{name:"File Explorer".into(),id:"Nexus.Explorer".into()});
        list.push(AppItem{name:"Task Manager".into(),id:"Nexus.TaskManager".into()});
    }
    list
}

pub fn launch_entry(id:&str)->bool{
    if cfg!(feature="nexus"){
        if ["Nexus.Explorer","Microsoft.Windows.Explorer"].iter().any(|v|id.eq_ignore_ascii_case(v)){return crate::controls::rustyfiles::open(&[])}
        if ["Nexus.TaskManager","Microsoft.Windows.TaskManager"].iter().any(|v|id.eq_ignore_ascii_case(v)){return crate::controls::rustyfiles::task_manager()}
    }
    if let Some(path)=executable(id) {
        if !std::path::Path::new(path).is_file(){return false}
        // Restore a running app rather than start another copy.
        if let Some(w)=crate::taskbar::winwatch::enum_tasks().into_iter().find(|w|w.exe.eq_ignore_ascii_case(path)){
            crate::taskbar::winwatch::activate(w.hwnd);
            return true
        }
        return crate::taskbar::pins::launch(path)
    }
    crate::taskbar::pins::launch_app(id)
}

/// Windows AppsFolder plus the portable apps known to this machine.
pub fn app_list() -> Vec<(String, String)> {
    all_apps().into_iter().map(|a|(a.name,a.id)).collect()
}

/// Opens the folder `path` is in, with it selected.
pub fn show_in_folder(path: &str, rustyfiles: bool) {
    if cfg!(feature="nexus") {
        if !crate::controls::rustyfiles::open(&["/select,",path]){log::debug("Nexus Explorer could not select the file");}
        return;
    }
    if rustyfiles && crate::controls::rustyfiles::open(&["/select,", path]) {
        return;
    }
    let shown = || -> Result<()> {
        unsafe {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
            let list = SHGetIDListFromObject(&item)?;
            let done = SHOpenFolderAndSelectItems(list, None, 0);
            CoTaskMemFree(Some(list as *const _));
            done
        }
    };
    if let Err(e) = shown() {
        log::debug(&format!("showing a file in its folder failed: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Live check (run with --ignored): Windows lists its apps. Counts only.
    #[test]
    #[ignore]
    fn apps_are_listed_on_this_pc() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let t = std::time::Instant::now();
        let list = apps().expect("apps");
        println!("{} apps in {} ms", list.len(), t.elapsed().as_millis());
        assert!(list.len() > 10);
    }
}
