//! The port scan: reads a list of ports as the user types it ([`parse_ports`])
//! and tries a TCP connect on each ([`scan`]).

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinSet;

use super::{Probe, tcp_probe};

/// Why a port list was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortError {
    Empty,
    /// This part is not a number from 1 to 65535.
    Invalid(String),
    /// This range starts with the larger number.
    Reversed(String),
}

/// Parses a list such as `22,80,443`, `1-1024` or both mixed. Commas,
/// semicolons and white space separate the parts. The result is sorted and has
/// no duplicates.
pub fn parse_ports(text: &str) -> Result<Vec<u16>, PortError> {
    // One flag per port sorts the list and removes duplicates on the way, and
    // keeps the memory fixed even for many overlapping ranges.
    let mut seen = vec![false; 65536];
    let mut any = false;
    for part in text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let num = |s: &str| -> Result<u16, PortError> {
            match s.trim().parse::<u32>() {
                Ok(n) if (1..=65535).contains(&n) => Ok(n as u16),
                _ => Err(PortError::Invalid(part.to_string())),
            }
        };
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (num(a)?, num(b)?),
            None => {
                let n = num(part)?;
                (n, n)
            }
        };
        if a > b {
            return Err(PortError::Reversed(part.to_string()));
        }
        for p in a..=b {
            seen[p as usize] = true;
        }
        any = true;
    }
    if !any {
        return Err(PortError::Empty);
    }
    Ok((1..=65535u16).filter(|p| seen[*p as usize]).collect())
}

/// State of a port as the scan reports it, see [`Probe`] for the meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PortState {
    Open,
    Filtered,
    Closed,
}

impl From<Probe> for PortState {
    fn from(p: Probe) -> Self {
        match p {
            Probe::Open(_) => PortState::Open,
            Probe::Closed => PortState::Closed,
            Probe::Filtered => PortState::Filtered,
        }
    }
}

/// Connects to every port in `ports` on `ip`, at most `concurrency` at the same
/// time, and sends each result to `tx` as it arrives, in no fixed order. Ends
/// when all ports are done or the receiver is gone. If the task that runs this
/// is aborted, the open connects are dropped with it.
pub async fn scan(
    ip: IpAddr,
    ports: Vec<u16>,
    concurrency: usize,
    timeout: Duration,
    tx: UnboundedSender<(u16, PortState)>,
) {
    let mut set = JoinSet::new();
    let mut todo = ports.into_iter();
    loop {
        // Fill up to the limit, then wait for one connect to finish.
        while set.len() < concurrency.max(1) {
            let Some(port) = todo.next() else { break };
            set.spawn(async move {
                let state = tcp_probe(SocketAddr::new(ip, port), timeout).await;
                (port, PortState::from(state))
            });
        }
        match set.join_next().await {
            Some(Ok(r)) => {
                if tx.send(r).is_err() {
                    return;
                }
            }
            Some(Err(_)) => {}
            None => return,
        }
    }
}

/// Common name of the service on a well-known port, shown next to the result.
/// It is only a guess from the number, nothing asks the service.
pub fn service_name(port: u16) -> Option<&'static str> {
    Some(match port {
        20 | 21 => "ftp",
        22 => "ssh",
        23 => "telnet",
        25 => "smtp",
        53 => "dns",
        80 => "http",
        110 => "pop3",
        143 => "imap",
        389 => "ldap",
        443 => "https",
        445 => "smb",
        465 | 587 => "smtp",
        636 => "ldaps",
        990 => "ftps",
        993 => "imaps",
        995 => "pop3s",
        1433 => "mssql",
        3306 => "mysql",
        3389 => "rdp",
        5432 => "postgres",
        5900 => "vnc",
        6379 => "redis",
        8080 | 8000 => "http-alt",
        8443 => "https-alt",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_list_and_range() {
        assert_eq!(parse_ports("22,80,443").unwrap(), vec![22, 80, 443]);
        assert_eq!(parse_ports("1-5").unwrap(), vec![1, 2, 3, 4, 5]);
        assert_eq!(
            parse_ports(" 443, 22  80-82;22 ").unwrap(),
            vec![22, 80, 81, 82, 443]
        );
        assert_eq!(parse_ports("7-7").unwrap(), vec![7]);
    }

    #[test]
    fn full_range_is_capped_by_dedup() {
        let all = parse_ports("1-65535,1-65535,22").unwrap();
        assert_eq!(all.len(), 65535);
        assert_eq!(all.first(), Some(&1));
        assert_eq!(all.last(), Some(&65535));
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(parse_ports(""), Err(PortError::Empty));
        assert_eq!(parse_ports(" , ,"), Err(PortError::Empty));
        assert_eq!(parse_ports("0"), Err(PortError::Invalid("0".into())));
        assert_eq!(
            parse_ports("65536"),
            Err(PortError::Invalid("65536".into()))
        );
        assert_eq!(parse_ports("ssh"), Err(PortError::Invalid("ssh".into())));
        assert_eq!(parse_ports("1-"), Err(PortError::Invalid("1-".into())));
        assert_eq!(parse_ports("-5"), Err(PortError::Invalid("-5".into())));
        assert_eq!(
            parse_ports("100-10"),
            Err(PortError::Reversed("100-10".into()))
        );
        assert!(parse_ports("1-2-3").is_err());
    }

    #[test]
    fn scan_finds_open_and_closed() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let open = listener.local_addr().unwrap().port();
            // A port that was free a moment ago is very likely closed now.
            let closed = {
                let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
                l.local_addr().unwrap().port()
            };
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            scan(
                "127.0.0.1".parse().unwrap(),
                vec![open, closed],
                4,
                // Windows retries a refused connect for about 2 s.
                Duration::from_secs(5),
                tx,
            )
            .await;
            let mut got = Vec::new();
            while let Ok(r) = rx.try_recv() {
                got.push(r);
            }
            got.sort();
            let mut want = vec![(open, PortState::Open), (closed, PortState::Closed)];
            want.sort();
            assert_eq!(got, want);
        });
    }
}
