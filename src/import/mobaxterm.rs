//! MobaXterm sessions from `MobaXterm.ini`.
//!
//! Only the `[Bookmarks]` and `[Bookmarks_N]` sections are read; passwords
//! and host keys live in other sections (or the registry) and are never
//! looked at. A session line is `name=#icon#type%f1%f2%...#display#...`;
//! the field positions per type follow the community write-up of the
//! format (MobaXterm has no public documentation) and a real 25.x file.

use std::io;
use std::path::Path;

use super::{Candidate, Gateway, Preview, Reason, Source, app_key, app_port, set_gateways};
use crate::model::Protocol;

/// Reads a `MobaXterm.ini` (Windows-1252, UTF-8 accepted). `home` is
/// `%USERPROFILE%` (MobaXterm's `_ProfileDir_`); `_CurrentDrive_` is the
/// drive the file is on.
pub fn mobaxterm_file(path: &Path, home: &Path) -> io::Result<Preview> {
    let bytes = std::fs::read(path)?;
    let drive = path
        .to_string_lossy()
        .get(..2)
        .filter(|d| d.ends_with(':'))
        .unwrap_or("C:")
        .to_string();
    Ok(mobaxterm(&decode(&bytes), &home.to_string_lossy(), &drive))
}

/// UTF-8 (with or without BOM) if valid, else Windows-1252. Windows-1252 text
/// with umlauts is practically never valid UTF-8, so trying UTF-8 first is
/// safe.
fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    // 0x80-0x9F differ from Latin-1; undefined ones map to U+FFFD.
    const HIGH: [char; 32] = [
        '€', '\u{FFFD}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{FFFD}', 'Ž',
        '\u{FFFD}', '\u{FFFD}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ',
        '\u{FFFD}', 'ž', 'Ÿ',
    ];
    bytes
        .iter()
        .map(|&b| match b {
            0x80..=0x9F => HIGH[usize::from(b - 0x80)],
            _ => char::from(b),
        })
        .collect()
}

/// MobaXterm's escapes inside fields and names.
fn unescape(s: &str) -> String {
    s.replace("__DIEZE__", "#")
        .replace("__PERCENT__", "%")
        .replace("__PIPE__", "|")
        .replace("__PTVIRG__", ";")
        .replace("__DBLQUO__", "\"")
}

/// Session type ids MobaXterm writes as the first `%` field.
const SSH: u32 = 0;
const RDP: u32 = 4;
const FTP: u32 = 6;
const SFTP: u32 = 7;

// Positions of the `%` fields that are read. The first three mean the same in
// every session type, the others belong to one type.
const HOST: usize = 1;
const PORT: usize = 2;
const USER: usize = 3;
const SSH_COMMAND: usize = 7;
/// Hosts, ports, users and key files of the SSH gateways.
const SSH_GATEWAYS: [usize; 4] = [8, 9, 10, 15];
const SSH_KEY: usize = 14;
const SSH_PROXY: usize = 19;
const SFTP_KEY: usize = 9;
const RDP_SSH_GATEWAY: usize = 13;
const RDP_GATEWAY: usize = 20;

/// Display name of a type Rift does not import. Only ids confirmed by the
/// format write-up are named; the rest show their number.
fn type_name(t: u32) -> String {
    match t {
        1 => "Telnet".into(),
        5 => "VNC".into(),
        11 => "Browser".into(),
        t => format!("MobaXterm type {t}"),
    }
}

/// Folder path and (name, value) session lines of one bookmarks section.
type Section = (Vec<String>, Vec<(String, String)>);

/// Maps the bookmarks of a `MobaXterm.ini` text to an import preview.
/// `home` and `drive` replace `_ProfileDir_` and `_CurrentDrive_` in key
/// paths.
pub fn mobaxterm(text: &str, home: &str, drive: &str) -> Preview {
    let mut p = Preview::new(Source::MobaXterm);
    let mut sections: Vec<Section> = Vec::new();
    let mut in_bookmarks = false;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(name) = line
            .trim()
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
        {
            let lower = name.to_ascii_lowercase();
            in_bookmarks = lower == "bookmarks"
                || lower
                    .strip_prefix("bookmarks_")
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            if in_bookmarks {
                sections.push((Vec::new(), Vec::new()));
            }
            continue;
        }
        if !in_bookmarks {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let Some((folder, sessions)) = sections.last_mut() else {
            continue;
        };
        match key.trim() {
            k if k.eq_ignore_ascii_case("SubRep") => {
                *folder = value
                    .split('\\')
                    .map(|s| unescape(s.trim()))
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            "" => {}
            // Icon of the folder.
            k if k.eq_ignore_ascii_case("ImgNum") => {}
            k => sessions.push((unescape(k), value.to_string())),
        }
    }
    for (folder, sessions) in sections {
        for (name, value) in sessions {
            session(&mut p, &folder, &name, &value, home, drive);
        }
    }
    p
}

/// Adds one bookmark line to the preview, or the reason why it is left out.
/// `value` is the part after `=`; the other parameters as in [`mobaxterm`].
fn session(p: &mut Preview, folder: &[String], name: &str, value: &str, home: &str, drive: &str) {
    // `#icon#type%...#...`: the part before the first `#` is empty.
    let Some(settings) = value.split('#').nth(2) else {
        p.skip(name, Reason::Unreadable("MobaXterm format".into()));
        return;
    };
    let raw: Vec<&str> = settings.split('%').collect();
    let f = |i: usize| unescape(raw.get(i).copied().unwrap_or_default().trim());
    let Ok(kind) = raw[0].trim().parse::<u32>() else {
        p.skip(name, Reason::Unreadable("MobaXterm format".into()));
        return;
    };
    let (protocol, key_field) = match kind {
        SSH => (Protocol::Ssh, Some(SSH_KEY)),
        SFTP => (Protocol::Sftp, Some(SFTP_KEY)),
        RDP => (Protocol::Rdp, None),
        // ponytail: MobaXterm's FTP has an "explicit TLS" box whose field is
        // not documented; imported as plain FTP (marked), user can switch.
        FTP => (Protocol::Ftp, None),
        t => {
            p.skip(name, Reason::Kind(type_name(t)));
            return;
        }
    };
    let host = f(HOST);
    if host.is_empty() {
        p.skip(name, Reason::NoHost);
        return;
    }
    let Some(port) = app_port(p, name, Some(&f(PORT)), protocol.default_port()) else {
        return;
    };
    let path = |s: String| expand(&s, home, drive);
    let key_file = key_field.and_then(|i| app_key(p, name, &path(f(i))));
    let uid = format!("{}\\{name}", folder.join("\\"));
    p.items.push(Candidate {
        name: name.to_string(),
        host,
        port,
        user: f(USER),
        key_file,
        protocol,
        folder: folder.to_vec(),
        uid,
        ..Default::default()
    });
    let idx = p.items.len() - 1;
    // What else the session has set: SSH gateways become jump hosts, the rest
    // is reported.
    match kind {
        SSH => {
            if !f(SSH_COMMAND).is_empty() {
                p.skip(name, Reason::Unsupported("Execute command".into()));
            }
            if !matches!(f(SSH_PROXY).as_str(), "" | "0") {
                p.skip(name, Reason::Unsupported("Proxy".into()));
            }
            let gws = gateways(p, name, &raw, SSH_GATEWAYS, home, drive);
            set_gateways(p, idx, gws);
        }
        RDP => {
            if !f(RDP_SSH_GATEWAY).is_empty() {
                p.skip(name, Reason::Unsupported("SSH gateway".into()));
            }
            if !f(RDP_GATEWAY).is_empty() {
                p.skip(name, Reason::Unsupported("RD Gateway".into()));
            }
        }
        _ => {}
    }
}

/// SSH gateways (jump hosts): `__PIPE__`-separated host, port, user and key
/// lists at the given field positions. A gateway with a bad port is
/// dropped with the whole chain (the session connects directly then).
fn gateways(
    p: &mut Preview,
    name: &str,
    raw: &[&str],
    [hosts, ports, users, keys]: [usize; 4],
    home: &str,
    drive: &str,
) -> Vec<Gateway> {
    let list = |i: usize| -> Vec<String> {
        raw.get(i)
            .copied()
            .unwrap_or_default()
            .split("__PIPE__")
            .map(|s| unescape(s.trim()))
            .collect()
    };
    let (hosts, ports, users, keys) = (list(hosts), list(ports), list(users), list(keys));
    let mut out = Vec::new();
    for (i, host) in hosts.iter().enumerate() {
        if host.is_empty() {
            continue;
        }
        let Some(port) = app_port(p, name, ports.get(i).map(String::as_str), 22) else {
            return Vec::new();
        };
        let key = keys.get(i).cloned().unwrap_or_default();
        out.push(Gateway {
            host: host.clone(),
            port,
            user: users.get(i).cloned().unwrap_or_default(),
            key_file: app_key(p, name, &expand(&key, home, drive)),
        });
    }
    out
}

/// Replaces the placeholder a MobaXterm path can start with: `_ProfileDir_`
/// by `home`, `_CurrentDrive_` by the drive the ini is on.
fn expand(s: &str, home: &str, drive: &str) -> String {
    if let Some(rest) = s.strip_prefix("_ProfileDir_") {
        format!("{home}{rest}")
    } else if let Some(rest) = s.strip_prefix("_CurrentDrive_") {
        format!("{drive}{rest}")
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::{JumpRef, apply, prepare};
    use crate::model::{Connection, Credentials, Login, Profile};
    use std::path::PathBuf;

    const HOME: &str = r"C:\Users\test";

    /// Hand-made, shaped like a real file: SSH lines with all fields.
    fn ssh(host: &str, port: &str, user: &str, key: &str) -> String {
        format!(
            " #109#0%{host}%{port}%{user}%%-1%-1%%%%%0%0%0%{key}%%-1%0%0%0%%1080%%0%0%1%%0%%%0%-1%-1%0#MobaFont%10%0%0%-1%15%236,236,236%30,30,30%180,180,180%0%-1%0%%xterm%-1%-1%_Std_Colors_0_%80%24%0%1%-1%<none>%%0%0%-1#0# #-1"
        )
    }

    fn reasons(p: &Preview) -> Vec<(String, Reason)> {
        p.skipped
            .iter()
            .map(|s| (s.name.clone(), s.reason.clone()))
            .collect()
    }

    fn item<'a>(p: &'a Preview, name: &str) -> &'a Candidate {
        p.items.iter().find(|c| c.name == name).unwrap()
    }

    #[test]
    fn bookmarks_folders_and_types() {
        let ini = format!(
            "[Misc]\r\nSessionName=ignored #109#0%nope%22\r\n\
             [Bookmarks]\r\nSubRep=\r\nImgNum=42\r\n\
             web={}\r\n\
             desk= #91#4%win.example.com%3390%EXAMPLE\\bob%%-1%%%%%0%0%%%%%%%%%%0#MobaFont#0# #-1\r\n\
             files= #130#6%ftp.example.com%%anon%%#MobaFont#0# #-1\r\n\
             sftp= #140#7%192.0.2.7%2022%carol%%%%%%_ProfileDir_\\.ssh\\id_ed25519%%#MobaFont#0# #-1\r\n\
             old= #98#1%router.example.com%23%%%#MobaFont#0# #-1\r\n\
             vnc= #128#5%192.0.2.9%5900#MobaFont#0# #-1\r\n\
             odd= #1#99%x%1#MobaFont#0# #-1\r\n\
             [Bookmarks_1]\r\nSubRep=Work\\Lab\r\nImgNum=41\r\n\
             lab={}\r\n\
             six={}\r\n\
             [Passwords]\r\nssh22:alice@web.example.com=secretstuff\r\n",
            ssh("web.example.com", "22", "alice", ""),
            ssh("lab.example.com", "2200", "", "_ProfileDir_\\keys\\lab.key"),
            ssh("2001:db8::7", "", "dave", "_CurrentDrive_\\keys\\six.key"),
        );
        // A drive other than C: would make the test depend on that drive's type.
        let p = mobaxterm(&ini, HOME, "C:");
        let names: Vec<_> = p.items.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["web", "desk", "files", "sftp", "lab", "six"]);
        let web = item(&p, "web");
        assert_eq!(
            (web.host.as_str(), web.port, web.user.as_str()),
            ("web.example.com", 22, "alice")
        );
        assert!(web.folder.is_empty() && web.key_file.is_none());
        let desk = item(&p, "desk");
        assert_eq!(desk.protocol, Protocol::Rdp);
        assert_eq!((desk.port, desk.user.as_str()), (3390, r"EXAMPLE\bob"));
        let files = item(&p, "files");
        assert_eq!((files.protocol, files.port), (Protocol::Ftp, 21));
        let sftp = item(&p, "sftp");
        assert_eq!((sftp.protocol, sftp.port), (Protocol::Sftp, 2022));
        assert_eq!(
            sftp.key_file,
            Some(PathBuf::from(r"C:\Users\test\.ssh\id_ed25519"))
        );
        let lab = item(&p, "lab");
        assert_eq!(lab.folder, ["Work", "Lab"]);
        assert_eq!(
            (lab.port, lab.key_file.clone()),
            (2200, Some(PathBuf::from(r"C:\Users\test\keys\lab.key")))
        );
        let six = item(&p, "six");
        assert_eq!((six.host.as_str(), six.port), ("2001:db8::7", 22));
        assert_eq!(six.key_file, Some(PathBuf::from(r"C:\keys\six.key")));
        assert_eq!(
            reasons(&p),
            vec![
                ("old".into(), Reason::Kind("Telnet".into())),
                ("vnc".into(), Reason::Kind("VNC".into())),
                ("odd".into(), Reason::Kind("MobaXterm type 99".into())),
            ]
        );
        // The password section is never turned into anything.
        assert!(p.items.iter().all(|c| !c.host.contains("secret")));
    }

    #[test]
    fn missing_fields_bad_ports_and_broken_lines() {
        let ini = "[Bookmarks]\nshort= #109#0%only.example.com\nnohost= #109#0%%22%u\n\
                   bigport= #109#0%h.example.com%70000\nbroken=not a session\n\
                   notype= #109#x%h.example.com\n=nameless\n";
        let p = mobaxterm(ini, HOME, "C:");
        assert_eq!(p.items.len(), 1);
        let s = &p.items[0];
        assert_eq!(
            (s.name.as_str(), s.host.as_str(), s.port, s.user.as_str()),
            ("short", "only.example.com", 22, "")
        );
        assert_eq!(
            reasons(&p),
            vec![
                ("nohost".into(), Reason::NoHost),
                ("bigport".into(), Reason::BadPort("70000".into())),
                (
                    "broken".into(),
                    Reason::Unreadable("MobaXterm format".into())
                ),
                (
                    "notype".into(),
                    Reason::Unreadable("MobaXterm format".into())
                ),
            ]
        );
    }

    #[test]
    fn escapes_ppk_and_network_keys() {
        let ini = format!(
            "[Bookmarks]\nhash__DIEZE__1={}\nunc={}\nrel={}\n",
            ssh("a.example.com", "22", "", r"C:\nowhere\k.ppk"),
            ssh("b.example.com", "22", "", r"\\server\share\id"),
            ssh("c.example.com", "22", "", r"keys\id"),
        );
        let p = mobaxterm(&ini, HOME, "C:");
        assert_eq!(p.items[0].name, "hash#1");
        assert!(p.items.iter().all(|c| c.key_file.is_none()));
        assert_eq!(
            reasons(&p),
            vec![
                ("hash#1".into(), Reason::PpkKey(r"C:\nowhere\k.ppk".into())),
                ("unc".into(), Reason::KeyPath(r"\\server\share\id".into())),
                ("rel".into(), Reason::KeyPath(r"keys\id".into())),
            ]
        );
    }

    #[test]
    fn cp1252_names_decode() {
        let mut bytes = b"[Bookmarks]\nM\xfcller \x80=".to_vec();
        bytes.extend(ssh("m.example.com", "22", "", "").as_bytes());
        let p = mobaxterm(&decode(&bytes), HOME, "C:");
        assert_eq!(p.items[0].name, "Müller €");
        let bom = decode(b"\xEF\xBB\xBF[Bookmarks]");
        assert_eq!(bom, "[Bookmarks]");
    }

    /// SSH line with gateway fields 8/9/10 and an execute command.
    fn via(host: &str, gw_hosts: &str, gw_ports: &str, gw_users: &str) -> String {
        format!(
            " #109#0%{host}%22%%%-1%-1%uptime%{gw_hosts}%{gw_ports}%{gw_users}%0%0%0%%%-1%0%0%2%proxy.example.com%3128%#MobaFont#0# #-1"
        )
    }

    #[test]
    fn gateways_become_jump_hosts() {
        let ini = format!(
            "[Bookmarks]\nbastion={}\ninner={}\ndeep={}\n",
            ssh("bastion.example.com", "22", "ops", ""),
            via("10.0.0.5", "bastion.example.com", "22", "ops"),
            via(
                "10.0.0.6",
                "gw1.example.com__PIPE__gw2.example.com",
                "22__PIPE__2222",
                "a__PIPE__b"
            ),
        );
        let mut p = mobaxterm(&ini, HOME, "C:");
        // Two gateways that are no session of their own were added.
        let names: Vec<_> = p.items.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "bastion",
                "inner",
                "deep",
                "gw1.example.com",
                "gw2.example.com:2222"
            ]
        );
        assert!(reasons(&p).contains(&("inner".into(), Reason::Unsupported("Proxy".into()))));
        assert!(reasons(&p).contains(&(
            "inner".into(),
            Reason::Unsupported("Execute command".into())
        )));
        let mut profile = Profile::default();
        prepare(&mut p, &profile);
        assert_eq!(
            item(&p, "inner").jump,
            Some(JumpRef::Import(item(&p, "bastion").key().to_string()))
        );
        apply(&mut profile, &p, 0, false);
        let by = |n: &str| profile.connections.iter().find(|c| c.name == n).unwrap();
        let chain: Vec<_> = crate::model::jump_chain(by("deep"), &profile.connections)
            .unwrap()
            .iter()
            .map(|c| c.name.clone())
            .collect();
        assert_eq!(chain, ["gw1.example.com", "gw2.example.com:2222"]);
        assert_eq!(by("gw2.example.com:2222").port, 2222);
    }

    #[test]
    fn gateway_matching_saved_connection_is_linked_not_duplicated() {
        let mut profile = Profile::default();
        let saved = Connection {
            name: "Saved bastion".into(),
            host: "bastion.example.com".into(),
            credentials: Credentials::Own(Login {
                username: "ops".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let id = saved.id;
        profile.connections.push(saved);
        let ini = format!(
            "[Bookmarks]\ninner={}\n",
            via("10.0.0.5", "bastion.example.com", "22", "ops")
        );
        let mut p = mobaxterm(&ini, HOME, "C:");
        prepare(&mut p, &profile);
        assert!(reasons(&p).contains(&("bastion.example.com".into(), Reason::Duplicate)));
        apply(&mut profile, &p, 0, false);
        assert_eq!(profile.connections.len(), 2);
        let inner = profile
            .connections
            .iter()
            .find(|c| c.name == "inner")
            .unwrap();
        assert_eq!(inner.jump_host, Some(id));
    }

    #[test]
    fn same_name_in_two_folders_and_folders_created_once() {
        let ini = format!(
            "[Bookmarks_1]\nSubRep=A\nsrv={}\n[Bookmarks_2]\nSubRep=A\\B\nsrv={}\n[Bookmarks_3]\nSubRep=A\\B\nsrv2={}\n",
            ssh("a.example.com", "22", "", ""),
            ssh("b.example.com", "22", "", ""),
            ssh("c.example.com", "22", "", ""),
        );
        let mut p = mobaxterm(&ini, HOME, "C:");
        let mut profile = Profile::default();
        prepare(&mut p, &profile);
        assert_eq!(apply(&mut profile, &p, 0, false), 3);
        // Imported (MobaXterm), A, B.
        assert_eq!(profile.folders.len(), 3);
        let b = profile.folders.iter().find(|f| f.name == "B").unwrap();
        let a = profile.folders.iter().find(|f| f.name == "A").unwrap();
        assert_eq!(b.parent, Some(a.id));
        let in_b = profile
            .connections
            .iter()
            .filter(|c| c.folder == Some(b.id))
            .count();
        assert_eq!(in_b, 2);
        // Again: nothing new, no new folders.
        assert_eq!(apply(&mut profile, &p, 0, false), 0);
        assert_eq!(profile.folders.len(), 3);
    }

    #[test]
    fn rdp_gateway_reported() {
        let ini = "[Bookmarks]\nd= #91#4%192.0.2.10%%u%%%%%%%%%%jump.example.com%22%%%%%%rdgw.example.com#MobaFont#0# #-1\n";
        let p = mobaxterm(ini, HOME, "C:");
        assert_eq!(p.items.len(), 1);
        assert_eq!(p.items[0].port, 3389);
        assert_eq!(
            reasons(&p),
            vec![
                ("d".into(), Reason::Unsupported("SSH gateway".into())),
                ("d".into(), Reason::Unsupported("RD Gateway".into())),
            ]
        );
    }
}
