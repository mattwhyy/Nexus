//! The last hour of a metric, one point per collector pass, kept on the UI side so a chart never recomputes it.
//! Charts show the last minute (`POINTS`); an expanded Performance panel shows the whole retained hour.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration,Instant};

use crate::app::Device;
use crate::chart::sparkline::Series;
use crate::format;
use crate::snapshot::Snapshot;

/// One minute at one snapshot a second: what the sidebar cards and the collapsed panels chart.
pub const POINTS: usize = 60;
/// How many seconds of history are kept in memory: an hour per device (3600 `f32`, already nothing).
pub const RETAINED: usize = 60 * 60;

/// The network chart never scales below this, so an idle network is a flat line at the bottom, not magnified noise.
pub const NET_FLOOR: f64 = 1_000_000.0; // 1 Mbit/s, in bits per second

#[derive(Clone, Debug, Default)]
pub struct History {
    points: VecDeque<f32>,
}

impl History {
    pub fn push(&mut self, v: f32) {
        if self.points.len() == RETAINED {
            self.points.pop_front();
        }
        self.points.push_back(v);
    }

    /// Oldest first.
    pub fn iter(&self) -> impl Iterator<Item = f32> + '_ {
        self.points.iter().copied()
    }

    /// The newest `n` points, oldest first.
    pub fn last_n(&self, n: usize) -> Vec<f32> {
        let skip = self.points.len().saturating_sub(n);
        self.points.iter().skip(skip).copied().collect()
    }

    pub fn last(&self) -> Option<f32> {
        self.points.back().copied()
    }

    /// 0 when empty.
    pub fn max(&self) -> f32 {
        self.iter().fold(0.0, f32::max)
    }

    /// The largest of the newest `n` points, 0 when empty: a minute chart scales to its own peak, so a spike
    /// an hour old cannot flatten it.
    pub fn last_n_max(&self, n: usize) -> f32 {
        self.points.iter().rev().take(n).fold(0.0, |a, &b| a.max(b))
    }
}

/// The top of a rate chart: the smallest 1, 2 or 5 × 10ⁿ at or above `max`, never below `floor`. A fixed set of steps
/// keeps the scale from jumping with every small change in traffic.
pub fn nice_ceiling(max: f64, floor: f64) -> f64 {
    if !max.is_finite() || max <= floor {
        return floor;
    }
    let base = 10f64.powi(max.log10().floor() as i32);
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * base)
        .find(|&v| v >= max)
        .unwrap_or(10.0 * base)
}

/// What a sidebar card or a Performance panel shows for one device: the latest value, the minute as a chart with
/// its scale, and how a point of the chart reads in a tooltip. `chart` is `None` while the device has no data yet
/// (or none at all, as a machine without GPU counters): the card then shows "—", never an invented zero. The hour
/// is not built here: `reading` runs for every device on every frame, so the full series is made only by
/// [`Histories::hour`] for the panel that is open.
#[derive(Clone)]
pub struct Reading {
    pub value: String,
    pub chart: Option<Arc<Series>>,
    pub fmt: fn(f32) -> String,
}

static EMPTY: History = History { points: VecDeque::new() };

/// Process attribution from existing samples only, with elapsed-time
/// expiry and a bounded monotonic queue per metric. No extra system calls.
const PEAK_WINDOW:Duration=Duration::from_secs(600);
const PEAK_MAX:usize=600;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Metric{Cpu,Memory,Gpu,Io,Network}
impl Metric{
    const ALL:[Self;5]=[Self::Cpu,Self::Memory,Self::Gpu,Self::Io,Self::Network];
    fn label(self)->&'static str{match self{Self::Cpu=>"CPU",Self::Memory=>"Memory",Self::Gpu=>"GPU engine",Self::Io=>"Process I/O",Self::Network=>"Network"}}
    fn value(self,p:&crate::snapshot::ProcInfo)->Option<u64>{
        let percent=|v:f32| (v.is_finite()&&v>0.0&&v<=100.0).then(||(v*1000.0).round()as u64);
        match self{
            Self::Cpu=>percent(p.cpu),Self::Gpu=>percent(p.gpu),
            Self::Memory=>Some(p.memory),Self::Io=>Some(p.io_bps),Self::Network=>p.net_bps,
        }.filter(|v|*v>0)
    }
    fn format(self,v:u64)->String{match self{
        Self::Cpu|Self::Gpu=>format::percent(v as f32/1000.0),
        Self::Memory=>format::bytes(v),Self::Io=>format::rate(v),Self::Network=>format::bits(v),
    }}
}
#[derive(Clone,Debug)]
struct ProcessPeak{
    name:String,
    key:crate::snapshot::ProcKey,
    value:u64,
    seq:u64,
    at:Instant,
}
#[derive(Clone,Debug,Default)]
struct MetricHistory{
    recent:VecDeque<ProcessPeak>,
    current:Option<ProcessPeak>,
}
impl MetricHistory{
    fn push(&mut self,peak:Option<ProcessPeak>,seq:u64,now:Instant){
        self.current=peak.clone();
        while self.recent.front().is_some_and(|p|seq.saturating_sub(p.seq)>=PEAK_MAX as u64||now.saturating_duration_since(p.at)>PEAK_WINDOW){self.recent.pop_front();}
        if let Some(peak)=peak{
            // A newer peak of equal or greater magnitude dominates an older
            // one until the older one's entire retention period has expired.
            while self.recent.back().is_some_and(|p|p.value<=peak.value){self.recent.pop_back();}
            self.recent.push_back(peak);
        }
    }
}
#[derive(Clone,Debug,Default)]
pub struct ProcessPeaks {
    seq:u64,
    metrics:[MetricHistory;5],
}
#[derive(Clone,Debug,Default)]
pub struct ProcessDetails {
    rows:[Vec<String>;5],
}
impl ProcessDetails{
    pub fn detail(&self,device:Device)->impl Iterator<Item=String>+'_{
        let i=match device{Device::Cpu=>0,Device::Memory=>1,Device::Gpu=>2,Device::Disk(_)=>3,Device::Network=>4};
        self.rows[i].iter().cloned()
    }
}
impl ProcessPeaks {
    fn push(&mut self,s:&Snapshot){
        self.seq=self.seq.saturating_add(1);
        // Select each winner using the existing immutable sample.
        // Clone process names only for the five winners, not all processes.
        for (i,metric) in Metric::ALL.into_iter().enumerate(){
            let peak=s.procs.iter().filter(|p|p.pid!=0)
                .filter_map(|p|metric.value(p).map(|v|(p,v)))
                .max_by_key(|(_,v)|*v)
                .map(|(p,value)|ProcessPeak{name:p.name.chars().take(80).collect(),key:p.key(),value,seq:self.seq,at:s.taken});
            self.metrics[i].push(peak,self.seq,s.taken);
        }
    }
    pub fn details(&self)->ProcessDetails{
        let mut out=ProcessDetails::default();
        for (i,metric) in Metric::ALL.into_iter().enumerate(){
            let h=&self.metrics[i];
            let line=|label:&str,p:&ProcessPeak|format!("{label} {}: {} (PID {}) · {}",metric.label(),p.name,p.key.pid,metric.format(p.value));
            if let Some(p)=&h.current{out.rows[i].push(line("Top",p));}
            if let Some(p)=h.recent.front(){
                out.rows[i].push(line("Recent peak (up to 10 min)",p));
            }
            if metric==Metric::Io&&!out.rows[i].is_empty(){out.rows[i].push("Process I/O includes files, devices and pipes; not specific to this disk.".into());}
            if metric==Metric::Gpu&&!out.rows[i].is_empty(){out.rows[i].push("GPU values refer to each process's busiest engine.".into());}
        }
        out
    }
}

/// Every device's retained hour.
#[derive(Clone, Debug, Default)]
pub struct Histories {
    pub cpu: History,
    pub process_peaks: ProcessPeaks,
    pub mem: History,
    /// Each disk's active time, by its number.
    pub disks: std::collections::HashMap<u32, History>,
    /// Bits per second, received + sent.
    pub net: History,
    pub gpu: History,
    // The four below are drawn by the Performance rework (core tiles, per-adapter and graphics-memory charts); they
    // are kept from now on so those charts start with a full minute.
    /// Each logical processor's load, in the order of `DeviceLoad::cores`.
    #[allow(dead_code)]
    pub cores: Vec<History>,
    /// Each network adapter's minute, by the counter's name for it.
    #[allow(dead_code)]
    pub nics: std::collections::HashMap<String, NicHistory>,
    /// Graphics memory in use, bytes, all adapters together.
    #[allow(dead_code)]
    pub gpu_dedicated: History,
    #[allow(dead_code)]
    pub gpu_shared: History,
}

/// One adapter's received and sent bits per second.
#[derive(Clone, Debug, Default)]
pub struct NicHistory {
    #[allow(dead_code)]
    pub rx: History,
    #[allow(dead_code)]
    pub tx: History,
}

impl Histories {
    pub fn push(&mut self, s: &Snapshot) {
        self.cpu.push(s.cpu_total);
        self.process_peaks.push(s);
        if s.mem_total > 0 {
            self.mem.push((s.mem_used as f64 / s.mem_total as f64 * 100.0) as f32);
        }
        let d = &s.devices;
        for disk in &d.disks {
            self.disks.entry(disk.number).or_default().push(disk.active);
        }
        // a disk taken out leaves the list
        self.disks.retain(|n, _| d.disks.iter().any(|disk| disk.number == *n));
        if let (Some(rx), Some(tx)) = (d.net_rx_bps, d.net_tx_bps) {
            self.net.push(rx.saturating_add(tx).saturating_mul(8) as f32);
        }
        if let Some(v) = d.gpu {
            self.gpu.push(v);
        }
        // a first pass has no per-core values yet; a changed core count (a core taken offline) starts the lists over
        if !d.cores.is_empty() {
            if self.cores.len() != d.cores.len() {
                self.cores = vec![History::default(); d.cores.len()];
            }
            for (h, c) in self.cores.iter_mut().zip(&d.cores) {
                h.push(c.load);
            }
        }
        for nic in &d.nics {
            let h = self.nics.entry(nic.name.clone()).or_default();
            h.rx.push(nic.rx_bps.saturating_mul(8) as f32);
            h.tx.push(nic.tx_bps.saturating_mul(8) as f32);
        }
        // an adapter taken out leaves the list
        self.nics.retain(|n, _| d.nics.iter().any(|nic| nic.name == *n));
        if !d.gpu_memory.is_empty() {
            self.gpu_dedicated.push(d.gpu_memory.iter().map(|m| m.dedicated).sum::<u64>() as f32);
            self.gpu_shared.push(d.gpu_memory.iter().map(|m| m.shared).sum::<u64>() as f32);
        }
    }

    /// The device's history and how its rate charts scale: a fixed top for percent devices, and for the network
    /// the nice ceiling over the peak asked for (`peak` of the points being drawn, so each chart scales to what
    /// it shows: the minute's peak for `reading`, the hour's for `hour`).
    fn scaled(&self, device: Device, peak: impl Fn(&History) -> f32) -> (&History, fn(f32) -> String, f32) {
        fn percent(v: f32) -> String {
            format::percent(v)
        }
        fn bits(v: f32) -> String {
            format::bits(v as u64)
        }
        match device {
            Device::Cpu => (&self.cpu, percent, 100.0),
            Device::Memory => (&self.mem, percent, 100.0),
            Device::Gpu => (&self.gpu, percent, 100.0),
            // the disk's active time, as Task Manager charts it
            Device::Disk(n) => match self.disks.get(&n) {
                Some(h) => (h, percent, 100.0),
                None => (&EMPTY, percent, 100.0),
            },
            Device::Network => (&self.net, bits, nice_ceiling(peak(&self.net) as f64, NET_FLOOR) as f32),
        }
    }

    pub fn reading(&self, device: Device) -> Reading {
        let (h, fmt, top) = self.scaled(device, |h| h.last_n_max(POINTS));
        Reading {
            value: h.last().map_or_else(|| crate::text::NO_VALUE.into(), fmt),
            chart: h.last().is_some().then(|| Arc::new(Series { values: h.last_n(POINTS), max: top, span: POINTS, bucket: 1 })),
            fmt,
        }
    }

    /// Every retained point with the hour's own scale, for a panel opened full width; `None` while the device has
    /// no data, as [`Histories::reading`]. Built on demand: copying the hour for every device on every frame
    /// would cost far more than the one open panel ever draws.
    pub fn hour(&self, device: Device) -> Option<(Vec<f32>, f32)> {
        let (h, _, top) = self.scaled(device, History::max);
        h.last().is_some().then(|| (h.iter().collect(), top))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_peak_history_is_bounded_and_expires(){
        let mut peaks=ProcessPeaks::default();
        let mut snap=snapshot_with(Default::default());
        let start=snap.taken;
        for i in 0..(PEAK_MAX+10){snap.taken=start+Duration::from_millis(i as u64);peaks.push(&snap);}
        assert!(peaks.metrics.iter().all(|m|m.recent.is_empty()));
        assert!(peaks.details().detail(Device::Cpu).next().is_none());
        snap.taken=start+PEAK_WINDOW+Duration::from_secs(1);peaks.push(&snap);
        assert!(peaks.metrics.iter().all(|m|m.recent.is_empty()));
    }

    #[test]
    fn monotonic_peaks_expire_by_time_and_sample_count_and_keep_process_identity(){
        let start=Instant::now();
        let sample=|seq:u64,value:u64,creation:u64,at:Instant|ProcessPeak{
            name:"javaw.exe".into(),key:crate::snapshot::ProcKey{pid:42,start_time:creation},value,seq,at,
        };
        let mut h=MetricHistory::default();
        h.push(Some(sample(1,90,10,start)),1,start);
        h.push(Some(sample(2,30,11,start+Duration::from_secs(1))),2,start+Duration::from_secs(1));
        assert_eq!(h.recent.front().unwrap().key.start_time,10);
        assert_eq!(h.current.as_ref().unwrap().key.start_time,11);
        let now=start+PEAK_WINDOW+Duration::from_millis(1);
        h.push(None,3,now);
        assert_eq!(h.recent.front().unwrap().value,30);
        assert!(h.current.is_none());
        h.push(None,602,now);
        assert!(h.recent.is_empty());
        for i in 1..=700{
            h.push(Some(sample(i,1000-i,10,start)),i,start);
        }
        assert_eq!(h.recent.len(),PEAK_MAX);
        assert_eq!(h.recent.front().unwrap().seq,101);
        h.push(Some(sample(701,1000,11,start)),701,start);
        assert_eq!(h.recent.len(),1);
    }

    #[test]
    fn process_detail_distinguishes_io_and_network_units(){
        let mut peaks=ProcessPeaks::default();
        let at=Instant::now();
        for i in [3usize,4]{
            peaks.metrics[i].push(Some(ProcessPeak{name:"Cloudtap".into(),key:crate::snapshot::ProcKey{pid:8,start_time:1},value:1024,seq:1,at}),1,at);
        }
        let details=peaks.details();
        let disk:Vec<_>=details.detail(Device::Disk(0)).collect();
        assert_eq!(disk.len(),3);
        assert!(disk[0].contains("Process I/O"));
        assert!(disk[2].contains("not specific to this disk"));
        let net:Vec<_>=details.detail(Device::Network).collect();
        assert_eq!(net.len(),2);
        assert!(net[0].contains("Network"));
    }

    #[test]
    fn keeps_the_last_hour_oldest_first() {
        let mut h = History::default();
        for i in 0..RETAINED + 10 {
            h.push(i as f32);
        }
        assert_eq!(h.iter().count(), RETAINED);
        assert_eq!(h.iter().next(), Some(10.0));
        assert_eq!(h.iter().last(), Some((RETAINED + 9) as f32));
        assert_eq!(h.last(), Some((RETAINED + 9) as f32));
        assert_eq!(h.max(), (RETAINED + 9) as f32);
    }

    #[test]
    fn the_reading_charts_the_last_minute_and_the_hour_is_kept() {
        let mut hs = Histories::default();
        for i in 0..90 {
            hs.cpu.push(i as f32);
        }
        let r = hs.reading(Device::Cpu);
        let minute = r.chart.unwrap().values.clone();
        assert_eq!(minute.len(), POINTS);
        assert_eq!(minute[0], 30.0);
        let (hour, _) = hs.hour(Device::Cpu).unwrap();
        assert_eq!(hour.len(), 90);
        assert_eq!(hour[0], 0.0);
    }

    #[test]
    fn a_spike_an_hour_ago_scales_the_hour_but_not_the_minute() {
        let mut hs = Histories::default();
        hs.net.push(200_000_000.0);
        for _ in 0..POINTS {
            hs.net.push(2_000_000.0);
        }
        // the minute's own peak is 2 Mbit/s, so its chart tops at 2e6; the hour saw 200 Mbit/s, so its
        // chart tops at 2e8 — each chart scales to the points it draws
        assert_eq!(hs.reading(Device::Network).chart.unwrap().max, 2_000_000.0);
        assert_eq!(hs.hour(Device::Network).unwrap().1, 200_000_000.0);
        assert!(hs.hour(Device::Gpu).is_none());
    }

    #[test]
    fn a_short_history_has_only_its_points() {
        let mut h = History::default();
        h.push(3.0);
        h.push(1.0);
        assert_eq!(h.iter().collect::<Vec<_>>(), vec![3.0, 1.0]);
        assert_eq!(h.max(), 3.0);
    }

    #[test]
    fn empty_history_has_no_points() {
        assert_eq!(History::default().iter().count(), 0);
        assert_eq!(History::default().max(), 0.0);
        assert_eq!(History::default().last(), None);
    }

    #[test]
    fn a_device_without_data_has_no_chart() {
        let h = Histories::default();
        let r = h.reading(Device::Gpu);
        assert!(r.chart.is_none());
        assert_eq!(r.value, crate::text::NO_VALUE);
    }

    #[test]
    fn rate_charts_scale_to_a_nice_ceiling() {
        let mut h = Histories::default();
        h.disks.entry(1).or_default().push(30.0);
        let r = h.reading(Device::Disk(1));
        assert_eq!((r.chart.unwrap().max, r.value.as_str()), (100.0, "30.0%"));
        assert!(h.reading(Device::Disk(7)).chart.is_none());
        h.net.push(10.0);
        assert_eq!(h.reading(Device::Network).chart.unwrap().max, NET_FLOOR as f32);
    }

    fn snapshot_with(devices: crate::win::pdh::DeviceLoad) -> Snapshot {
        Snapshot {
            taken: std::time::Instant::now(),
            procs: Vec::new(),
            threads: 0,
            handles: 0,
            net_per_process: false,
            cpu_total: 0.0,
            mem_used: 0,
            mem_total: 0,
            devices,
            mem_committed: None,
            mem_cached: None,
            uptime_secs: 0,
            collect_ms: 0,
        }
    }

    #[test]
    fn per_core_adapter_and_gpu_memory_minutes_are_kept() {
        use crate::win::pdh::{CoreLoad, DeviceLoad, GpuMemory, NicLoad};
        let core = |index, load| CoreLoad { group: 0, index, load };
        let nic = |name: &str, rx, tx| NicLoad { name: name.into(), rx_bps: rx, tx_bps: tx };
        let mut h = Histories::default();
        h.push(&snapshot_with(DeviceLoad {
            cores: vec![core(0, 10.0), core(1, 20.0)],
            nics: vec![nic("Wi-Fi", 100, 50), nic("Ethernet", 1, 2)],
            gpu_memory: vec![
                GpuMemory { adapter: "a".into(), dedicated: 300, shared: 5 },
                GpuMemory { adapter: "b".into(), dedicated: 200, shared: 1 },
            ],
            ..Default::default()
        }));
        assert_eq!(h.cores.len(), 2);
        assert_eq!(h.cores[1].last(), Some(20.0));
        // bits per second
        assert_eq!(h.nics["Wi-Fi"].rx.last(), Some(800.0));
        assert_eq!(h.nics["Wi-Fi"].tx.last(), Some(400.0));
        assert_eq!((h.gpu_dedicated.last(), h.gpu_shared.last()), (Some(500.0), Some(6.0)));
        // a pass without per-core values keeps the lists; an adapter that is gone leaves
        h.push(&snapshot_with(DeviceLoad { nics: vec![nic("Wi-Fi", 0, 0)], ..Default::default() }));
        assert_eq!(h.cores.len(), 2);
        assert_eq!(h.cores[0].iter().count(), 1);
        assert_eq!(h.nics.len(), 1);
        assert_eq!(h.nics["Wi-Fi"].rx.iter().count(), 2);
        // a changed core count starts over
        h.push(&snapshot_with(DeviceLoad { cores: vec![core(0, 1.0)], ..Default::default() }));
        assert_eq!(h.cores.len(), 1);
    }

    #[test]
    fn nice_steps() {
        assert_eq!(nice_ceiling(3.2e6, 1e6), 5e6);
        assert_eq!(nice_ceiling(5e6, 1e6), 5e6);
        assert_eq!(nice_ceiling(5.1e6, 1e6), 1e7);
        assert_eq!(nice_ceiling(1.1e7, 1e6), 2e7);
        assert_eq!(nice_ceiling(1.5e8, 1e6), 2e8);
    }

    #[test]
    fn all_zero_uses_the_floor() {
        assert_eq!(nice_ceiling(0.0, NET_FLOOR), NET_FLOOR);
        assert_eq!(nice_ceiling(f64::NAN, NET_FLOOR), NET_FLOOR);
        assert_eq!(nice_ceiling(-5.0, NET_FLOOR), NET_FLOOR);
        assert_eq!(nice_ceiling(f64::INFINITY, NET_FLOOR), NET_FLOOR);
    }
}
