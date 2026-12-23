//! Explicit screenshot QR recognition; local-only and never opens decoded URLs.
use std::sync::atomic::{AtomicBool,Ordering};
use super::capture::Shot;
use crate::events::{AppEvent,EventSender};

const MAX_PIXELS:usize=4_000_000;
const MAX_SIDE:usize=4096;
const MAX_TEXT:usize=8192;
static ACTIVE:AtomicBool=AtomicBool::new(false);
struct Active;
impl Drop for Active{fn drop(&mut self){ACTIVE.store(false,Ordering::Release)}}

fn dimensions(shot:&Shot)->Result<(usize,usize),String>{
    let w=usize::try_from(shot.at.width()).unwrap_or(0);
    let h=usize::try_from(shot.at.height()).unwrap_or(0);
    if w<21||h<21||w>MAX_SIDE||h>MAX_SIDE||w*h>MAX_PIXELS||w*h*4!=shot.px.len(){
        return Err("Select a smaller region around a single QR code.".into())
    }
    Ok((w,h))
}
fn luminance(bgra:&[u8])->u8{
    ((u32::from(bgra[2])*77+u32::from(bgra[1])*150+u32::from(bgra[0])*29+128)>>8)as u8
}
fn decode(shot:Shot)->Result<String,String>{
    let(w,h)=dimensions(&shot)?;
    let mut image=rqrr::PreparedImage::prepare_from_greyscale(w,h,|x,y|{
        let i=(y*w+x)*4;luminance(&shot.px[i..i+4])
    });
    drop(shot);
    let grids=image.detect_grids();
    // Require one distinct readable code. Never concatenate separate payloads.
    let mut found:Option<String>=None;
    for grid in grids.iter().take(32){
        let Ok((_,text))=grid.decode()else{continue};
        if text.is_empty()||text.len()>MAX_TEXT||text.chars().any(|c|c.is_control()&&!matches!(c,'\n'|'\r'|'\t')){continue}
        if found.as_ref().is_some_and(|s|s!=&text){return Err("Multiple QR codes found. Select just one.".into())}
        found=Some(text);
    }
    if grids.len()>32{return Err("Too many QR candidates. Select a smaller region.".into())}
    found.ok_or_else(||"No readable QR code found.".into())
}
pub fn start(shot:Shot,sequence:u32,tx:EventSender)->Result<(),String>{
    dimensions(&shot)?;
    if ACTIVE.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire).is_err(){
        return Err("QR recognition is already running.".into())
    }
    let guard=Active;
    std::thread::Builder::new().name("nexus-capture-qr".into()).spawn(move||{
        let _guard=guard;
        tx.send(AppEvent::CaptureQrResult{sequence,result:decode(shot)});
    }).map(|_|()).map_err(|_|"Could not start QR recognition.".into())
}
#[cfg(test)]
mod tests{
    use super::*;
    use crate::layout::RectI;
    #[test]fn reads_known_qr_without_an_image_dependency(){
        // QR version 1-L, UTF-8 "Nexus QR test", with four-module quiet zone.
        let rows=[
            "00000000000000000000000000000",
            "00000000000000000000000000000",
            "00000000000000000000000000000",
            "00000000000000000000000000000",
            "00001111111000001011111110000",
            "00001000001000101010000010000",
            "00001011101000111010111010000",
            "00001011101010101010111010000",
            "00001011101011001010111010000",
            "00001000001001010010000010000",
            "00001111111010101011111110000",
            "00000000000000000000000000000",
            "00001100011100010000110000000",
            "00001000000101001011111000000",
            "00001011101100101010011100000",
            "00001011100110101001011010000",
            "00001111111101101101100000000",
            "00000000000011110001000000000",
            "00001111111011111000001100000",
            "00001000001011010110111110000",
            "00001011101001001111010110000",
            "00001011101001010100111000000",
            "00001011101000101111101110000",
            "00001000001011011101111000000",
            "00001111111011111011010100000",
            "00000000000000000000000000000",
            "00000000000000000000000000000",
            "00000000000000000000000000000",
            "00000000000000000000000000000",
        ];
        let n=29*5;
        let mut px=Vec::new();
        for y in 0..n{for x in 0..n{
            let value=if rows[y/5].as_bytes()[x/5]==b'1'{0}else{255};
            px.extend_from_slice(&[value,value,value,255]);
        }}
        let shot=Shot{at:RectI{left:0,top:0,right:n as i32,bottom:n as i32},px};
        assert_eq!(decode(shot).unwrap(),"Nexus QR test");
    }
    #[test]fn blank_and_invalid_images_do_not_produce_results(){
        let at=RectI{left:0,top:0,right:64,bottom:64};
        assert!(decode(Shot{at,px:vec![255;64*64*4]}).is_err());
        assert!(dimensions(&Shot{at,px:vec![0;4]}).is_err());
        assert_eq!(luminance(&[255,255,255,255]),255);
    }
}
