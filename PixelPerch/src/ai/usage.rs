//! Read-only, in-memory Groq quota snapshots. No polling, inference or credentials.
use serde_json::Value;

#[derive(Debug)]
pub(super) struct Window {
    pub limit:u64,
    pub remaining:u64,
    reset_ms:Option<u64>,
}
impl Window {
    fn parse(value:&Value)->Option<Self>{
        let limit=value["limit"].as_u64()?;
        let remaining=value["remaining"].as_u64()?;
        if limit==0||limit>999_999_999_999_999||remaining>limit{return None}
        let reset_ms=value["resetMs"].as_u64().filter(|v|*v<=7*86_400_000);
        Some(Self{limit,remaining,reset_ms})
    }
    pub fn expired(&self,age:u64)->bool{self.reset_ms.is_some_and(|ms|age>=ms)}
}

#[derive(Debug)]
pub(super) struct Snapshot{
    pub observed:u64,
    pub requests:Option<Window>,
    pub tokens:Option<Window>,
}
impl Snapshot{
    pub fn parse(value:&Value,observed:u64)->Option<Self>{
        let requests=Window::parse(&value["requests"]);
        let tokens=Window::parse(&value["tokens"]);
        if requests.is_none()&&tokens.is_none(){return None}
        Some(Self{observed,requests,tokens})
    }
}
pub(super) fn line(label:&str,window:Option<&Window>,age:u64)->String{
    let Some(w)=window else{return format!("{label} · not reported")};
    if w.expired(age){return format!("{label} · window elapsed; stale snapshot")}
    let age_text=if age<60_000{"<1m".to_owned()}else if age<3_600_000{format!("{}m",age/60_000)}else{format!("{}h",age/3_600_000)};
    format!("{label} · {}/{} left · {} old",w.remaining,w.limit,age_text)
}

#[cfg(test)]
mod tests{
    use super::*;
    use serde_json::json;
    #[test]fn separates_windows_and_never_guesses(){
        let q=Snapshot::parse(&json!({"requests":{"limit":100,"remaining":87,"resetMs":1000},"tokens":{"limit":8000,"remaining":5000,"resetMs":100}}),0).unwrap();
        assert!(line("Requests/day",q.requests.as_ref(),50).contains("87/100"));
        assert!(line("Tokens/min",q.tokens.as_ref(),100).contains("stale"));
        assert!(line("Requests/day",q.requests.as_ref(),100).contains("87/100"));
        assert!(line("Tokens/min",None,0).contains("not reported"));
    }
    #[test]fn rejects_invalid_data(){
        assert!(Snapshot::parse(&json!({"requests":{"limit":0,"remaining":0},"tokens":{"limit":100,"remaining":101}}),0).is_none());
        assert!(Snapshot::parse(&json!({"requests":{"limit":"100","remaining":5}}),0).is_none());
    }
}
