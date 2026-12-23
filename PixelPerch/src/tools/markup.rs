//! Small, bounded capture editor. All marks use screen-pixel coordinates.
//! The exported crop contains only flattened pixels, never editable layers.
use crate::layout::RectI;
use crate::config::Rgba;
use super::capture::Shot;

pub const MAX_MARKS:usize=64;
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub enum Kind { #[default] Redact, Outline, Highlight }
impl Kind {
    pub fn label(self)->&'static str{match self{Self::Redact=>"Redact",Self::Outline=>"Rectangle",Self::Highlight=>"Highlight"}}
    pub fn color(self)->Rgba{match self{
        Self::Redact=>Rgba(0,0,0,255),
        Self::Outline=>Rgba(255,188,51,255),
        Self::Highlight=>Rgba(255,220,40,90),
    }}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Mark{pub kind:Kind,pub rect:RectI}
pub fn intersection(a:RectI,b:RectI)->Option<RectI>{
    let r=RectI{left:a.left.max(b.left),top:a.top.max(b.top),right:a.right.min(b.right),bottom:a.bottom.min(b.bottom)};
    (r.right>r.left&&r.bottom>r.top).then_some(r)
}
pub fn drag(a:(i32,i32),b:(i32,i32),bounds:RectI)->Option<RectI>{
    intersection(RectI{left:a.0.min(b.0),top:a.1.min(b.1),right:a.0.max(b.0).saturating_add(1),bottom:a.1.max(b.1).saturating_add(1)},bounds)
}
/// Non-overlapping outline strips; the same geometry is used in preview and export.
pub fn strips(mark:Mark)->Vec<RectI>{
    let r=mark.rect;
    if r.width()<=0||r.height()<=0{return vec![]}
    if mark.kind!=Kind::Outline||r.width()<=6||r.height()<=6{return vec![r]}
    vec![
        RectI{bottom:r.top+3,..r},
        RectI{top:r.bottom-3,..r},
        RectI{top:r.top+3,bottom:r.bottom-3,right:r.left+3,..r},
        RectI{top:r.top+3,bottom:r.bottom-3,left:r.right-3,..r},
    ]
}
/// Redactions always win over decorative marks, regardless of creation order.
pub fn ordered(marks:&[Mark])->impl Iterator<Item=Mark>+'_ {
    marks.iter().filter(|m|m.kind!=Kind::Redact).chain(marks.iter().filter(|m|m.kind==Kind::Redact)).copied()
}
pub fn flatten(shot:&mut Shot,marks:&[Mark])->bool{
    let w=shot.at.width();let h=shot.at.height();
    if w<=0||h<=0||marks.len()>MAX_MARKS{return false}
    let Some(len)=(w as usize).checked_mul(h as usize).and_then(|n|n.checked_mul(4))else{return false};
    if len!=shot.px.len(){return false}
    for mark in ordered(marks){
        let Some(rect)=intersection(mark.rect,shot.at)else{continue};
        let Rgba(r,g,b,a)=mark.kind.color();
        for rgn in strips(Mark{rect,..mark}){
            let x=(rgn.left-shot.at.left)as usize*4;
            let n=rgn.width()as usize*4;
            for y in rgn.top-shot.at.top..rgn.bottom-shot.at.top{
                let start=y as usize*w as usize*4+x;
                for pixel in shot.px[start..start+n].chunks_exact_mut(4){
                    for (dst,src) in pixel[..3].iter_mut().zip([b,g,r]){
                        *dst=((u32::from(*dst)*u32::from(255-a)+u32::from(src)*u32::from(a)+127)/255)as u8;
                    }
                    pixel[3]=255;
                }
            }
        }
    }
    true
}
#[cfg(test)]
mod tests{
    use super::*;
    fn rect(l:i32,t:i32,r:i32,b:i32)->RectI{RectI{left:l,top:t,right:r,bottom:b}}
    #[test]fn opaque_redaction_overwrites_every_channel_and_wins(){
        let mut shot=Shot{at:rect(-3,-2,1,1),px:vec![199;48]};
        let marks=[Mark{kind:Kind::Redact,rect:rect(-5,-1,-1,3)},Mark{kind:Kind::Highlight,rect:shot.at}];
        assert!(flatten(&mut shot,&marks));
        for y in 0..3{for x in 0..4{
            let i=(y*4+x)*4;
            if y>=1&&x<2{assert_eq!(&shot.px[i..i+4],&[0,0,0,255]);}
            else{assert_ne!(&shot.px[i..i+4],&[0,0,0,255]);}
        }}
    }
    #[test]fn outline_does_not_cover_center(){
        let mut shot=Shot{at:rect(0,0,10,10),px:vec![255;400]};
        assert!(flatten(&mut shot,&[Mark{kind:Kind::Outline,rect:shot.at}]));
        assert_eq!(&shot.px[..4],&[51,188,255,255]);
        assert_eq!(&shot.px[220..224],&[255,255,255,255]);
    }
    #[test]fn reverse_drag_clips_and_invalid_frames_fail(){
        assert_eq!(drag((9,9),(-5,1),rect(0,0,5,5)),Some(rect(0,1,5,5)));
        let mut bad=Shot{at:rect(0,0,2,2),px:vec![0;4]};
        assert!(!flatten(&mut bad,&[]));
    }
}
