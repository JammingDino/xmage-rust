//! Transport-level XMage client test: connect, log in, join the main chat, send a
//! message and print pushed callbacks.
//! `cargo run -p jboss-remoting --example xclient -- 127.0.0.1 17271 rustuser "hello"`

use javaser::{ClassDesc, FieldDesc, Object, Value};
use jboss_remoting::{ClientEvent, ClientOptions, RemotingClient};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<String> = std::env::args().collect();
    let host = a.get(1).cloned().unwrap_or_else(|| "127.0.0.1".into());
    let port: u16 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(17171);
    let user = a.get(3).cloned().unwrap_or_else(|| "rustuser".into());
    let text = a.get(4).cloned().unwrap_or_else(|| "hello from rust".into());

    let (c, events) = RemotingClient::connect(&host, port, ClientOptions::default())?;
    println!("connected csid={}", c.csid);
    let ver = ClassDesc::new(
        "mage.utils.MageVersion",
        -5872491576857560039,
        2,
        vec![
            FieldDesc::prim("major", b'I'),
            FieldDesc::prim("minor", b'I'),
            FieldDesc::prim("release", b'I'),
            FieldDesc::obj("buildTime", "Ljava/lang/String;"),
            FieldDesc::obj("releaseInfo", "Ljava/lang/String;"),
        ],
        None,
    );
    let version = Value::object(Object::with_fields(
        &ver,
        vec![("major", Value::Int(1)), ("minor", Value::Int(4)), ("release", Value::Int(63)), ("buildTime", Value::string("rust")), ("releaseInfo", Value::string("V2"))],
    ));
    let s = |x: &str| Value::string(x);
    let ok = c.invoke(
        "connectUser",
        vec![s(&user), s(""), s(&c.csid), s(""), version, Value::Null],
        &["java.lang.String", "java.lang.String", "java.lang.String", "java.lang.String", "mage.utils.MageVersion", "java.lang.String"],
    )?;
    println!("connectUser -> {ok:?}");
    let room = c.invoke("serverGetMainRoomId", vec![], &[])?;
    println!("main room -> {room:?}");
    let chat = c.invoke("chatFindByRoom", vec![room.clone()], &["java.util.UUID"])?;
    println!("room chat -> {chat:?}");
    let users = c.invoke("roomGetUsers", vec![room.clone()], &["java.util.UUID"])?;
    println!("users -> {:?}", javaser::jdk::list_elements(&users).map(|v| v.len()));
    println!(
        "chatJoin -> {:?}",
        c.invoke("chatJoin", vec![chat.clone(), s(&c.csid), s(&user)], &["java.util.UUID", "java.lang.String", "java.lang.String"])
    );
    println!(
        "chatSendMessage -> {:?}",
        c.invoke("chatSendMessage", vec![chat.clone(), s(&user), s(&text)], &["java.util.UUID", "java.lang.String", "java.lang.String"])
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(a.get(5).and_then(|x| x.parse().ok()).unwrap_or(4));
    while let Ok(ev) = events.recv_deadline(deadline) {
        match ev {
            ClientEvent::Callback(cb) => {
                let method = cb.field("method").and_then(|m| m.as_enum()).unwrap_or("?").to_string();
                let data = javaser::unzip_if_zipped(cb.field("data").unwrap_or(&Value::Null))?;
                let msg = data.field("message").and_then(|m| m.as_str()).unwrap_or("");
                let from = data.field("username").and_then(|m| m.as_str()).unwrap_or("");
                println!("CALLBACK {method} from={from} text={msg}");
            }
            ClientEvent::Disconnected(why) => {
                println!("DISCONNECTED {why}");
                break;
            }
        }
    }
    c.disconnect();
    println!("done");
    Ok(())
}
