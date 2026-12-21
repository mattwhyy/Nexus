//! Network traffic per process, as Windows' Task Manager and Resource Monitor read it: an ETW session on the
//! Microsoft-Windows-Kernel-Network provider, whose TCP and UDP send and receive events carry the process and the
//! byte count. Starting such a session needs administrator rights, so this runs only in an elevated Task Manager;
//! unelevated, the Network column says so instead of showing zeros.
//!
//! The session has a fixed name, so one left behind by a crash is stopped before a new one starts, and it is stopped
//! when the window closes.

use std::collections::HashMap;
use std::sync::Mutex;
use std::thread;

use windows::Win32::System::Diagnostics::Etw::{
    CONTROLTRACE_HANDLE, CloseTrace, ControlTraceW, EVENT_CONTROL_CODE_ENABLE_PROVIDER, EVENT_RECORD,
    EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_LOGFILEW, EVENT_TRACE_PROPERTIES, EVENT_TRACE_REAL_TIME_MODE,
    EnableTraceEx2, OpenTraceW, PROCESS_TRACE_MODE_EVENT_RECORD, PROCESS_TRACE_MODE_REAL_TIME, ProcessTrace,
    StartTraceW, TRACE_LEVEL_INFORMATION, WNODE_FLAG_TRACED_GUID,
};
use windows::core::{GUID, HSTRING, PWSTR};

const SESSION: &str = "rustyfiles-hypertask-network";

/// Microsoft-Windows-Kernel-Network.
const PROVIDER: GUID = GUID::from_u128(0x7dd42a49_5329_4832_8dfd_43d979153a88);

/// Bytes sent and received per PID since the last `take`.
static TOTALS: Mutex<Option<HashMap<u32, (u64, u64)>>> = Mutex::new(None);

/// TCP and UDP send and receive, IPv4 and IPv6. Each begins with the process id and the byte count.
fn direction(event_id: u16) -> Option<bool> {
    match event_id {
        10 | 26 | 42 | 58 => Some(true),  // sent
        11 | 27 | 43 | 59 => Some(false), // received
        _ => None,
    }
}

/// The IPv6 events: their addresses are 16 bytes, not 4.
fn is_ipv6(event_id: u16) -> bool {
    matches!(event_id, 26 | 27 | 58 | 59)
}

/// Traffic that never leaves the machine (to 127.x or ::1, or between two of its own addresses), as a local server
/// and its client exchange. The adapters don't count it, so the column must not either, or the processes add up to
/// more than the machine's total.
fn is_local(event_id: u16, payload: &[u8]) -> bool {
    if is_ipv6(event_id) {
        let (Some(dst), Some(src)) = (payload.get(8..24), payload.get(24..40)) else { return false };
        let loopback = dst[..15].iter().all(|&b| b == 0) && dst[15] == 1;
        loopback || dst == src
    } else {
        let (Some(dst), Some(src)) = (payload.get(8..12), payload.get(12..16)) else { return false };
        dst[0] == 127 || dst == src
    }
}

/// One event's process and size, from the first eight bytes of its payload; `None` for local traffic.
fn parse(event_id: u16, payload: &[u8]) -> Option<(u32, u64, bool)> {
    let sent = direction(event_id)?;
    if is_local(event_id, payload) {
        return None;
    }
    let pid = u32::from_le_bytes(payload.get(0..4)?.try_into().ok()?);
    let size = u32::from_le_bytes(payload.get(4..8)?.try_into().ok()?);
    Some((pid, size as u64, sent))
}

unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
    let Some(r) = (unsafe { record.as_ref() }) else { return };
    if r.EventHeader.ProviderId != PROVIDER || r.UserData.is_null() {
        return;
    }
    let payload = unsafe { std::slice::from_raw_parts(r.UserData.cast::<u8>(), r.UserDataLength as usize) };
    let Some((pid, size, sent)) = parse(r.EventHeader.EventDescriptor.Id, payload) else { return };
    let mut totals = TOTALS.lock().unwrap_or_else(|e| e.into_inner());
    let e = totals.get_or_insert_with(HashMap::new).entry(pid).or_default();
    if sent {
        e.0 += size;
    } else {
        e.1 += size;
    }
}

/// What every process sent and received since the previous call.
pub fn take() -> HashMap<u32, (u64, u64)> {
    TOTALS.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default()
}

/// EVENT_TRACE_PROPERTIES followed by room for the session's name, which Windows writes there.
fn properties() -> Vec<u64> {
    let bytes = size_of::<EVENT_TRACE_PROPERTIES>() + (SESSION.len() + 1) * 2 + 64;
    let mut buf = vec![0u64; bytes.div_ceil(8)];
    let p = unsafe { &mut *buf.as_mut_ptr().cast::<EVENT_TRACE_PROPERTIES>() };
    p.Wnode.BufferSize = (buf.len() * 8) as u32;
    p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    p.Wnode.ClientContext = 1; // QueryPerformanceCounter timestamps
    p.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
    p.FlushTimer = 1; // deliver at least once a second, as the collector reads
    p.LoggerNameOffset = size_of::<EVENT_TRACE_PROPERTIES>() as u32;
    buf
}

/// Stops the session by name, whoever started it (this run, or one that crashed).
pub fn stop() {
    let mut props = properties();
    unsafe {
        let _ = ControlTraceW(
            CONTROLTRACE_HANDLE::default(),
            &HSTRING::from(SESSION),
            props.as_mut_ptr().cast(),
            EVENT_TRACE_CONTROL_STOP,
        );
    }
}

/// Starts the session and a thread that delivers its events. `Err` says why (unelevated: access denied).
pub fn start() -> Result<(), String> {
    stop();
    let mut props = properties();
    let mut handle = CONTROLTRACE_HANDLE::default();
    let r = unsafe { StartTraceW(&mut handle, &HSTRING::from(SESSION), props.as_mut_ptr().cast()) };
    if r.0 != 0 {
        return Err(format!("StartTrace: {}", windows::core::Error::from(r.to_hresult()).message()));
    }
    let r = unsafe {
        EnableTraceEx2(
            handle,
            &PROVIDER,
            EVENT_CONTROL_CODE_ENABLE_PROVIDER.0,
            TRACE_LEVEL_INFORMATION as u8,
            0x30, // KERNEL_NETWORK_KEYWORD_IPV4 | _IPV6
            0,
            0,
            None,
        )
    };
    if r.0 != 0 {
        stop();
        return Err(format!("EnableTrace: {}", windows::core::Error::from(r.to_hresult()).message()));
    }
    thread::Builder::new()
        .name("hypertask-network".into())
        .spawn(|| {
            let mut name: Vec<u16> = SESSION.encode_utf16().chain(Some(0)).collect();
            let mut log = EVENT_TRACE_LOGFILEW {
                LoggerName: PWSTR(name.as_mut_ptr()),
                ..Default::default()
            };
            log.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
            log.Anonymous2.EventRecordCallback = Some(on_event);
            let trace = unsafe { OpenTraceW(&mut log) };
            if trace.Value == u64::MAX {
                log::warn!("network trace could not be opened");
                return;
            }
            // returns when the session stops
            let r = unsafe { ProcessTrace(&[trace], None, None) };
            if r.0 != 0 {
                log::warn!("network trace ended: {r:?}");
            }
            unsafe {
                let _ = CloseTrace(trace);
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v4(dst: [u8; 4], src: [u8; 4]) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend(1234u32.to_le_bytes());
        p.extend(1500u32.to_le_bytes());
        p.extend(dst);
        p.extend(src);
        p.extend([0u8; 8]);
        p
    }

    #[test]
    fn traffic_inside_the_machine_is_left_out() {
        assert_eq!(parse(10, &v4([127, 0, 0, 1], [127, 0, 0, 1])), None);
        assert_eq!(parse(11, &v4([192, 168, 0, 29], [192, 168, 0, 29])), None);
        let mut v6 = Vec::new();
        v6.extend(1u32.to_le_bytes());
        v6.extend(10u32.to_le_bytes());
        let mut lo = [0u8; 16];
        lo[15] = 1;
        v6.extend(lo);
        v6.extend([0x20u8; 16]);
        assert_eq!(parse(26, &v6), None, "to ::1");
        v6[8 + 15] = 2;
        v6[8] = 0x2a;
        assert_eq!(parse(26, &v6), Some((1, 10, true)));
    }

    #[test]
    fn events_give_the_process_and_size() {
        let payload = v4([93, 184, 216, 34], [192, 168, 0, 29]);
        assert_eq!(parse(10, &payload), Some((1234, 1500, true)));
        assert_eq!(parse(59, &payload), Some((1234, 1500, false)));
        assert_eq!(parse(12, &payload), None, "a connect event carries no traffic");
        assert_eq!(parse(11, &payload[..6]), None);
    }

    #[test]
    fn unelevated_the_session_is_refused() {
        if crate::win::shell::is_elevated() {
            return;
        }
        assert!(start().is_err());
    }
}
