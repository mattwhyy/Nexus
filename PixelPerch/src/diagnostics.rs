//! Local, bounded render/CPU diagnostics. No network or polling thread.
//! Atomic counters on paint; one process sample per 30 seconds from the
//! existing island poll. Writes the latest snapshot, not an unbounded log.
use std::sync::atomic::{AtomicU64,Ordering::Relaxed};
use std::time::Duration;
use windows::Win32::Foundation::{FILETIME,HANDLE};
use windows::Win32::System::Threading::{GetCurrentProcess,GetProcessTimes};
use windows::Win32::System::SystemInformation::GetTickCount64;

struct Counter{count:AtomicU64,total_us:AtomicU64,peak_us:AtomicU64}
impl Counter{
    const fn new()->Self{Self{count:AtomicU64::new(0),total_us:AtomicU64::new(0),peak_us:AtomicU64::new(0)}}
    fn record(&self,d:Duration){
        let us=d.as_micros().min(u64::MAX as u128) as u64;
        self.count.fetch_add(1,Relaxed);self.total_us.fetch_add(us,Relaxed);self.peak_us.fetch_max(us,Relaxed);
    }
    fn take(&self,seconds:f64)->String{
        let n=self.count.swap(0,Relaxed);let t=self.total_us.swap(0,Relaxed);let p=self.peak_us.swap(0,Relaxed);
        format!("{:.1} draws/s, mean {:.2} ms, peak {:.2} ms",n as f64/seconds,t as f64/n.max(1) as f64/1000.0,p as f64/1000.0)
    }
}
static ISLAND:Counter=Counter::new();static BAR:Counter=Counter::new();
static LAST:AtomicU64=AtomicU64::new(0);static CPU:AtomicU64=AtomicU64::new(0);
pub fn path()->std::path::PathBuf{crate::config::data_dir().join("performance.txt")}
pub fn draw(bar:bool,d:Duration){if cfg!(feature="nexus"){if bar{BAR.record(d)}else{ISLAND.record(d)}}}
fn cpu_ticks()->Option<u64>{
    let mut created=FILETIME::default();let mut exited=FILETIME::default();let mut kernel=FILETIME::default();let mut user=FILETIME::default();
    unsafe{GetProcessTimes(GetCurrentProcess(),&mut created,&mut exited,&mut kernel,&mut user).ok()?}
    let ticks=|t:FILETIME|((t.dwHighDateTime as u64)<<32)|t.dwLowDateTime as u64;
    Some(ticks(kernel).saturating_add(ticks(user)))
}
// PROCESS_MEMORY_COUNTERS; avoid adding a new crate or broad feature.
#[repr(C)]
struct Memory{cb:u32,faults:u32,peak_ws:usize,ws:usize,peak_paged:usize,paged:usize,peak_nonpaged:usize,nonpaged:usize,pagefile:usize,peak_pagefile:usize}
#[link(name="kernel32")]
unsafe extern "system" {fn K32GetProcessMemoryInfo(process:HANDLE,counters:*mut Memory,size:u32)->i32;}
fn memory()->Option<f64>{
    let mut m:Memory=unsafe{std::mem::zeroed()};
    m.cb=std::mem::size_of::<Memory>() as u32;
    (unsafe{K32GetProcessMemoryInfo(GetCurrentProcess(),&mut m,std::mem::size_of::<Memory>() as u32)}!=0).then_some(m.ws as f64/1048576.0)
}
pub fn sample(){
    if !cfg!(feature="nexus"){return}
    let now=unsafe{GetTickCount64()};
    let last=LAST.load(Relaxed);
    if last!=0&&now.saturating_sub(last)<30000{return}
    if LAST.compare_exchange(last,now,Relaxed,Relaxed).is_err(){return}
    let Some(cpu)=cpu_ticks()else{return};
    let previous=CPU.swap(cpu,Relaxed);
    if last==0{ISLAND.take(1.0);BAR.take(1.0);return}
    let seconds=(now-last) as f64/1000.0;
    let cores=std::thread::available_parallelism().map(|n|n.get()).unwrap_or(1) as f64;
    let percent=cpu.saturating_sub(previous) as f64/10_000_000.0/seconds/cores*100.0;
    let msg=format!("Nexus shell performance (last {:.0}s)\nCPU: {:.2}% of logical processors\nWorking set: {}\nIsland: {}\nTaskbar: {}\nLocal diagnostic, no telemetry.\n",seconds,percent,memory().map(|m|format!("{m:.1} MiB")).unwrap_or_else(||"Unavailable".into()),ISLAND.take(seconds),BAR.take(seconds));
    // Keep file I/O off the UI path; at most one small job per 30s.
    let _=std::thread::Builder::new().name("nexus-perf-snapshot".into()).spawn(move||{let _=std::fs::write(path(),msg);});
}
pub fn summary()->String{std::fs::read_to_string(path()).unwrap_or_else(|_|"Collecting a local performance sample. No external telemetry.".into())}
