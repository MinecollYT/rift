//! DNS lookup with the resolver of Windows, so the result is what other
//! programs on this PC get too (including the hosts file). A name gives its
//! addresses, an address gives its name.

use std::net::IpAddr;

/// Result of [`lookup`]. Depending on the question either the addresses or the
/// name are filled in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lookup {
    /// IPv4 addresses of the name, without duplicates.
    pub v4: Vec<IpAddr>,
    /// IPv6 addresses of the name, without duplicates.
    pub v6: Vec<IpAddr>,
    /// Name of the address, if an address was looked up.
    pub ptr: Option<String>,
}

/// Looks up `query`, a name or an address (IPv6 also in brackets). An error if
/// nothing was found. Must run on the tokio runtime.
pub async fn lookup(query: &str) -> std::io::Result<Lookup> {
    let q = query.trim().trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = q.parse::<IpAddr>() {
        let ptr = tokio::task::spawn_blocking(move || reverse(ip))
            .await
            .map_err(std::io::Error::other)??;
        return Ok(Lookup {
            ptr: Some(ptr),
            ..Default::default()
        });
    }
    let mut out = Lookup::default();
    for a in tokio::net::lookup_host((q, 0)).await? {
        let ip = a.ip();
        let list = if ip.is_ipv4() {
            &mut out.v4
        } else {
            &mut out.v6
        };
        if !list.contains(&ip) {
            list.push(ip);
        }
    }
    Ok(out)
}

/// Longest host name `GetNameInfoW` can return, with its terminating zero
/// (`NI_MAXHOST` in ws2tcpip.h).
#[cfg(windows)]
const NI_MAXHOST: usize = 1025;

/// The name that belongs to `ip` (PTR record). An address without a name is an
/// error. Blocks until the resolver has answered.
#[cfg(windows)]
pub fn reverse(ip: IpAddr) -> std::io::Result<String> {
    use windows_sys::Win32::Networking::WinSock::{
        AF_INET, AF_INET6, GetNameInfoW, IN_ADDR, IN6_ADDR, NI_NAMEREQD, SOCKADDR, SOCKADDR_IN,
        SOCKADDR_IN6, WSACleanup, WSADATA, WSAStartup,
    };
    let mut host = [0u16; NI_MAXHOST];
    let mut name_info = |sa: *const SOCKADDR, len: usize| {
        // SAFETY: `sa` points to a sockaddr of `len` bytes that outlives the
        // call; the output buffer is passed with its length in characters.
        unsafe {
            GetNameInfoW(
                sa,
                len as i32,
                host.as_mut_ptr(),
                host.len() as u32,
                std::ptr::null_mut(),
                0,
                // Without this flag the function returns the address as text
                // when there is no name.
                NI_NAMEREQD as i32,
            )
        }
    };
    // SAFETY: WSAStartup/WSACleanup are reference counted; a zeroed sockaddr
    // is valid and lives until `name_info` returns.
    let rc = unsafe {
        let mut data: WSADATA = std::mem::zeroed();
        if WSAStartup(0x0202, &mut data) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let rc = match ip {
            IpAddr::V4(v4) => {
                let mut sa: SOCKADDR_IN = std::mem::zeroed();
                sa.sin_family = AF_INET;
                sa.sin_addr = IN_ADDR::default();
                sa.sin_addr.S_un.S_addr = u32::from_ne_bytes(v4.octets());
                name_info((&sa as *const SOCKADDR_IN).cast(), size_of::<SOCKADDR_IN>())
            }
            IpAddr::V6(v6) => {
                let mut sa: SOCKADDR_IN6 = std::mem::zeroed();
                sa.sin6_family = AF_INET6;
                sa.sin6_addr = IN6_ADDR::default();
                sa.sin6_addr.u.Byte = v6.octets();
                name_info(
                    (&sa as *const SOCKADDR_IN6).cast(),
                    size_of::<SOCKADDR_IN6>(),
                )
            }
        };
        WSACleanup();
        rc
    };
    if rc != 0 {
        return Err(std::io::Error::from_raw_os_error(rc));
    }
    let len = host.iter().position(|&c| c == 0).unwrap_or(host.len());
    Ok(String::from_utf16_lossy(&host[..len]))
}

#[cfg(not(windows))]
pub fn reverse(_: IpAddr) -> std::io::Result<String> {
    Err(std::io::Error::other(
        "reverse lookup is only built on Windows",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run<T>(f: impl std::future::Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(f)
    }

    #[test]
    fn localhost_resolves() {
        let r = run(lookup("localhost")).unwrap();
        assert!(!r.v4.is_empty() || !r.v6.is_empty());
        assert_eq!(r.ptr, None);
    }

    #[test]
    fn address_gets_ptr() {
        // The loopback address has a name on every Windows box.
        let r = run(lookup("127.0.0.1")).unwrap();
        assert!(r.ptr.is_some_and(|n| !n.is_empty()));
    }
}
