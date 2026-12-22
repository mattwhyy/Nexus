//! Standalone copies of Cloudtap's transport glyph outlines. Nexus supplies
//! its own theme colours; no link to Cloudtap or its executable is needed.
use std::collections::HashMap;
use windows::Win32::Graphics::Direct2D::ID2D1SvgDocument;
use crate::{config::Rgba,layout::RectF,ui::painter::Painter};

#[derive(Clone,Copy,Debug,PartialEq,Eq,Hash)]
pub(super) enum Icon{Prev,Play,Pause,Next,Volume,VolumeLow,VolumeMuted,Eq}
impl Icon{
    fn markup(self)->&'static str{
        match self{
            Self::Prev=>r#"<g><path fill="white" stroke="none" d="M18.5 4.9c.9-.6 2.1.1 2.1 1.2v11.8c0 1.1-1.2 1.8-2.1 1.2L8.9 13.2a1.4 1.4 0 0 1 0-2.4z"/>
    <path stroke-width="2.8" d="M5 5.8v12.4"/></g>"#,
            Self::Play=>r#"<g><path fill="white" stroke="none" d="M6.3 4.2c0-1.2 1.3-1.9 2.3-1.3l12 7.8a1.55 1.55 0 0 1 0 2.6l-12 7.8c-1 .6-2.3-.1-2.3-1.3z"/></g>"#,
            Self::Pause=>r#"<g fill="white" stroke="none"><rect x="5.3" y="3.8" width="4.7" height="16.4" rx="1.4"/>
    <rect x="14" y="3.8" width="4.7" height="16.4" rx="1.4"/></g>"#,
            Self::Next=>r#"<g transform="translate(24) scale(-1 1)"><path fill="white" stroke="none" d="M18.5 4.9c.9-.6 2.1.1 2.1 1.2v11.8c0 1.1-1.2 1.8-2.1 1.2L8.9 13.2a1.4 1.4 0 0 1 0-2.4z"/>
    <path stroke-width="2.8" d="M5 5.8v12.4"/></g>"#,
            Self::Eq=>r#"<g><path d="M3 7h8m5 0h5M3 17h3m5 0h10"/>
    <circle cx="13.5" cy="7" r="2.5"/><circle cx="8.5" cy="17" r="2.5"/></g>"#,
            Self::Volume=>r#"<g><path d="M3 9h3.4l5-4v14l-5-4H3z"/>
    <path d="M15 8.5a5 5 0 0 1 0 7M18 5.5a9 9 0 0 1 0 13"/></g>"#,
            Self::VolumeLow=>r#"<g><path d="M3 9h3.4l5-4v14l-5-4H3z"/>
    <path d="M15 8.5a5 5 0 0 1 0 7"/></g>"#,
            Self::VolumeMuted=>r#"<g><path d="M3 9h3.4l5-4v14l-5-4H3z"/>
    <path d="M15.5 9.5l5 5m0-5-5 5"/></g>"#,
        }
    }
    fn xml(self,color:Rgba)->String{
        let hex=format!("#{:02x}{:02x}{:02x}",color.0,color.1,color.2);
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="{}" stroke-width="1.95" stroke-linecap="round" stroke-linejoin="round">{}</svg>"#,hex,self.markup().replace("white",&hex))
    }
}
#[derive(Default)]
pub(super) struct Icons(HashMap<(Icon,Rgba),Option<ID2D1SvgDocument>>);
impl Icons{
    pub fn draw(&mut self,p:&mut Painter,icon:Icon,cx:f32,cy:f32,size:f32,color:Rgba){
        if self.0.len()>=64 && !self.0.contains_key(&(icon,color)){self.0.clear();}
        let doc=self.0.entry((icon,color)).or_insert_with(||p.load_svg(&icon.xml(color)).ok());
        if let Some(doc)=doc{
            p.svg(doc,RectF{x:cx-size/2.0,y:cy-size/2.0,w:size,h:size});
        }else{
            // The same native painter supports these system glyphs even if
            // SVG rendering is unavailable on an older device.
            let glyph=match icon{
                Icon::Prev=>'\u{E892}',Icon::Play=>'\u{E768}',Icon::Pause=>'\u{E769}',Icon::Next=>'\u{E893}',
                Icon::Volume|Icon::VolumeLow=>'\u{E767}',Icon::VolumeMuted=>'\u{E74F}',Icon::Eq=>'\u{E9E9}',
            };
            p.icon(glyph,RectF{x:cx-size/2.0,y:cy-size/2.0,w:size,h:size},size,color);
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn transport_glyphs_render(){
        let dev=crate::ui::painter::shot::device();
        for icon in [Icon::Prev,Icon::Play,Icon::Pause,Icon::Next,Icon::Volume,Icon::VolumeLow,Icon::VolumeMuted,Icon::Eq]{
            let px=crate::ui::painter::shot::drawn(&dev,(48,48),1.0,(0,0),Rgba(0,0,0,0),|p|{
                assert!(p.load_svg(&icon.xml(Rgba(255,255,255,255))).is_ok(),"{icon:?}");
                Icons::default().draw(p,icon,24.0,24.0,40.0,Rgba(255,255,255,255));
            });
            assert!(px.chunks_exact(4).any(|p|p[3]>128),"{icon:?}");
        }
    }
}
