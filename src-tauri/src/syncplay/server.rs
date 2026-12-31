//! TCP listener for the Syncplay server, with optional STARTTLS using the
//! current certificate from the [`CertStore`] (read per connection, so a
//! renewed certificate applies to new connections without a restart).
//! Unless vanilla mode is on, the same port also answers HTTP(S) for the
//! YarmiplayTV extensions (see [`super::mux`]).

use super::devices::{self, Decision, DeviceStore};
use super::discovery;
use super::ext::{self, Effect, JellyfinShare, PlexShare, TlsInfo};
use super::mux::{self, ConnMeta, HttpSender, Sniff};
use super::protocol::{line, now_secs};
use super::room::{Access, ConnId, Out, RoomInfo, ServerState, SyncplayOptions};
use super::voice::{self, VoiceHub, VoiceRuntime};
use crate::config::SyncplayAccess;
use crate::net::proxy::LocalProxy;
use crate::relay::Relay;
use crate::tls::CertStore;
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{
    AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, ReadBuf,
};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::task::JoinHandle;
use tracing::{debug, error, info, warn};

/// One write that makes no progress for this long means the client stopped
/// reading; its connection is closed.
pub(super) const WRITE_STALL: Duration = Duration::from_secs(15);
/// Kernel send buffer of a Syncplay connection: about 16 KB of bytes in flight.
/// Left to autotuning the buffer grows to megabytes, and a pause then waits
/// behind all of that audio. 16 KB carries four 128 kbps voices (eight at
/// 64 kbps) at a 250 ms round trip; anything the link cannot carry is dropped
/// by the voice queue instead of delaying the next pause.
///
/// Linux doubles the value passed to `SO_SNDBUF`; Windows and macOS use it as
/// given, so they are asked for the whole 16 KB. They used to get half, which
/// throttled voice on a Windows host and made it arrive in bursts.
#[cfg(target_os = "linux")]
const SYNCPLAY_SEND_BUFFER: usize = 8 * 1024;
#[cfg(not(target_os = "linux"))]
const SYNCPLAY_SEND_BUFFER: usize = 16 * 1024;
/// A YarmiplayTV client must answer a device challenge within this.
const AUTH_TIMEOUT: Duration = Duration::from_secs(30);
/// An unauthenticated connection must send its Hello within this.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(30);
/// Max queued non-voice bytes for a slow reader before dropping it.
const MAX_QUEUED_LINES_BYTES: usize = 2 << 20;
/// How long a device may wait for the host to approve it.
const PENDING_LIMIT: Duration = Duration::from_secs(10 * 60);
const PENDING_KEEPALIVE: Duration = Duration::from_secs(60);
const AUTH_FAILED: &str = "Device authentication failed";

pub type ChangeNotify = Arc<dyn Fn() + Send + Sync>;
/// Approve a Jellyfin Quick Connect code for the guest account.
pub type AuthorizeFn = Arc<dyn Fn(String) -> BoxFuture<'static, Result<(), String>> + Send + Sync>;
/// Invite a plex.tv user (username or email, Syncplay name) to the host's Plex.
pub type PlexInviteFn =
    Arc<dyn Fn(String, String) -> BoxFuture<'static, Result<(), String>> + Send + Sync>;

/// The async parts behind the YarmiplayTV extensions. All optional: without
/// them the server is a plain Syncplay server.
#[derive(Clone, Default)]
pub struct Extensions {
    pub relay: Option<Relay>,
    pub proxy: Option<Arc<LocalProxy>>,
    pub plex_proxy: Option<Arc<LocalProxy>>,
    pub authorize: Option<AuthorizeFn>,
    pub plex_invite: Option<PlexInviteFn>,
    /// Approved device keys; without it nobody gets a device challenge.
    pub devices: Option<Arc<DeviceStore>>,
    /// Where the MyAnimeList passthrough goes (tests point it elsewhere).
    pub mal_upstream: Option<mux::MalUpstream>,
    /// Where the online subtitles passthrough goes (tests point it elsewhere).
    pub subs_upstream: Option<mux::SubsUpstream>,
    /// Voice relay, filled in once its sockets are bound. Shared with the HTTP mux.
    pub voice: Arc<Mutex<Option<Arc<VoiceHub>>>>,
    /// Custom libraries provider. Stock builds leave this empty (routes 404).
    pub libraries: Option<Arc<dyn super::libraries::LibraryProvider>>,
    /// Poster cache used by the libraries image route.
    pub images: Option<super::images::ImageCache>,
    /// Optional room event consumer. Stock builds attach none.
    pub room_events: Option<super::events::RoomEventLink>,
}

pub struct SyncplayServer {
    pub port: u16,
    shared: Arc<Shared>,
    accept: JoinHandle<()>,
    heartbeat: JoinHandle<()>,
    http: JoinHandle<()>,
    discovery: Option<JoinHandle<()>>,
}

pub(crate) struct Shared {
    port: u16,
    state: Arc<Mutex<ServerState>>,
    tls: CertStore,
    next_id: AtomicU64,
    notify: ChangeNotify,
    ext: Extensions,
    http: HttpSender,
    voice_rt: Mutex<Option<VoiceRuntime>>,
    /// Last voice enabled/disabled line, so reconcile does not repeat it.
    voice_announced: Mutex<Option<bool>>,
}

/// Words for a failed `bind` of the Syncplay port. Voice uses that same port.
pub fn describe_bind_failure(port: u16, e: &std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::AddrInUse {
        format!(
            "EADDRINUSE: Syncplay port {port} is already in use. Comfyplay Server cannot start this server while another program, including YarmiplayServerTV, is using that port. Stop the other program or pick another port. Voice uses this same port, so there is no extra voice port to open. ({e})"
        )
    } else {
        format!(
            "failed to bind Syncplay port {port}: {e} (kind {:?}). Voice uses this same port; no extra voice port is opened.",
            e.kind()
        )
    }
}

impl Shared {
    fn relay_on(&self, opts: &SyncplayOptions) {
        if let Some(r) = &self.ext.relay {
            r.set_enabled(opts.file_relay && !opts.vanilla_mode);
        }
    }

    /// Hand queued [`Effect`]s to the relay, Jellyfin and Plex.
    fn dispatch(self: &Arc<Self>) {
        if let Some(link) = &self.ext.room_events {
            let events = self.state.lock().take_events();
            for event in events {
                let _ = link.events.send(event);
            }
        }
        let effects = self.state.lock().take_effects();
        for effect in effects {
            match effect {
                Effect::AuthorizeJellyfin { conn, code } => {
                    let shared = self.clone();
                    tokio::spawn(async move { shared.authorize(conn, code).await });
                }
                Effect::InvitePlex {
                    conn,
                    username,
                    syncplay_name,
                } => {
                    let shared = self.clone();
                    tokio::spawn(
                        async move { shared.invite_plex(conn, username, syncplay_name).await },
                    );
                }
                other => {
                    if let Some(r) = &self.ext.relay {
                        r.handle(&other);
                    }
                }
            }
        }
    }

    async fn authorize(&self, conn: ConnId, code: String) {
        let result = match &self.ext.authorize {
            Some(f) => f(code.clone()).await,
            None => Err("Jellyfin sharing is off on this server".into()),
        };
        let reply = match result {
            Ok(()) => json!({ "code": code, "ok": true }),
            Err(e) => {
                debug!(error = %e, "Quick Connect approval failed");
                json!({ "code": code, "ok": false, "error": e })
            }
        };
        self.state.lock().send_ext(conn, "jellyfinAuthorize", reply);
    }

    async fn invite_plex(&self, conn: ConnId, username: String, syncplay_name: String) {
        let result = match &self.ext.plex_invite {
            Some(f) => f(username, syncplay_name).await,
            None => Err("Plex sharing is off on this server".into()),
        };
        let reply = match result {
            Ok(()) => json!({ "ok": true }),
            Err(e) => {
                debug!(error = %e, "Plex invite failed");
                json!({ "ok": false, "error": e })
            }
        };
        self.state.lock().send_ext(conn, "plexInvite", reply);
    }
}

/// How often (in heartbeat seconds) the home addresses are looked up again.
const LAN_REFRESH_TICKS: u64 = 30;

/// The certificate's name and the home addresses, while a certificate is loaded.
fn tls_info(store: &CertStore, lan: &[String]) -> Option<TlsInfo> {
    store.read().as_ref().map(|b| TlsInfo {
        name: b.host.clone(),
        lan: lan.to_vec(),
        lan_name: b
            .names
            .iter()
            .find(|n| !n.eq_ignore_ascii_case(&b.host))
            .cloned(),
    })
}

/// An IPv6 socket that takes IPv4 too, bound but not listening yet.
fn dual_stack_socket(ip: std::net::Ipv6Addr, port: u16) -> std::io::Result<socket2::Socket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let s = Socket::new(Domain::IPV6, Type::STREAM, Some(Protocol::TCP))?;
    s.set_only_v6(false)?;
    #[cfg(unix)]
    s.set_reuse_address(true)?;
    s.bind(&SocketAddr::from((ip, port)).into())?;
    Ok(s)
}

/// Listen on IPv6 and IPv4 at once, so devices with IPv6 reach the PC directly
/// (no NAT); fall back to IPv4 only where IPv6 is unavailable.
pub(crate) fn bind_dual_stack(port: u16) -> std::io::Result<TcpListener> {
    // A test build takes IPv4 loopback on the same kind of socket: see `LISTEN_V4`.
    let ip = if cfg!(test) {
        std::net::Ipv4Addr::LOCALHOST.to_ipv6_mapped()
    } else {
        std::net::Ipv6Addr::UNSPECIFIED
    };
    let v6 = || -> std::io::Result<std::net::TcpListener> {
        let s = dual_stack_socket(ip, port)?;
        s.listen(1024)?;
        s.set_nonblocking(true)?;
        Ok(s.into())
    };
    let std = match v6() {
        Ok(l) => l,
        Err(e) => {
            debug!(error = %e, "IPv6 unavailable, listening on IPv4 only");
            let l = std::net::TcpListener::bind(SocketAddr::from((crate::net::LISTEN_V4, port)))?;
            l.set_nonblocking(true)?;
            l
        }
    };
    TcpListener::from_std(std)
}

impl SyncplayServer {
    pub async fn start(
        port: u16,
        opts: SyncplayOptions,
        tls: CertStore,
        notify: ChangeNotify,
        ext: Extensions,
    ) -> std::io::Result<Self> {
        let listener = match bind_dual_stack(port) {
            Ok(listener) => listener,
            Err(e) => {
                let msg = describe_bind_failure(port, &e);
                error!("{msg}");
                return Err(e);
            }
        };
        let local = listener.local_addr()?;
        let port = local.port();
        let mut lan = crate::net::ip::lan_addresses(port);
        let mut st = ServerState::new(opts.clone());
        st.set_tls(tls_info(&tls, &lan));
        if let Some(store) = ext.devices.clone() {
            let approved = store.clone();
            st.set_admission_hook(Some(super::admission::hook(
                store,
                Arc::new(move |fp| approved.is_approved(fp)),
            )));
        }
        if let Some(lib) = &ext.libraries {
            st.set_libraries(lib.enabled());
        }
        if ext.room_events.is_some() {
            st.set_record_events(true);
        }
        let state = Arc::new(Mutex::new(st));
        if let Some(link) = &ext.room_events {
            (link.attach)(super::events::RoomControl::new(Arc::downgrade(&state)));
        }
        let discovery = match &ext.devices {
            Some(d) => discovery::start(port, &state, d.server_id()).await,
            None => None,
        };
        if let Some(r) = &ext.relay {
            r.attach(Arc::downgrade(&state));
        }
        let sessions: mux::SessionSlot = Arc::default();
        let (http_tx, http) =
            mux::start_http(Arc::downgrade(&state), ext.clone(), local, sessions.clone());
        let shared = Arc::new(Shared {
            port,
            state: state.clone(),
            tls,
            next_id: AtomicU64::new(1),
            notify: notify.clone(),
            ext,
            http: http_tx,
            voice_rt: Mutex::new(None),
            voice_announced: Mutex::new(None),
        });
        shared.relay_on(&opts);
        {
            let weak = Arc::downgrade(&shared);
            let _ = sessions.set(Arc::new(
                move |io: mux::BoxIo, peer: SocketAddr, tls: bool| {
                    let weak = weak.clone();
                    Box::pin(async move {
                        if let Some(shared) = weak.upgrade() {
                            serve_stream(io, peer, tls, shared).await;
                        }
                    })
                },
            ));
        }

        let accept = {
            let shared = shared.clone();
            tokio::spawn(async move {
                let mut conns = tokio::task::JoinSet::new();
                loop {
                    tokio::select! {
                        accepted = listener.accept() => {
                            let Ok((stream, peer)) = accepted else { continue };
                            crate::watchdog::note_accept();
                            // IPv4 clients on the dual-stack socket show up as ::ffff:a.b.c.d.
                            let peer = SocketAddr::new(peer.ip().to_canonical(), peer.port());
                            let _ = stream.set_nodelay(true);
                            let shared = shared.clone();
                            conns.spawn(async move { serve_conn(stream, peer, shared).await });
                        }
                        Some(_) = conns.join_next(), if !conns.is_empty() => {}
                    }
                }
            })
        };

        let heartbeat = {
            let shared = shared.clone();
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(Duration::from_secs(1));
                let mut ticks: u64 = 0;
                loop {
                    tick.tick().await;
                    ticks += 1;
                    if ticks.is_multiple_of(LAN_REFRESH_TICKS) {
                        lan = crate::net::ip::lan_addresses(port);
                    }
                    let tls = tls_info(&shared.tls, &lan);
                    let dropped = {
                        let mut st = shared.state.lock();
                        st.set_tls(tls);
                        st.tick(now_secs())
                    };
                    shared.dispatch();
                    if !dropped.is_empty() {
                        notify();
                    }
                }
            })
        };

        info!(
            port,
            "Syncplay server listening (voice, when enabled, uses this same port; no extra port to open)"
        );
        Ok(Self {
            port,
            shared,
            accept,
            heartbeat,
            http,
            discovery,
        })
    }

    pub fn set_options(&self, opts: SyncplayOptions) {
        self.shared.state.lock().set_options(opts.clone());
        self.shared.relay_on(&opts);
        self.shared.dispatch();
    }

    pub(crate) fn voice_control(&self) -> Arc<Shared> {
        self.shared.clone()
    }

    /// Turn the voice relay on. It does not bind a port of its own.
    pub async fn ensure_voice(&self) {
        self.shared.ensure_voice().await;
    }

    /// Hand an already-bound relay to the server. Tests use an ephemeral port.
    pub fn install_voice(&self, rt: VoiceRuntime) {
        self.shared.install_voice(rt);
    }

    pub fn stop_voice(&self) {
        self.shared.stop_voice();
    }

    /// Push the Voice page limits into the running relay. Clients hear about
    /// advertised changes immediately. Nothing here restarts the process.
    pub fn apply_voice_policy(&self, policy: voice::VoicePolicy) {
        let changed = self
            .shared
            .ext
            .voice
            .lock()
            .as_ref()
            .is_some_and(|hub| hub.set_policy(policy));
        if changed {
            self.shared.state.lock().broadcast_ext_state();
        }
    }

    pub fn voice_occupancy(&self) -> Vec<voice::VoiceRoomCount> {
        self.shared
            .ext
            .voice
            .lock()
            .as_ref()
            .map(|hub| hub.occupancy())
            .unwrap_or_default()
    }

    pub fn voice_relay_up(&self) -> bool {
        self.shared
            .ext
            .voice
            .lock()
            .as_ref()
            .is_some_and(|hub| hub.listening())
    }
}

impl Shared {
    fn announce_voice(&self, enabled: bool) {
        let mut prev = self.voice_announced.lock();
        if *prev == Some(enabled) {
            return;
        }
        *prev = Some(enabled);
        if enabled {
            info!(
                port = self.port,
                "voice relay enabled on Syncplay port {} (no extra port to open)", self.port
            );
        } else {
            info!(
                port = self.port,
                "voice relay disabled on Syncplay port {}; clients are told \"{}\"",
                self.port,
                voice::DISABLED_MESSAGE
            );
        }
    }

    /// Voice frames are multiplexed on the Syncplay connection. Nothing is bound.
    pub(crate) async fn ensure_voice(self: &Arc<Self>) {
        if self.voice_rt.lock().is_none() {
            self.install_voice(VoiceRuntime::start(self.port));
        } else {
            self.state.lock().set_voice_enabled(true);
        }
        self.announce_voice(true);
    }

    pub(crate) fn install_voice(self: &Arc<Self>, rt: VoiceRuntime) {
        *self.ext.voice.lock() = Some(rt.hub.clone());
        {
            let mut st = self.state.lock();
            st.set_voice_enabled(true);
            st.attach_voice(Some(rt.hub.clone()));
        }
        if let Some(old) = self.voice_rt.lock().replace(rt) {
            old.shutdown();
        }
    }

    /// Drop the listeners and every seat.
    pub(crate) fn stop_voice(&self) {
        if let Some(rt) = self.voice_rt.lock().take() {
            rt.shutdown();
        }
        *self.ext.voice.lock() = None;
        let mut st = self.state.lock();
        st.set_voice_enabled(false);
        st.attach_voice(None);
        drop(st);
        self.announce_voice(false);
    }
}

impl SyncplayServer {
    /// What extension sessions are told about the shared Jellyfin.
    pub fn set_jellyfin(&self, share: Option<JellyfinShare>) {
        self.shared.state.lock().set_jellyfin(share);
    }

    /// What extension sessions are told about the shared Plex.
    pub fn set_plex(&self, share: Option<PlexShare>) {
        self.shared.state.lock().set_plex(share);
    }

    /// Disconnect every login that used this device key.
    pub fn kick_device(&self, fingerprint: &str) {
        let kicked = self.shared.state.lock().kick_device(fingerprint);
        self.shared.dispatch();
        if kicked > 0 {
            (self.shared.notify)();
        }
    }

    pub fn user_count(&self) -> usize {
        self.shared.state.lock().user_count()
    }

    pub fn rooms(&self) -> Vec<RoomInfo> {
        self.shared.state.lock().rooms()
    }

    pub fn stop(self) {
        self.abort_tasks();
        self.shared.state.lock().close_all();
        info!(port = self.port, "Syncplay server stopped");
    }

    fn abort_tasks(&self) {
        self.accept.abort();
        self.heartbeat.abort();
        self.http.abort();
        if let Some(d) = &self.discovery {
            d.abort();
        }
        if let Some(r) = &self.shared.ext.relay {
            r.detach();
        }
        if let Some(rt) = self.shared.voice_rt.lock().take() {
            rt.shutdown();
        }
    }
}

impl Drop for SyncplayServer {
    fn drop(&mut self) {
        self.abort_tasks();
    }
}

/// Read one JSON line. A voice frame here is an error: the caller wanted Syncplay JSON
/// (the handshake, or a client that has not opted into multiplexed voice).
async fn read_line<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    buf: &mut Vec<u8>,
) -> std::io::Result<Option<Value>> {
    let _ = buf;
    match voice::read_record(reader).await? {
        None => Ok(None),
        Some(voice::Record::Voice(_)) => {
            debug!("voice relay received a frame where a Syncplay JSON message was required");
            Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "voice frame is not a Syncplay JSON message",
            ))
        }
        Some(voice::Record::Line(text)) => match serde_json::from_str::<Value>(&text) {
            Ok(v) if v.is_object() => Ok(Some(v)),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "not a JSON object",
            )),
        },
    }
}

fn relay_voice(shared: &Shared, id: ConnId, tx: &UnboundedSender<Out>, packet: &[u8]) {
    let Some(hub) = shared.ext.voice.lock().clone() else {
        // One line per frame: a client that keeps sending would fill the log.
        debug!(
            "voice relay received a frame but voice is disabled ({})",
            voice::DISABLED_MESSAGE
        );
        return;
    };
    hub.attach_mux(id, super::room::voice_mux_send(tx.clone()), true);
    hub.ingest_connection(id, packet);
}

/// What the first byte says, unless vanilla mode keeps the port Syncplay-only.
async fn sniff_http(stream: TcpStream, peer: SocketAddr, shared: &Shared) -> Option<TcpStream> {
    let _sniff = crate::watchdog::InFlight::enter(&crate::watchdog::SNIFF);
    if shared.state.lock().vanilla() {
        return Some(stream);
    }
    let mut first = [0u8; 1];
    match tokio::time::timeout(Duration::from_secs(15), stream.peek(&mut first)).await {
        Ok(Ok(1)) => {}
        _ => return None,
    }
    match mux::sniff(first[0]) {
        Sniff::Syncplay => Some(stream),
        Sniff::Http => {
            // The browser's Syncplay session is a WebSocket on this same socket, so it
            // gets the same small send buffer. Other HTTP (the file relay, Jellyfin,
            // Plex) keeps the large buffer a video stream needs.
            let mut head = [0u8; 160];
            if let Ok(n) = stream.peek(&mut head).await {
                if is_syncplay_ws(&head[..n]) {
                    cap_syncplay_send_buffer(&stream, peer);
                }
            }
            let _handoff = crate::watchdog::InFlight::enter(&crate::watchdog::HANDOFF);
            let meta = ConnMeta { peer, tls: false };
            let _ = shared.http.send((Box::new(stream), meta)).await;
            None
        }
        Sniff::Tls => {
            let bundle = shared.tls.read().clone()?;
            let mut config = (*bundle.config).clone();
            config.alpn_protocols = vec![b"http/1.1".to_vec()];
            let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
            crate::watchdog::note_handshake();
            match tokio::time::timeout(Duration::from_secs(15), acceptor.accept(stream)).await {
                Ok(Ok(tls)) => hand_https(tls, peer, shared).await,
                Ok(Err(e)) => debug!(%peer, error = %e, "HTTPS handshake failed"),
                Err(_) => debug!(%peer, "HTTPS handshake timed out"),
            }
            None
        }
    }
}

fn cap_syncplay_send_buffer(stream: &TcpStream, peer: SocketAddr) {
    if let Err(e) = socket2::SockRef::from(stream).set_send_buffer_size(SYNCPLAY_SEND_BUFFER) {
        debug!(%peer, error = %e, "could not size the Syncplay send buffer");
    }
}

fn is_syncplay_ws(head: &[u8]) -> bool {
    const WS: &[u8] = b"/yarmiplay/ws";
    head.windows(WS.len()).any(|w| w == WS)
}

/// HTTPS on this port hides the request until the handshake. Read the start
/// of it, cap the send buffer when it is the Syncplay WebSocket (a browser's
/// voice would otherwise queue behind megabytes of autotuned buffer), and put
/// those bytes back so axum still sees the whole request. Jellyfin and the
/// file relay keep the large buffer a video stream needs.
async fn hand_https(
    mut tls: tokio_rustls::server::TlsStream<TcpStream>,
    peer: SocketAddr,
    shared: &Shared,
) {
    let mut head = [0u8; 160];
    let n = match tokio::time::timeout(Duration::from_secs(15), tls.read(&mut head)).await {
        Ok(Ok(n)) if n > 0 => n,
        Ok(Ok(_)) => {
            debug!(%peer, "HTTPS closed before a request");
            return;
        }
        Ok(Err(e)) => {
            debug!(%peer, error = %e, "HTTPS request read failed");
            return;
        }
        Err(_) => {
            debug!(%peer, "HTTPS request timed out");
            return;
        }
    };
    if is_syncplay_ws(&head[..n]) {
        cap_syncplay_send_buffer(tls.get_ref().0, peer);
    }
    let io = Prefixed {
        prefix: head[..n].to_vec(),
        pos: 0,
        inner: tls,
    };
    let _handoff = crate::watchdog::InFlight::enter(&crate::watchdog::HANDOFF);
    let meta = ConnMeta { peer, tls: true };
    let _ = shared.http.send((Box::new(io), meta)).await;
}

/// Bytes already taken off a stream, played back before whatever follows.
struct Prefixed<S> {
    prefix: Vec<u8>,
    pos: usize,
    inner: S,
}

impl<S: AsyncRead + Unpin> AsyncRead for Prefixed<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        if this.pos < this.prefix.len() {
            let n = (this.prefix.len() - this.pos).min(buf.remaining());
            buf.put_slice(&this.prefix[this.pos..this.pos + n]);
            this.pos += n;
            if this.pos == this.prefix.len() {
                this.prefix.clear();
                this.pos = 0;
            }
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut this.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Prefixed<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.get_mut().inner).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}

async fn serve_conn(stream: TcpStream, peer: SocketAddr, shared: Arc<Shared>) {
    let Some(stream) = sniff_http(stream, peer, &shared).await else {
        return;
    };
    cap_syncplay_send_buffer(&stream, peer);
    let id = shared.next_id.fetch_add(1, Ordering::Relaxed);
    debug!(%peer, id, "Syncplay connection");
    let mut reader = BufReader::new(stream);
    let mut buf = Vec::new();
    let first = match tokio::time::timeout(LOGIN_TIMEOUT, read_line(&mut reader, &mut buf)).await {
        Ok(Ok(Some(v))) => v,
        _ => return,
    };

    // STARTTLS is only offered as the very first message, before Hello.
    if first.get("TLS").is_some() {
        let bundle = shared.tls.read().clone();
        let Some(bundle) = bundle else {
            if reader
                .get_mut()
                .write_all(line(&json!({ "TLS": { "startTLS": "false" } })).as_bytes())
                .await
                .is_err()
            {
                return;
            }
            return run_session(reader, None, id, peer, false, shared).await;
        };
        if reader
            .get_mut()
            .write_all(line(&json!({ "TLS": { "startTLS": "true" } })).as_bytes())
            .await
            .is_err()
        {
            return;
        }
        if !reader.buffer().is_empty() {
            warn!(%peer, "client sent data before the TLS handshake; dropping");
            return;
        }
        let tcp = reader.into_inner();
        let acceptor = tokio_rustls::TlsAcceptor::from(bundle.config.clone());
        match tokio::time::timeout(std::time::Duration::from_secs(15), acceptor.accept(tcp)).await {
            Ok(Ok(tls)) => {
                debug!(%peer, "Syncplay TLS established");
                run_session(BufReader::new(tls), None, id, peer, true, shared).await
            }
            Ok(Err(e)) => debug!(%peer, error = %e, "Syncplay TLS handshake failed"),
            Err(_) => debug!(%peer, "Syncplay TLS handshake timed out"),
        }
        return;
    }
    run_session(reader, Some(first), id, peer, false, shared).await
}

/// A Syncplay session over any stream, e.g. the browser client's WebSocket
/// (no STARTTLS there: a `TLS` line is answered with `startTLS: false`).
async fn serve_stream(io: mux::BoxIo, peer: SocketAddr, tls: bool, shared: Arc<Shared>) {
    let id = shared.next_id.fetch_add(1, Ordering::Relaxed);
    debug!(%peer, id, tls, "Syncplay WebSocket connection");
    run_session(BufReader::new(io), None, id, peer, tls, shared).await
}

async fn run_session<S>(
    reader: BufReader<S>,
    mut pending: Option<Value>,
    id: ConnId,
    peer: SocketAddr,
    tls: bool,
    shared: Arc<Shared>,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let _session = crate::watchdog::InFlight::enter(&crate::watchdog::SESSION);
    let (tx, rx) = unbounded_channel::<Out>();
    let stream = reader;
    let (rd, wr) = tokio::io::split(stream);
    let mut reader = BufReader::new(rd);

    let mut writer = tokio::spawn(write_loop(wr, rx, peer));
    let mut writer_done = false;

    let drop_with_error = |message: &str| {
        let _ = tx.send(Out::Line(line(&json!({ "Error": { "message": message } }))));
        let _ = tx.send(Out::Close);
    };

    let mut buf = Vec::new();
    let mut logged = false;
    let mut pre_login_tls: u8 = 0;
    let login_deadline = tokio::time::Instant::now() + LOGIN_TIMEOUT;
    loop {
        let message = if let Some(m) = pending.take() {
            m
        } else {
            // The writer ends on Close (a timeout, a kick) or a dead socket: so does the session.
            let record = tokio::select! {
                record = voice::read_record(&mut reader) => record,
                _ = tokio::time::sleep_until(login_deadline), if !logged => {
                    debug!(%peer, "Syncplay connection timed out before Hello");
                    break;
                }
                _ = &mut writer, if !writer_done => {
                    writer_done = true;
                    break;
                }
            };
            match record {
                Ok(None) => break,
                Ok(Some(voice::Record::Voice(pkt))) => {
                    if !logged {
                        debug!(
                            %peer,
                            "voice relay received a frame before login on the Syncplay connection"
                        );
                        continue;
                    }
                    relay_voice(&shared, id, &tx, &pkt);
                    continue;
                }
                Ok(Some(voice::Record::Line(text))) => match serde_json::from_str::<Value>(&text) {
                    Ok(v) if v.is_object() => v,
                    _ => {
                        error!(%peer, "Syncplay connection sent a line that is not a JSON object");
                        break;
                    }
                },
                Err(e) => {
                    if e.kind() == std::io::ErrorKind::InvalidData {
                        error!(%peer, error = %e, "voice relay error on the Syncplay connection");
                    } else {
                        debug!(%peer, error = %e, "Syncplay connection error");
                    }
                    break;
                }
            }
        };
        let Some(obj) = message.as_object() else {
            continue;
        };

        if !logged {
            if obj.contains_key("TLS") {
                pre_login_tls = pre_login_tls.saturating_add(1);
                if pre_login_tls > 2 {
                    break;
                }
                let _ = tx.send(Out::Line(line(&json!({ "TLS": { "startTLS": "false" } }))));
                continue;
            }
            let Some(hello) = obj.get("Hello") else {
                drop_with_error("You must be known to server before sending this command");
                break;
            };
            let devices = shared.ext.devices.clone();
            let access = shared.state.lock().check_access(hello, devices.is_some());
            let device = match (access, &devices) {
                (Access::Admit, _) => None,
                (Access::Reject(msg), _) => {
                    debug!(%peer, error = %msg, "Syncplay Hello rejected");
                    drop_with_error(&msg);
                    break;
                }
                (Access::Challenge(mode), Some(store)) => {
                    let shake = Handshake {
                        tx: &tx,
                        store,
                        hello,
                        mode,
                        peer,
                        shared: &shared,
                    };
                    match shake.run(&mut reader, &mut buf).await {
                        Some(device) => device,
                        None => break,
                    }
                }
                (Access::Challenge(_), None) => {
                    drop_with_error(AUTH_FAILED);
                    break;
                }
            };
            let result = {
                let device_approved = device
                    .as_deref()
                    .is_some_and(|fp| devices.as_ref().is_some_and(|s| s.is_approved(fp)));
                let mut state = shared.state.lock();
                match state.verify_post_handshake(hello, device_approved) {
                    Ok(()) => state.login(id, hello, tx.clone(), now_secs(), device.clone()),
                    Err(msg) => Err(msg),
                }
            };
            match result {
                Ok(()) => {
                    logged = true;
                    if let (Some(fp), Some(store)) = (&device, &devices) {
                        let name = hello.get("username").and_then(Value::as_str).unwrap_or("");
                        store.seen(fp, name.trim());
                    }
                    debug!(%peer, tls, device = ?device, "Syncplay client logged in");
                    shared.dispatch();
                    (shared.notify)();
                    let rest: Map<String, Value> = obj
                        .iter()
                        .filter(|(k, _)| k.as_str() != "Hello")
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect();
                    if !rest.is_empty() {
                        let keep = shared.state.lock().handle_message(id, &rest, now_secs());
                        shared.dispatch();
                        if !keep {
                            break;
                        }
                    }
                }
                Err(msg) => {
                    debug!(%peer, error = %msg, "Syncplay Hello rejected");
                    drop_with_error(&msg);
                    break;
                }
            }
            continue;
        }

        if obj.contains_key("TLS") {
            let _ = tx.send(Out::Line(line(&json!({ "TLS": { "startTLS": "false" } }))));
        }
        let (keep, rooms_changed) = {
            let mut state = shared.state.lock();
            let before = state.rooms();
            let keep = state.handle_message(id, obj, now_secs());
            (keep, keep && state.rooms() != before)
        };
        shared.dispatch();
        if rooms_changed {
            (shared.notify)();
        }
        if !keep {
            break;
        }
    }

    let was_logged = shared.state.lock().is_logged(id);
    shared.state.lock().remove(id);
    shared.dispatch();
    if was_logged {
        (shared.notify)();
    }
    drop(tx);
    if !writer_done
        && tokio::time::timeout(Duration::from_secs(5), &mut writer)
            .await
            .is_err()
    {
        writer.abort();
    }
}

/// The only task that writes to a Syncplay connection. Waiting lines go first,
/// in order and flushed together, so pause, play and seek never queue behind
/// audio. Voice fills the gaps and is dropped once it is too late to play.
async fn write_loop<W: AsyncWrite + Unpin>(
    mut wr: W,
    mut rx: UnboundedReceiver<Out>,
    peer: SocketAddr,
) {
    let mut lines = String::new();
    let mut voice = voice::VoiceQueue::default();
    let mut closing = false;
    let mut dropped: u64 = 0;
    loop {
        if !closing && lines.is_empty() && voice.is_empty() {
            match rx.recv().await {
                Some(out) => queue(out, &mut lines, &mut voice, &mut closing),
                None => break,
            }
        }
        while !closing {
            let Ok(out) = rx.try_recv() else { break };
            queue(out, &mut lines, &mut voice, &mut closing);
            if lines.len() > MAX_QUEUED_LINES_BYTES {
                warn!(%peer, "Syncplay client outbound queue exceeded limit; closing the connection");
                lines.clear();
                closing = true;
                break;
            }
        }
        let bytes = if !lines.is_empty() {
            std::mem::take(&mut lines).into_bytes()
        } else if closing {
            break;
        } else if let Some(packet) = voice.pop(std::time::Instant::now()) {
            let Some(frame) = voice::encode_frame(&packet) else {
                continue;
            };
            frame
        } else {
            // Every waiting frame was too old to play. Say so, then wait for more.
            let late = voice.take_dropped();
            if late > 0 && dropped == 0 {
                warn!(
                    %peer,
                    "voice relay is dropping late audio: this client's connection can't keep up"
                );
            }
            dropped += late;
            continue;
        };
        let late = voice.take_dropped();
        if late > 0 && dropped == 0 {
            warn!(
                %peer,
                "voice relay is dropping late audio: this client's connection can't keep up"
            );
        }
        dropped += late;
        let sent = tokio::time::timeout(WRITE_STALL, async {
            wr.write_all(&bytes).await?;
            wr.flush().await
        })
        .await;
        match sent {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                debug!(%peer, error = %e, "Syncplay connection write failed");
                break;
            }
            Err(_) => {
                warn!(%peer, "Syncplay client stopped reading for {WRITE_STALL:?}; closing the connection");
                break;
            }
        }
    }
    if dropped > 0 {
        info!(%peer, dropped, "voice frames dropped for a client that couldn't keep up");
    }
    let _ = tokio::time::timeout(Duration::from_secs(2), wr.shutdown()).await;
}

fn queue(out: Out, lines: &mut String, voice: &mut voice::VoiceQueue, closing: &mut bool) {
    match out {
        Out::Line(l) => lines.push_str(&l),
        Out::Voice(queued, packet) => voice.push(queued, packet),
        Out::Close => *closing = true,
    }
}

/// The device challenge a YarmiplayTV client goes through before its Hello
/// is answered (`password` and `approved` access).
struct Handshake<'a> {
    tx: &'a UnboundedSender<Out>,
    store: &'a DeviceStore,
    hello: &'a Value,
    mode: SyncplayAccess,
    peer: SocketAddr,
    shared: &'a Shared,
}

impl Handshake<'_> {
    fn send(&self, value: Value) {
        let _ = self.tx.send(Out::Line(line(&value)));
    }

    fn status(&self, state: &str, fingerprint: &str) {
        self.send(
            json!({ "Yarmiplay": { "status": { "state": state, "fingerprint": fingerprint } } }),
        );
    }

    fn fail(&self, message: &str) {
        debug!(peer = %self.peer, error = message, "Syncplay device not admitted");
        self.send(json!({ "Error": { "message": message } }));
        let _ = self.tx.send(Out::Close);
    }

    /// `Some(device)` to log in (`None` inside: admitted by password without
    /// an approved key); `None` when the connection is done.
    async fn run<R: AsyncRead + Unpin>(
        &self,
        reader: &mut BufReader<R>,
        buf: &mut Vec<u8>,
    ) -> Option<Option<String>> {
        let server_id = self.store.server_id();
        let nonce = devices::new_nonce();
        self.send(json!({ "Yarmiplay": { "challenge": {
            "protocol": ext::PROTOCOL,
            "serverId": server_id,
            "nonce": nonce,
            "access": self.mode.as_str(),
        } } }));
        let auth = match tokio::time::timeout(AUTH_TIMEOUT, read_line(reader, buf)).await {
            Ok(Ok(Some(m))) => m.get("Yarmiplay").and_then(|y| y.get("auth")).cloned(),
            Ok(_) => return None,
            Err(_) => {
                self.fail("Device authentication timed out");
                return None;
            }
        };
        let Some(auth) = auth else {
            self.fail(AUTH_FAILED);
            return None;
        };
        let field = |k: &str| auth.get(k).and_then(Value::as_str).unwrap_or("");
        let Some(fp) = devices::verify(field("publicKey"), field("signature"), &server_id, &nonce)
        else {
            self.fail(AUTH_FAILED);
            return None;
        };
        if self.store.is_approved(&fp) {
            self.status("approved", &fp);
            return Some(Some(fp));
        }
        let request = auth
            .get("requestAccess")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let (current_mode, password, auto_approve) = {
            let state = self.shared.state.lock();
            (
                state.access_mode(),
                state.password_ok(self.hello),
                state.auto_approve_password(),
            )
        };
        match current_mode {
            SyncplayAccess::Open => return Some(None),
            SyncplayAccess::PasswordOnly => match password {
                Ok(()) => return Some(None),
                Err(e) => {
                    self.fail(&e);
                    return None;
                }
            },
            SyncplayAccess::Password => match password {
                Ok(()) if auto_approve => {
                    let username = self
                        .hello
                        .get("username")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    match self.store.remember(
                        &fp,
                        field("publicKey"),
                        field("deviceName"),
                        username,
                    ) {
                        Ok(()) => {
                            info!(
                                fingerprint = %fp,
                                "approved a Syncplay device that joined with the password"
                            );
                            self.status("approved", &fp);
                            (self.shared.notify)();
                            return Some(Some(fp));
                        }
                        Err(e) => {
                            warn!(
                                error = %e,
                                "could not save the device that joined with the password"
                            );
                            return Some(None);
                        }
                    }
                }
                Ok(()) => return Some(None),
                Err(e) if !request => {
                    self.fail(&e);
                    return None;
                }
                Err(_) => {}
            },
            SyncplayAccess::Approved => {
                if !request {
                    self.status("required", &fp);
                    self.fail("This device isn't approved on this server");
                    return None;
                }
            }
        }

        let username = self
            .hello
            .get("username")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let ip = self.peer.ip().to_canonical().to_string();
        let mut decision =
            match self
                .store
                .request(&fp, field("publicKey"), field("deviceName"), username, &ip)
            {
                Ok(rx) => rx,
                Err(e) => {
                    self.fail(&e);
                    return None;
                }
            };
        let room = self
            .hello
            .get("room")
            .and_then(|r| r.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        self.store.set_pending_room(&fp, room.clone());
        if let Some(room) = room.as_deref() {
            if let Some(label) = super::admission::label_for(self.store, &fp, room) {
                let max = self.shared.state.lock().max_chat_len();
                let lines = super::admission::join_notice(&label, max);
                let posted = {
                    let mut st = self.shared.state.lock();
                    lines.iter().all(|line| {
                        st.inject_chat(room, super::events::SERVER_SPEAKER, line)
                    })
                };
                if posted {
                    self.store.mark_announced(&fp);
                }
            }
        }
        struct PendingGuard<'a> {
            store: &'a DeviceStore,
            fp: String,
            notify: &'a ChangeNotify,
        }
        impl Drop for PendingGuard<'_> {
            fn drop(&mut self) {
                self.store.disconnected(&self.fp);
                (self.notify)();
            }
        }
        let _pending_guard = PendingGuard {
            store: self.store,
            fp: fp.clone(),
            notify: &self.shared.notify,
        };
        info!(fingerprint = %fp, "Syncplay device is waiting for approval");
        self.status("pending", &fp);
        (self.shared.notify)();

        let deadline = tokio::time::sleep(PENDING_LIMIT);
        tokio::pin!(deadline);
        let start = tokio::time::Instant::now() + PENDING_KEEPALIVE;
        let mut keepalive = tokio::time::interval_at(start, PENDING_KEEPALIVE);
        buf.clear();
        let outcome = loop {
            tokio::select! {
                changed = decision.changed() => match changed.map(|_| *decision.borrow_and_update()) {
                    Ok(Decision::Waiting) => {}
                    Ok(Decision::Approved) => {
                        self.status("approved", &fp);
                        break Some(Some(fp.clone()));
                    }
                    Ok(Decision::Denied) => {
                        self.status("denied", &fp);
                        self.fail("The host denied this device");
                        break None;
                    }
                    Err(_) => {
                        self.status("expired", &fp);
                        self.fail("The request is no longer waiting; try again");
                        break None;
                    }
                },
                _ = keepalive.tick() => self.status("pending", &fp),
                line = drain_pending_line(reader, buf) => match line {
                    Ok(true) => {}
                    _ => break None,
                },
                _ = &mut deadline => {
                    self.status("expired", &fp);
                    self.fail("Nobody approved this device in time");
                    break None;
                }
            }
        };
        drop(_pending_guard);
        outcome
    }
}

/// Cancel-safe reader used while a client is waiting for device approval:
/// accumulates partial bytes in `acc` outside `tokio::select!` so keepalive
/// ticks or approval notifications never lose already-read bytes.
async fn drain_pending_line<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    acc: &mut Vec<u8>,
) -> std::io::Result<bool> {
    loop {
        let chunk = reader.fill_buf().await?;
        if chunk.is_empty() {
            return Ok(false);
        }
        if let Some(nl) = chunk.iter().position(|&b| b == b'\n') {
            let take = nl + 1;
            if acc.len().saturating_add(take) > super::protocol::MAX_LINE_LENGTH {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "line too long",
                ));
            }
            reader.consume(take);
            acc.clear();
            return Ok(true);
        }
        let take = chunk.len();
        if acc.len().saturating_add(take) > super::protocol::MAX_LINE_LENGTH {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "line too long",
            ));
        }
        acc.extend_from_slice(chunk);
        reader.consume(take);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    #[test]
    fn bind_failure_names_eaddrinuse_and_the_syncplay_port() {
        let e = std::io::Error::new(std::io::ErrorKind::AddrInUse, "address already in use");
        let msg = describe_bind_failure(8999, &e);
        assert!(msg.contains("EADDRINUSE"));
        assert!(msg.contains("8999"));
        assert!(msg.contains("no extra voice port"));
        let other = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied");
        let msg = describe_bind_failure(8999, &other);
        assert!(msg.contains("PermissionDenied"));
        assert!(msg.contains("no extra voice port"));
    }

    #[test]
    fn occupied_syncplay_port_is_reported_without_panicking() {
        let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = held.local_addr().unwrap().port();
        let err = bind_dual_stack(port).expect_err("the held port must fail");
        assert_eq!(err.kind(), std::io::ErrorKind::AddrInUse);
        let msg = describe_bind_failure(port, &err);
        assert!(msg.contains("already in use"));
        assert!(msg.contains("YarmiplayServerTV"));
        assert!(msg.contains(&port.to_string()));
    }

    async fn read_msg<R: AsyncRead + Unpin>(r: &mut BufReader<R>) -> Value {
        let mut buf = Vec::new();
        tokio::time::timeout(std::time::Duration::from_secs(5), read_line(r, &mut buf))
            .await
            .expect("timeout")
            .unwrap()
            .expect("eof")
    }

    async fn read_until_key<R: AsyncRead + Unpin>(r: &mut BufReader<R>, key: &str) -> Value {
        loop {
            let m = read_msg(r).await;
            if m.get(key).is_some() {
                return m;
            }
        }
    }

    fn hello(name: &str) -> String {
        line(
            &json!({ "Hello": { "username": name, "room": { "name": "lobby" }, "version": "1.2.255", "realversion": "1.7.4" } }),
        )
    }

    #[tokio::test]
    async fn two_clients_over_tcp() {
        let server = SyncplayServer::start(
            0,
            SyncplayOptions::default(),
            Arc::default(),
            Arc::new(|| {}),
            Extensions::default(),
        )
        .await
        .unwrap();
        let port = server.port;

        let mut a = BufReader::new(TcpStream::connect(("127.0.0.1", port)).await.unwrap());
        a.get_mut()
            .write_all(hello("alice").as_bytes())
            .await
            .unwrap();
        assert_eq!(
            read_until_key(&mut a, "Hello").await["Hello"]["username"],
            "alice"
        );

        let mut b = BufReader::new(TcpStream::connect(("127.0.0.1", port)).await.unwrap());
        b.get_mut()
            .write_all(hello("bob").as_bytes())
            .await
            .unwrap();
        read_until_key(&mut b, "Hello").await;

        let joined = read_until_key(&mut a, "Set").await;
        assert!(joined["Set"]["user"]["bob"]["event"]["joined"]
            .as_bool()
            .unwrap());
        assert_eq!(server.user_count(), 2);

        b.get_mut()
            .write_all(line(&json!({ "Chat": "hi" })).as_bytes())
            .await
            .unwrap();
        let chat = read_until_key(&mut a, "Chat").await;
        assert_eq!(chat["Chat"]["username"], "bob");

        // Heartbeat State arrives within about a second.
        let st = read_until_key(&mut a, "State").await;
        assert!(st["State"]["ping"]["latencyCalculation"].as_f64().is_some());

        drop(b);
        let left = loop {
            let m = read_until_key(&mut a, "Set").await;
            if m["Set"]["user"]["bob"]["event"]["left"].as_bool() == Some(true) {
                break m;
            }
        };
        assert!(left.is_object());
        server.stop();
    }

    #[tokio::test]
    async fn starttls_refused_without_certificate_then_plain_works() {
        let server = SyncplayServer::start(
            0,
            SyncplayOptions::default(),
            Arc::default(),
            Arc::new(|| {}),
            Extensions::default(),
        )
        .await
        .unwrap();
        let mut a = BufReader::new(
            TcpStream::connect(("127.0.0.1", server.port))
                .await
                .unwrap(),
        );
        a.get_mut()
            .write_all(line(&json!({ "TLS": { "startTLS": "send" } })).as_bytes())
            .await
            .unwrap();
        assert_eq!(read_msg(&mut a).await["TLS"]["startTLS"], "false");
        a.get_mut()
            .write_all(hello("alice").as_bytes())
            .await
            .unwrap();
        read_until_key(&mut a, "Hello").await;
        server.stop();
    }

    #[tokio::test]
    async fn starttls_with_certificate() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let params = rcgen::CertificateParams::new(vec!["localhost".into()]).unwrap();
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        let config = crate::tls::server_config(&cert.pem(), &key.serialize_pem()).unwrap();
        let store: CertStore = Arc::new(parking_lot::RwLock::new(Some(Arc::new(
            crate::tls::CertBundle {
                host: "localhost".into(),
                names: vec!["localhost".into()],
                cert_pem: cert.pem(),
                key_pem: key.serialize_pem(),
                not_before: 0,
                not_after: i64::MAX,
                staging: true,
                fingerprint: String::new(),
                config,
            },
        ))));
        let server = SyncplayServer::start(
            0,
            SyncplayOptions::default(),
            store,
            Arc::new(|| {}),
            Extensions::default(),
        )
        .await
        .unwrap();

        let mut tcp = TcpStream::connect(("127.0.0.1", server.port))
            .await
            .unwrap();
        tcp.write_all(line(&json!({ "TLS": { "startTLS": "send" } })).as_bytes())
            .await
            .unwrap();
        let mut reply = Vec::new();
        loop {
            let mut byte = [0u8; 1];
            tcp.read_exact(&mut byte).await.unwrap();
            reply.push(byte[0]);
            if byte[0] == b'\n' {
                break;
            }
        }
        assert!(String::from_utf8_lossy(&reply).contains("\"true\""));

        let mut roots = rustls::RootCertStore::empty();
        roots.add(cert.der().clone()).unwrap();
        let client = rustls::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let connector = tokio_rustls::TlsConnector::from(Arc::new(client));
        let tls = connector
            .connect(
                rustls::pki_types::ServerName::try_from("localhost").unwrap(),
                tcp,
            )
            .await
            .expect("TLS handshake");
        let mut tls = BufReader::new(tls);
        tls.get_mut()
            .write_all(hello("secure").as_bytes())
            .await
            .unwrap();
        assert_eq!(
            read_until_key(&mut tls, "Hello").await["Hello"]["username"],
            "secure"
        );
        server.stop();
    }

    #[tokio::test]
    async fn non_hello_before_login_is_rejected() {
        let server = SyncplayServer::start(
            0,
            SyncplayOptions::default(),
            Arc::default(),
            Arc::new(|| {}),
            Extensions::default(),
        )
        .await
        .unwrap();
        let mut a = BufReader::new(
            TcpStream::connect(("127.0.0.1", server.port))
                .await
                .unwrap(),
        );
        a.get_mut()
            .write_all(line(&json!({ "List": null })).as_bytes())
            .await
            .unwrap();
        assert!(read_msg(&mut a).await["Error"]["message"]
            .as_str()
            .unwrap()
            .contains("known"));
        server.stop();
    }

    use crate::syncplay::devices::testkey::DeviceKey;
    use crate::syncplay::protocol::md5_hex;
    use crate::syncplay::room::APPROVED_ONLY;

    type Conn = BufReader<TcpStream>;

    async fn start_with(
        access: SyncplayAccess,
        vanilla_mode: bool,
        store: &Arc<DeviceStore>,
    ) -> SyncplayServer {
        let opts = SyncplayOptions {
            access,
            password: if access.uses_password() {
                "pw".into()
            } else {
                String::new()
            },
            vanilla_mode,
            ..SyncplayOptions::default()
        };
        let ext = Extensions {
            devices: Some(store.clone()),
            ..Extensions::default()
        };
        SyncplayServer::start(0, opts, Arc::default(), Arc::new(|| {}), ext)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn listens_on_ipv4_and_ipv6() {
        let store = Arc::new(DeviceStore::in_memory());
        let server = start_with(SyncplayAccess::Open, false, &store).await;
        assert!(TcpStream::connect(("127.0.0.1", server.port)).await.is_ok());
        server.stop();
        // Hosts without IPv6 fall back to IPv4 only.
        if std::net::TcpListener::bind("[::1]:0").is_ok() {
            // The app's own address. Not listening, so Windows Firewall doesn't ask.
            let all = dual_stack_socket(std::net::Ipv6Addr::UNSPECIFIED, 0).unwrap();
            assert!(!all.only_v6().unwrap(), "takes IPv4 as well");
            let v6 = dual_stack_socket(std::net::Ipv6Addr::LOCALHOST, 0).unwrap();
            v6.listen(1).unwrap();
            let addr = v6.local_addr().unwrap().as_socket().unwrap();
            assert!(TcpStream::connect(addr).await.is_ok());
        }
    }

    async fn connect(server: &SyncplayServer) -> Conn {
        BufReader::new(
            TcpStream::connect(("127.0.0.1", server.port))
                .await
                .unwrap(),
        )
    }

    async fn send(c: &mut Conn, v: Value) {
        c.get_mut().write_all(line(&v).as_bytes()).await.unwrap();
    }

    /// The next message, or `None` once the server closed the connection.
    async fn next(c: &mut Conn) -> Option<Value> {
        let mut buf = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), read_line(c, &mut buf))
            .await
            .expect("timeout")
            .ok()
            .flatten()
    }

    /// Every message until the connection closes.
    async fn rest(c: &mut Conn) -> Vec<Value> {
        let mut out = Vec::new();
        while let Some(m) = next(c).await {
            out.push(m);
        }
        out
    }

    fn hello_with(name: &str, ext: bool, password: Option<&str>) -> Value {
        let mut h = json!({ "username": name, "room": { "name": "lobby" }, "version": "1.2.255",
            "realversion": "1.7.4", "features": { "sharedPlaylists": true, "chat": true } });
        if ext {
            h["features"]["yarmiplay"] =
                json!({ "protocol": 1, "client": "YarmiplayTV", "version": "2.0.0" });
        }
        if let Some(p) = password {
            h["password"] = json!(md5_hex(p));
        }
        json!({ "Hello": h })
    }

    /// Answer the device challenge with `key`.
    async fn answer(c: &mut Conn, key: &DeviceKey, request_access: bool, access: &str) {
        let m = next(c).await.unwrap();
        let ch = &m["Yarmiplay"]["challenge"];
        assert_eq!(ch["protocol"], 1);
        assert_eq!(ch["access"], access);
        let sig = key.sign(
            ch["serverId"].as_str().unwrap(),
            ch["nonce"].as_str().unwrap(),
        );
        send(
            c,
            json!({ "Yarmiplay": { "auth": {
            "publicKey": key.public_key(), "signature": sig,
            "deviceName": "Test device", "requestAccess": request_access,
        } } }),
        )
        .await;
    }

    async fn expect_status(c: &mut Conn, state: &str, key: &DeviceKey) {
        let m = next(c).await.unwrap();
        assert_eq!(m["Yarmiplay"]["status"]["state"], state, "{m}");
        assert_eq!(m["Yarmiplay"]["status"]["fingerprint"], key.fingerprint());
    }

    fn approve(store: &DeviceStore, key: &DeviceKey) {
        store
            .request(
                &key.fingerprint(),
                &key.public_key(),
                "Phone",
                "ana",
                "10.0.0.9",
            )
            .unwrap();
        store.approve(&key.fingerprint()).unwrap();
    }

    fn error_of(msgs: &[Value]) -> String {
        msgs.iter()
            .find_map(|m| m["Error"]["message"].as_str())
            .unwrap_or_default()
            .to_string()
    }

    #[tokio::test]
    async fn approved_devices_skip_the_password() {
        let store = Arc::new(DeviceStore::in_memory());
        let key = DeviceKey::new();
        approve(&store, &key);
        let server = start_with(SyncplayAccess::Password, false, &store).await;

        let mut c = connect(&server).await;
        send(&mut c, hello_with("ana", true, None)).await;
        answer(&mut c, &key, false, "password").await;
        expect_status(&mut c, "approved", &key).await;
        let h = read_until_key(&mut c, "Hello").await;
        assert_eq!(h["Hello"]["features"]["yarmiplay"]["device"], "approved");
        assert_eq!(h["Hello"]["features"]["yarmiplay"]["access"], "password");
        assert_eq!(store.status().approved[0].last_username, "ana");

        // An unknown key still needs the password...
        let other = DeviceKey::new();
        let mut c = connect(&server).await;
        send(&mut c, hello_with("bo", true, None)).await;
        answer(&mut c, &other, false, "password").await;
        assert_eq!(error_of(&rest(&mut c).await), "Password required");
        assert!(!store.is_approved(&other.fingerprint()));
        // ...and with it is added to the approved list (on by default).
        let mut c = connect(&server).await;
        send(&mut c, hello_with("cy", true, Some("pw"))).await;
        answer(&mut c, &other, false, "password").await;
        expect_status(&mut c, "approved", &other).await;
        let h = read_until_key(&mut c, "Hello").await;
        assert_eq!(h["Hello"]["features"]["yarmiplay"]["device"], "approved");
        let saved = store
            .status()
            .approved
            .into_iter()
            .find(|d| d.fingerprint == other.fingerprint())
            .unwrap();
        assert_eq!(saved.name, "Test device");
        assert_eq!(saved.last_username, "cy");
        // Next time the password is unnecessary.
        let mut c = connect(&server).await;
        send(&mut c, hello_with("cy", true, None)).await;
        answer(&mut c, &other, false, "password").await;
        expect_status(&mut c, "approved", &other).await;
        // A different key with a wrong password and requestAccess waits for the host.
        let third = DeviceKey::new();
        let mut c = connect(&server).await;
        send(&mut c, hello_with("di", true, Some("nope"))).await;
        answer(&mut c, &third, true, "password").await;
        expect_status(&mut c, "pending", &third).await;
        server.stop();
    }

    #[tokio::test]
    async fn password_does_not_approve_when_the_toggle_is_off() {
        let store = Arc::new(DeviceStore::in_memory());
        let opts = SyncplayOptions {
            access: SyncplayAccess::Password,
            password: "pw".into(),
            auto_approve_password: false,
            ..SyncplayOptions::default()
        };
        let ext = Extensions {
            devices: Some(store.clone()),
            ..Extensions::default()
        };
        let server = SyncplayServer::start(0, opts, Arc::default(), Arc::new(|| {}), ext)
            .await
            .unwrap();
        let key = DeviceKey::new();
        let mut c = connect(&server).await;
        send(&mut c, hello_with("cy", true, Some("pw"))).await;
        answer(&mut c, &key, false, "password").await;
        let h = read_until_key(&mut c, "Hello").await;
        assert_eq!(h["Hello"]["features"]["yarmiplay"]["device"], "none");
        assert!(!store.is_approved(&key.fingerprint()));
        server.stop();
    }

    #[tokio::test]
    async fn password_only_needs_the_password_from_approved_devices_too() {
        let store = Arc::new(DeviceStore::in_memory());
        let key = DeviceKey::new();
        approve(&store, &key);
        let server = start_with(SyncplayAccess::PasswordOnly, false, &store).await;

        let mut c = connect(&server).await;
        send(&mut c, hello_with("ana", true, None)).await;
        let out = rest(&mut c).await;
        assert!(
            out.iter().all(|m| m.get("Yarmiplay").is_none()),
            "no challenge"
        );
        assert_eq!(error_of(&out), "Password required");

        let mut c = connect(&server).await;
        send(&mut c, hello_with("ana", true, Some("pw"))).await;
        let h = read_until_key(&mut c, "Hello").await;
        let marker = &h["Hello"]["features"]["yarmiplay"];
        assert_eq!(marker["access"], "passwordOnly");
        assert_eq!(marker["device"], "none");
        assert!(store.status().pending.is_empty());
        server.stop();
    }

    #[tokio::test]
    async fn pending_devices_get_in_once_approved() {
        let store = Arc::new(DeviceStore::in_memory());
        let server = start_with(SyncplayAccess::Approved, false, &store).await;
        let key = DeviceKey::new();
        let mut c = connect(&server).await;
        send(&mut c, hello_with("ana", true, None)).await;
        answer(&mut c, &key, true, "approved").await;
        expect_status(&mut c, "pending", &key).await;
        let pending = store.status().pending;
        assert_eq!(pending[0].fingerprint, key.fingerprint());
        assert_eq!(pending[0].name, "Test device");
        assert_eq!(pending[0].username, "ana");
        assert_eq!(pending[0].ip, "127.0.0.1");

        store.approve(&key.fingerprint()).unwrap();
        expect_status(&mut c, "approved", &key).await;
        let h = read_until_key(&mut c, "Hello").await;
        assert_eq!(h["Hello"]["features"]["yarmiplay"]["device"], "approved");
        assert_eq!(server.user_count(), 1);
        server.stop();
    }

    #[tokio::test]
    async fn denied_unrequested_and_forged_devices_are_refused() {
        let store = Arc::new(DeviceStore::in_memory());
        let server = start_with(SyncplayAccess::Approved, false, &store).await;
        let key = DeviceKey::new();

        let mut c = connect(&server).await;
        send(&mut c, hello_with("ana", true, None)).await;
        answer(&mut c, &key, true, "approved").await;
        expect_status(&mut c, "pending", &key).await;
        store.deny(&key.fingerprint()).unwrap();
        expect_status(&mut c, "denied", &key).await;
        assert!(error_of(&rest(&mut c).await).contains("denied"));

        let mut c = connect(&server).await;
        send(&mut c, hello_with("ana", true, None)).await;
        answer(&mut c, &key, false, "approved").await;
        expect_status(&mut c, "required", &key).await;
        assert!(error_of(&rest(&mut c).await).contains("isn't approved"));

        let mut c = connect(&server).await;
        send(&mut c, hello_with("ana", true, None)).await;
        next(&mut c).await.unwrap();
        let forged = key.sign("someone else's server", "nonce");
        send(&mut c, json!({ "Yarmiplay": { "auth": {
            "publicKey": key.public_key(), "signature": forged, "deviceName": "x", "requestAccess": true,
        } } }))
        .await;
        assert_eq!(error_of(&rest(&mut c).await), AUTH_FAILED);
        assert!(store.status().pending.is_empty());
        assert_eq!(server.user_count(), 0);
        server.stop();
    }

    #[tokio::test]
    async fn official_clients_and_vanilla_mode_see_an_official_server() {
        let store = Arc::new(DeviceStore::in_memory());
        let key = DeviceKey::new();
        approve(&store, &key);
        let no_ext = |msgs: &[Value]| {
            msgs.iter().all(|m| {
                m.get("Yarmiplay").is_none() && m["Hello"]["features"].get("yarmiplay").is_none()
            })
        };

        // Approved devices only: an official client is refused, readably.
        let server = start_with(SyncplayAccess::Approved, false, &store).await;
        let mut c = connect(&server).await;
        send(&mut c, hello_with("v", false, Some("pw"))).await;
        let out = rest(&mut c).await;
        assert_eq!(error_of(&out), APPROVED_ONLY);
        assert!(no_ext(&out));
        server.stop();

        // Password mode: an official client gets today's replies.
        let server = start_with(SyncplayAccess::Password, false, &store).await;
        let mut c = connect(&server).await;
        send(&mut c, hello_with("v", false, Some("pw"))).await;
        let mut out = Vec::new();
        loop {
            let m = next(&mut c).await.unwrap();
            let done = m.get("Hello").is_some();
            out.push(m);
            if done {
                break;
            }
        }
        assert!(no_ext(&out));
        server.stop();

        // Open mode: YarmiplayTV gets no challenge, only the marker.
        let server = start_with(SyncplayAccess::Open, false, &store).await;
        let mut c = connect(&server).await;
        send(&mut c, hello_with("y", true, None)).await;
        let first = next(&mut c).await.unwrap();
        assert!(first["Yarmiplay"].get("challenge").is_none());
        let h = read_until_key(&mut c, "Hello").await;
        assert_eq!(h["Hello"]["features"]["yarmiplay"]["access"], "open");
        server.stop();

        // Vanilla mode: no challenge, no marker, and approved keys don't skip the password.
        let server = start_with(SyncplayAccess::Password, true, &store).await;
        let mut c = connect(&server).await;
        send(&mut c, hello_with("y", true, None)).await;
        let out = rest(&mut c).await;
        assert_eq!(error_of(&out), "Password required");
        assert!(no_ext(&out));
        let mut c = connect(&server).await;
        send(&mut c, hello_with("y", true, Some("pw"))).await;
        let mut out = Vec::new();
        loop {
            let m = next(&mut c).await.unwrap();
            let done = m.get("Hello").is_some();
            out.push(m);
            if done {
                break;
            }
        }
        assert!(no_ext(&out));
        server.stop();
    }

    #[tokio::test]
    async fn removed_devices_are_disconnected() {
        let store = Arc::new(DeviceStore::in_memory());
        let key = DeviceKey::new();
        approve(&store, &key);
        let server = start_with(SyncplayAccess::Approved, false, &store).await;
        let mut c = connect(&server).await;
        send(&mut c, hello_with("ana", true, None)).await;
        answer(&mut c, &key, false, "approved").await;
        expect_status(&mut c, "approved", &key).await;
        read_until_key(&mut c, "Hello").await;

        store.remove(&key.fingerprint()).unwrap();
        server.kick_device(&key.fingerprint());
        let out = rest(&mut c).await;
        assert!(out
            .iter()
            .any(|m| m["Yarmiplay"]["status"]["state"] == "revoked"));
        assert!(error_of(&out).contains("removed"));
        assert_eq!(server.user_count(), 0);
        server.stop();
    }
}
