//! README screenshots (`RIFT_TOUR_README` set, `scripts/audit-tour.ps1
//! -Readme`): a tidy demo profile against `examples/demo_server` (fake
//! hosts on 127.0.0.2 to 127.0.0.5 with shell integration marks, server
//! widgets and a fake SFTP web root) and one capture per README image.

use super::*;
use crate::widgets::config::WidgetKind;

/// Demo profile ids the scenes refer to.
struct Demo {
    web1: Uuid,
    web2: Uuid,
    db: Uuid,
    build: Uuid,
    nas: Uuid,
    files: Uuid,
    rdp: Uuid,
}

impl Tour {
    /// Takes all README images. The order matters: the scenes from
    /// `readme_hero` to `readme_fix` work with the tabs that are already
    /// open.
    pub(super) async fn readme(&self, cx: &mut Cx) {
        self.wait(cx, 1500).await;
        self.resize(cx, 1440., 900.);
        self.wait(cx, 400).await;
        let ids = self.app(cx, seed).unwrap();
        self.wait(cx, 1500).await;

        self.readme_connect(cx, &ids).await;
        self.readme_hero(cx, &ids).await;
        self.readme_palette(cx).await;
        self.readme_docking(cx).await;
        self.readme_shell(cx, &ids).await;
        self.readme_macro(cx).await;
        self.readme_editor(cx, &ids).await;
        self.readme_import(cx).await;
        self.readme_fix(cx).await;
        self.readme_files(cx, &ids).await;
        self.readme_rdp(cx, &ids).await;
        self.readme_tools(cx).await;
        self.readme_settings(cx).await;
        self.readme_welcome(cx).await;
    }

    /// Unknown host key, trust, shell: the frames of a GIF.
    async fn readme_connect(&self, cx: &mut Cx, ids: &Demo) {
        if self.wanted("connect") {
            forget_demo_host("127.0.0.2");
            self.open_conn(cx, ids.web1);
            if self.wait_prompt(cx, 10).await {
                self.shot(cx, "connect-1").await;
                self.answer(cx, Some(""));
            }
            self.wait(cx, 2500).await;
            self.shot(cx, "connect-2").await;
            self.send(cx, b"fastfetch\r");
            self.wait(cx, 800).await;
            self.shot(cx, "connect-3").await;
            self.close_tabs(cx);
            self.wait(cx, 500).await;
        }
    }

    /// Three tabs, the first split into terminal and files. The tabs stay
    /// open for the scenes after it.
    async fn readme_hero(&self, cx: &mut Cx, ids: &Demo) {
        self.open_conn(cx, ids.db);
        self.wait(cx, 2500).await;
        self.send(cx, b"htop\r");
        if let Some(t) = self.term(cx) {
            // The session log dot on a background tab.
            self.win(cx, |_, cx| t.update(cx, |v, cx| v.toggle_log(cx)));
        }
        self.open_conn(cx, ids.nas);
        self.wait(cx, 2500).await;
        self.send(cx, b"df -h\r");
        self.open_conn(cx, ids.web1);
        self.wait(cx, 2500).await;
        self.send(cx, b"fastfetch\r");
        self.wait(cx, 300).await;
        self.send(cx, b"systemctl status nginx\r");
        self.wait(cx, 500).await;
        self.app(cx, |app, window, cx| app.toggle_files(window, cx));
        self.wait(cx, 1500).await;
        // Back to the terminal: the widgets follow the focused terminal.
        self.app(cx, |app, _, cx| {
            app.tabs
                .update(cx, |t, cx| t.focus_dir(Direction::Left, cx))
        });
        if let Some(t) = self.term(cx) {
            self.win(cx, |window, cx| {
                window.focus(&t.read(cx).focus_handle().clone(), cx)
            });
        }
        // Widgets need a few reads for the CPU history.
        self.wait(cx, 20_000).await;
        self.shot(cx, "hero").await;
    }

    /// The command palette over the hero scene.
    async fn readme_palette(&self, cx: &mut Cx) {
        self.win(cx, |window, cx| {
            window.dispatch_action(Box::new(cmd::CommandPalette), cx)
        });
        self.shot(cx, "palette").await;
        self.reset(cx).await;
    }

    /// The terminal's pane header dragged over the file panel.
    async fn readme_docking(&self, cx: &mut Cx) {
        if self.wanted("docking") {
            let (w, _) = self.size(cx);
            self.drag(cx, (420., 87.), (w - 230., 380.), "docking")
                .await;
            self.reset(cx).await;
        }
    }

    /// Gutter marks, sticky header and command history in a fourth tab.
    async fn readme_shell(&self, cx: &mut Cx, ids: &Demo) {
        self.open_conn(cx, ids.build);
        self.wait(cx, 2500).await;
        for c in ["ls -la", "git pull", "cat /etc/shadow", "uptime", "df -h"] {
            self.send(cx, format!("{c}\r").as_bytes());
            self.wait(cx, 400).await;
        }
        self.wait(cx, 800).await;
        self.shot(cx, "shell-gutter").await;
        self.send(cx, b"journalctl -u nginx -n 80\r");
        self.wait(cx, 1000).await;
        // Into the long journalctl output: its command sticks at the top.
        self.scroll(cx, 0.6, 0.5, 250.);
        self.shot(cx, "shell-sticky").await;
        self.scroll(cx, 0.6, 0.5, -100_000.);
        if let Some(t) = self.term(cx) {
            self.win(cx, |window, cx| {
                window.focus(&t.read(cx).focus_handle().clone(), cx);
                window.dispatch_action(Box::new(cmd::CommandHistory), cx);
            });
            self.shot(cx, "shell-history").await;
            self.reset(cx).await;
        }
    }

    /// The correction of a mistyped command, in the tab of `readme_shell`,
    /// then all tabs are closed.
    /// The README shows the part from (252, 36), 720 x 240, so it stays legible.
    async fn readme_fix(&self, cx: &mut Cx) {
        self.send(cx, b"clear\r");
        self.wait(cx, 400).await;
        for c in ["df -h", "gti pull"] {
            self.send(cx, format!("{c}\r").as_bytes());
            self.wait(cx, 400).await;
        }
        self.shot(cx, "command-fix").await;
        self.close_tabs(cx);
    }

    /// Confirmation before a macro runs on two sessions.
    async fn readme_macro(&self, cx: &mut Cx) {
        self.win(cx, |window, cx| {
            macros_ui::confirm_run(
                window,
                cx,
                "Restart nginx".into(),
                vec![(
                    vec!["web-01".into(), "web-02".into()],
                    b"sudo systemctl restart nginx\rsystemctl status nginx --no-pager\r".to_vec(),
                )],
                |_, _| {},
            );
        });
        self.shot(cx, "macro-confirm").await;
        self.reset(cx).await;
    }

    /// The connection editor.
    async fn readme_editor(&self, cx: &mut Cx, ids: &Demo) {
        self.edit_conn(cx, ids.web2);
        self.shot(cx, "editor").await;
        self.reset(cx).await;
    }

    /// Preview of a MobaXterm import.
    async fn readme_import(&self, cx: &mut Cx) {
        if let Some(fx) = self.fixtures.clone() {
            let home = platform::home_dir();
            if let Ok(mut preview) = crate::import::mobaxterm_file(&fx.join("MobaXterm.ini"), &home)
            {
                self.app(cx, |app, window, cx| {
                    crate::import::prepare(&mut preview, &app.workspace.read(cx).profile);
                    app.sidebar
                        .update(cx, |s, cx| s.show_import(preview, window, cx));
                });
                self.shot(cx, "import").await;
                self.reset(cx).await;
            }
        }
    }

    /// An SFTP tab and its permissions dialog.
    async fn readme_files(&self, cx: &mut Cx, ids: &Demo) {
        self.open_conn(cx, ids.files);
        self.wait(cx, 3000).await;
        self.shot(cx, "files").await;
        for _ in 0..8 {
            self.key(cx, "down");
        }
        self.key(cx, "alt-enter");
        self.shot(cx, "files-permissions").await;
        self.reset(cx).await;
        self.close_tabs(cx);
    }

    /// The RDP login card.
    async fn readme_rdp(&self, cx: &mut Cx, ids: &Demo) {
        self.open_conn(cx, ids.rdp);
        self.wait(cx, 800).await;
        self.shot(cx, "rdp").await;
        self.close_tabs(cx);
    }

    /// Port scan and password generator.
    async fn readme_tools(&self, cx: &mut Cx) {
        let tools = self.app(cx, |app, window, cx| app.open_tools(window, cx));
        if let Some(tools) = tools {
            let t = tools.clone();
            self.win(cx, move |window, cx| {
                t.update(cx, |t, cx| {
                    t.tour_scan("127.0.0.2", "22,80,443,3306,5432,8080", window, cx)
                })
            });
            self.wait(cx, 2500).await;
            self.shot(cx, "tools-ports").await;
            let t = tools.clone();
            self.win(cx, move |window, cx| {
                t.update(cx, |t, cx| t.tour_run(ToolPage::Password, window, cx))
            });
            self.shot(cx, "tools-password").await;
            self.win(cx, move |_, cx| {
                tools.update(cx, |t, cx| t.tour_passphrase(true, cx))
            });
            self.shot(cx, "tools-passphrase").await;
        }
        self.close_tabs(cx);
    }

    /// Appearance, widgets and the key manager.
    async fn readme_settings(&self, cx: &mut Cx) {
        self.app(cx, |app, window, cx| {
            app.open_settings(Some(SettingsPage::Appearance), window, cx)
        });
        self.shot(cx, "settings").await;
        self.close_tabs(cx);
        self.show_settings(cx, SettingsPage::Widgets);
        self.shot(cx, "settings-widgets").await;
        self.close_tabs(cx);
        self.show_settings(cx, SettingsPage::Identities);
        let ident = self.app(cx, |app, _, cx| {
            Self::settings_view(app).map(|v| v.read(cx).tour_identities())
        });
        if let Some(ident) = ident.flatten() {
            self.wait(cx, 1500).await;
            self.win(cx, move |_, cx| {
                let keys = ident.read(cx).tour_keys();
                keys.update(cx, |k, cx| k.tour_expand_first(cx));
            });
            self.scroll(cx, 0.7, 0.6, 5000.);
            self.shot(cx, "keys").await;
        }
        self.close_tabs(cx);
    }

    /// The welcome page, folded and with "Customize" open.
    async fn readme_welcome(&self, cx: &mut Cx) {
        self.app(cx, |app, window, cx| app.open_welcome(false, window, cx));
        self.shot(cx, "welcome").await;
        let (w, h) = self.size(cx);
        // "Customize", right of "Get started" below the centered card.
        self.click(cx, w / 2. + 79., h / 2. + 173., MouseButton::Left)
            .await;
        self.shot(cx, "welcome-customize").await;
    }

    /// Size of the window in logical pixels.
    fn size(&self, cx: &mut Cx) -> (f32, f32) {
        self.win(cx, |window, _| {
            let s = window.viewport_size();
            (f32::from(s.width), f32::from(s.height))
        })
        .unwrap_or((1440., 900.))
    }
}

/// Trusts the demo server's host key for its four addresses, so no tab
/// stops at the host key prompt.
fn trust_demo_hosts() {
    let ssh = platform::home_dir().join(".ssh");
    let Ok(key) = std::fs::read_to_string(ssh.join("id_ed25519")) else {
        return;
    };
    let Some(public) = russh::keys::decode_secret_key(&key, None)
        .ok()
        .and_then(|k| k.public_key().to_openssh().ok())
    else {
        return;
    };
    let lines: String = (2..=5).map(|i| format!("127.0.0.{i} {public}\n")).collect();
    let _ = std::fs::write(ssh.join("known_hosts"), lines);
}

/// Drops `host` from the fake known_hosts, so its next connect asks.
fn forget_demo_host(host: &str) {
    let path = platform::home_dir().join(".ssh").join("known_hosts");
    if let Ok(s) = std::fs::read_to_string(&path) {
        let keep: String = s
            .lines()
            .filter(|l| l.split(' ').next() != Some(host))
            .map(|l| format!("{l}\n"))
            .collect();
        let _ = std::fs::write(path, keep);
    }
}

/// A tidy profile: folders with icons and colors, the demo hosts, one
/// file-only SFTP tab, an RDP desktop and a few example.com hosts that are
/// only edited, never opened.
fn seed(app: &mut RiftApp, _: &mut Window, cx: &mut Context<RiftApp>) -> Demo {
    trust_demo_hosts();
    let folder = |name: &str, parent: Option<Uuid>, icon: Option<&str>| Folder {
        id: Uuid::new_v4(),
        name: name.into(),
        parent,
        icon: icon.map(Into::into),
        ..Default::default()
    };
    let prod = folder("Production", None, Some("building-2"));
    let web = folder("Web", Some(prod.id), None);
    let dbs = folder("Databases", Some(prod.id), None);
    let lab = folder("Home lab", None, Some("house"));
    let ident = Identity {
        id: Uuid::new_v4(),
        name: "deploy key".into(),
        login: Login {
            username: "deploy".into(),
            auth: Auth::Key {
                source: KeySource::File {
                    path: platform::home_dir().join(".ssh").join("id_ed25519"),
                },
                save_passphrase: false,
            },
            public_key: None,
        },
    };
    let key = Credentials::Identity { id: ident.id };
    let c = |name: &str, host: &str, protocol: Protocol, folder: Uuid| Connection {
        name: name.into(),
        host: host.into(),
        port: if protocol == Protocol::Rdp { 3389 } else { 22 },
        protocol,
        folder: Some(folder),
        credentials: key.clone(),
        ..Default::default()
    };
    let bastion = Connection {
        color: Some(TagColor::Orange),
        icon: Some("shield".into()),
        ..c("bastion", "bastion.example.com", Protocol::Ssh, prod.id)
    };
    let web1 = Connection {
        color: Some(TagColor::Green),
        icon: Some("debian".into()),
        ..c("web-01", "127.0.0.2", Protocol::Ssh, web.id)
    };
    let web2 = Connection {
        color: Some(TagColor::Green),
        icon: Some("debian".into()),
        jump_host: Some(bastion.id),
        note: "Second shop node behind the load balancer".into(),
        forwards: vec![Forward {
            kind: ForwardKind::Local,
            bind_port: 8080,
            host: "127.0.0.1".into(),
            port: 80,
            ..Default::default()
        }],
        macros: vec![Macro {
            name: "Restart nginx".into(),
            text: "sudo systemctl restart nginx".into(),
            confirm: true,
            ..Default::default()
        }],
        ..c("web-02", "web-02.example.com", Protocol::Ssh, web.id)
    };
    let db = Connection {
        color: Some(TagColor::Blue),
        icon: Some("postgresql".into()),
        ..c("db-01", "127.0.0.3", Protocol::Ssh, dbs.id)
    };
    let build = Connection {
        color: Some(TagColor::Purple),
        icon: Some("docker".into()),
        ..c("build-01", "127.0.0.4", Protocol::Ssh, lab.id)
    };
    let nas = Connection {
        color: Some(TagColor::Teal),
        icon: Some("hard-drive".into()),
        ..c("backup-nas", "127.0.0.5", Protocol::Ssh, lab.id)
    };
    // Only listed, never opened.
    let home_nas = Connection {
        color: Some(TagColor::Teal),
        icon: Some("hard-drive".into()),
        credentials: Credentials::Own(Login {
            username: "jonas".into(),
            auth: Auth::Password { save: false },
            public_key: None,
        }),
        ..c("nas", "nas.home.example.com", Protocol::Ssh, lab.id)
    };
    let files = Connection {
        color: Some(TagColor::Green),
        ..c("shop files", "127.0.0.2", Protocol::Sftp, web.id)
    };
    let rdp = Connection {
        icon: Some("windows".into()),
        credentials: Credentials::Own(Login {
            username: "j.doe".into(),
            auth: Auth::Password { save: false },
            public_key: None,
        }),
        rdp: crate::model::RdpOptions {
            domain: "EXAMPLE".into(),
            ..Default::default()
        },
        // A closed local port: only the login card is shown.
        port: 3399,
        ..c("office-pc", "127.0.0.1", Protocol::Rdp, lab.id)
    };
    let ids = Demo {
        web1: web1.id,
        web2: web2.id,
        db: db.id,
        build: build.id,
        nas: nas.id,
        files: files.id,
        rdp: rdp.id,
    };
    let r = app.workspace.update(cx, |ws, cx| {
        let r = ws.edit_profile(|p| {
            p.folders = vec![prod, web, dbs, lab];
            p.identities = vec![ident];
            p.connections = vec![bastion, web1, web2, files, db, build, nas, home_nas, rdp];
            p.macros = vec![
                Macro {
                    name: "Update packages".into(),
                    text: "sudo apt update && sudo apt upgrade".into(),
                    confirm: true,
                    ..Default::default()
                },
                Macro {
                    name: "Disk usage".into(),
                    text: "df -h".into(),
                    shortcut: Some("ctrl-alt-d".into()),
                    ..Default::default()
                },
            ];
        });
        if let Some(Ok(w)) = ws.edit_settings(|s| {
            s.cursor_blink = false;
            // CPU and RAM only: the folder tree stays fully visible.
            for slot in &mut s.widgets.items {
                slot.enabled = matches!(slot.kind, WidgetKind::Cpu | WidgetKind::Memory);
            }
        }) {
            let _ = w.run();
        }
        cx.notify();
        r
    });
    if let Err(e) = r {
        eprintln!("tour: seeding failed: {e}");
    }
    ids
}
