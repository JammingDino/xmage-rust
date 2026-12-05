//! Headless lobby check: `cargo run -p xmage-client-core --example lobby -- HOST PORT USER "message" SECONDS`
//! Logs in, prints server state, users and tables, joins the main chat, sends a message
//! and prints chat events for SECONDS.

use std::time::{Duration, Instant};
use xmage_client_core::{ConnectOptions, Event, MageClient};

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let host = a.get(1).cloned().unwrap_or_else(|| "127.0.0.1".into());
    let port: u16 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(17171);
    let user = a.get(3).cloned().unwrap_or_else(|| "rustlobby".into());
    let text = a.get(4).cloned().unwrap_or_else(|| "hello from rust".into());
    let secs: u64 = a.get(5).and_then(|s| s.parse().ok()).unwrap_or(5);

    let (c, events) = MageClient::connect(&ConnectOptions::new(&host, port, &user))?;
    println!("LOBBY connected session={}", c.session_id());
    let st = c.server_state()?;
    println!("LOBBY serverState version={:?} gameTypes={} deckTypes={}", st.version.as_ref().map(|v| (v.major, v.minor, v.release)), st.game_types.len(), st.deck_types.len());
    let room = c.main_room_id()?;
    println!("LOBBY mainRoom={room}");
    let users = c.room_users(room)?;
    println!("LOBBY users={:?}", users.users_view.iter().map(|u| u.user_name.clone()).collect::<Vec<_>>());
    let tables = c.room_tables(room)?;
    println!("LOBBY tables={}", tables.len());
    for t in &tables {
        println!("LOBBY table {} '{}' {} {:?}", t.table_id, t.table_name, t.game_type, t.table_state);
    }
    let chat = c.chat_find_by_room(room)?;
    c.chat_join(chat)?;
    println!("LOBBY joined chat={chat}");
    c.chat_send(chat, &text)?;
    println!("LOBBY sent");
    let deadline = Instant::now() + Duration::from_secs(secs);
    while let Ok(ev) = events.recv_deadline(deadline) {
        match ev {
            Event::Chat { message, .. } => println!("LOBBY chat from={} text={}", message.username, message.message),
            Event::ServerMessage { text } => println!("LOBBY server message {text}"),
            Event::Callback { method, .. } => println!("LOBBY callback {method:?}"),
            Event::Disconnected(w) => {
                println!("LOBBY disconnected {w}");
                break;
            }
            other => println!("LOBBY event {other:?}"),
        }
    }
    c.disconnect();
    println!("LOBBY done");
    Ok(())
}
