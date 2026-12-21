//! Executable icons, loaded on a worker thread. Rows draw a placeholder until the icon arrives;
//! a slow or broken file holds up only the icon queue, never the table or the data.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::thread;

use futures::channel::mpsc as fmpsc;
use gpui_kit::RenderImage;

/// Icons are drawn at 16 logical px; 32 px keeps them sharp at 200 % scale.
const ICON_PX: u32 = 32;

/// Stands for processes whose executable path Windows does not reveal: drawn with the generic
/// application icon.
pub static GENERIC_EXE: std::sync::LazyLock<Arc<PathBuf>> =
    std::sync::LazyLock::new(|| Arc::new(PathBuf::from("app.exe")));

pub type IconResult = (Arc<PathBuf>, Option<Arc<RenderImage>>);

pub struct IconCache {
    /// `None` = the file has no usable icon; a missing key = not requested yet.
    known: HashMap<Arc<PathBuf>, Option<Arc<RenderImage>>>,
    requests: mpsc::Sender<Arc<PathBuf>>,
}

impl IconCache {
    pub fn new() -> (Self, fmpsc::UnboundedReceiver<IconResult>) {
        let (req_tx, req_rx) = mpsc::channel::<Arc<PathBuf>>();
        let (res_tx, res_rx) = fmpsc::unbounded::<IconResult>();
        let spawned = thread::Builder::new()
            .name("hypertask-icons".into())
            .spawn(move || {
                // The shell icon lookup wants COM on its thread.
                let _com = unsafe {
                    windows::Win32::System::Com::CoInitializeEx(
                        None,
                        windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
                    )
                };
                while let Ok(path) = req_rx.recv() {
                    let image = crate::win::icons::icon_for(&path, ICON_PX).and_then(|b| {
                        let buf = image::RgbaImage::from_raw(b.width, b.height, b.data)?;
                        // GPUI's RenderImage takes BGRA pixels in an RGBA container, as GetDIBits gives them.
                        Some(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
                    });
                    if res_tx.unbounded_send((path, image)).is_err() {
                        break;
                    }
                }
            });
        if let Err(e) = spawned {
            log::error!("icon thread did not start, rows stay without icons: {e}");
        }
        (
            Self {
                known: HashMap::new(),
                requests: req_tx,
            },
            res_rx,
        )
    }

    /// The icon if it is loaded; otherwise queues it (once) and returns `None`.
    pub fn get(&mut self, path: &Arc<PathBuf>) -> Option<Arc<RenderImage>> {
        if let Some(icon) = self.known.get(path) {
            return icon.clone();
        }
        // Mark as known-without-icon until the worker answers, so it is requested only once.
        self.known.insert(path.clone(), None);
        let _ = self.requests.send(path.clone());
        None
    }

    pub fn insert(&mut self, path: Arc<PathBuf>, icon: Option<Arc<RenderImage>>) {
        self.known.insert(path, icon);
    }
}
