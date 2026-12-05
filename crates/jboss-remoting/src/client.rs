//! Client side of the bisocket transport: what `mage.remote.SessionImpl.connect()`
//! does through JBoss (spec: `.ref/wire-protocol.md` §5, §6, §8, §11).
//!
//! * Method calls use a pool of primary-port sockets (P-T).
//! * Lease pings, `addListener` etc. use a second pool (P-C).
//! * Callbacks arrive on sockets *we* open to the server's secondary port when it
//!   asks on the control connection (S-CTL / S-ORD). They are delivered on a channel.

use crate::conn::{Conn, ConnError};
use crate::proxy::{Dialer, Proxy};
use crate::wire::{self, InvocationRequest, InvocationResponse, Locator};
use crate::{ids, CALLBACK_SUBSYSTEM, MAGE_SUBSYSTEM};
use crossbeam_channel::{unbounded, Receiver, Sender};
use javaser::{jdk, Value};
use parking_lot::Mutex;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, thiserror::Error)]
pub enum RemoteError {
    #[error("connection: {0}")]
    Conn(#[from] ConnError),
    #[error("{class}: {message}")]
    Exception { class: String, message: String, throwable: Value },
    #[error("protocol: {0}")]
    Protocol(String),
    #[error("client is disconnected")]
    Disconnected,
}

impl RemoteError {
    fn from_throwable(t: Value) -> Self {
        let (class, message) = wire::describe_throwable(&t);
        RemoteError::Exception { class, message, throwable: t }
    }
}

/// Events from the transport.
#[derive(Debug, Clone)]
pub enum ClientEvent {
    /// A pushed callback object (for XMage: a `mage.interfaces.callback.ClientCallback`).
    Callback(Value),
    /// The server stopped answering / closed the control connection.
    Disconnected(String),
}

pub struct ClientOptions {
    pub connect_timeout: Duration,
    /// Route every socket (primary, control, callbacks) through this proxy.
    pub proxy: Option<Proxy>,
    /// Request payload attached to every MageServer call (XMage sends these two).
    pub call_metadata: Vec<(String, String)>,
}

impl Default for ClientOptions {
    fn default() -> Self {
        ClientOptions {
            connect_timeout: Duration::from_secs(10),
            proxy: None,
            call_metadata: vec![("writeTimeout".into(), "10000".into()), ("generalizeSocketException".into(), "true".into())],
        }
    }
}

const CALLBACK_CONFIG: &[(&str, &str)] = &[
    ("maxNumThreadsOneway", "10"),
    ("generalizeSocketException", "true"),
    ("enableLease", "true"),
    ("useClientConnectionIdentity", "true"),
    ("writeTimeout", "10000"),
    ("validatorPingTimeout", "3000"),
    ("validatorPingPeriod", "4000"),
    ("numberOfCallRetries", "1"),
];

struct Pool {
    host: String,
    port: u16,
    dialer: Dialer,
    idle: Mutex<Vec<Conn>>,
}

impl Pool {
    fn new(host: &str, port: u16, dialer: Dialer) -> Self {
        Pool { host: host.to_string(), port, dialer, idle: Mutex::new(vec![]) }
    }

    /// One request/response, retrying once on a stale pooled socket.
    fn call(&self, req: &Value) -> Result<Value, ConnError> {
        for attempt in 0..2 {
            let pooled = self.idle.lock().pop();
            let fresh = pooled.is_none();
            let mut c = match pooled {
                Some(c) => c,
                None => Conn::handshake(self.dialer.dial(&self.host, self.port)?)?,
            };
            let r = c.send(req).and_then(|_| c.recv());
            match r {
                Ok(v) => {
                    self.idle.lock().push(c);
                    return Ok(v);
                }
                Err(e) if e.is_closed() && !fresh && attempt == 0 => continue,
                Err(e) => return Err(e),
            }
        }
        Err(ConnError::Closed)
    }

    fn close_all(&self) {
        for c in self.idle.lock().drain(..) {
            c.shutdown();
        }
    }
}

/// A connected JBoss bisocket client with an active callback listener.
pub struct RemotingClient {
    host: String,
    calls: Pool,
    session: Pool,
    /// XMage's session id (the callback client's session id).
    pub csid: String,
    /// Callback invoker session id (lease owner).
    pub isid: String,
    /// TransporterClient session id (on MageServer calls).
    pub tsid: String,
    pub lpid: String,
    pub lid: String,
    pub lease_period: i64,
    call_payload: Vec<(String, String)>,
    closed: Arc<AtomicBool>,
    control: Mutex<Option<TcpStream>>,
}

impl RemotingClient {
    /// Connect to `host:port`, establish the lease and the callback channel.
    pub fn connect(host: &str, port: u16, opts: ClientOptions) -> Result<(Arc<RemotingClient>, Receiver<ClientEvent>), RemoteError> {
        let dialer = Dialer { proxy: opts.proxy.clone(), timeout: opts.connect_timeout };
        let client = RemotingClient {
            host: host.to_string(),
            calls: Pool::new(host, port, dialer.clone()),
            session: Pool::new(host, port, dialer.clone()),
            csid: ids::new_id(),
            isid: ids::new_id(),
            tsid: ids::new_id(),
            lpid: ids::new_id(),
            lid: ids::new_id(),
            lease_period: 5000,
            call_payload: opts.call_metadata,
            closed: Arc::new(AtomicBool::new(false)),
            control: Mutex::new(None),
        };
        let mut client = client;
        let (tx, rx) = unbounded();

        // 1. Establish the lease (double-wrapped response carries clientLeasePeriod).
        let est = InvocationRequest {
            session_id: Some(client.isid.clone()),
            arg: Value::string("$PING$"),
            request_payload: wire::string_map(&[
                ("leasePingerId", &client.lpid),
                ("timeStamp", &now_ms().to_string()),
                ("timeout", "30000"),
            ]),
            return_payload: jdk::hash_map(vec![]),
            ..Default::default()
        };
        let inner = client.session_call(&est)?;
        if let Some(ir) = InvocationResponse::from_value(&inner) {
            let entries = jdk::map_entries(&ir.payload).unwrap_or_default();
            if let Some(p) = wire::map_get(&entries, "clientLeasePeriod").and_then(|v| v.as_i64()) {
                if p > 0 {
                    client.lease_period = p;
                }
            }
        }
        client.lease_ping()?;

        // 2. Secondary locator, control connection, then addListener.
        let sec = client.session_call(&InvocationRequest {
            arg: wire::internal_invocation("getSecondaryInvokerLocator", None),
            ..Default::default()
        })?;
        let sec = Locator::from_value(&sec).ok_or_else(|| RemoteError::Protocol(format!("bad secondary locator {sec:?}")))?;
        // The server may advertise a hostname we cannot resolve (or a private
        // address behind NAT/proxy); fall back to the host we dialled.
        let sec_host = if dialer.proxy.is_none()
            && (sec.host.as_str(), sec.port as u16).to_socket_addrs().map(|mut a| a.next().is_some()).unwrap_or(false)
        {
            sec.host.clone()
        } else {
            host.to_string()
        };
        let sec_port = sec.port as u16;
        let mut ctl = dialer.dial(&sec_host, sec_port).map_err(ConnError::Io)?;
        ctl.set_nodelay(true).ok();
        ctl.write_all(&action_frame(2, &client.lid)).map_err(ConnError::Io)?;
        *client.control.lock() = Some(ctl.try_clone().map_err(ConnError::Io)?);

        let local_ip = ctl.local_addr().map(|a| a.ip().to_string()).unwrap_or_else(|_| "127.0.0.1".into());
        let fake_port = 40000 + (now_ms() % 20000) as i32;
        let port_s = fake_port.to_string();
        let callback_params = vec![
            ("callbackServerHost".to_string(), local_ip.clone()),
            ("callbackServerPort".to_string(), port_s.clone()),
            ("callbackServerProtocol".to_string(), "bisocket".to_string()),
            ("isCallbackServer".to_string(), "true".to_string()),
        ];
        let cb_locator = Locator { protocol: Some("bisocket".into()), host: local_ip.clone(), port: fake_port, path: "/callback".into(), params: callback_params };
        client.session_call(&InvocationRequest {
            session_id: Some(client.csid.clone()),
            subsystem: Some(CALLBACK_SUBSYSTEM.into()),
            arg: wire::internal_invocation("addListener", None),
            request_payload: wire::string_map(&[
                ("listenerId", &client.lid),
                ("isCallbackServer", "true"),
                ("callbackServerPort", &port_s),
                ("callbackServerProtocol", "bisocket"),
                ("callbackServerHost", &local_ip),
            ]),
            locator: cb_locator.to_value(),
            ..Default::default()
        })?;
        client.session_call(&InvocationRequest {
            session_id: Some(client.csid.clone()),
            subsystem: Some(CALLBACK_SUBSYSTEM.into()),
            ..Default::default()
        })?;

        let client = Arc::new(client);
        let sec_target = (dialer, sec_host, sec_port);
        spawn_control_reader(ctl, sec_target, client.lid.clone(), tx.clone(), client.closed.clone());
        spawn_lease_pinger(Arc::downgrade(&client), tx, client.closed.clone());
        Ok((client, rx))
    }

    /// The host this client dialled.
    pub fn host(&self) -> &str {
        &self.host
    }

    fn session_call(&self, req: &InvocationRequest) -> Result<Value, RemoteError> {
        let resp = self.session.call(&req.to_value())?;
        unwrap_response(resp)
    }

    fn lease_ping(&self) -> Result<(), RemoteError> {
        let holder = wire::client_holder(&self.csid, self.lease_period, CALLBACK_CONFIG);
        let req = InvocationRequest {
            session_id: Some(self.isid.clone()),
            arg: Value::string("$PING$"),
            request_payload: jdk::hash_map(vec![
                (Value::string("leasePingerId"), Value::string(&self.lpid)),
                (Value::string("timeStamp"), Value::string(now_ms().to_string())),
                (Value::string("ClientHolderKey"), jdk::hash_map(vec![(Value::string(&self.csid), holder)])),
            ]),
            ..Default::default()
        };
        self.session_call(&req).map(|_| ())
    }

    /// Call a `MageServer` method. `sig` are the Java parameter type names.
    pub fn invoke(&self, method: &str, params: Vec<Value>, sig: &[&str]) -> Result<Value, RemoteError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(RemoteError::Disconnected);
        }
        let payload: Vec<(&str, &str)> = self.call_payload.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let req = InvocationRequest {
            session_id: Some(self.tsid.clone()),
            subsystem: Some(MAGE_SUBSYSTEM.into()),
            arg: wire::name_based_invocation(method, params, sig),
            request_payload: wire::string_map(&payload),
            ..Default::default()
        };
        let resp = self.calls.call(&req.to_value())?;
        unwrap_response(resp)
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Orderly disconnect: removeListener, then terminate both leases.
    pub fn disconnect(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = self.session_call(&InvocationRequest {
            session_id: Some(self.csid.clone()),
            subsystem: Some(CALLBACK_SUBSYSTEM.into()),
            arg: wire::internal_invocation("removeListener", None),
            request_payload: wire::string_map(&[("listenerId", &self.lid)]),
            ..Default::default()
        });
        if let Some(c) = self.control.lock().take() {
            let _ = c.shutdown(std::net::Shutdown::Both);
        }
        let holder = wire::client_holder(&self.csid, self.lease_period, CALLBACK_CONFIG);
        let _ = self.session_call(&InvocationRequest {
            session_id: Some(self.isid.clone()),
            arg: Value::string("$DISCONNECT$"),
            request_payload: jdk::hash_map(vec![
                (Value::string("ClientHolderKey"), holder),
                (Value::string("timeout"), Value::string("30000")),
            ]),
            ..Default::default()
        });
        let _ = self.session_call(&InvocationRequest {
            session_id: Some(self.isid.clone()),
            arg: Value::string("$DISCONNECT$"),
            request_payload: wire::string_map(&[("timeout", "30000")]),
            ..Default::default()
        });
        self.calls.close_all();
        self.session.close_all();
    }
}

impl Drop for RemotingClient {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
        if let Some(c) = self.control.lock().take() {
            let _ = c.shutdown(std::net::Shutdown::Both);
        }
    }
}

fn unwrap_response(resp: Value) -> Result<Value, RemoteError> {
    let r = InvocationResponse::from_value(&resp).ok_or_else(|| RemoteError::Protocol(format!("expected InvocationResponse, got {resp:?}")))?;
    if r.is_exception {
        return Err(RemoteError::from_throwable(r.result));
    }
    Ok(r.result)
}

/// `action` byte followed by Java `writeUTF(listenerId)`.
pub(crate) fn action_frame(action: u8, lid: &str) -> Vec<u8> {
    let utf = javaser::writer::encode_modified_utf8(lid);
    let mut b = vec![action];
    b.extend_from_slice(&(utf.len() as u16).to_be_bytes());
    b.extend_from_slice(&utf);
    b
}

fn now_ms() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

fn spawn_lease_pinger(client: std::sync::Weak<RemotingClient>, tx: Sender<ClientEvent>, closed: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("jboss-lease-pinger".into())
        .spawn(move || {
            let mut failures = 0;
            loop {
                let period = match client.upgrade() {
                    Some(c) => c.lease_period.max(1000) as u64,
                    None => return,
                };
                std::thread::sleep(Duration::from_millis(period));
                if closed.load(Ordering::SeqCst) {
                    return;
                }
                let Some(c) = client.upgrade() else { return };
                match c.lease_ping() {
                    Ok(()) => failures = 0,
                    Err(e) => {
                        failures += 1;
                        tracing::warn!("lease ping failed ({failures}): {e}");
                        if failures >= 3 {
                            closed.store(true, Ordering::SeqCst);
                            let _ = tx.send(ClientEvent::Disconnected(format!("lease pings failing: {e}")));
                            return;
                        }
                    }
                }
            }
        })
        .expect("spawn lease pinger");
}

/// Reads the control connection: `01` = keep-alive, `04` = open a callback socket.
type SecTarget = (Dialer, String, u16);

fn spawn_control_reader(mut ctl: TcpStream, sec: SecTarget, lid: String, tx: Sender<ClientEvent>, closed: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("jboss-control".into())
        .spawn(move || {
            // The Java server pings every 5 s; 20 s of silence means it is gone.
            let _ = ctl.set_read_timeout(Some(Duration::from_secs(20)));
            let mut last = Instant::now();
            let mut b = [0u8; 1];
            loop {
                match ctl.read(&mut b) {
                    Ok(0) => break,
                    Ok(_) => {
                        last = Instant::now();
                        if b[0] == 4 {
                            open_callback_socket(&sec, &lid, tx.clone(), closed.clone());
                        }
                    }
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                        if last.elapsed() > Duration::from_secs(20) {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            if !closed.swap(true, Ordering::SeqCst) {
                let _ = tx.send(ClientEvent::Disconnected("control connection lost".into()));
            }
        })
        .expect("spawn control reader");
}

fn open_callback_socket(sec: &SecTarget, lid: &str, tx: Sender<ClientEvent>, closed: Arc<AtomicBool>) {
    let (dialer, sec_host, sec_port) = sec.clone();
    let lid = lid.to_string();
    std::thread::Builder::new()
        .name("jboss-callback".into())
        .spawn(move || {
            let mut s = match dialer.dial(&sec_host, sec_port) {
                Ok(s) => s,
                Err(e) => {
                    tracing::warn!("callback socket connect failed: {e}");
                    return;
                }
            };
            if s.write_all(&action_frame(4, &lid)).is_err() {
                return;
            }
            let mut conn = match Conn::handshake(s) {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!("callback socket handshake failed: {e}");
                    return;
                }
            };
            // Like Java's callback ServerThread: close (with CLOSING) after 60 s idle.
            let _ = conn.set_read_timeout(Some(Duration::from_secs(60)));
            loop {
                match conn.recv() {
                    Ok(v) => {
                        let Some(req) = InvocationRequest::from_value(&v) else { continue };
                        let oneway = req.payload_str("oneway").as_deref() == Some("true");
                        if let Some(cb) = wire::callback_object(&req) {
                            if tx.send(ClientEvent::Callback(cb)).is_err() {
                                break;
                            }
                        }
                        if !oneway {
                            let resp = InvocationResponse::ok(req.session_id.clone(), Value::Null);
                            if conn.send(&resp.to_value()).is_err() {
                                break;
                            }
                        }
                    }
                    Err(ConnError::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                        conn.send_closing();
                        break;
                    }
                    Err(ConnError::Ser(javaser::Error::Io(e)))
                        if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
                    {
                        conn.send_closing();
                        break;
                    }
                    Err(_) => break,
                }
                if closed.load(Ordering::SeqCst) {
                    break;
                }
            }
            conn.shutdown();
        })
        .expect("spawn callback socket");
}
