//! Icons a connection or folder can show instead of its default (server,
//! folder): Lucide symbols (ISC) and monochrome OS and service logos from
//! Simple Icons (see `THIRD_PARTY.md`), vendored in `assets/icons/` and
//! `assets/icons/brands/`.
//!
//! The catalog is a `static` table of string slices and embedded bytes, so it
//! costs nothing at startup; gpui loads and rasterizes an SVG only when it is
//! drawn. A profile stores the icon id; an unknown id falls back to the
//! default icon.

use gpui::SharedString;
use gpui_component::{Icon, IconName};
use rust_i18n::t;

use super::icons::RiftIcon;

/// Section of the picker an icon is listed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    General,
    Hardware,
    Network,
    Os,
    Services,
    Cloud,
}

impl Group {
    pub const ALL: [Group; 6] = [
        Group::General,
        Group::Hardware,
        Group::Network,
        Group::Os,
        Group::Services,
        Group::Cloud,
    ];

    /// Locale key of the section title.
    pub fn key(self) -> &'static str {
        match self {
            Group::General => "icon_picker.group.general",
            Group::Hardware => "icon_picker.group.hardware",
            Group::Network => "icon_picker.group.network",
            Group::Os => "icon_picker.group.os",
            Group::Services => "icon_picker.group.services",
            Group::Cloud => "icon_picker.group.cloud",
        }
    }
}

/// One selectable icon.
pub struct ConnIcon {
    /// Stored in the profile; unique.
    pub id: &'static str,
    pub group: Group,
    /// Product name for logos (never translated). `None`: the label is the
    /// locale key `conn_icon.<id>`.
    brand: Option<&'static str>,
    /// Extra search words, English and German, space separated.
    keywords: &'static str,
    /// Asset path under the `rift/` prefix.
    pub path: &'static str,
    pub(super) data: &'static [u8],
}

impl ConnIcon {
    /// Display name in the current language.
    pub fn label(&self) -> String {
        match self.brand {
            Some(name) => name.to_string(),
            None => t!(format!("conn_icon.{}", self.id)).to_string(),
        }
    }

    /// Whether every word of `query` (lowercase) appears in the id, the label
    /// in English or the UI language, or the keywords.
    pub fn matches(&self, query: &str) -> bool {
        self.matches_in(query, &rust_i18n::locale())
    }

    fn matches_in(&self, query: &str, locale: &str) -> bool {
        let mut hay = format!("{} {}", self.id, self.keywords);
        match self.brand {
            Some(name) => hay.push_str(&format!(" {name}")),
            None => {
                let key = format!("conn_icon.{}", self.id);
                hay.push_str(&format!(
                    " {} {}",
                    t!(&key, locale = "en"),
                    t!(&key, locale = locale)
                ));
            }
        }
        let hay = hay.to_lowercase();
        query.split_whitespace().all(|w| hay.contains(w))
    }

    pub fn icon(&self) -> Icon {
        Icon::empty().path(SharedString::new_static(self.path))
    }
}

macro_rules! lucide {
    ($group:ident, $id:literal, $kw:literal) => {
        ConnIcon {
            id: $id,
            group: Group::$group,
            brand: None,
            keywords: $kw,
            path: concat!("rift/", $id, ".svg"),
            data: include_bytes!(concat!("../../assets/icons/", $id, ".svg")),
        }
    };
}

macro_rules! brand {
    ($group:ident, $id:literal, $name:literal, $kw:literal) => {
        ConnIcon {
            id: $id,
            group: Group::$group,
            brand: Some($name),
            keywords: $kw,
            path: concat!("rift/brands/", $id, ".svg"),
            data: include_bytes!(concat!("../../assets/icons/brands/", $id, ".svg")),
        }
    };
}

/// All icons in picker order (grouped).
pub static CATALOG: &[ConnIcon] = &[
    // General
    lucide!(General, "terminal", "shell console konsole bash"),
    lucide!(General, "code-xml", "dev entwicklung programming"),
    lucide!(General, "house", "home homelab zuhause"),
    lucide!(General, "building", "office büro company firma"),
    lucide!(General, "building-2", "office büro company firma"),
    lucide!(General, "factory", "industry industrie production"),
    lucide!(General, "store", "shop laden"),
    lucide!(General, "warehouse", "storage lager"),
    lucide!(General, "school", "schule education bildung"),
    lucide!(General, "hospital", "krankenhaus medical"),
    lucide!(General, "landmark", "bank government behörde"),
    lucide!(General, "briefcase", "work arbeit job business"),
    lucide!(General, "user", "person account konto"),
    lucide!(General, "users", "team group gruppe people"),
    lucide!(General, "bot", "robot roboter ai ki"),
    lucide!(General, "brain", "ai ki ml gehirn"),
    lucide!(General, "zap", "power fast schnell blitz lightning"),
    lucide!(General, "flame", "fire feuer hot"),
    lucide!(General, "leaf", "green grün eco"),
    lucide!(General, "trees", "forest wald nature natur"),
    lucide!(General, "mountain", "berg"),
    lucide!(General, "rocket", "launch deploy production prod"),
    lucide!(
        General,
        "flask-conical",
        "lab labor test staging experiment"
    ),
    lucide!(General, "test-tube", "lab labor test reagenzglas"),
    lucide!(General, "bug", "debug fehler käfer"),
    lucide!(General, "wrench", "tools werkzeug maintenance wartung"),
    lucide!(General, "hammer", "build werkzeug"),
    lucide!(General, "settings", "config gear zahnrad einstellungen"),
    lucide!(General, "key-round", "key schlüssel auth"),
    lucide!(General, "lock", "secure sicher schloss"),
    lucide!(General, "shield", "security sicherheit"),
    lucide!(General, "shield-check", "security sicherheit secure"),
    lucide!(General, "vault", "safe tresor secrets"),
    lucide!(General, "globe", "web internet www"),
    lucide!(General, "mail", "email smtp imap post"),
    lucide!(General, "message-square", "chat nachricht"),
    lucide!(General, "phone", "voip telefon sip"),
    lucide!(General, "git-branch", "git repo version"),
    lucide!(General, "git-merge", "git repo"),
    lucide!(General, "workflow", "ci cd pipeline automation"),
    lucide!(General, "webhook", "api hook"),
    lucide!(General, "package", "paket deb rpm"),
    lucide!(General, "archive", "backup archiv"),
    lucide!(General, "book-open", "docs wiki buch dokumentation"),
    lucide!(General, "library", "bibliothek docs"),
    lucide!(General, "graduation-cap", "school uni study studium"),
    lucide!(General, "gamepad-2", "game spiel gaming"),
    lucide!(General, "dice-5", "game spiel würfel"),
    lucide!(General, "music", "audio musik"),
    lucide!(General, "film", "video movie media"),
    lucide!(General, "camera", "photo foto kamera"),
    lucide!(General, "image", "photo foto picture bild"),
    lucide!(General, "shopping-cart", "shop einkauf cart"),
    lucide!(General, "coffee", "kaffee break"),
    lucide!(General, "sun", "sonne day tag"),
    lucide!(General, "moon", "mond night nacht"),
    lucide!(General, "star", "favorite favorit stern"),
    lucide!(General, "heart", "favorite favorit herz"),
    lucide!(General, "flag", "fahne"),
    lucide!(General, "tag", "label etikett"),
    lucide!(General, "bookmark", "lesezeichen"),
    lucide!(General, "target", "ziel"),
    lucide!(General, "compass", "kompass navigation"),
    lucide!(General, "map-pin", "location ort standort"),
    lucide!(General, "anchor", "anker"),
    lucide!(General, "plane", "flugzeug travel"),
    lucide!(General, "car", "auto"),
    lucide!(General, "ship", "schiff boot"),
    lucide!(General, "crown", "krone king admin"),
    lucide!(General, "gem", "edelstein diamond"),
    lucide!(General, "trophy", "pokal award"),
    lucide!(General, "ghost", "geist"),
    lucide!(General, "skull", "danger gefahr totenkopf"),
    lucide!(General, "cat", "katze"),
    lucide!(General, "dog", "hund"),
    lucide!(General, "fish", "fisch"),
    lucide!(General, "bird", "vogel"),
    lucide!(General, "paw-print", "pet haustier"),
    lucide!(General, "atom", "science wissenschaft"),
    lucide!(General, "dna", "bio science"),
    lucide!(General, "infinity", "unendlich"),
    lucide!(General, "layers", "stack ebenen"),
    lucide!(General, "braces", "json code"),
    lucide!(General, "binary", "code binär"),
    lucide!(General, "file-code", "script skript code"),
    lucide!(General, "calendar", "kalender cron"),
    lucide!(General, "clock", "uhr time zeit cron"),
    lucide!(General, "bell", "alert notification glocke"),
    lucide!(General, "lightbulb", "idea idee lamp light licht"),
    lucide!(General, "scale", "waage law recht"),
    lucide!(General, "euro", "money geld finance"),
    lucide!(General, "bitcoin", "crypto krypto"),
    lucide!(General, "folder", "ordner directory"),
    // Hardware
    lucide!(Hardware, "server", "host rack"),
    lucide!(Hardware, "server-cog", "host rack admin config"),
    lucide!(Hardware, "database", "db sql datenbank"),
    lucide!(
        Hardware,
        "hard-drive",
        "disk hdd ssd nas storage festplatte"
    ),
    lucide!(Hardware, "cpu", "prozessor chip"),
    lucide!(Hardware, "microchip", "chip embedded"),
    lucide!(Hardware, "memory-stick", "ram memory speicher"),
    lucide!(Hardware, "circuit-board", "pcb platine embedded"),
    lucide!(Hardware, "gpu", "graphics grafikkarte cuda"),
    lucide!(Hardware, "monitor", "desktop pc screen bildschirm"),
    lucide!(Hardware, "laptop", "notebook"),
    lucide!(Hardware, "smartphone", "phone handy mobile"),
    lucide!(Hardware, "tablet", "ipad"),
    lucide!(Hardware, "printer", "drucker"),
    lucide!(Hardware, "keyboard", "tastatur kvm"),
    lucide!(Hardware, "mouse", "maus"),
    lucide!(Hardware, "tv", "fernseher media"),
    lucide!(Hardware, "webcam", "camera kamera"),
    lucide!(
        Hardware,
        "cctv",
        "camera kamera surveillance überwachung nvr"
    ),
    lucide!(Hardware, "headphones", "kopfhörer audio"),
    lucide!(Hardware, "headset", "audio"),
    lucide!(Hardware, "speaker", "lautsprecher audio"),
    lucide!(Hardware, "mic", "mikrofon audio"),
    lucide!(Hardware, "watch", "uhr smartwatch"),
    lucide!(Hardware, "battery", "akku ups usv"),
    lucide!(Hardware, "plug", "stecker power strom"),
    lucide!(Hardware, "power", "strom on off"),
    lucide!(Hardware, "usb", "serial"),
    lucide!(Hardware, "disc-3", "cd dvd iso"),
    lucide!(Hardware, "fan", "lüfter cooling kühlung"),
    lucide!(Hardware, "thermometer", "temperature temperatur sensor"),
    lucide!(Hardware, "gauge", "monitoring performance"),
    lucide!(Hardware, "joystick", "game spiel"),
    lucide!(Hardware, "container", "docker lxc"),
    lucide!(Hardware, "box", "vm container"),
    lucide!(Hardware, "boxes", "cluster vms containers"),
    // Network
    lucide!(Network, "network", "lan netzwerk switch"),
    lucide!(Network, "router", "gateway"),
    lucide!(Network, "wifi", "wlan wireless access point"),
    lucide!(Network, "house-wifi", "home wlan smart home"),
    lucide!(Network, "ethernet-port", "lan port"),
    lucide!(Network, "cable", "kabel"),
    lucide!(Network, "radio", "funk"),
    lucide!(Network, "radio-tower", "antenna funk mast"),
    lucide!(Network, "satellite", "satellit"),
    lucide!(Network, "satellite-dish", "satellit schüssel"),
    lucide!(Network, "antenna", "antenne lora"),
    lucide!(Network, "signal", "mobile lte 5g"),
    lucide!(Network, "earth", "world welt internet"),
    lucide!(Network, "link", "verbindung"),
    lucide!(Network, "waypoints", "mesh vpn"),
    lucide!(Network, "brick-wall-fire", "firewall"),
    lucide!(Network, "activity", "monitoring"),
    lucide!(Network, "chart-line", "metrics monitoring statistik"),
    lucide!(Network, "rss", "feed"),
    lucide!(Network, "send", "senden"),
    lucide!(Network, "scan-eye", "ids scan"),
    brand!(Network, "mikrotik", "MikroTik", "router routeros"),
    brand!(Network, "ubiquiti", "Ubiquiti", "unifi"),
    brand!(Network, "cisco", "Cisco", "switch router"),
    brand!(Network, "fritz", "FRITZ!", "fritzbox avm router"),
    brand!(Network, "tplink", "TP-Link", "router omada"),
    // OS
    brand!(Os, "linux", "Linux", "tux"),
    brand!(Os, "windows", "Windows", "microsoft"),
    brand!(Os, "debian", "Debian", "linux"),
    brand!(Os, "ubuntu", "Ubuntu", "linux"),
    brand!(Os, "redhat", "Red Hat", "rhel linux"),
    brand!(Os, "centos", "CentOS", "linux"),
    brand!(Os, "rockylinux", "Rocky Linux", "rhel"),
    brand!(Os, "almalinux", "AlmaLinux", "rhel"),
    brand!(Os, "archlinux", "Arch Linux", "arch"),
    brand!(Os, "alpinelinux", "Alpine Linux", "alpine"),
    brand!(Os, "opensuse", "openSUSE", "suse linux"),
    brand!(Os, "nixos", "NixOS", "nix linux"),
    brand!(Os, "gentoo", "Gentoo", "linux"),
    brand!(Os, "linuxmint", "Linux Mint", "mint"),
    brand!(Os, "manjaro", "Manjaro", "linux"),
    brand!(Os, "kalilinux", "Kali Linux", "kali pentest"),
    brand!(Os, "freebsd", "FreeBSD", "bsd"),
    brand!(Os, "openbsd", "OpenBSD", "bsd"),
    brand!(Os, "apple", "Apple", "mac"),
    brand!(Os, "macos", "macOS", "mac apple"),
    brand!(Os, "raspberrypi", "Raspberry Pi", "pi rpi"),
    brand!(Os, "proxmox", "Proxmox", "pve hypervisor"),
    brand!(Os, "vmware", "VMware", "esxi vsphere hypervisor"),
    brand!(Os, "truenas", "TrueNAS", "nas zfs"),
    brand!(Os, "unraid", "Unraid", "nas"),
    brand!(Os, "openmediavault", "openmediavault", "omv nas"),
    brand!(Os, "synology", "Synology", "nas dsm"),
    brand!(Os, "qnap", "QNAP", "nas"),
    brand!(Os, "pfsense", "pfSense", "firewall"),
    brand!(Os, "opnsense", "OPNsense", "firewall"),
    brand!(Os, "openwrt", "OpenWrt", "router"),
    // Services
    brand!(Services, "docker", "Docker", "container"),
    brand!(Services, "kubernetes", "Kubernetes", "k8s"),
    brand!(Services, "podman", "Podman", "container"),
    brand!(Services, "portainer", "Portainer", "docker"),
    brand!(Services, "nginx", "nginx", "web proxy"),
    brand!(Services, "apache", "Apache", "httpd web"),
    brand!(Services, "caddy", "Caddy", "web proxy"),
    brand!(Services, "traefikproxy", "Traefik", "proxy"),
    brand!(Services, "haproxy", "HAProxy", "proxy load balancer"),
    brand!(
        Services,
        "postgresql",
        "PostgreSQL",
        "postgres db datenbank"
    ),
    brand!(Services, "mysql", "MySQL", "db datenbank"),
    brand!(Services, "mariadb", "MariaDB", "mysql db datenbank"),
    brand!(Services, "redis", "Redis", "cache"),
    brand!(Services, "mongodb", "MongoDB", "mongo db datenbank"),
    brand!(Services, "elasticsearch", "Elasticsearch", "elastic search"),
    brand!(Services, "influxdb", "InfluxDB", "influx db"),
    brand!(Services, "sqlite", "SQLite", "db"),
    brand!(Services, "rabbitmq", "RabbitMQ", "queue amqp"),
    brand!(Services, "grafana", "Grafana", "dashboard monitoring"),
    brand!(Services, "prometheus", "Prometheus", "monitoring metrics"),
    brand!(Services, "uptimekuma", "Uptime Kuma", "monitoring"),
    brand!(
        Services,
        "homeassistant",
        "Home Assistant",
        "smart home hass"
    ),
    brand!(Services, "pihole", "Pi-hole", "dns adblock"),
    brand!(Services, "adguard", "AdGuard", "dns adblock"),
    brand!(Services, "nextcloud", "Nextcloud", "cloud files dateien"),
    brand!(Services, "jellyfin", "Jellyfin", "media"),
    brand!(Services, "plex", "Plex", "media"),
    brand!(
        Services,
        "vaultwarden",
        "Vaultwarden",
        "passwords passwörter"
    ),
    brand!(Services, "minio", "MinIO", "s3 storage"),
    brand!(Services, "gitlab", "GitLab", "git"),
    brand!(Services, "github", "GitHub", "git"),
    brand!(Services, "gitea", "Gitea", "git"),
    brand!(Services, "forgejo", "Forgejo", "git"),
    brand!(Services, "jenkins", "Jenkins", "ci"),
    brand!(Services, "ansible", "Ansible", "automation"),
    brand!(Services, "terraform", "Terraform", "iac"),
    brand!(Services, "wireguard", "WireGuard", "vpn"),
    brand!(Services, "openvpn", "OpenVPN", "vpn"),
    brand!(Services, "tailscale", "Tailscale", "vpn mesh"),
    brand!(Services, "n8n", "n8n", "automation workflow"),
    brand!(Services, "syncthing", "Syncthing", "sync"),
    // Cloud
    lucide!(Cloud, "cloud", "wolke"),
    lucide!(Cloud, "cloud-cog", "wolke config"),
    lucide!(Cloud, "cloud-upload", "wolke upload backup"),
    lucide!(Cloud, "cloud-download", "wolke download"),
    lucide!(Cloud, "cloud-lightning", "wolke storm"),
    brand!(Cloud, "googlecloud", "Google Cloud", "gcp"),
    brand!(Cloud, "hetzner", "Hetzner", "vps"),
    brand!(Cloud, "digitalocean", "DigitalOcean", "droplet vps"),
    brand!(Cloud, "ovh", "OVHcloud", "vps"),
    brand!(Cloud, "cloudflare", "Cloudflare", "cdn tunnel"),
    brand!(Cloud, "vultr", "Vultr", "vps"),
    brand!(Cloud, "scaleway", "Scaleway", "vps"),
    brand!(Cloud, "ionos", "IONOS", "vps"),
    brand!(Cloud, "netcup", "netcup", "vps"),
    brand!(Cloud, "akamai", "Akamai", "linode cdn"),
];

/// The icon with `id`, if it exists.
pub fn find(id: &str) -> Option<&'static ConnIcon> {
    CATALOG.iter().find(|i| i.id == id)
}

/// Bytes of an asset under `rift/` that belongs to the catalog.
pub fn load(path: &str) -> Option<&'static [u8]> {
    CATALOG.iter().find(|i| i.path == path).map(|i| i.data)
}

/// Icon of a connection: the chosen one, else the server.
pub fn connection_icon(id: Option<&str>) -> Icon {
    match id.and_then(find) {
        Some(i) => i.icon(),
        None => Icon::new(RiftIcon::Server),
    }
}

/// Icon of a macro: the chosen one, else the lightning bolt.
pub fn macro_icon(id: Option<&str>) -> Icon {
    match id.and_then(find) {
        Some(i) => i.icon(),
        None => Icon::new(RiftIcon::Zap),
    }
}

/// Icon of a folder: the chosen one, else open or closed folder.
pub fn folder_icon(id: Option<&str>, expanded: bool) -> Icon {
    match id.and_then(find) {
        Some(i) => i.icon(),
        None if expanded => Icon::new(IconName::FolderOpen),
        None => Icon::new(IconName::Folder),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn ids_unique_and_paths_load() {
        let mut seen = HashSet::new();
        for i in CATALOG {
            assert!(seen.insert(i.id), "duplicate {}", i.id);
            assert!(!i.data.is_empty(), "{}", i.id);
            assert_eq!(load(i.path), Some(i.data));
            assert!(
                std::str::from_utf8(i.data).unwrap().contains("<svg"),
                "{}",
                i.id
            );
        }
    }

    #[test]
    fn lucide_labels_exist_in_locales() {
        for i in CATALOG.iter().filter(|i| i.brand.is_none()) {
            let key = format!("conn_icon.{}", i.id);
            for locale in crate::i18n::codes() {
                let text = t!(&key, locale = locale);
                assert_ne!(text, key, "{key} missing in {locale}");
            }
        }
        for g in Group::ALL {
            for locale in crate::i18n::codes() {
                assert_ne!(t!(g.key(), locale = locale), g.key());
            }
        }
    }

    #[test]
    fn search_matches_labels_keywords_and_brands() {
        let hits = |q: &str| -> Vec<&str> {
            CATALOG
                .iter()
                .filter(|i| i.matches_in(q, "de"))
                .map(|i| i.id)
                .collect()
        };
        assert!(hits("datenbank").contains(&"database"));
        assert!(hits("database").contains(&"database"));
        assert!(hits("postgres").contains(&"postgresql"));
        assert!(hits("debian").contains(&"debian"));
        assert!(hits("nas").contains(&"synology"));
        assert!(hits("zzzz-nothing").is_empty());
    }

    #[test]
    fn unknown_id_uses_default() {
        assert!(find("no-such-icon").is_none());
        assert!(find("debian").is_some());
    }
}
