//! One RDP connection: TCP, X.224 negotiation, TLS (certificate checked
//! before any credential leaves), NLA/CredSSP (NTLM), then the active
//! session loop on the tokio runtime.
//!
//! IronRDP does the protocol without any I/O of its own: it says what to read
//! and returns the bytes to send. `connect` drives its login sequence,
//! `active` its running session (`ActiveStage`), where each server message
//! and each command from the view yields a list of outputs to act on.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ironrdp_cliprdr::pdu::ClipboardFormatId;
use ironrdp_cliprdr::{Client, CliprdrClient, CliprdrSvcMessages};
use ironrdp_connector::connection_activation::{
    ConnectionActivationSequence, ConnectionActivationState,
};
use ironrdp_connector::sspi::generator::NetworkRequest;
use ironrdp_connector::{
    BitmapConfig, ClientConnector, ConnectionResult, ConnectorError, ConnectorErrorKind,
    ConnectorResult, Credentials, DesktopSize,
};
use ironrdp_core::WriteBuf;
use ironrdp_displaycontrol::client::DisplayControlClient;
use ironrdp_dvc::DrdynvcClient;
use ironrdp_pdu::PduResult;
use ironrdp_pdu::gcc::KeyboardType;
use ironrdp_pdu::rdp::capability_sets::MajorPlatformType;
use ironrdp_pdu::rdp::client_info::{PerformanceFlags, TimezoneInfo};
use ironrdp_session::{ActiveStage, ActiveStageBuilder, ActiveStageOutput};
use ironrdp_tokio::{FramedWrite as _, TokioFramed};
use tokio::io::{ReadHalf, WriteHalf};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_rustls::client::TlsStream;

use super::clipboard::{self, Backend, Clip};
use super::frame::{self, SharedFrame};
use super::{CertProblem, Closed, Command, Event, Params};
use crate::model::PinMode;
use crate::transfer::tls;

/// Limit for the TCP connection alone (with name resolution).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Limit for everything until the desktop: TCP, negotiation, TLS and login.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(45);

/// Smallest and largest desktop width and height (MS-RDPEDISP 2.2.2.2.1).
const MIN_SIDE: u32 = 200;
const MAX_SIDE: u32 = 8192;

/// Longest client name in the protocol, in characters.
const MAX_CLIENT_NAME: usize = 15;

/// Why a session stopped before or while running.
enum Stop {
    /// The certificate was refused; the user has to decide.
    Cert(CertProblem),
    Closed(Closed),
}

/// A failure before the session runs. `key`: the `t!()` key of the summary.
fn failed(key: &'static str, details: impl std::fmt::Display) -> Stop {
    Stop::Closed(Closed::Failed {
        key,
        details: details.to_string(),
    })
}

/// A running session lost its connection.
fn lost(e: &std::io::Error) -> Closed {
    Closed::Failed {
        key: "rdp.error.lost",
        details: report(e),
    }
}

/// The server sent something a running session cannot handle.
fn protocol_error(e: &dyn std::error::Error) -> Closed {
    Closed::Failed {
        key: "rdp.error.protocol",
        details: report(e),
    }
}

/// Error with its whole source chain on one line (no secrets in them). Parts
/// that a wrapping error repeats already are left out.
fn report(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string();
    let mut src = e.source();
    while let Some(s) = src {
        let text = s.to_string();
        if !out.contains(&text) {
            out.push_str(": ");
            out.push_str(&text);
        }
        src = src.and_then(|e| e.source());
    }
    out
}

/// A failed login sequence, with the summary that fits its kind.
fn connector_stop(e: ConnectorError) -> Stop {
    let key = match e.kind() {
        ConnectorErrorKind::Credssp(_) => "rdp.error.auth",
        ConnectorErrorKind::AccessDenied => "rdp.error.denied",
        ConnectorErrorKind::Negotiation(_) => "rdp.error.negotiation",
        _ => "rdp.error.protocol",
    };
    failed(key, report(&e))
}

/// Kerberos would ask the KDC through this; Rift logs in with NTLM only.
struct NoNetwork;

impl ironrdp_tokio::NetworkClient for NoNetwork {
    async fn send(&mut self, _: &NetworkRequest) -> ConnectorResult<Vec<u8>> {
        Err(ironrdp_connector::general_err!(
            "Kerberos is not supported, NTLM only"
        ))
    }
}

/// Desktop sizes the protocol allows: 200..=8192, width even.
pub fn clamp_size(w: u32, h: u32) -> (u16, u16) {
    let w = (w.clamp(MIN_SIDE, MAX_SIDE) & !1) as u16;
    let h = h.clamp(MIN_SIDE, MAX_SIDE) as u16;
    (w, h)
}

/// Locale id of the active keyboard layout (0x0407 German, ...), so the
/// server types with the same layout. 0 lets the server pick.
fn keyboard_layout() -> u32 {
    #[cfg(windows)]
    {
        // SAFETY: plain query for the calling thread's layout.
        let hkl = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout(0) };
        // The low word is the language, the high word the physical layout.
        (hkl as usize & 0xFFFF) as u32
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// Client name the server shows for the session (like mstsc: the
/// computer name).
fn client_name() -> String {
    let name = std::env::var("COMPUTERNAME").unwrap_or_default();
    let name: String = name.chars().take(MAX_CLIENT_NAME).collect();
    if name.is_empty() { "rift".into() } else { name }
}

/// What Rift tells the server about itself and what it asks for. Features
/// that Rift does not implement (sound, the graphics pipeline, remote apps)
/// are switched off, so that the server does not use them.
#[allow(deprecated, reason = "a `Config` literal names every field")]
fn config(p: &Params) -> ironrdp_connector::Config {
    let (username, domain) = super::split_user(&p.username, &p.domain);
    let (width, height) = clamp_size(p.size.0.into(), p.size.1.into());
    let codecs =
        ironrdp_pdu::rdp::capability_sets::client_codecs_capabilities(&[]).unwrap_or_default();
    ironrdp_connector::Config {
        credentials: Credentials::UsernamePassword {
            username,
            password: p.password.to_string(),
        },
        domain,
        // TLS with or without NLA, but never the old RDP encryption.
        enable_tls: true,
        enable_credssp: true,
        enable_standard_rdp_security: false,
        keyboard_type: KeyboardType::IBM_ENHANCED,
        keyboard_subtype: 0,
        keyboard_layout: keyboard_layout(),
        keyboard_functional_keys_count: 12,
        connection_type: ironrdp_pdu::gcc::ConnectionType::Lan,
        ime_file_name: String::new(),
        dig_product_id: String::new(),
        desktop_size: DesktopSize { width, height },
        monitor_layout: None,
        bitmap: Some(BitmapConfig {
            lossy_compression: false,
            color_depth: p.color_depth,
            codecs,
            drawing_orders: false,
        }),
        client_build: 0,
        client_name: client_name(),
        client_dir: "C:\\Windows\\System32\\mstscax.dll".to_owned(),
        platform: MajorPlatformType::WINDOWS,
        enable_server_pointer: true,
        request_data: None,
        autologon: true,
        enable_audio_playback: false,
        enable_audio_capture: false,
        audio_playback_mode: None,
        compression_type: None,
        // IronRDP draws the server's pointer into the picture.
        pointer_software_rendering: true,
        multitransport_flags: None,
        support_dyn_vc_gfx_protocol: false,
        rdp_version: ironrdp_pdu::gcc::RdpVersion::V5_PLUS,
        performance_flags: PerformanceFlags::default(),
        desktop_scale_factor: 0,
        desktop_physical_size: None,
        desktop_orientation: None,
        device_scale_factor: None,
        monitor_extended_layout: None,
        relative_mouse_input: false,
        hardware_id: None,
        license_cache: None,
        timezone_info: TimezoneInfo::default(),
        alternate_shell: String::new(),
        work_dir: String::new(),
        remote_application_mode: false,
        rail_support_level: ironrdp_pdu::rdp::capability_sets::RailSupportLevel::empty(),
    }
}

/// The encrypted connection everything after the negotiation runs on.
type Tls = TlsStream<TcpStream>;

/// TLS with the FTPS verifier: CA-valid certificates pass, others only
/// when pinned. Returns the stream and the server's public key (CredSSP
/// binds the login to it).
async fn tls_upgrade(
    tcp: TcpStream,
    host: &str,
    pin: Option<&str>,
) -> Result<(Tls, Vec<u8>), Stop> {
    let (config, verifier) = tls::client_config(
        tls::default_roots(),
        pin.map(str::to_string),
        PinMode::Lenient,
    )
    .map_err(|e| failed("rdp.error.tls", e))?;
    let name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|e| failed("rdp.error.tls", e))?;
    let stream = match tokio_rustls::TlsConnector::from(config)
        .connect(name, tcp)
        .await
    {
        Ok(s) => s,
        Err(e) => {
            return Err(match verifier.rejected() {
                Some(r) => Stop::Cert(CertProblem::from_rejected(pin, r)),
                None => failed("rdp.error.tls", report(&e)),
            });
        }
    };
    // CredSSP needs the key of the certificate that was really presented.
    let cert = stream
        .get_ref()
        .1
        .peer_certificates()
        .and_then(|c| c.first())
        .ok_or_else(|| failed("rdp.error.tls", "no server certificate"))?;
    let key = server_public_key(cert.as_ref()).map_err(|e| failed("rdp.error.tls", e))?;
    Ok((stream, key))
}

/// The subjectPublicKey bits of a DER certificate: the key alone, without the
/// algorithm that stands in front of it.
fn server_public_key(der: &[u8]) -> Result<Vec<u8>, String> {
    use x509_cert::der::Decode as _;
    let cert = x509_cert::Certificate::from_der(der).map_err(|e| e.to_string())?;
    cert.tbs_certificate()
        .subject_public_key_info()
        .subject_public_key
        .as_bytes()
        .map(<[u8]>::to_vec)
        .ok_or_else(|| "public key is not byte aligned".to_string())
}

/// A connection that is logged in and has not shown anything yet.
struct Connected {
    /// What was negotiated: channels, desktop size, options.
    result: ConnectionResult,
    stream: TokioFramed<Tls>,
    /// What the clipboard channel wants done (see [`clipboard`]).
    clips: mpsc::UnboundedReceiver<Clip>,
}

/// Connects and logs in. The order matters: the password is only sent by
/// `connect_finalize`, after `tls_upgrade` has checked the certificate.
async fn connect(p: &Params) -> Result<Connected, Stop> {
    let addr = format!("{}:{}", p.host, p.port);
    let tcp = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&addr))
        .await
        .map_err(|_| failed("rdp.error.timeout", &addr))?
        .map_err(|e| failed("rdp.error.connect", report(&e)))?;
    let _ = tcp.set_nodelay(true);
    let client_addr = tcp
        .local_addr()
        .map_err(|e| failed("rdp.error.connect", e))?;

    // Channels have to be announced before the login: the display control
    // channel (resizing), and the clipboard unless it is switched off.
    let (clip_tx, clips) = mpsc::unbounded_channel();
    let drdynvc =
        DrdynvcClient::new().with_dynamic_channel(DisplayControlClient::new(|_| Ok(Vec::new())));
    let mut connector = ClientConnector::new(config(p), client_addr).with_static_channel(drdynvc);
    if p.clipboard {
        connector =
            connector.with_static_channel(CliprdrClient::new(Box::new(Backend::new(clip_tx))));
    }

    // Agree on a security protocol in clear text, then switch to TLS.
    let mut framed = TokioFramed::new(tcp);
    let should_upgrade = ironrdp_tokio::connect_begin(&mut framed, &mut connector)
        .await
        .map_err(connector_stop)?;
    let tcp = framed.into_inner_no_leftover();
    let (tls, server_key) = tls_upgrade(tcp, &p.host, p.pin.as_deref()).await?;
    let upgraded = ironrdp_tokio::mark_as_upgraded(should_upgrade, &mut connector);

    // NLA login, licensing and the exchange of capabilities.
    let mut stream = TokioFramed::new(tls);
    let outcome = ironrdp_tokio::connect_finalize(
        upgraded,
        connector,
        &mut stream,
        &mut NoNetwork,
        p.host.clone().into(),
        server_key,
        None,
    )
    .await
    .map_err(connector_stop)?;
    let result = outcome.into_connected().map_err(connector_stop)?;
    Ok(Connected {
        result,
        stream,
        clips,
    })
}

/// Session task: connects, then runs until closed. Reports everything as
/// [`Event`]s; never panics the runtime.
pub async fn run(
    params: Params,
    mut commands: mpsc::UnboundedReceiver<Command>,
    events: mpsc::UnboundedSender<Event>,
    frame: SharedFrame,
    redraw: Arc<AtomicBool>,
) {
    let login = async {
        tokio::select! {
            r = tokio::time::timeout(LOGIN_TIMEOUT, connect(&params)) => {
                r.unwrap_or_else(|_| Err(failed("rdp.error.timeout", format!("{}:{}", params.host, params.port))))
            }
            // Closed while connecting.
            _ = wait_close(&mut commands) => Err(Stop::Closed(Closed::User)),
        }
    };
    let connected = match login.await {
        Ok(v) => v,
        Err(Stop::Cert(c)) => {
            let _ = events.send(Event::Certificate(c));
            return;
        }
        Err(Stop::Closed(c)) => {
            let _ = events.send(Event::Closed(c));
            return;
        }
    };
    // Wipes this copy of the password; the login is done.
    drop(params);
    let end = active(connected, &mut commands, &events, &frame, &redraw).await;
    let _ = events.send(Event::Closed(end));
}

/// Waits for `Command::Close` (or the view going away) while connecting. Other
/// commands are dropped: there is no desktop yet that they could apply to.
async fn wait_close(commands: &mut mpsc::UnboundedReceiver<Command>) {
    while let Some(c) = commands.recv().await {
        if matches!(c, Command::Close) {
            return;
        }
    }
}

/// Posts `Event::Redraw` unless the view still has one to handle. Without
/// this a busy desktop would fill the channel faster than the view paints.
fn post_redraw(events: &mpsc::UnboundedSender<Event>, redraw: &AtomicBool) {
    if !redraw.swap(true, Ordering::AcqRel) {
        let _ = events.send(Event::Redraw);
    }
}

/// The loop of a running session, until one side ends it. Every round takes
/// one server message, command or clipboard message, and then acts on what
/// IronRDP makes of it.
async fn active(
    connected: Connected,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    events: &mpsc::UnboundedSender<Event>,
    frame: &SharedFrame,
    redraw: &AtomicBool,
) -> Closed {
    let Connected {
        result,
        stream,
        mut clips,
    } = connected;
    // The server may have chosen another size than the one asked for.
    let size = result.desktop_size;
    frame::lock(frame).reset(size.width, size.height);
    let _ = events.send(Event::Connected {
        width: size.width,
        height: size.height,
    });
    let activation = result.activation_factory;
    let mut stage = ActiveStageBuilder {
        static_channels: result.static_channels,
        user_channel_id: result.user_channel_id,
        io_channel_id: result.io_channel_id,
        message_channel_id: result.message_channel_id,
        share_id: result.share_id,
        compression_type: result.compression_type,
        enable_server_pointer: result.enable_server_pointer,
        pointer_software_rendering: result.pointer_software_rendering,
    }
    .build();
    let (mut reader, mut writer) = ironrdp_tokio::split_tokio_framed(stream);

    macro_rules! send {
        ($bytes:expr) => {
            if let Err(e) = writer.write_all(&$bytes).await {
                return lost(&e);
            }
        };
    }

    loop {
        let outputs = tokio::select! {
            pdu = reader.read_pdu() => {
                let (action, payload) = match pdu {
                    Ok(v) => v,
                    Err(e) => return lost(&e),
                };
                let at = reader.last_read_at();
                let mut f = frame::lock(frame);
                match stage.process(&mut f.image, action, &payload, at) {
                    Ok(o) => o,
                    Err(e) => return protocol_error(&e),
                }
            }
            cmd = commands.recv() => match cmd {
                None | Some(Command::Close) => return Closed::User,
                Some(Command::Input(ev)) => {
                    // Needs the picture because the pointer is drawn into it.
                    let mut f = frame::lock(frame);
                    match stage.process_fastpath_input(&mut f.image, &ev) {
                        Ok(o) => o,
                        Err(e) => return protocol_error(&e),
                    }
                }
                Some(Command::Resize(w, h)) => {
                    let (w, h) = clamp_size(w, h);
                    match stage.encode_resize(w.into(), h.into(), None, None) {
                        Some(Ok(bytes)) => send!(bytes),
                        Some(Err(e)) => eprintln!("rdp resize: {}", report(&e)),
                        None => { let _ = events.send(Event::ResizeUnsupported); }
                    }
                    Vec::new()
                }
                Some(Command::CopyText(text)) => {
                    if let Some(c) = stage.get_svc_processor_mut::<CliprdrClient>() {
                        if let Some(b) = c.downcast_backend_mut::<Backend>() {
                            b.set_local(text);
                        }
                        if let Some(bytes) = advertise(&mut stage) {
                            send!(bytes);
                        }
                    }
                    Vec::new()
                }
            },
            Some(clip) = clips.recv() => {
                let bytes = match clip {
                    Clip::Text(t) => {
                        let _ = events.send(Event::RemoteText(t));
                        None
                    }
                    Clip::Advertise => advertise(&mut stage),
                    Clip::Fetch => on_clipboard(&mut stage, |c| {
                        c.initiate_paste(ClipboardFormatId::CF_UNICODETEXT)
                    }),
                    Clip::Reply(r) => on_clipboard(&mut stage, |c| c.submit_format_data(r)),
                };
                if let Some(bytes) = bytes {
                    send!(bytes);
                }
                Vec::new()
            }
        };

        let mut drawn = false;
        for out in outputs {
            match out {
                ActiveStageOutput::ResponseFrame(bytes) => {
                    if !bytes.is_empty() {
                        send!(bytes)
                    }
                }
                ActiveStageOutput::GraphicsUpdate(r) => {
                    frame::lock(frame).mark(r.left, r.top, r.right, r.bottom);
                    drawn = true;
                }
                ActiveStageOutput::Terminate(reason) => {
                    return Closed::Server(reason.description());
                }
                ActiveStageOutput::DeactivateAll => {
                    let seq = activation.create();
                    match reactivate(seq, &mut stage, &mut reader, &mut writer, frame).await {
                        Ok(size) => {
                            let _ = events.send(Event::Resized {
                                width: size.width,
                                height: size.height,
                            });
                            drawn = true;
                        }
                        Err(closed) => return closed,
                    }
                }
                _ => {}
            }
        }
        if drawn {
            post_redraw(events, redraw);
        }
    }
}

/// The Deactivation-Reactivation Sequence (MS-RDPBCGR 1.3.1.3): the server
/// changes the desktop, usually its size after a resize, by taking the session
/// down and running the last part of the connection setup again. `seq` is a
/// fresh run of that part. Returns the new size; the frame is empty then.
async fn reactivate(
    mut seq: ConnectionActivationSequence,
    stage: &mut ActiveStage,
    reader: &mut TokioFramed<ReadHalf<Tls>>,
    writer: &mut TokioFramed<WriteHalf<Tls>>,
    frame: &SharedFrame,
) -> Result<DesktopSize, Closed> {
    let mut buf = WriteBuf::new();
    loop {
        let written = ironrdp_tokio::single_sequence_step_read(reader, &mut seq, &mut buf)
            .await
            .map_err(|e| protocol_error(&e))?;
        if written.size().is_some() {
            writer.write_all(buf.filled()).await.map_err(|e| lost(&e))?;
        }
        let ConnectionActivationState::Finalized {
            desktop_size,
            share_id,
            enable_server_pointer,
            pointer_software_rendering,
            static_channel_chunk_size,
            ..
        } = seq.connection_activation_state()
        else {
            continue;
        };
        frame::lock(frame).reset(desktop_size.width, desktop_size.height);
        let accepted = stage.reactivate(
            seq.io_channel_id(),
            seq.user_channel_id(),
            share_id,
            enable_server_pointer,
            pointer_software_rendering,
            static_channel_chunk_size,
        );
        if !accepted {
            return Err(Closed::Failed {
                key: "rdp.error.protocol",
                details: "invalid static channel chunk size".into(),
            });
        }
        return Ok(desktop_size);
    }
}

/// Lets the clipboard channel build a message and encodes it for sending.
/// `None` without a clipboard channel or if the channel refuses; a clipboard
/// that does not work must not end the session.
fn on_clipboard(
    stage: &mut ActiveStage,
    build: impl FnOnce(&mut CliprdrClient) -> PduResult<CliprdrSvcMessages<Client>>,
) -> Option<Vec<u8>> {
    let msgs = build(stage.get_svc_processor_mut::<CliprdrClient>()?).ok()?;
    stage.process_svc_processor_messages(msgs).ok()
}

/// Encodes "our clipboard has text" for the server.
fn advertise(stage: &mut ActiveStage) -> Option<Vec<u8>> {
    on_clipboard(stage, |c| c.initiate_copy(&clipboard::text_formats()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_stay_in_protocol_bounds() {
        assert_eq!(clamp_size(1921, 1081), (1920, 1081));
        assert_eq!(clamp_size(10, 10), (200, 200));
        assert_eq!(clamp_size(99999, 99999), (8192, 8192));
    }

    /// Manual check against a real server:
    /// `RIFT_RDP_TEST=host:port:user:password cargo test rdp_live -- --ignored`.
    #[test]
    #[ignore = "needs an RDP server"]
    fn rdp_live() {
        let spec = std::env::var("RIFT_RDP_TEST").expect("RIFT_RDP_TEST=host:port:user:password");
        let mut it = spec.splitn(4, ':');
        let (host, port, user, pass) = (
            it.next().unwrap().to_string(),
            it.next().unwrap().parse().unwrap(),
            it.next().unwrap().to_string(),
            it.next().unwrap().to_string(),
        );
        let pin = std::env::var("RIFT_RDP_PIN").ok();
        let (handle, mut rx) = super::super::start(Params {
            host,
            port,
            username: user,
            domain: String::new(),
            password: zeroize::Zeroizing::new(pass),
            size: (1024, 768),
            color_depth: 32,
            pin,
            clipboard: true,
        });
        let rt = crate::ssh::runtime::get();
        let got = rt.block_on(async {
            let mut connected = false;
            loop {
                let ev = tokio::time::timeout(Duration::from_secs(30), rx.recv()).await;
                match ev {
                    Ok(Some(Event::Certificate(c))) => return format!("certificate: {c:?}"),
                    Ok(Some(Event::Connected { width, height })) => {
                        eprintln!("connected {width}x{height}");
                        connected = true;
                    }
                    Ok(Some(Event::Redraw)) if connected => {
                        let f = frame::lock(handle.frame());
                        let lit = f
                            .image
                            .data()
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .filter(|p| p[..3] != [0, 0, 0])
                            .count();
                        eprintln!("redraw: {lit} lit");
                        if lit > 1000 {
                            if let Ok(path) = std::env::var("RIFT_RDP_PNG") {
                                let mut rgba = f.image.data().to_vec();
                                for p in rgba.as_chunks_mut::<4>().0 {
                                    p.swap(0, 2);
                                    p[3] = 0xFF;
                                }
                                image::RgbaImage::from_raw(
                                    f.width().into(),
                                    f.height().into(),
                                    rgba,
                                )
                                .expect("frame size")
                                .save(path)
                                .expect("png");
                            }
                            return format!("pixels: {lit} lit of {}x{}", f.width(), f.height());
                        }
                        drop(f);
                        handle.redraw_done();
                    }
                    Ok(Some(Event::Closed(c))) => return format!("closed: {c:?}"),
                    Ok(Some(_)) => {}
                    Ok(None) | Err(_) => return "timeout".into(),
                }
            }
        });
        handle.close();
        eprintln!("{got}");
        assert!(got.starts_with("pixels"), "{got}");
    }
}
