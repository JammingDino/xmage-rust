//! Server side of the bisocket transport: what a stock XMage server's JBoss
//! `BisocketServerInvoker` does (spec: `.ref/wire-protocol.md` §5–§10).
//!
//! * Primary port: framed request/response connections (method calls, lease
//!   pings, `addListener`…), any number per client.
//! * Secondary port: raw `action + UTF(listenerId)` sockets. `02`/`03` = control
//!   socket for a listener (we write `01` keep-alives and `04` socket requests),
//!   `04` = an ordinary callback socket we push oneway callback frames down.
//!
//! The application supplies a [`Handler`]; it sees MageServer calls and session
//! lifecycle, and gets a [`CallbackSender`] per session for pushes.

use crate::conn::{Conn, ConnError};
use crate::wire::{self, InvocationRequest, InvocationResponse, Locator};
use crate::{CALLBACK_SUBSYSTEM, MAGE_SUBSYSTEM};
use crossbeam_channel::{unbounded, Receiver, RecvTimeoutError, Sender};
use javaser::{jdk, Value};
use parking_lot::{Condvar, Mutex};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

/// Idle time after which we close a primary connection (with CLOSING), like Java.
const PRIMARY_IDLE: Duration = Duration::from_secs(60);
/// Pooled callback sockets older than this are discarded (the client closes them at 60 s).
const CALLBACK_SOCKET_MAX_IDLE: Duration = Duration::from_secs(45);
/// How long to wait for the client to open a callback socket after we ask.
const CALLBACK_SOCKET_WAIT: Duration = Duration::from_secs(10);
const CONTROL_PING_EVERY: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug)]
pub struct ServerOptions {
    pub bind_host: String,
    pub port: u16,
    /// 0 = any free port (it is advertised to clients).
    pub secondary_port: u16,
    pub lease_period_ms: i64,
    /// Host to advertise for the secondary port; default = the local IP of each accepted socket.
    pub advertise_host: Option<String>,
}

impl Default for ServerOptions {
    fn default() -> Self {
        ServerOptions { bind_host: "0.0.0.0".into(), port: 17171, secondary_port: 17172, lease_period_ms: 5000, advertise_host: None }
    }
}

/// A `MageServer` method call.
#[derive(Debug, Clone)]
pub struct Call {
    pub method: String,
    pub params: Vec<Value>,
    /// Java parameter type names.
    pub sig: Vec<String>,
    pub peer: Option<SocketAddr>,
    /// The JBoss request session id (TransporterClient's id; not the XMage session).
    pub session_id: Option<String>,
}

impl Call {
    pub fn param(&self, i: usize) -> &Value {
        static NULL: Value = Value::Null;
        self.params.get(i).unwrap_or(&NULL)
    }
    pub fn str_param(&self, i: usize) -> Option<&str> {
        self.param(i).as_str()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseReason {
    /// removeListener / `$DISCONNECT$` from the client.
    Disconnected,
    /// Lease expired, control socket lost or a callback push failed.
    LostConnection,
    /// The application asked (see [`RemotingServer::close_session`]).
    Kicked,
    /// Server shutdown.
    Shutdown,
}

pub trait Handler: Send + Sync + 'static {
    /// Handle a `MageServer` call. `Err` carries a Throwable value (e.g. [`wire::mage_exception`]).
    fn invoke(&self, call: &Call) -> Result<Value, Value>;
    /// A client registered its callback listener; `csid` is the XMage session id.
    fn session_created(&self, csid: &str, sender: CallbackSender, peer: Option<SocketAddr>);
    /// The session is gone (called once per created session).
    fn session_closed(&self, csid: &str, reason: CloseReason);
}

// ---- callback listener --------------------------------------------------------

struct Listener {
    lid: String,
    csid: Mutex<Option<String>>,
    control: Mutex<Option<TcpStream>>,
    /// Idle callback sockets, with when they were last used / arrived.
    sockets: Mutex<Vec<(Conn, Instant)>>,
    arrived: Condvar,
    closed: AtomicBool,
    server_locator: Mutex<Value>,
}

impl Listener {
    fn new(lid: &str) -> Arc<Listener> {
        Arc::new(Listener {
            lid: lid.to_string(),
            csid: Mutex::new(None),
            control: Mutex::new(None),
            sockets: Mutex::new(vec![]),
            arrived: Condvar::new(),
            closed: AtomicBool::new(false),
            server_locator: Mutex::new(Value::Null),
        })
    }

    fn write_control(&self, b: u8) -> bool {
        let mut g = self.control.lock();
        match g.as_mut() {
            Some(s) => {
                if s.write_all(&[b]).and_then(|_| s.flush()).is_ok() {
                    true
                } else {
                    *g = None;
                    false
                }
            }
            None => false,
        }
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        if let Some(c) = self.control.lock().take() {
            let _ = c.shutdown(std::net::Shutdown::Both);
        }
        for (c, _) in self.sockets.lock().drain(..) {
            c.shutdown();
        }
        self.arrived.notify_all();
    }

    /// An idle callback socket that still looks open, or a new one requested over control.
    fn take_socket(&self) -> Option<Conn> {
        let deadline = Instant::now() + CALLBACK_SOCKET_WAIT;
        let mut asked = false;
        let mut g = self.sockets.lock();
        loop {
            while let Some((c, t)) = g.pop() {
                if t.elapsed() < CALLBACK_SOCKET_MAX_IDLE && socket_alive(&c) {
                    return Some(c);
                }
                c.shutdown();
            }
            if self.closed.load(Ordering::SeqCst) || Instant::now() >= deadline {
                return None;
            }
            if !asked {
                drop(g);
                if !self.write_control(4) {
                    return None;
                }
                asked = true;
                g = self.sockets.lock();
                continue;
            }
            let _ = self.arrived.wait_for(&mut g, Duration::from_millis(500));
        }
    }

    fn give_back(&self, c: Conn) {
        if self.closed.load(Ordering::SeqCst) {
            c.shutdown();
        } else {
            self.sockets.lock().push((c, Instant::now()));
        }
    }

    fn push(&self, frame: &Value) -> Result<(), String> {
        for attempt in 0..2 {
            let Some(mut c) = self.take_socket() else {
                return Err("no callback socket from client".into());
            };
            match c.send(frame) {
                Ok(()) => {
                    self.give_back(c);
                    return Ok(());
                }
                Err(e) => {
                    c.shutdown();
                    if attempt == 1 {
                        return Err(format!("callback write failed: {e}"));
                    }
                }
            }
        }
        unreachable!()
    }
}

/// A pooled callback socket is dead if the client wrote anything (CLOSING) or closed it.
fn socket_alive(c: &Conn) -> bool {
    let Ok(s) = c.try_clone_stream() else { return false };
    if s.set_nonblocking(true).is_err() {
        return false;
    }
    let mut b = [0u8; 4];
    let alive = matches!(s.peek(&mut b), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock);
    let _ = s.set_nonblocking(false);
    alive
}

/// Pushes callbacks for one session, in order, from its own thread.
#[derive(Clone)]
pub struct CallbackSender {
    tx: Sender<Value>,
    listener: Arc<Listener>,
    csid: String,
}

impl CallbackSender {
    /// Queue a callback object (for XMage, a `ClientCallback`). False if the session is gone.
    pub fn send(&self, callback_object: Value) -> bool {
        !self.listener.closed.load(Ordering::SeqCst) && self.tx.send(callback_object).is_ok()
    }
    pub fn is_open(&self) -> bool {
        !self.listener.closed.load(Ordering::SeqCst)
    }
    pub fn csid(&self) -> &str {
        &self.csid
    }
}

impl std::fmt::Debug for CallbackSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CallbackSender({})", self.csid)
    }
}

fn spawn_sender(inner: Weak<Inner>, listener: Arc<Listener>, csid: String, rx: Receiver<Value>) {
    std::thread::Builder::new()
        .name(format!("jboss-push-{}", &csid[..csid.len().min(8)]))
        .spawn(move || loop {
            match rx.recv_timeout(Duration::from_secs(1)) {
                Ok(cb) => {
                    let frame = wire::callback_push(&format!("{csid}+{}", listener.lid), cb, listener.server_locator.lock().clone());
                    if let Err(e) = listener.push(&frame) {
                        tracing::warn!("callback push to {csid} failed: {e}");
                        if let Some(i) = inner.upgrade() {
                            i.close_session(&csid, CloseReason::LostConnection);
                        }
                        return;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    if listener.closed.load(Ordering::SeqCst) {
                        return;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        })
        .expect("spawn push thread");
}

// ---- server state -------------------------------------------------------------

struct Lease {
    last: Instant,
    pinger_id: Option<String>,
    csids: Vec<String>,
}

struct Inner {
    me: Weak<Inner>,
    opts: ServerOptions,
    handler: Arc<dyn Handler>,
    secondary_port: u16,
    primary_port: u16,
    /// By listener id (created when the control socket arrives).
    listeners: Mutex<HashMap<String, Arc<Listener>>>,
    /// By XMage session id (CSID), once `addListener` bound it.
    sessions: Mutex<HashMap<String, Arc<Listener>>>,
    /// By invoker session id (ISID).
    leases: Mutex<HashMap<String, Lease>>,
    stopped: AtomicBool,
}

impl Inner {
    fn close_session(&self, csid: &str, reason: CloseReason) {
        let l = self.sessions.lock().remove(csid);
        if let Some(l) = l {
            self.listeners.lock().remove(&l.lid);
            l.close();
            tracing::info!("session {csid} closed: {reason:?}");
            self.handler.session_closed(csid, reason);
        }
    }

    fn lease_window(&self) -> Duration {
        Duration::from_millis((self.opts.lease_period_ms.max(1000) * 2) as u64)
    }

    fn maintenance(self: Arc<Self>) {
        let mut last_ping = Instant::now();
        while !self.stopped.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(500));
            if last_ping.elapsed() >= CONTROL_PING_EVERY {
                last_ping = Instant::now();
                let ls: Vec<_> = self.listeners.lock().values().cloned().collect();
                for l in ls {
                    l.write_control(1);
                }
            }
            let window = self.lease_window();
            let expired: Vec<(String, Lease)> = {
                let mut g = self.leases.lock();
                let keys: Vec<String> = g.iter().filter(|(_, l)| l.last.elapsed() > window).map(|(k, _)| k.clone()).collect();
                keys.into_iter().filter_map(|k| g.remove(&k).map(|l| (k, l))).collect()
            };
            for (isid, lease) in expired {
                tracing::info!("lease {isid} expired ({} clients)", lease.csids.len());
                for c in lease.csids {
                    self.close_session(&c, CloseReason::LostConnection);
                }
            }
        }
    }

    fn advertised_host(&self, local: Option<SocketAddr>) -> String {
        self.opts
            .advertise_host
            .clone()
            .unwrap_or_else(|| local.map(|a| a.ip().to_string()).unwrap_or_else(|| "127.0.0.1".into()))
    }

    // ---- primary dispatch ----

    fn handle_request(&self, req: &InvocationRequest, peer: Option<SocketAddr>, local: Option<SocketAddr>) -> Result<Value, Value> {
        // Lease / disconnect pings carry a bare String arg.
        if let Some(cmd) = req.arg.as_str() {
            return match cmd {
                "$PING$" => Ok(self.ping(req)),
                "$DISCONNECT$" => {
                    self.disconnect(req);
                    Ok(Value::Null)
                }
                other => Err(wire::runtime_exception(&format!("unknown command {other}"))),
            };
        }
        if req.arg.is_null() {
            // XMage's "session host" hook (invoke(null) on the CALLBACK subsystem).
            return Ok(Value::Null);
        }
        let class = req.arg.class_name().unwrap_or("").to_string();
        if class == "org.jboss.remoting.invocation.OnewayInvocation" {
            let inner = wire::invocation_parts(&req.arg).and_then(|(_, p)| p.into_iter().next()).unwrap_or(Value::Null);
            let sub = InvocationRequest { arg: inner, ..req.clone() };
            return self.handle_request(&sub, peer, local);
        }
        if class == "org.jboss.remoting.invocation.InternalInvocation" {
            let (name, _params) = wire::invocation_parts(&req.arg).unwrap_or_default();
            return match name.as_str() {
                "getSecondaryInvokerLocator" => Ok(Locator {
                    protocol: None,
                    host: self.advertised_host(local),
                    port: self.secondary_port as i32,
                    path: String::new(),
                    params: vec![],
                }
                .to_value()),
                "addListener" => self.add_listener(req, peer, local),
                "removeListener" => {
                    let csid = req.session_id.clone().unwrap_or_default();
                    if self.sessions.lock().contains_key(&csid) {
                        self.close_session(&csid, CloseReason::Disconnected);
                        Ok(Value::Null)
                    } else {
                        Err(wire::runtime_exception(&format!("no callback listener for {csid}")))
                    }
                }
                other => Err(wire::runtime_exception(&format!("unsupported internal invocation {other}"))),
            };
        }
        if class == "org.jboss.remoting.invocation.NameBasedInvocation" {
            if req.subsystem.as_deref().map(|s| !s.eq_ignore_ascii_case(MAGE_SUBSYSTEM)).unwrap_or(false) {
                return Err(wire::runtime_exception(&format!("unknown subsystem {:?}", req.subsystem)));
            }
            let (method, params) = wire::invocation_parts(&req.arg).unwrap_or_default();
            let sig = req
                .arg
                .field("sig")
                .and_then(jdk::array_elements)
                .unwrap_or_default()
                .iter()
                .map(|v| v.as_str().unwrap_or("").to_string())
                .collect();
            let call = Call { method, params, sig, peer, session_id: req.session_id.clone() };
            return self.handler.invoke(&call).map(|v| jdk::boxed(&v));
        }
        Err(wire::runtime_exception(&format!("unsupported invocation {class}")))
    }

    fn ping(&self, req: &InvocationRequest) -> Value {
        let entries = req.payload_entries();
        if let Some(isid) = wire::map_get(&entries, "invokerSessionId").and_then(|v| v.as_str()) {
            // ConnectionValidator: a bare Boolean, no renewal.
            return jdk::boolean(self.leases.lock().contains_key(isid));
        }
        let isid = req.session_id.clone().unwrap_or_default();
        let pinger = wire::map_get(&entries, "leasePingerId").and_then(|v| v.as_str()).map(str::to_string);
        let holders: Option<Vec<String>> = wire::map_get(&entries, "ClientHolderKey")
            .and_then(jdk::map_entries)
            .map(|m| m.iter().filter_map(|(k, _)| k.as_str().map(str::to_string)).collect());
        let mut replaced = vec![];
        {
            let mut g = self.leases.lock();
            let lease = g.entry(isid.clone()).or_insert_with(|| Lease { last: Instant::now(), pinger_id: pinger.clone(), csids: vec![] });
            if pinger.is_some() && lease.pinger_id.is_some() && lease.pinger_id != pinger {
                // A new client instance reusing the id: the old one is gone.
                replaced = std::mem::take(&mut lease.csids);
                lease.pinger_id = pinger;
            }
            lease.last = Instant::now();
            if let Some(h) = holders {
                lease.csids = h;
            }
        }
        for c in replaced {
            self.close_session(&c, CloseReason::LostConnection);
        }
        InvocationResponse {
            session_id: req.session_id.clone(),
            result: jdk::boolean(true),
            is_exception: false,
            payload: jdk::hash_map(vec![(Value::string("clientLeasePeriod"), jdk::long(self.opts.lease_period_ms))]),
        }
        .to_value()
    }

    fn disconnect(&self, req: &InvocationRequest) {
        let entries = req.payload_entries();
        let isid = req.session_id.clone().unwrap_or_default();
        if let Some(holder) = wire::map_get(&entries, "ClientHolderKey") {
            if let Some(csid) = holder.field("sessionId").and_then(|v| v.as_str()) {
                if let Some(l) = self.leases.lock().get_mut(&isid) {
                    l.csids.retain(|c| c != csid);
                }
                self.close_session(csid, CloseReason::Disconnected);
            }
        } else if let Some(lease) = self.leases.lock().remove(&isid) {
            for c in lease.csids {
                self.close_session(&c, CloseReason::Disconnected);
            }
        }
    }

    fn add_listener(&self, req: &InvocationRequest, peer: Option<SocketAddr>, local: Option<SocketAddr>) -> Result<Value, Value> {
        if req.subsystem.as_deref() != Some(CALLBACK_SUBSYSTEM) {
            return Err(wire::runtime_exception("addListener for unknown subsystem"));
        }
        let csid = req.session_id.clone().ok_or_else(|| wire::runtime_exception("addListener without session id"))?;
        let lid = req.payload_str("listenerId").ok_or_else(|| wire::runtime_exception("addListener without listenerId"))?;
        // The control socket is normally connected just before addListener; allow it a moment.
        let deadline = Instant::now() + Duration::from_secs(5);
        let listener = loop {
            if let Some(l) = self.listeners.lock().get(&lid).cloned() {
                break l;
            }
            if Instant::now() >= deadline {
                return Err(wire::runtime_exception(&format!("no control connection for listener {lid}")));
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        *listener.csid.lock() = Some(csid.clone());
        *listener.server_locator.lock() = Locator {
            protocol: Some("bisocket".into()),
            host: self.advertised_host(local),
            port: self.primary_port as i32,
            path: String::new(),
            params: vec![],
        }
        .to_value();
        if let Some(old) = self.sessions.lock().insert(csid.clone(), listener.clone()) {
            if !Arc::ptr_eq(&old, &listener) {
                self.listeners.lock().remove(&old.lid);
                old.close();
            }
        }
        let (tx, rx) = unbounded();
        spawn_sender(self.me.clone(), listener.clone(), csid.clone(), rx);
        let sender = CallbackSender { tx, listener: listener.clone(), csid: csid.clone() };
        tracing::info!("session {csid} created (listener {lid}, peer {peer:?})");
        self.handler.session_created(&csid, sender, peer);
        Ok(Value::Null)
    }
}

// ---- connections ----------------------------------------------------------------

fn is_timeout(e: &ConnError) -> bool {
    let io = match e {
        ConnError::Io(e) => e,
        ConnError::Ser(javaser::Error::Io(e)) => e,
        _ => return false,
    };
    matches!(io.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)
}

fn serve_primary(inner: Arc<Inner>, stream: TcpStream) {
    let peer = stream.peer_addr().ok();
    let local = stream.local_addr().ok();
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    let mut conn = match Conn::handshake(stream) {
        Ok(c) => c,
        Err(e) => {
            tracing::debug!("primary handshake from {peer:?} failed: {e}");
            return;
        }
    };
    let _ = conn.set_read_timeout(Some(PRIMARY_IDLE));
    loop {
        let msg = match conn.recv() {
            Ok(m) => m,
            Err(e) if is_timeout(&e) => {
                conn.send_closing();
                break;
            }
            Err(e) => {
                if !e.is_closed() {
                    tracing::debug!("primary recv from {peer:?}: {e}");
                }
                break;
            }
        };
        let Some(req) = InvocationRequest::from_value(&msg) else {
            tracing::warn!("primary: not an InvocationRequest: {msg:?}");
            break;
        };
        let oneway = req.arg.class_name() == Some("org.jboss.remoting.invocation.OnewayInvocation");
        let result = inner.handle_request(&req, peer, local);
        if oneway {
            continue;
        }
        let mut resp = match result {
            Ok(v) => InvocationResponse::ok(req.session_id.clone(), v),
            Err(t) => InvocationResponse::exception(req.session_id.clone(), t),
        };
        resp.payload = req.return_payload.clone();
        if let Err(e) = conn.send(&resp.to_value()) {
            tracing::debug!("primary send to {peer:?}: {e}");
            break;
        }
    }
    conn.shutdown();
}

fn read_action(s: &mut TcpStream) -> std::io::Result<(u8, String)> {
    let mut a = [0u8; 1];
    s.read_exact(&mut a)?;
    let mut l = [0u8; 2];
    s.read_exact(&mut l)?;
    let mut buf = vec![0u8; u16::from_be_bytes(l) as usize];
    s.read_exact(&mut buf)?;
    let lid = javaser::reader::decode_modified_utf8(&buf);
    Ok((a[0], lid))
}

fn serve_secondary(inner: Arc<Inner>, mut stream: TcpStream) {
    let peer = stream.peer_addr().ok();
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
    let (action, lid) = match read_action(&mut stream) {
        Ok(x) => x,
        Err(e) => {
            tracing::debug!("secondary from {peer:?}: {e}");
            return;
        }
    };
    let _ = stream.set_nodelay(true);
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    match action {
        2 | 3 => {
            let listener = inner.listeners.lock().entry(lid.clone()).or_insert_with(|| Listener::new(&lid)).clone();
            let reader = match stream.try_clone() {
                Ok(r) => r,
                Err(_) => return,
            };
            if let Some(old) = listener.control.lock().replace(stream) {
                let _ = old.shutdown(std::net::Shutdown::Both);
            }
            listener.write_control(1);
            // Nothing is expected from the client; EOF means the control link is gone.
            let mut reader = reader;
            let _ = reader.set_read_timeout(None);
            let mut b = [0u8; 64];
            loop {
                match reader.read(&mut b) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
            tracing::debug!("control connection for {lid} closed");
            let csid = listener.csid.lock().clone();
            // If this is still the current control socket, the client is gone (it would reconnect with 03).
            let current = listener.control.lock().as_ref().map(|s| s.peer_addr().ok() == reader.peer_addr().ok()).unwrap_or(true);
            if current && !listener.closed.load(Ordering::SeqCst) {
                *listener.control.lock() = None;
                match csid {
                    Some(c) => inner.close_session(&c, CloseReason::LostConnection),
                    None => {
                        inner.listeners.lock().remove(&lid);
                    }
                }
            }
        }
        4 => {
            let listener = inner.listeners.lock().get(&lid).cloned();
            let Some(listener) = listener else {
                tracing::debug!("callback socket for unknown listener {lid}");
                return;
            };
            let _ = stream.set_read_timeout(None);
            match Conn::handshake(stream) {
                Ok(c) => {
                    listener.sockets.lock().push((c, Instant::now()));
                    listener.arrived.notify_all();
                }
                Err(e) => tracing::debug!("callback socket handshake for {lid}: {e}"),
            }
        }
        other => tracing::debug!("secondary: unknown action {other} from {peer:?}"),
    }
}

// ---- public server ----------------------------------------------------------------

/// A running JBoss bisocket server. Dropping it does not stop it; call [`RemotingServer::shutdown`].
#[derive(Clone)]
pub struct RemotingServer {
    inner: Arc<Inner>,
}

impl RemotingServer {
    /// Bind the primary and secondary ports and start serving.
    pub fn bind(opts: ServerOptions, handler: Arc<dyn Handler>) -> std::io::Result<RemotingServer> {
        let primary = TcpListener::bind((opts.bind_host.as_str(), opts.port))?;
        let secondary = TcpListener::bind((opts.bind_host.as_str(), opts.secondary_port))?;
        let primary_port = primary.local_addr()?.port();
        let secondary_port = secondary.local_addr()?.port();
        let inner = Arc::new_cyclic(|me| Inner {
            me: me.clone(),
            opts,
            handler,
            secondary_port,
            primary_port,
            listeners: Mutex::new(HashMap::new()),
            sessions: Mutex::new(HashMap::new()),
            leases: Mutex::new(HashMap::new()),
            stopped: AtomicBool::new(false),
        });
        spawn_acceptor("jboss-primary", primary, inner.clone(), serve_primary);
        spawn_acceptor("jboss-secondary", secondary, inner.clone(), serve_secondary);
        let m = inner.clone();
        std::thread::Builder::new().name("jboss-maintenance".into()).spawn(move || m.maintenance())?;
        tracing::info!("JBoss bisocket server on {primary_port} (secondary {secondary_port})");
        Ok(RemotingServer { inner })
    }

    pub fn port(&self) -> u16 {
        self.inner.primary_port
    }

    pub fn secondary_port(&self) -> u16 {
        self.inner.secondary_port
    }

    /// XMage session ids with an active callback listener.
    pub fn sessions(&self) -> Vec<String> {
        self.inner.sessions.lock().keys().cloned().collect()
    }

    /// Drop a session's callback channel (the client will notice and disconnect).
    pub fn close_session(&self, csid: &str) {
        self.inner.close_session(csid, CloseReason::Kicked);
    }

    pub fn shutdown(&self) {
        if self.inner.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        for c in self.sessions() {
            self.inner.close_session(&c, CloseReason::Shutdown);
        }
        // Unblock the acceptors.
        let _ = TcpStream::connect(("127.0.0.1", self.inner.primary_port));
        let _ = TcpStream::connect(("127.0.0.1", self.inner.secondary_port));
    }
}

fn spawn_acceptor(name: &str, l: TcpListener, inner: Arc<Inner>, serve: fn(Arc<Inner>, TcpStream)) {
    let name = name.to_string();
    std::thread::Builder::new()
        .name(name.clone())
        .spawn(move || {
            for s in l.incoming() {
                if inner.stopped.load(Ordering::SeqCst) {
                    return;
                }
                match s {
                    Ok(s) => {
                        let i = inner.clone();
                        let _ = std::thread::Builder::new().name(format!("{name}-conn")).spawn(move || serve(i, s));
                    }
                    Err(e) => tracing::warn!("{name} accept: {e}"),
                }
            }
        })
        .expect("spawn acceptor");
}
