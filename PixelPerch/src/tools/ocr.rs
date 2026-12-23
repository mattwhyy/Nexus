//! Explicit, local screenshot-to-text. Uses Windows OCR, not a cloud provider.
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use super::capture::Shot;
use crate::events::{AppEvent, EventSender};

static ACTIVE: AtomicBool = AtomicBool::new(false);
const MAX_PIXELS: u64 = 16_000_000;
const MAX_TEXT: usize = 128 * 1024;

struct Active;
impl Drop for Active {
    fn drop(&mut self) { ACTIVE.store(false, Ordering::Release); }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) { unsafe { CoUninitialize(); } }
}

fn dimensions(shot: &Shot) -> Result<(i32, i32), String> {
    let (w,h) = (shot.at.width(),shot.at.height());
    if w <= 0 || h <= 0 { return Err("Select a valid screen region.".into()); }
    let pixels = u64::try_from(w).unwrap_or(0) * u64::try_from(h).unwrap_or(0);
    if pixels > MAX_PIXELS || pixels * 4 != shot.px.len() as u64 {
        return Err("Select a smaller screen region.".into());
    }
    Ok((w,h))
}

fn read(shot: Shot) -> Result<String, String> {
    let _apartment = apartment()?;
    read_in_apartment(shot)
}

fn apartment() -> Result<Apartment,String> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() }
        .map_err(|_| "Windows text recognition is unavailable.".to_string())?;
    Ok(Apartment)
}

fn read_in_apartment(shot: Shot) -> Result<String, String> {
    let (w,h) = dimensions(&shot)?;
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .or_else(|_| {
            let languages = OcrEngine::AvailableRecognizerLanguages()?;
            let first = languages.into_iter().next().ok_or_else(windows::core::Error::empty)?;
            OcrEngine::TryCreateFromLanguage(&first)
        })
        .map_err(|_| "Install a Windows OCR language pack in Language settings.".to_string())?;
    let max = OcrEngine::MaxImageDimension().map_err(|_| "Windows OCR is unavailable.".to_string())?;
    if (w.max(h) as u32) > max {
        return Err("This region exceeds the Windows OCR size limit. Select a smaller area.".into());
    }
    let result = (|| -> windows::core::Result<String> {
        let writer = DataWriter::new()?;
        writer.WriteBytes(&shot.px)?;
        let buffer = writer.DetachBuffer()?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, w, h)?;
        drop(shot);
        let recognized = engine.RecognizeAsync(&bitmap)?.join()?;
        let mut lines = Vec::new();
        for line in recognized.Lines()? {
            lines.push(line.Text()?.to_string_lossy());
        }
        Ok(lines.join("\r\n"))
    })().map_err(|_| "Windows could not read text from the selected region.".to_string())?;
    checked_text(result)
}

fn checked_text(text: String) -> Result<String,String> {
    if text.trim().is_empty() { return Err("No text was found in the selected region.".into()); }
    if text.len() > MAX_TEXT { return Err("The text is too large. Select a smaller region.".into()); }
    Ok(text)
}

/// At most one OCR job; no worker exists when idle. Sequence prevents a
/// slow result overwriting a newer, unrelated clipboard copy.
pub fn start(shot: Shot, sequence:u32, tx: EventSender) -> Result<(),String> {
    dimensions(&shot)?;
    if ACTIVE.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire).is_err() {
        return Err("Text recognition is already running.".into());
    }
    let guard = Active;
    std::thread::Builder::new().name("nexus-capture-ocr".into()).spawn(move || {
        let _guard = guard;
        tx.send(AppEvent::CaptureTextResult { sequence, result: read(shot) });
    }).map(|_| ()).map_err(|_| "Could not start text recognition.".into())
}

/// Explicit, local image indexing; uses the same one-job guard as screen OCR.
pub(crate) fn start_clipboard(id:u64, path:std::path::PathBuf, tx:EventSender) -> Result<(),String> {
    if ACTIVE.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire).is_err() {
        return Err("Text recognition is already running.".into());
    }
    let guard=Active;
    std::thread::Builder::new().name("nexus-clipboard-ocr".into()).spawn(move||{
        let _guard=guard;
        let result=(|| {
            use std::io::Read as _;
            let _apartment=apartment()?;
            let mut png=Vec::new();
            let cap=crate::clipboard::store::MAX_IMAGE_BYTES;
            std::fs::File::open(&path).and_then(|f| f.take((cap+1) as u64).read_to_end(&mut png))
                .map_err(|_|"Could not read the clipboard image.".to_owned())?;
            if png.len()>cap { return Err("Image is too large.".into()); }
            let (w,h,px)=crate::clipboard::imaging::decode_bgra(&png,MAX_PIXELS)
                .map_err(|_|"Image could not be decoded or is too large.".to_owned())?;
            drop(png);
            let shot=Shot { at:crate::layout::RectI { left:0,top:0,right:w as i32,bottom:h as i32 },px };
            read_in_apartment(shot)
        })();
        tx.send(AppEvent::ClipboardOcrResult { id,result });
    }).map(|_|()).map_err(|_|"Could not start text recognition.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::RectI;

    #[test]
    fn bounds_validate_before_ocr() {
        let shot=Shot { at:RectI { left:-2,top:0,right:0,bottom:3 }, px:vec![0;24] };
        assert_eq!(dimensions(&shot),Ok((2,3)));
        let broken=Shot { px:vec![0;3], ..shot };
        assert!(dimensions(&broken).is_err());
    }
    #[test]
    fn never_returns_empty_or_oversized_text() {
        assert!(checked_text(" \r\n".into()).is_err());
        assert!(checked_text("a".repeat(MAX_TEXT+1)).is_err());
        assert_eq!(checked_text("One\r\nTwo".into()).unwrap(),"One\r\nTwo");
    }
}
