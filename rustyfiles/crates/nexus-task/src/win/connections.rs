//! The machine's TCP connections and UDP endpoints with the process that owns each, from the IP Helper tables
//! (`GetExtendedTcpTable`, `GetExtendedUdpTable`, IPv4 and IPv6). Reading them needs no administrator rights. Ending a
//! connection (`SetTcpEntry`) does, and is not offered.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID, MIB_UDP6ROW_OWNER_PID,
    MIB_UDPROW_OWNER_PID, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};

const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Proto {
    Tcp,
    Udp,
}

/// `MIB_TCP_STATE`, in the order the TCP state machine goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TcpState {
    Closed,
    Listen,
    SynSent,
    SynReceived,
    Established,
    FinWait1,
    FinWait2,
    CloseWait,
    Closing,
    LastAck,
    TimeWait,
    DeleteTcb,
}

impl TcpState {
    fn from_raw(raw: u32) -> Option<TcpState> {
        Some(match raw {
            1 => TcpState::Closed,
            2 => TcpState::Listen,
            3 => TcpState::SynSent,
            4 => TcpState::SynReceived,
            5 => TcpState::Established,
            6 => TcpState::FinWait1,
            7 => TcpState::FinWait2,
            8 => TcpState::CloseWait,
            9 => TcpState::Closing,
            10 => TcpState::LastAck,
            11 => TcpState::TimeWait,
            12 => TcpState::DeleteTcb,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connection {
    pub proto: Proto,
    pub local: IpAddr,
    pub local_port: u16,
    /// UDP has no remote end.
    pub remote: Option<IpAddr>,
    pub remote_port: u16,
    /// UDP has no state.
    pub state: Option<TcpState>,
    pub pid: u32,
    /// The owning process's image name, "" when it is gone or cannot be named.
    pub process: String,
}

/// The port field holds the port in network byte order in its low 16 bits.
fn port(raw: u32) -> u16 {
    u16::from_be(raw as u16)
}

fn v4(raw: u32) -> IpAddr {
    // the address is stored as the bytes of the address in memory order
    IpAddr::V4(Ipv4Addr::from(raw.to_le_bytes()))
}

/// Asks one of the two table calls until its buffer is big enough (connections come and go between the calls).
fn fetch(mut call: impl FnMut(*mut core::ffi::c_void, &mut u32) -> u32) -> Result<Vec<u64>, String> {
    let mut size = 0u32;
    let mut buf: Vec<u64> = Vec::new();
    for _ in 0..8 {
        let r = call(if buf.is_empty() { std::ptr::null_mut() } else { buf.as_mut_ptr().cast() }, &mut size);
        match r {
            0 => return Ok(buf),
            ERROR_INSUFFICIENT_BUFFER => buf = vec![0u64; (size as usize).div_ceil(8) + 64],
            e => return Err(windows::core::Error::from(windows::Win32::Foundation::WIN32_ERROR(e).to_hresult()).message()),
        }
    }
    Err("the connection table kept growing".into())
}

/// The rows of a table: the entry count first, then that many records of `T`.
///
/// SAFETY of the reads: `fetch` returned a buffer the call filled; every record is checked to lie inside it.
fn rows<T: Copy>(buf: &[u64]) -> Vec<T> {
    let bytes = buf.len() * 8;
    let base = buf.as_ptr().cast::<u8>();
    if bytes < 4 {
        return Vec::new();
    }
    let n = unsafe { std::ptr::read_unaligned(base.cast::<u32>()) } as usize;
    let size = size_of::<T>();
    (0..n)
        .take_while(|i| 4 + (i + 1) * size <= bytes)
        .map(|i| unsafe { std::ptr::read_unaligned(base.add(4 + i * size).cast::<T>()) })
        .collect()
}

/// Every connection and endpoint, named by process. May block briefly; call it off the window's thread.
pub fn read() -> Result<Vec<Connection>, String> {
    let mut out = Vec::new();
    for af in [AF_INET.0 as u32, AF_INET6.0 as u32] {
        // SAFETY: the call writes at most `size` bytes into the buffer it is given.
        let tcp = fetch(|p, size| unsafe {
            GetExtendedTcpTable((!p.is_null()).then_some(p), size, false, af, TCP_TABLE_OWNER_PID_ALL, 0)
        })?;
        if af == AF_INET.0 as u32 {
            for r in rows::<MIB_TCPROW_OWNER_PID>(&tcp) {
                out.push(Connection {
                    proto: Proto::Tcp,
                    local: v4(r.dwLocalAddr),
                    local_port: port(r.dwLocalPort),
                    remote: Some(v4(r.dwRemoteAddr)),
                    remote_port: port(r.dwRemotePort),
                    state: TcpState::from_raw(r.dwState),
                    pid: r.dwOwningPid,
                    process: String::new(),
                });
            }
        } else {
            for r in rows::<MIB_TCP6ROW_OWNER_PID>(&tcp) {
                out.push(Connection {
                    proto: Proto::Tcp,
                    local: IpAddr::V6(Ipv6Addr::from(r.ucLocalAddr)),
                    local_port: port(r.dwLocalPort),
                    remote: Some(IpAddr::V6(Ipv6Addr::from(r.ucRemoteAddr))),
                    remote_port: port(r.dwRemotePort),
                    state: TcpState::from_raw(r.dwState),
                    pid: r.dwOwningPid,
                    process: String::new(),
                });
            }
        }
        // SAFETY: as above.
        let udp = fetch(|p, size| unsafe { GetExtendedUdpTable((!p.is_null()).then_some(p), size, false, af, UDP_TABLE_OWNER_PID, 0) })?;
        if af == AF_INET.0 as u32 {
            for r in rows::<MIB_UDPROW_OWNER_PID>(&udp) {
                out.push(Connection {
                    proto: Proto::Udp,
                    local: v4(r.dwLocalAddr),
                    local_port: port(r.dwLocalPort),
                    remote: None,
                    remote_port: 0,
                    state: None,
                    pid: r.dwOwningPid,
                    process: String::new(),
                });
            }
        } else {
            for r in rows::<MIB_UDP6ROW_OWNER_PID>(&udp) {
                out.push(Connection {
                    proto: Proto::Udp,
                    local: IpAddr::V6(Ipv6Addr::from(r.ucLocalAddr)),
                    local_port: port(r.dwLocalPort),
                    remote: None,
                    remote_port: 0,
                    state: None,
                    pid: r.dwOwningPid,
                    process: String::new(),
                });
            }
        }
    }
    let mut buf = Vec::new();
    if let Ok(procs) = crate::win::sysproc::processes(&mut buf) {
        let names: std::collections::HashMap<u32, String> = procs.into_iter().map(|p| (p.pid, p.name)).collect();
        for c in &mut out {
            c.process = names.get(&c.pid).cloned().unwrap_or_default();
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_port_is_read_from_network_byte_order() {
        // 8080 = 0x1F90, stored as the bytes 1F 90 in memory: 0x901F on a little-endian load
        assert_eq!(port(0x0000_901F), 8080);
        assert_eq!(port(0x5000), 80);
    }

    #[test]
    fn an_address_is_read_in_memory_order() {
        // 127.0.0.1 is the bytes 7F 00 00 01, which load as 0x0100007F
        assert_eq!(v4(0x0100_007F), IpAddr::V4(Ipv4Addr::LOCALHOST));
    }

    #[test]
    fn this_machines_connections_are_read_with_their_owners() {
        let all = read().unwrap();
        assert!(!all.is_empty());
        // something listens on this machine, and a TCP row has a remote end and a state
        assert!(all.iter().any(|c| c.proto == Proto::Tcp && c.state == Some(TcpState::Listen)));
        assert!(all.iter().filter(|c| c.proto == Proto::Tcp).all(|c| c.remote.is_some()));
        assert!(all.iter().filter(|c| c.proto == Proto::Udp).all(|c| c.remote.is_none()));
    }
}
