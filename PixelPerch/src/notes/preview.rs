//! Deliberately small, local Markdown block preview. No HTML, remote
//! resources, scripts, link activation, or changes to the source document.
use crate::{config::Rgba,layout::RectF,ui::painter::{Painter,TextStyle}};
const MAX_BYTES:usize=64*1024;
const MAX_LINES:usize=1000;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Kind{Text,Heading(u8),Quote,Code,Bullet,Rule,Space,Notice}
#[derive(Clone,Debug,PartialEq,Eq)]
struct Block{kind:Kind,text:String}
fn parse(source:&str)->Vec<Block>{
    let mut end=source.len().min(MAX_BYTES);
    while !source.is_char_boundary(end){end-=1}
    let mut blocks=Vec::new();
    let mut fence:Option<char>=None;
    for line in source[..end].lines().take(MAX_LINES){
        let t=line.trim_start();
        let marker=t.chars().next().filter(|c|matches!(c,'\x60'|'~'));
        if let Some(c)=marker.filter(|c|t.chars().take(3).count()==3&&t.chars().take(3).all(|x|x==*c)){
            if fence.is_none(){fence=Some(c);continue}
            if fence==Some(c)&&t.trim_matches(c).trim().is_empty(){fence=None;continue}
        }
        let (kind,text)=if fence.is_some(){(Kind::Code,line.to_owned())}
        else if t.trim().is_empty(){(Kind::Space,String::new())}
        else if matches!(t.trim(),"---"|"***"|"___"){(Kind::Rule,String::new())}
        else if let Some(q)=t.strip_prefix("> "){(Kind::Quote,q.to_owned())}
        else if let Some(q)=t.strip_prefix("- [x] ").or_else(||t.strip_prefix("- [X] ")){(Kind::Bullet,format!("☑  {q}"))}
        else if let Some(q)=t.strip_prefix("- [ ] "){(Kind::Bullet,format!("☐  {q}"))}
        else if let Some(q)=t.strip_prefix("- ").or_else(||t.strip_prefix("* ")).or_else(||t.strip_prefix("+ ")){(Kind::Bullet,format!("•  {q}"))}
        else{
            let level=t.bytes().take_while(|c|*c==b'#').count();
            if (1..=6).contains(&level)&&t.as_bytes().get(level)==Some(&b' '){
                (Kind::Heading(level as u8),t[level+1..].trim().to_owned())
            }else{(Kind::Text,line.to_owned())}
        };
        blocks.push(Block{kind,text});
    }
    if end<source.len()||source[..end].lines().count()>MAX_LINES{
        blocks.push(Block{kind:Kind::Notice,text:"Preview limit reached. The full source remains in Edit.".into()});
    }
    blocks
}
fn style(kind:Kind,text:Rgba,sub:Rgba,accent:Rgba)->TextStyle{
    let(size,weight,color,mono)=match kind{
        Kind::Heading(n)=>(match n{1=>28.0,2=>23.0,3=>19.0,_=>16.0},700,text,false),
        Kind::Code=>(13.0,400,text,true),
        Kind::Quote=>(15.0,400,sub,false),
        Kind::Notice=>(12.0,600,accent,false),
        _=>(15.0,400,text,false),
    };
    TextStyle{size,weight,color,mono,ellipsis:false,..Default::default()}
}
struct Row{block:Block,y:f32,h:f32}
#[derive(Default)]
pub(super) struct Preview{source:String,width:f32,rows:Vec<Row>,height:f32,pub scroll:f32}
impl Preview{
    pub fn reset(&mut self){*self=Self::default();}
    pub fn wheel(&mut self,delta:i32){self.scroll=(self.scroll-delta as f32/120.0*48.0).max(0.0)}
    pub fn draw(&mut self,p:&mut Painter,r:RectF,source:&str){
        let t=p.theme.clone();
        let width=(r.w-24.0).max(1.0);
        if self.source!=source||self.width!=width{
            self.source=source.to_owned();self.width=width;self.rows.clear();self.height=0.0;
            for block in parse(source){
                let st=style(block.kind,t.text,t.subtext,t.accent);
                let indent=if matches!(block.kind,Kind::Quote|Kind::Code|Kind::Bullet){14.0}else{0.0};
                let h=match block.kind{
                    Kind::Space=>10.0,Kind::Rule=>14.0,
                    _=>{
                        let mut m=windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS::default();
                        let measured=p.lines(&block.text,(width-indent-6.0).max(1.0),&st)
                            .filter(|l|unsafe{l.GetMetrics(&mut m)}.is_ok()).map(|_|m.height).unwrap_or(st.size*1.5);
                        measured.max(st.size*1.4)+6.0
                    }
                };
                self.rows.push(Row{block,y:self.height,h});
                self.height+=h;
            }
        }
        self.scroll=self.scroll.min((self.height-r.h).max(0.0));
        p.push_clip(r);
        for row in &self.rows{
            let y=r.y+row.y-self.scroll;
            if y+row.h<=r.y||y>=r.y+r.h{continue}
            let b=&row.block;
            let x=r.x+12.0;
            if b.kind==Kind::Space{continue}
            if b.kind==Kind::Rule{p.round_rect(RectF{x,y:y+6.0,w:width,h:1.0},0.0,Rgba(t.subtext.0,t.subtext.1,t.subtext.2,90));continue}
            let indent=if matches!(b.kind,Kind::Quote|Kind::Code|Kind::Bullet){14.0}else{0.0};
            if b.kind==Kind::Quote{p.round_rect(RectF{x,y:y+3.0,w:2.0,h:(row.h-6.0).max(1.0)},1.0,t.accent)}
            if b.kind==Kind::Code{p.round_rect(RectF{x,y,w:width,h:row.h},3.0,Rgba(t.text.0,t.text.1,t.text.2,16))}
            p.text(&b.text,RectF{x:x+indent,y,w:(width-indent-6.0).max(1.0),h:row.h},&style(b.kind,t.text,t.subtext,t.accent));
        }
        p.pop_clip();
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn preview_does_not_interpret_code_or_remote_content(){
        let blocks=parse("# Heading\n- [x] Done\n> Quote\n~~~rust\n# literal\n~~~\n![image](https://example.com/image)\n---");
        assert_eq!(blocks[0].kind,Kind::Heading(1));
        assert_eq!(blocks[1].text,"☑  Done");
        assert_eq!(blocks[3],Block{kind:Kind::Code,text:"# literal".into()});
        assert_eq!(blocks[4].text,"![image](https://example.com/image)");
        assert_eq!(blocks[5].kind,Kind::Rule);
    }
    #[test]fn preview_budget_preserves_utf8(){
        let source="ž".repeat(MAX_BYTES);
        let b=parse(&source);
        assert_eq!(b.last().unwrap().kind,Kind::Notice);
        assert!(b[0].text.len()<=MAX_BYTES);
    }
}
