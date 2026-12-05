//! Rust client <-> Rust server over real sockets: calls, exceptions, callback pushes
//! (control socket + on-demand callback sockets) and orderly disconnect.

use crossbeam_channel::{unbounded, Sender};
use javaser::{jdk, Value};
use jboss_remoting::{wire, Call, CallbackSender, ClientEvent, ClientOptions, CloseReason, Handler, RemoteError, RemotingClient, RemotingServer, ServerOptions};
use parking_lot::Mutex;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

#[derive(Default)]
struct Echo {
    senders: Mutex<Vec<CallbackSender>>,
    events: Mutex<Option<Sender<String>>>,
}

impl Handler for Echo {
    fn invoke(&self, call: &Call) -> Result<Value, Value> {
        match call.method.as_str() {
            "echo" => Ok(call.param(0).clone()),
            "push" => {
                let n = call.param(0).as_i64().unwrap_or(1);
                for s in self.senders.lock().iter() {
                    for i in 0..n {
                        s.send(Value::string(format!("cb-{i}")));
                    }
                }
                Ok(Value::Bool(true))
            }
            _ => Err(wire::mage_exception(&format!("no method {}", call.method))),
        }
    }
    fn session_created(&self, csid: &str, sender: CallbackSender, _peer: Option<SocketAddr>) {
        self.senders.lock().push(sender);
        if let Some(t) = self.events.lock().as_ref() {
            let _ = t.send(format!("created {csid}"));
        }
    }
    fn session_closed(&self, csid: &str, reason: CloseReason) {
        if let Some(t) = self.events.lock().as_ref() {
            let _ = t.send(format!("closed {csid} {reason:?}"));
        }
    }
}

#[test]
fn rust_client_against_rust_server() {
    let handler = Arc::new(Echo::default());
    let (etx, erx) = unbounded();
    *handler.events.lock() = Some(etx);
    let server = RemotingServer::bind(
        ServerOptions { bind_host: "127.0.0.1".into(), port: 0, secondary_port: 0, lease_period_ms: 5000, advertise_host: None },
        handler.clone(),
    )
    .expect("bind");

    let (client, events) = RemotingClient::connect("127.0.0.1", server.port(), ClientOptions::default()).expect("connect");
    let created = erx.recv_timeout(Duration::from_secs(5)).expect("session_created");
    assert_eq!(created, format!("created {}", client.csid));
    assert_eq!(server.sessions(), vec![client.csid.clone()]);

    // Plain call: strings round-trip, primitives come back boxed.
    let v = client.invoke("echo", vec![Value::string("hi")], &["java.lang.String"]).expect("echo");
    assert_eq!(v.as_str(), Some("hi"));
    let v = client.invoke("echo", vec![Value::Int(7)], &["int"]).expect("echo int");
    assert_eq!(jdk::unboxed(&v).as_i64(), Some(7));

    // Application exception arrives as MageException (unwrapped from InvocationTargetException).
    match client.invoke("nope", vec![], &[]) {
        Err(RemoteError::Exception { class, message, .. }) => {
            assert_eq!(class, "mage.MageException");
            assert!(message.contains("no method nope"), "{message}");
        }
        other => panic!("expected exception, got {other:?}"),
    }

    // Pushes arrive in order over server-requested callback sockets.
    client.invoke("push", vec![Value::Int(5)], &["int"]).expect("push");
    let mut got = vec![];
    while got.len() < 5 {
        match events.recv_timeout(Duration::from_secs(10)).expect("callback") {
            ClientEvent::Callback(v) => got.push(v.as_str().unwrap_or("").to_string()),
            ClientEvent::Disconnected(w) => panic!("disconnected: {w}"),
        }
    }
    // The client hands pushes to a channel in arrival order; a single pooled socket keeps them ordered.
    assert_eq!(got, (0..5).map(|i| format!("cb-{i}")).collect::<Vec<_>>());

    client.disconnect();
    let closed = erx.recv_timeout(Duration::from_secs(5)).expect("session_closed");
    assert_eq!(closed, format!("closed {} Disconnected", client.csid));
    assert!(server.sessions().is_empty());
    server.shutdown();
}
