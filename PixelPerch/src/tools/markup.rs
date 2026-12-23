//! Small, bounded capture editor. All marks use screen-pixel coordinates.
//! The exported crop contains only flattened pixels, never editable layers.
use crate::layout::RectI;
use crate::config::Rgba;
use super::capture::Shot;

pub const MAX_MARKS:usize=64;
pub const MAX_POINTS:usize=256;
const MAX_STEPS:usize=16384;
const MAX_SPANS:usize=4096;
const MAX_TOTAL_SPANS:usize=12000;
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub enum Kind { #[default] Redact, Outline, Highlight, Pen, Arrow }
impl Kind {
    pub fn label(self)->&'static str{match self{Self::Redact=>"Redact",Self::Outline=>"Rectangle",Self::Highlight=>"Highlight",Self::Pen=>"Pen",Self::Arrow=>"Arrow"}}
    pub fn is_ink(self)->bool{matches!(self,Self::Pen|Self::Arrow)}
    pub fn color(self)->Rgba{match self{
        Self::Redact=>Rgba(0,0,0,255),
        Self::Outline=>Rgba(255,188,51,255),
        Self::Highlight=>Rgba(255,220,40,90),
        Self::Pen|Self::Arrow=>Rgba(255,100,95,255),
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
/// A single undoable mark. Ink geometry is cached when the drag ends.
#[derive(Clone,Debug)]
pub struct Annotation{pub kind:Kind,spans:Vec<RectI>}
impl From<Mark> for Annotation{
    fn from(mark:Mark)->Self{Self{kind:mark.kind,spans:strips(mark)}}
}
impl Annotation{
    pub fn spans(&self)->&[RectI]{&self.spans}
}
pub fn accepts(marks:&[Annotation],next:&Annotation)->bool{
    marks.len()<MAX_MARKS&&marks.iter().map(|m|m.spans.len()).sum::<usize>()+next.spans.len()<=MAX_TOTAL_SPANS
}
/// Clip every sampled brush point before rasterization. Merge horizontal
/// intervals on each row to avoid repeatedly painting overlapping stamps.
pub fn stroke(kind:Kind,points:&[(i32,i32)],bounds:RectI)->Option<Annotation>{
    if !kind.is_ink()||points.is_empty()||points.len()>MAX_POINTS||bounds.width()<=0||bounds.height()<=0{return None}
    let clamp=|p:(i32,i32)|(p.0.clamp(bounds.left,bounds.right-1),p.1.clamp(bounds.top,bounds.bottom-1));
    let mut pts:Vec<_>=points.iter().copied().map(clamp).collect();
    let mut segments:Vec<((i32,i32),(i32,i32))>=Vec::new();
    if kind==Kind::Arrow{
        let a=pts[0];let b=*pts.last()?;
        let dx=f64::from(b.0)-f64::from(a.0);let dy=f64::from(b.1)-f64::from(a.1);
        let length=dx.hypot(dy);
        segments.push((a,b));
        if length>=4.0{
            let (ux,uy)=(dx/length,dy/length);
            let head=(length*0.35).clamp(4.0,24.0);
            for side in [-1.0,1.0]{
                let p=((f64::from(b.0)-head*ux+side*head*0.55*uy).round()as i32,
                    (f64::from(b.1)-head*uy-side*head*0.55*ux).round()as i32);
                segments.push((b,clamp(p)));
            }
        }
    }else{
        if pts.len()==1{pts.push(pts[0]);}
        segments.extend(pts.windows(2).map(|p|(p[0],p[1])));
    }
    let mut rows:std::collections::BTreeMap<i32,Vec<(i32,i32)>>=Default::default();
    let mut work=0usize;
    for (a,b) in segments{
        let dx=i64::from(b.0)-i64::from(a.0);let dy=i64::from(b.1)-i64::from(a.1);
        let n=dx.unsigned_abs().max(dy.unsigned_abs()).max(1)as usize;
        work=work.checked_add(n+1)?;
        if work>MAX_STEPS{return None}
        for step in 0..=n{
            let x=(f64::from(a.0)+dx as f64*step as f64/n as f64).round()as i32;
            let y=(f64::from(a.1)+dy as f64*step as f64/n as f64).round()as i32;
            let l=x.saturating_sub(1).max(bounds.left);
            let r=x.saturating_add(2).min(bounds.right);
            for y in y.saturating_sub(1).max(bounds.top)..y.saturating_add(2).min(bounds.bottom){
                rows.entry(y).or_default().push((l,r));
            }
        }
    }
    let mut spans:Vec<RectI>=Vec::new();
    for (y,mut row) in rows{
        row.sort_unstable();
        let mut merged:Vec<(i32,i32)>=Vec::new();
        for (l,r) in row{
            if let Some(last)=merged.last_mut().filter(|last|last.1>=l){last.1=last.1.max(r)}
            else{merged.push((l,r));}
        }
        for (left,right) in merged{
            // A vertical stroke becomes one rectangle, not a row per pixel.
            if let Some(last)=spans.last_mut().filter(|last|last.bottom==y&&last.left==left&&last.right==right){last.bottom=y+1}
            else{spans.push(RectI{left,right,top:y,bottom:y+1});}
            if spans.len()>MAX_SPANS{return None}
        }
    }
    (!spans.is_empty()).then_some(Annotation{kind,spans})
}
/// Redactions always win over decorative marks, including the live preview.
pub fn ordered<'a>(marks:&'a[Annotation],preview:Option<&'a Annotation>)->impl Iterator<Item=&'a Annotation>{
    marks.iter().chain(preview).filter(|m|m.kind!=Kind::Redact)
        .chain(marks.iter().chain(preview).filter(|m|m.kind==Kind::Redact))
}
pub fn flatten(shot:&mut Shot,marks:&[Annotation])->bool{
    let w=shot.at.width();let h=shot.at.height();
    if w<=0||h<=0||marks.len()>MAX_MARKS||marks.iter().map(|m|m.spans.len()).sum::<usize>()>MAX_TOTAL_SPANS{return false}
    let Some(len)=(w as usize).checked_mul(h as usize).and_then(|n|n.checked_mul(4))else{return false};
    if len!=shot.px.len(){return false}
    for mark in ordered(marks,None){
        let Rgba(r,g,b,a)=mark.kind.color();
        for span in mark.spans(){
            let Some(rgn)=intersection(*span,shot.at)else{continue};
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
        let marks=[Mark{kind:Kind::Redact,rect:rect(-5,-1,-1,3)}.into(),Mark{kind:Kind::Highlight,rect:shot.at}.into()];
        assert!(flatten(&mut shot,&marks));
        for y in 0..3{for x in 0..4{
            let i=(y*4+x)*4;
            if y>=1&&x<2{assert_eq!(&shot.px[i..i+4],&[0,0,0,255]);}
            else{assert_ne!(&shot.px[i..i+4],&[0,0,0,255]);}
        }}
    }
    #[test]fn outline_does_not_cover_center(){
        let mut shot=Shot{at:rect(0,0,10,10),px:vec![255;400]};
        let mark=Mark{kind:Kind::Outline,rect:shot.at}.into();
        assert!(flatten(&mut shot,&[mark]));
        assert_eq!(&shot.px[..4],&[51,188,255,255]);
        assert_eq!(&shot.px[220..224],&[255,255,255,255]);
    }
    #[test]fn pen_and_arrow_are_bounded_and_redactions_still_win(){
        let bounds=rect(-4,-4,12,12);
        let pen=stroke(Kind::Pen,&[(-4,-4),(2,2),(7,2)],bounds).unwrap();
        let arrow=stroke(Kind::Arrow,&[(0,10),(10,0)],bounds).unwrap();
        assert!(pen.spans().iter().all(|r|intersection(*r,bounds)==Some(*r)));
        let mut shot=Shot{at:bounds,px:vec![255;16*16*4]};
        let redact=Mark{kind:Kind::Redact,rect:rect(0,0,4,4)}.into();
        assert!(flatten(&mut shot,&[redact,pen,arrow]));
        let i=(6*16+6)*4;
        assert_eq!(&shot.px[i..i+4],&[0,0,0,255]);
        assert!(stroke(Kind::Pen,&vec![(0,0);MAX_POINTS+1],bounds).is_none());
        assert!(stroke(Kind::Pen,&[(0,0),(20000,0)],rect(0,0,20001,3)).is_none());
    }
    #[test]fn reverse_drag_clips_and_invalid_frames_fail(){
        assert_eq!(drag((9,9),(-5,1),rect(0,0,5,5)),Some(rect(0,1,5,5)));
        let mut bad=Shot{at:rect(0,0,2,2),px:vec![0;4]};
        assert!(!flatten(&mut bad,&[]));
    }
}
