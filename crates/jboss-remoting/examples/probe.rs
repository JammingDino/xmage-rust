//! Minimal probe: call `getServerState()` on a running Java XMage server.
//! `cargo run -p jboss-remoting --example probe -- 127.0.0.1:17171`

use jboss_remoting::{wire, Conn, InvocationRequest, InvocationResponse, MAGE_SUBSYSTEM};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let addr = std::env::args().nth(1).unwrap_or_else(|| "127.0.0.1:17171".into());
    let mut c = Conn::connect(addr.as_str(), Duration::from_secs(5))?;
    let req = InvocationRequest {
        session_id: Some(jboss_remoting::ids::new_id()),
        subsystem: Some(MAGE_SUBSYSTEM.into()),
        arg: wire::name_based_invocation("getServerState", vec![], &[]),
        request_payload: wire::string_map(&[("generalizeSocketException", "true")]),
        ..Default::default()
    };
    c.send(&req.to_value())?;
    let resp = c.recv()?;
    let r = InvocationResponse::from_value(&resp).ok_or("not an InvocationResponse")?;
    println!("isException={} result={:?}", r.is_exception, r.result);
    Ok(())
}
