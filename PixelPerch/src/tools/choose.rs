//! Files to convert: Nexus Explorer's own picker, with an explicit Windows option.

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{FOS_ALLOWMULTISELECT, FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
use windows::core::{HSTRING, PCWSTR, Result, w};

use super::News;
use super::convert::endings;
use crate::events::{AppEvent, EventSender};
use crate::log;

/// Every ending that can be converted: "*.png;*.jpg;…"
fn pattern() -> String {
    endings().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(";")
}

fn pick() -> Result<Vec<String>> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM)?;
        dialog.SetTitle(w!("Files to convert"))?;
        let pattern = HSTRING::from(pattern());
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Files that can be converted"), pszSpec: PCWSTR(pattern.as_ptr()) }])?;
        // Fails too when it is closed without a choice.
        dialog.Show(None)?;
        let items = dialog.GetResults()?;
        let path = |i| -> Result<String> {
            let p = items.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as *const _));
            Ok(s)
        };
        (0..items.GetCount()?).map(path).collect()
    }
}

#[cfg(feature="nexus")]
fn nexus_pick()->std::result::Result<Option<Vec<String>>,String>{
    use rustyfiles_dialog::proto::{Filter,Mode,Request};
    let req=Request{
        mode:Mode::Open,multi:true,title:"Files to convert".into(),ok_label:"Choose files".into(),
        filters:vec![Filter{name:"Files that can be converted".into(),spec:pattern()}],
        filter_index:1,app:"Nexus.exe".into(),..Default::default()
    };
    let answer=rustyfiles_dialog::pick_nexus(&req).ok_or("Nexus File Explorer did not respond. Retry Choose files or drag files onto Convert files.")?;
    if answer.windows {
        // Only when the user explicitly chose the original Windows dialog.
        return Ok(pick().ok());
    }
    Ok(answer.ok.then_some(answer.paths))
}

/// Shows the picker on a worker, without blocking the island.
pub fn choose(tx: EventSender) {
    static UP: AtomicBool = AtomicBool::new(false);
    if UP.swap(true, Ordering::Relaxed) {
        return;
    }
    let spawned = std::thread::Builder::new().name("choose-file".into()).spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        #[cfg(feature="nexus")]
        match nexus_pick(){
            Ok(Some(files))=>tx.send(AppEvent::Tool(News::Files(files))),
            Ok(None)=>{},
            Err(message)=>tx.send(AppEvent::Tool(News::ChooseError(message))),
        }
        #[cfg(not(feature="nexus"))]
        if let Ok(files) = pick() {
            tx.send(AppEvent::Tool(News::Files(files)));
        }
        UP.store(false, Ordering::Relaxed);
    });
    if let Err(e) = spawned {
        UP.store(false, Ordering::Relaxed);
        log::debug(&format!("file dialog thread failed: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::convert::kind_of;

    #[test]
    fn the_dialog_lists_what_can_be_converted() {
        let p = pattern();
        assert!(p.starts_with("*.png;") && p.contains(";*.mp3;") && p.ends_with("*.pdf"));
        assert!(p.split(';').all(|e| kind_of(&e.replace('*', "a")).is_some()));
    }
}
