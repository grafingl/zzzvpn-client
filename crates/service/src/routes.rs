//! Only compare gateway identity. No traffic, hostnames or routing changes.
use std::{io, net::IpAddr, ptr::null_mut};
use windows_sys::Win32::{
    NetworkManagement::IpHelper::{FreeMibTable, GetIpForwardTable2},
    Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC},
};
pub type Snapshot = Vec<(u64, IpAddr, u32)>;
pub fn snapshot() -> io::Result<Snapshot> {
    let mut table = null_mut();
    let mut result = Vec::new();
    // SAFETY: IP Helper supplies NumEntries entries. Release its allocation exactly once.
    unsafe {
        crate::win::check_code(GetIpForwardTable2(AF_UNSPEC, &mut table))?;
        for route in std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize) {
            if route.DestinationPrefix.PrefixLength != 0 || route.Loopback {
                continue;
            }
            let hop = match route.NextHop.si_family {
                AF_INET => IpAddr::from(route.NextHop.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes()),
                AF_INET6 => IpAddr::from(route.NextHop.Ipv6.sin6_addr.u.Byte),
                _ => continue,
            };
            result.push((route.InterfaceLuid.Value, hop, route.Metric));
        }
        FreeMibTable(table.cast());
    }
    result.sort_unstable();
    Ok(result)
}
