//! Watch a game against a live Java server. Client A creates a 1v1 table
//! (A is seat 0, always human, as in the Java client; seat 1 COMPUTER_MAD),
//! starts it and auto-passes every prompt on a thread. Client B calls
//! `roomWatchTable`, gets `WATCHGAME`, calls `gameWatchStart` and follows the
//! game as a watcher, printing each turn with the active player's name and
//! switching perspective once, then `gameWatchStop`.
//!
//! `watch.exe HOST PORT [TURNS]`

use anyhow::{bail, Context, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use xmage_client_core::game::{GameState, PromptKind};
use xmage_client_core::tables::{NewTable, PlayerType};
use xmage_client_core::{deck, ConnectOptions, Event, GameEvent, MageClient};

const DECK: &str = r"D:\xmage\xmage\mage-client\sample-decks\Top8 PT and Worlds decks (Standard)\Boros 34 World Championship 2009 (Rome) ST 11-19-09.dck";

/// A: answer every prompt with the most passive legal reply until `stop`, then concede.
fn host_loop(c: Arc<MageClient>, ev: crossbeam_channel::Receiver<Event>, stop: Arc<AtomicBool>) -> Result<()> {
    let mut st: Option<GameState> = None;
    let deadline = Instant::now() + Duration::from_secs(400);
    while Instant::now() < deadline {
        if stop.load(Ordering::Relaxed) {
            if let Some(s) = &st {
                let _ = c.concede_game(s.game_id);
                std::thread::sleep(Duration::from_secs(1));
                let _ = c.quit_match(s.game_id);
            }
            return Ok(());
        }
        let Ok(e) = ev.recv_timeout(Duration::from_millis(300)) else { continue };
        match e {
            Event::StartGame { game_id, player_id, .. } => {
                st = Some(GameState::new(game_id, player_id));
                c.join_game(game_id)?;
            }
            Event::Game(g) => {
                let Some(s) = st.as_mut() else { continue };
                s.apply(&g);
                if let GameEvent::Over { .. } = g {
                    return Ok(());
                }
                let Some(p) = s.prompt.clone() else { continue };
                let gid = s.game_id;
                s.answered();
                let first_click = s.clickable().first().copied().or_else(|| p.targets.first().copied()).or_else(|| p.cards.first().map(|c| c.id));
                match p.kind {
                    PromptKind::Ask | PromptKind::Select | PromptKind::PlayMana => c.send_bool(gid, false)?,
                    PromptKind::Target => match first_click {
                        Some(id) if p.required => c.send_uuid(gid, Some(id))?,
                        _ => c.send_bool(gid, false)?,
                    },
                    PromptKind::PlayXMana | PromptKind::Pile => c.send_bool(gid, true)?,
                    PromptKind::Amount => c.send_int(gid, p.min)?,
                    PromptKind::MultiAmount => {
                        let s = p.amounts.iter().map(|a| a.default_value.to_string()).collect::<Vec<_>>().join(" ");
                        c.send_string(gid, Some(&s))?
                    }
                    PromptKind::Choice => match p.choice_items().first() {
                        Some((v, _)) => c.send_string(gid, Some(v))?,
                        None => c.send_bool(gid, false)?,
                    },
                    PromptKind::Ability => match p.abilities.first() {
                        Some((id, _)) => c.send_uuid(gid, Some(*id))?,
                        None => c.send_bool(gid, false)?,
                    },
                }
            }
            Event::Disconnected(w) => bail!("host disconnected: {w}"),
            _ => {}
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let host = args.get(1).cloned().unwrap_or_else(|| "127.0.0.1".into());
    let port: u16 = args.get(2).and_then(|p| p.parse().ok()).unwrap_or(17271);
    let turns: i32 = args.get(3).and_then(|p| p.parse().ok()).unwrap_or(6);
    let dp = std::path::Path::new(DECK);
    let deck = if dp.exists() { deck::load_dck(dp)? } else { deck::parse_dck(deck::basic_lands_dck())? };

    let (a, a_ev) = MageClient::connect(&ConnectOptions::new(&host, port, "wtchhost")).context("A connect")?;
    let room = a.main_room_id()?;
    let t = NewTable { name: "rust watch test".into(), seats: vec![PlayerType::HUMAN, PlayerType::COMPUTER_MAD], wins_needed: 1, spectators_allowed: true, ..NewTable::default() };
    let table = a.create_table(room, &t).context("create_table")?;
    if !a.join_table(room, table.table_id, &deck, "")? {
        bail!("host join refused");
    }
    if !a.join_table_ai(room, table.table_id, "Computer 2", PlayerType::COMPUTER_MAD, 1, &deck)? {
        bail!("AI seat refused");
    }
    let stop = Arc::new(AtomicBool::new(false));
    let host_thread = {
        let (a, stop) = (a.clone(), stop.clone());
        std::thread::spawn(move || host_loop(a, a_ev, stop))
    };
    if !a.start_match(room, table.table_id)? {
        bail!("start_match refused");
    }
    println!("WATCH table {} started", table.table_id);

    // B: the watcher.
    let (b, b_ev) = MageClient::connect(&ConnectOptions::new(&host, port, "wtcher")).context("B connect")?;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match b.watch_table(room, table.table_id) {
            Ok(true) => break,
            r if Instant::now() > deadline => bail!("watch_table: {r:?}"),
            _ => std::thread::sleep(Duration::from_millis(500)),
        }
    }
    println!("WATCH roomWatchTable ok");

    let deadline = Instant::now() + Duration::from_secs(300);
    let mut st: Option<GameState> = None;
    let mut last_turn = -1;
    let mut updates = 0u32;
    let mut prompts_ignored = 0u32;
    let mut switched = false;
    let mut named_turns = 0;
    loop {
        let Ok(e) = b_ev.recv_deadline(deadline) else { bail!("timed out (updates={updates})") };
        match &e {
            Event::WatchGame { game_id, table_id, .. } => {
                println!("WATCH WATCHGAME game={game_id} table={table_id}");
                st = Some(GameState::watching(*game_id));
                if !b.watch_game(*game_id).context("gameWatchStart")? {
                    bail!("gameWatchStart refused");
                }
            }
            Event::Game(g) => {
                let Some(s) = st.as_mut() else { continue };
                if !s.apply(g) {
                    continue;
                }
                updates += 1;
                if let GameEvent::Prompt { .. } = g {
                    prompts_ignored += 1;
                }
                if let GameEvent::Over { message, .. } = g {
                    println!("WATCH game over: {message}");
                    break;
                }
                let Some(v) = s.view.clone() else { continue };
                if v.turn != last_turn {
                    last_turn = v.turn;
                    let me = s.me().map(|p| p.name.clone()).unwrap_or_default();
                    let lives: Vec<String> = v.players.iter().map(|p| format!("{}={}", p.name, p.life)).collect();
                    let name = s.active_player_name();
                    println!("WATCH {} (raw activePlayerName={:?}) perspective={me} life {}", s.turn_label(), v.active_player_name, lives.join(" "));
                    if v.turn >= 2 && name.is_empty() {
                        bail!("active player name unresolved on turn {}", v.turn);
                    }
                    if !name.is_empty() {
                        named_turns += 1;
                    }
                    if !switched && v.players.len() > 1 && v.turn >= 2 {
                        if let Some((id, n)) = v.players.iter().find(|p| p.player_id != s.player_id).map(|p| (p.player_id, p.name.clone())) {
                            s.set_perspective(id);
                            switched = true;
                            println!("WATCH perspective -> {n} (me={:?}, opponents={:?})", s.me().map(|p| &p.name), s.opponents().iter().map(|p| &p.name).collect::<Vec<_>>());
                        }
                    }
                    if v.turn >= turns {
                        break;
                    }
                }
            }
            Event::Disconnected(w) => bail!("watcher disconnected: {w}"),
            _ => {}
        }
    }
    let game = st.as_ref().map(|s| s.game_id).unwrap_or_default();
    b.stop_watching(game).context("gameWatchStop")?;
    println!("WATCH stop_watching ok: {updates} game events, {prompts_ignored} prompts ignored, {named_turns} named turns, last turn {last_turn}");
    stop.store(true, Ordering::Relaxed);
    let host_res = host_thread.join().map_err(|_| anyhow::anyhow!("host thread panicked"))?;
    let _ = a.leave_table(room, table.table_id);
    a.disconnect();
    b.disconnect();
    host_res?;
    if named_turns == 0 || !switched {
        bail!("watch incomplete (named_turns={named_turns}, switched={switched})");
    }
    println!("WATCH OK");
    Ok(())
}
