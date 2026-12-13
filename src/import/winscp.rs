//! WinSCP stored sessions, from the registry (`platform`) or `WinSCP.ini`.
//!
//! WinSCP writes only values that differ from its factory defaults, so a
//! missing value means the default (SFTP, port 22, no user). Strings are
//! URL-encoded (`%5C` for `\`). Passwords are never read.

use super::{Candidate, Gateway, Preview, Reason, Source, app_key, url_decode};
use crate::model::Protocol;

/// The values of one stored session the import reads, as stored (strings
/// still URL-encoded). `Password`, `TunnelPassword`, `ProxyPassword` and
/// everything else are never read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WinscpSession {
    /// Key / section name: URL-encoded `folder/sub/name`.
    pub key: String,
    pub host: Option<String>,
    pub port: Option<u32>,
    pub user: Option<String>,
    pub fs_protocol: Option<u32>,
    pub ftps: Option<u32>,
    pub key_file: Option<String>,
    pub agent_fwd: Option<u32>,
    pub is_workspace: Option<u32>,
    pub tunnel: Option<u32>,
    pub tunnel_host: Option<String>,
    pub tunnel_port: Option<u32>,
    pub tunnel_user: Option<String>,
    pub tunnel_key_file: Option<String>,
}

impl WinscpSession {
    /// Sets the field for a WinSCP value name; others are ignored.
    pub fn set(&mut self, name: &str, value: Value) {
        let (s, n) = match value {
            Value::Str(s) => (Some(s.clone()), s.trim().parse::<u32>().ok()),
            Value::Num(n) => (Some(n.to_string()), Some(n)),
        };
        match name {
            "HostName" => self.host = s,
            "PortNumber" => self.port = n,
            "UserName" => self.user = s,
            "FSProtocol" => self.fs_protocol = n,
            "Ftps" => self.ftps = n,
            "PublicKeyFile" => self.key_file = s,
            "AgentFwd" => self.agent_fwd = n,
            "IsWorkspace" => self.is_workspace = n,
            "Tunnel" => self.tunnel = n,
            "TunnelHostName" => self.tunnel_host = s,
            "TunnelPortNumber" => self.tunnel_port = n,
            "TunnelUserName" => self.tunnel_user = s,
            "TunnelPublicKeyFile" => self.tunnel_key_file = s,
            _ => {}
        }
    }

    /// The value names [`set`](Self::set) takes; the only ones read.
    pub const NAMES: [&'static str; 13] = [
        "HostName",
        "PortNumber",
        "UserName",
        "FSProtocol",
        "Ftps",
        "PublicKeyFile",
        "AgentFwd",
        "IsWorkspace",
        "Tunnel",
        "TunnelHostName",
        "TunnelPortNumber",
        "TunnelUserName",
        "TunnelPublicKeyFile",
    ];
}

/// A registry or ini value.
#[derive(Debug, Clone)]
pub enum Value {
    Str(String),
    Num(u32),
}

/// Sessions from a `WinSCP.ini` text: sections `[Sessions\<key>]`, only the
/// names in [`WinscpSession::NAMES`].
pub fn winscp_ini(text: &str) -> Vec<WinscpSession> {
    let mut out: Vec<WinscpSession> = Vec::new();
    let mut current = false;
    for line in text.lines() {
        let line = line.trim();
        if let Some(sec) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            current = false;
            if let Some(key) = sec.strip_prefix("Sessions\\")
                && !key.is_empty()
            {
                out.push(WinscpSession {
                    key: key.to_string(),
                    ..Default::default()
                });
                current = true;
            }
            continue;
        }
        if !current {
            continue;
        }
        if let Some((k, v)) = line.split_once('=')
            && WinscpSession::NAMES.contains(&k.trim())
            && let Some(s) = out.last_mut()
        {
            s.set(k.trim(), Value::Str(v.to_string()));
        }
    }
    out
}

/// Maps stored sessions to an import preview.
pub fn winscp(sessions: Vec<WinscpSession>) -> Preview {
    let mut p = Preview::new(Source::WinScp);
    for s in sessions {
        let mut path: Vec<String> = s.key.split('/').map(url_decode).collect();
        let name = path.pop().unwrap_or_default();
        if path.is_empty() && name == "Default Settings" {
            continue;
        }
        // Workspace entries repeat sessions (and may carry passwords).
        if s.is_workspace.unwrap_or(0) != 0 {
            continue;
        }
        let protocol = match (s.fs_protocol.unwrap_or(1), s.ftps.unwrap_or(0)) {
            // WinSCP is a file tool: SCP/SFTP sessions become SFTP connections.
            (0..=2, _) => Protocol::Sftp,
            (5, 0) => Protocol::Ftp,
            (5, 1) => Protocol::FtpsImplicit,
            (5, _) => Protocol::Ftps,
            (6, _) => {
                p.skip(name, Reason::Kind("WebDAV".into()));
                continue;
            }
            (7, _) => {
                p.skip(name, Reason::Kind("S3".into()));
                continue;
            }
            (n, _) => {
                p.skip(name, Reason::Kind(format!("WinSCP protocol {n}")));
                continue;
            }
        };
        let dec = |v: &Option<String>| v.as_deref().map(url_decode).unwrap_or_default();
        let host = dec(&s.host).trim().to_string();
        if host.is_empty() {
            p.skip(name, Reason::NoHost);
            continue;
        }
        let Some(port) = port_of(&mut p, &name, s.port, protocol.default_port()) else {
            continue;
        };
        let key_file = if protocol.uses_ssh() {
            app_key(&mut p, &name, &dec(&s.key_file))
        } else {
            None
        };
        if protocol.uses_ssh() && s.agent_fwd.unwrap_or(0) != 0 {
            p.skip(name.clone(), Reason::AgentForwardOff);
        }
        p.items.push(Candidate {
            uid: s.key.clone(),
            name: name.clone(),
            host,
            port,
            user: dec(&s.user).trim().to_string(),
            key_file,
            protocol,
            folder: path,
            ..Default::default()
        });
        if s.tunnel.unwrap_or(0) == 0 {
            continue;
        }
        let tunnel_host = dec(&s.tunnel_host).trim().to_string();
        if !protocol.can_jump() {
            p.skip(name, Reason::Unsupported("SSH tunnel".into()));
            continue;
        }
        if tunnel_host.is_empty() {
            continue;
        }
        let Some(tport) = port_of(&mut p, &name, s.tunnel_port, 22) else {
            // The session stays, connecting directly.
            continue;
        };
        let gw = Gateway {
            host: tunnel_host,
            port: tport,
            user: dec(&s.tunnel_user).trim().to_string(),
            key_file: app_key(&mut p, &name, &dec(&s.tunnel_key_file)),
        };
        let idx = p.items.len() - 1;
        super::set_gateways(&mut p, idx, vec![gw]);
    }
    p
}

/// 1-65535, `None` = `default`; anything else skips with
/// [`Reason::BadPort`].
fn port_of(p: &mut Preview, name: &str, raw: Option<u32>, default: u16) -> Option<u16> {
    match raw {
        None => Some(default),
        Some(n) => match u16::try_from(n) {
            Ok(n) if n > 0 => Some(n),
            _ => {
                p.skip(name, Reason::BadPort(n.to_string()));
                None
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::{JumpRef, prepare};
    use crate::model::Profile;
    use std::path::PathBuf;

    fn s(key: &str, host: &str) -> WinscpSession {
        WinscpSession {
            key: key.into(),
            host: Some(host.into()),
            ..Default::default()
        }
    }

    fn reasons(p: &Preview) -> Vec<(String, Reason)> {
        p.skipped
            .iter()
            .map(|s| (s.name.clone(), s.reason.clone()))
            .collect()
    }

    #[test]
    fn protocols_ports_folders_and_skips() {
        let p = winscp(vec![
            s("Default%20Settings", ""),
            s("plain", "sftp.example.com"),
            WinscpSession {
                fs_protocol: Some(0),
                port: Some(2222),
                user: Some("alice".into()),
                ..s("Work/Lab%20Servers/scp%20box", "192.0.2.4")
            },
            WinscpSession {
                fs_protocol: Some(5),
                ..s("ftp", "ftp.example.com")
            },
            WinscpSession {
                fs_protocol: Some(5),
                ftps: Some(1),
                ..s("ftps-implicit", "ftp.example.com")
            },
            WinscpSession {
                fs_protocol: Some(5),
                ftps: Some(3),
                port: Some(2121),
                ..s("ftps", "ftp.example.com")
            },
            WinscpSession {
                fs_protocol: Some(7),
                ftps: Some(1),
                ..s("bucket", "s3.example.com")
            },
            WinscpSession {
                fs_protocol: Some(6),
                ..s("dav", "dav.example.com")
            },
            WinscpSession {
                fs_protocol: Some(9),
                ..s("future", "f.example.com")
            },
            s("nohost", ""),
            WinscpSession {
                port: Some(70000),
                ..s("bigport", "b.example.com")
            },
            WinscpSession {
                is_workspace: Some(1),
                ..s("My%20Workspace/0000", "w.example.com")
            },
            s("v6", "2001%3Adb8%3A%3A1"),
        ]);
        let got: Vec<_> = p
            .items
            .iter()
            .map(|c| (c.name.as_str(), c.protocol, c.port, c.folder.join("/")))
            .collect();
        assert_eq!(
            got,
            vec![
                ("plain", Protocol::Sftp, 22, String::new()),
                ("scp box", Protocol::Sftp, 2222, "Work/Lab Servers".into()),
                ("ftp", Protocol::Ftp, 21, String::new()),
                ("ftps-implicit", Protocol::FtpsImplicit, 990, String::new()),
                ("ftps", Protocol::Ftps, 2121, String::new()),
                ("v6", Protocol::Sftp, 22, String::new()),
            ]
        );
        assert_eq!(p.items[1].user, "alice");
        assert_eq!(p.items[5].host, "2001:db8::1");
        assert_eq!(
            reasons(&p),
            vec![
                ("bucket".into(), Reason::Kind("S3".into())),
                ("dav".into(), Reason::Kind("WebDAV".into())),
                ("future".into(), Reason::Kind("WinSCP protocol 9".into())),
                ("nohost".into(), Reason::NoHost),
                ("bigport".into(), Reason::BadPort("70000".into())),
            ]
        );
    }

    #[test]
    fn keys_are_decoded_and_checked() {
        let p = winscp(vec![
            WinscpSession {
                key_file: Some("C%3A%5Cnowhere%5Cid.ppk".into()),
                ..s("ppk", "a.example.com")
            },
            WinscpSession {
                key_file: Some("C%3A%5Ckeys%5Cid_ed25519".into()),
                agent_fwd: Some(1),
                ..s("key", "b.example.com")
            },
            WinscpSession {
                key_file: Some("%5C%5Cserver%5Cshare%5Cid".into()),
                ..s("unc", "c.example.com")
            },
            WinscpSession {
                fs_protocol: Some(5),
                key_file: Some("C%3A%5Ckeys%5Cid".into()),
                ..s("ftp-key", "d.example.com")
            },
        ]);
        assert_eq!(
            p.items[1].key_file,
            Some(PathBuf::from(r"C:\keys\id_ed25519"))
        );
        assert!(p.items[3].key_file.is_none());
        assert_eq!(
            reasons(&p),
            vec![
                ("ppk".into(), Reason::PpkKey(r"C:\nowhere\id.ppk".into())),
                ("key".into(), Reason::AgentForwardOff),
                ("unc".into(), Reason::KeyPath(r"\\server\share\id".into())),
            ]
        );
    }

    #[test]
    fn tunnel_becomes_jump_host() {
        let mut p = winscp(vec![
            WinscpSession {
                tunnel: Some(1),
                tunnel_host: Some("jump.example.com".into()),
                tunnel_user: Some("ops".into()),
                tunnel_port: Some(2200),
                ..s("Lab/inner", "10.0.0.5")
            },
            WinscpSession {
                tunnel: Some(1),
                tunnel_host: Some("jump.example.com".into()),
                tunnel_user: Some("ops".into()),
                tunnel_port: Some(2200),
                ..s("inner2", "10.0.0.6")
            },
            WinscpSession {
                fs_protocol: Some(5),
                tunnel: Some(1),
                tunnel_host: Some("jump.example.com".into()),
                ..s("ftp-tunnel", "10.0.0.7")
            },
            WinscpSession {
                tunnel: Some(0),
                tunnel_host: Some("old.example.com".into()),
                ..s("tunnel-off", "10.0.0.8")
            },
        ]);
        // One gateway connection, in the folder of the first session using it.
        let gw: Vec<_> = p.items.iter().filter(|c| c.name.contains("jump")).collect();
        assert_eq!(gw.len(), 1);
        assert_eq!(
            (
                gw[0].name.as_str(),
                gw[0].user.as_str(),
                gw[0].folder.clone()
            ),
            ("jump.example.com:2200", "ops", vec!["Lab".to_string()])
        );
        let gw_key = gw[0].key().to_string();
        prepare(&mut p, &Profile::default());
        for n in ["inner", "inner2"] {
            let c = p.items.iter().find(|c| c.name == n).unwrap();
            assert_eq!(c.jump, Some(JumpRef::Import(gw_key.clone())), "{n}");
        }
        assert_eq!(
            reasons(&p),
            vec![(
                "ftp-tunnel".into(),
                Reason::Unsupported("SSH tunnel".into())
            )]
        );
    }

    #[test]
    fn ini_sections_only_named_values() {
        let ini = "[Configuration\\Interface]\nStorage=ini\n\
                   [Sessions\\Default%20Settings]\nHostName=\n\
                   [Sessions\\Folder/web]\nHostName=web.example.com\nPortNumber=2022\nUserName=bob\nPassword=A35C4E5F\nFSProtocol=2\n\
                   [Sessions\\]\nHostName=x\n\
                   [SshHostKeys]\nssh-ed25519@22:web.example.com=0x1\n";
        let sessions = winscp_ini(ini);
        assert_eq!(sessions.len(), 2);
        assert_eq!(
            sessions[1],
            WinscpSession {
                key: "Folder/web".into(),
                host: Some("web.example.com".into()),
                port: Some(2022),
                user: Some("bob".into()),
                fs_protocol: Some(2),
                ..Default::default()
            }
        );
        let p = winscp(sessions);
        assert_eq!(p.items.len(), 1);
        assert_eq!(p.items[0].folder, ["Folder"]);
    }
}
