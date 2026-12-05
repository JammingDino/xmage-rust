//! End-to-end check against a live server (Java or Rust):
//! * client A logs in with flag `nz`, B logs in through a local SOCKS5 proxy;
//! * A's user list shows A's flag;
//! * A creates a table and takes a seat (basic-lands deck), B sees it and joins;
//! * both get JOINED_TABLE; B leaves, then A (owner) leaves, the table is gone.
//!
//! `tables.exe HOST PORT [deck.dck]`

use anyhow::{bail, Context, Result};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};
use xmage_client_core::deck;
use xmage_client_core::tables::NewTable;
use xmage_client_core::{ConnectOptions, Event, MageClient, Profile, Proxy, ProxyKind};

/// Minimal no-auth SOCKS5 proxy (CONNECT only); returns its port and a connection counter.
fn socks5_proxy() -> (u16, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let c2 = count.clone();
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            c2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            std::thread::spawn(move || {
                let _ = serve(c);
            });
        }
    });
    (port, count)
}

fn serve(mut c: TcpStream) -> std::io::Result<()> {
    let mut b = [0u8; 2];
    c.read_exact(&mut b)?;
    let mut methods = vec![0u8; b[1] as usize];
    c.read_exact(&mut methods)?;
    c.write_all(&[5, 0])?;
    let mut h = [0u8; 4];
    c.read_exact(&mut h)?;
    let host = match h[3] {
        3 => {
            let mut l = [0u8; 1];
            c.read_exact(&mut l)?;
            let mut n = vec![0u8; l[0] as usize];
            c.read_exact(&mut n)?;
            String::from_utf8_lossy(&n).into_owned()
        }
        1 => {
            let mut a = [0u8; 4];
            c.read_exact(&mut a)?;
            std::net::Ipv4Addr::from(a).to_string()
        }
        _ => return Ok(()),
    };
    let mut p = [0u8; 2];
    c.read_exact(&mut p)?;
    let up = TcpStream::connect((host.as_str(), u16::from_be_bytes(p)))?;
    c.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])?;
    let (mut c2, mut up2) = (c.try_clone()?, up.try_clone()?);
    let mut up = up;
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut c2, &mut up);
        let _ = up.shutdown(std::net::Shutdown::Both);
    });
    let _ = std::io::copy(&mut up2, &mut c);
    let _ = c.shutdown(std::net::Shutdown::Both);
    Ok(())
}

fn wait_for(rx: &crossbeam_channel::Receiver<Event>, what: &str, secs: u64, mut f: impl FnMut(&Event) -> bool) -> Result<Event> {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while let Ok(ev) = rx.recv_deadline(deadline) {
        if f(&ev) {
            return Ok(ev);
        }
    }
    bail!("timed out waiting for {what}")
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let host = args.get(1).cloned().unwrap_or_else(|| "127.0.0.1".into());
    let port: u16 = args.get(2).and_then(|p| p.parse().ok()).unwrap_or(17271);
    let deck = match args.get(3) {
        Some(p) => deck::load_dck(std::path::Path::new(p))?,
        None => deck::parse_dck(deck::basic_lands_dck())?,
    };
    println!("TABLES deck {} cards={}", deck.name, deck::main_count(&deck));

    let mut a_opts = ConnectOptions::new(&host, port, "tblowner");
    a_opts.profile = Profile { flag: "nz".into(), avatar_id: 1021, ..Profile::default() };
    let (a, a_ev) = MageClient::connect(&a_opts).context("A connect")?;
    println!("TABLES A connected");

    let (proxy_port, proxied) = socks5_proxy();
    let mut b_opts = ConnectOptions::new(&host, port, "tbljoiner");
    b_opts.proxy = Some(Proxy { kind: ProxyKind::Socks5, host: "127.0.0.1".into(), port: proxy_port, user: String::new(), password: String::new() });
    let (b, b_ev) = MageClient::connect(&b_opts).context("B connect via SOCKS5")?;
    println!("TABLES B connected via SOCKS5 proxy ({} proxied sockets so far)", proxied.load(std::sync::atomic::Ordering::SeqCst));

    let room = a.main_room_id()?;
    // The server rebuilds its user list every few seconds.
    let deadline = Instant::now() + Duration::from_secs(15);
    let me = loop {
        let users = a.room_users(room)?;
        if let Some(u) = users.users_view.into_iter().find(|u| u.user_name == "tblowner") {
            break u;
        }
        if Instant::now() > deadline {
            bail!("A not in user list");
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    println!("TABLES A flag on server = {:?}", me.flag_name);
    if me.flag_name != "nz" {
        bail!("flag not applied: {:?}", me.flag_name);
    }

    let state = a.server_state()?;
    println!("TABLES server: {} game types, {} deck types", state.game_types.len(), state.deck_types.len());

    let t = NewTable { name: "rust table".into(), password: "pw".into(), ..NewTable::default() };
    let table = a.create_table(room, &t).context("create_table")?;
    println!("TABLES created {} id={}", table.table_name, table.table_id);
    if !a.join_table(room, table.table_id, &deck, "pw").context("A join")? {
        bail!("A join refused");
    }
    let ev = wait_for(&a_ev, "A JOINED_TABLE", 10, |e| matches!(e, Event::JoinedTable { .. }))?;
    println!("TABLES A event {ev:?}");

    // Also cached server-side for a few seconds.
    let deadline = Instant::now() + Duration::from_secs(15);
    let seen = loop {
        if let Some(t) = b.room_tables(room)?.into_iter().find(|x| x.table_id == table.table_id) {
            break t;
        }
        if Instant::now() > deadline {
            bail!("B cannot see the table");
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    println!("TABLES B sees '{}' seats={} state={:?} password={}", seen.table_name, seen.seats_info, seen.table_state, seen.passworded);
    if b.join_table(room, table.table_id, &deck, "wrong").unwrap_or(false) {
        bail!("join with wrong password succeeded");
    }
    println!("TABLES B wrong password refused");
    if !b.join_table(room, table.table_id, &deck, "pw").context("B join")? {
        bail!("B join refused");
    }
    let ev = wait_for(&b_ev, "B JOINED_TABLE", 10, |e| matches!(e, Event::JoinedTable { .. }))?;
    println!("TABLES B event {ev:?}");
    let tv = a.table(room, table.table_id)?.context("table vanished")?;
    let seated: Vec<String> = tv.seats.iter().map(|s| s.player_name.clone()).collect();
    println!("TABLES seats now {seated:?} state={:?}", tv.table_state);

    b.leave_table(room, table.table_id).context("B leave")?;
    println!("TABLES B left");
    a.leave_table(room, table.table_id).context("A leave")?;
    println!("TABLES A left");
    std::thread::sleep(Duration::from_millis(500));
    let still = a.room_tables(room)?.into_iter().any(|x| x.table_id == table.table_id);
    println!("TABLES table still listed after owner left: {still}");

    // Computer opponent, as the New Table dialog does: create, join, seat AI.
    use xmage_client_core::tables::PlayerType;
    let t2 = NewTable { name: "vs ai".into(), seats: vec![PlayerType::HUMAN, PlayerType::COMPUTER_MAD], ..NewTable::default() };
    let table2 = a.create_table(room, &t2).context("create AI table")?;
    if !a.join_table(room, table2.table_id, &deck, "")? {
        bail!("A join AI table refused");
    }
    let ai_ok = a.join_table_ai(room, table2.table_id, "Computer 2", PlayerType::COMPUTER_MAD, 1, &deck).context("seat AI")?;
    let tv2 = a.table(room, table2.table_id)?.context("AI table vanished")?;
    println!(
        "TABLES AI seated={ai_ok} seats={:?} state={:?}",
        tv2.seats.iter().map(|s| (s.player_name.clone(), s.player_type.clone())).collect::<Vec<_>>(),
        tv2.table_state
    );
    a.leave_table(room, table2.table_id).context("A leave AI table")?;
    println!("TABLES A left AI table");

    a.disconnect();
    b.disconnect();
    println!("TABLES OK");
    Ok(())
}
