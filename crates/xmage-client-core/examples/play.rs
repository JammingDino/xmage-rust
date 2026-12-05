//! Plays a real game against the server's AI with a dumb policy, to prove the
//! game protocol end to end: create a 1v1 table, seat COMPUTER_MAD, start, then
//! answer every prompt (play a land, cast what is playable, attack with
//! everything, pick the first/opponent target…) until GAME_OVER or turn N.
//!
//! `play.exe HOST PORT [deck.dck] [max_turns]`
//!
//! Prints `PLAY …` lines, a tally of every callback kind seen, and `PLAY OK` on success.
//! Fails if a game callback could not be decoded (watch for WARN lines) or nothing happened.

use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, Instant};
use uuid::Uuid;
use xmage_client_core::game::{self, option, GameEvent, GameState, PromptKind};
use xmage_client_core::tables::{NewTable, PlayerType};
use xmage_client_core::{deck, ConnectOptions, Event, MageClient, MessageType};

const DEFAULT_DECK: &str = r"D:\xmage\xmage\mage-client\sample-decks\Top8 PT and Worlds decks (Standard)\Boros 34 World Championship 2009 (Rome) ST 11-19-09.dck";

/// Per-turn memory so the bot does not loop on the same click.
#[derive(Default)]
struct Bot {
    turn: i32,
    land_played: bool,
    tried: HashSet<Uuid>,
    attackers_clicked: HashSet<Uuid>,
    last_prompt: Option<(PromptKind, String)>,
    repeats: u32,
}

impl Bot {
    fn new_turn(&mut self, turn: i32) {
        if turn != self.turn {
            *self = Bot { turn, ..Default::default() };
        }
    }
}

enum Answer {
    Uuid(Uuid),
    Bool(bool),
    Int(i32),
    Str(String),
}

fn decide(st: &GameState, bot: &mut Bot) -> Option<Answer> {
    let p = st.prompt.as_ref()?;
    bot.new_turn(st.turn());
    let key = (p.kind, p.message.clone());
    if bot.last_prompt.as_ref() == Some(&key) {
        bot.repeats += 1;
    } else {
        bot.repeats = 0;
        bot.last_prompt = Some(key);
    }
    // Same prompt over and over: our clicks are not being accepted; back out.
    let stuck = bot.repeats > 6;
    let opponent_ids: Vec<Uuid> = st.opponents().iter().map(|o| o.player_id).collect();
    Some(match p.kind {
        PromptKind::Ask => {
            let m = p.message.to_lowercase();
            Answer::Bool(!(m.contains("mulligan") || stuck))
        }
        PromptKind::Select => {
            let attackers = p.option_uuids(option::POSSIBLE_ATTACKERS);
            if !attackers.is_empty() {
                // Declare attackers: click each once, then Done.
                match attackers.iter().find(|a| !bot.attackers_clicked.contains(a)) {
                    Some(a) if !stuck => {
                        bot.attackers_clicked.insert(*a);
                        Answer::Uuid(*a)
                    }
                    _ => Answer::Bool(false),
                }
            } else if !p.option_uuids(option::POSSIBLE_BLOCKERS).is_empty() {
                Answer::Bool(false) // no blocks
            } else if st.is_my_turn() && st.stack().is_empty() && !stuck {
                // Main phase: a land first, then anything castable from hand.
                let playable: HashSet<Uuid> = st.playable().into_iter().collect();
                let hand = st.hand();
                let ok = |id: &Uuid| playable.contains(id) && !bot.tried.contains(id);
                // Basics before fetch/utility lands, so there is mana to cast with.
                let mut lands: Vec<_> = hand.iter().filter(|c| game::has_type(c, "LAND") && ok(&c.id)).collect();
                lands.sort_by_key(|c| !c.super_types.iter().any(|s| s.java_name() == "BASIC"));
                let land = lands.first().copied();
                let spell = hand.iter().find(|c| !game::has_type(c, "LAND") && ok(&c.id));
                // Crack fetch lands (activated "search your library" abilities).
                let fetch = st.me().and_then(|me| {
                    me.battlefield.values().find(|p| ok(&p.id) && p.rules.iter().any(|r| r.to_lowercase().contains("search your library")))
                });
                if let Some(f) = fetch.filter(|_| !stuck) {
                    bot.tried.insert(f.id);
                    return Some(Answer::Uuid(f.id));
                }
                match (land.filter(|_| !bot.land_played), spell) {
                    (Some(l), _) => {
                        bot.land_played = true;
                        bot.tried.insert(l.id);
                        Answer::Uuid(l.id)
                    }
                    (None, Some(s)) => {
                        bot.tried.insert(s.id);
                        Answer::Uuid(s.id)
                    }
                    _ => Answer::Bool(false),
                }
            } else {
                Answer::Bool(false) // pass priority
            }
        }
        PromptKind::Target => {
            if stuck && !p.required {
                Answer::Bool(false)
            } else if !p.cards.is_empty() {
                // Card dialog: pick a legal card (see GameState::clickable).
                match st.clickable().into_iter().find(|id| p.cards.iter().any(|c| c.id == *id)) {
                    Some(id) => Answer::Uuid(id),
                    None if !p.required => Answer::Bool(false),
                    None => Answer::Uuid(p.cards[0].id),
                }
            } else if let Some(o) = p.targets.iter().find(|t| opponent_ids.contains(t)) {
                Answer::Uuid(*o)
            } else if let Some(t) = p.targets.first() {
                Answer::Uuid(*t)
            } else {
                Answer::Bool(false)
            }
        }
        PromptKind::PlayMana => {
            // Autopay usually covers it; otherwise tap an untapped land we control.
            let me = st.me()?;
            let land = me.battlefield.values().find(|perm| !perm.tapped && game::perm_has_type(perm, "LAND") && !bot.tried.contains(&perm.id));
            match land {
                Some(l) if !stuck => {
                    bot.tried.insert(l.id);
                    Answer::Uuid(l.id)
                }
                _ => Answer::Bool(false),
            }
        }
        PromptKind::PlayXMana => Answer::Bool(true),
        PromptKind::Amount => Answer::Int(p.min),
        PromptKind::MultiAmount => Answer::Str(p.amounts.iter().map(|a| a.default_value.to_string()).collect::<Vec<_>>().join(" ")),
        PromptKind::Pile => Answer::Bool(true),
        PromptKind::Choice => match p.choice_items().first() {
            Some((v, _)) => Answer::Str(v.clone()),
            None => Answer::Bool(false),
        },
        PromptKind::Ability => match p.abilities.first() {
            Some((id, _)) => Answer::Uuid(*id),
            None => Answer::Bool(false),
        },
    })
}

fn main() -> Result<()> {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into())).init();
    let args: Vec<String> = std::env::args().collect();
    let host = args.get(1).cloned().unwrap_or_else(|| "127.0.0.1".into());
    let port: u16 = args.get(2).and_then(|p| p.parse().ok()).unwrap_or(17271);
    let deck_path = args.get(3).filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| DEFAULT_DECK.into());
    let max_turns: i32 = args.get(4).and_then(|p| p.parse().ok()).unwrap_or(10);
    let deck = if std::path::Path::new(&deck_path).exists() {
        deck::load_dck(std::path::Path::new(&deck_path))?
    } else {
        println!("PLAY deck {deck_path} not found, using basic lands");
        deck::parse_dck(deck::basic_lands_dck())?
    };
    println!("PLAY deck '{}' {} cards", deck.name, deck::main_count(&deck));

    let (c, ev) = MageClient::connect(&ConnectOptions::new(&host, port, "rustbot")).context("connect")?;
    let room = c.main_room_id()?;
    let t = NewTable { name: "rust bot game".into(), seats: vec![PlayerType::HUMAN, PlayerType::COMPUTER_MAD], wins_needed: 1, ..NewTable::default() };
    let table = c.create_table(room, &t).context("create_table")?;
    if !c.join_table(room, table.table_id, &deck, "")? {
        bail!("join refused");
    }
    if !c.join_table_ai(room, table.table_id, "Computer 2", PlayerType::COMPUTER_MAD, 1, &deck)? {
        bail!("AI seat refused");
    }
    if !c.start_match(room, table.table_id)? {
        bail!("start_match refused");
    }
    println!("PLAY table {} started", table.table_id);

    let mut counts: BTreeMap<String, u32> = BTreeMap::new();
    let mut st: Option<GameState> = None;
    let mut bot = Bot::default();
    let mut answers = 0u32;
    let mut last_turn = 0;
    let mut game_chat = None;
    let deadline = Instant::now() + Duration::from_secs(600);
    let mut result = None;

    while result.is_none() {
        let Ok(e) = ev.recv_deadline(deadline) else { bail!("timed out") };
        match &e {
            Event::StartGame { game_id, player_id, .. } => {
                *counts.entry("START_GAME".into()).or_default() += 1;
                println!("PLAY START_GAME game={game_id} me={player_id}");
                st = Some(GameState::new(*game_id, *player_id));
                c.join_game(*game_id).context("join_game")?;
                let chat = c.chat_find_by_game(*game_id)?;
                c.chat_join(chat)?;
                game_chat = Some(chat);
            }
            Event::Chat { chat_id, message } if Some(*chat_id) == game_chat => {
                if message.message_type == Some(MessageType::GAME) {
                    println!("PLAY log: {}", strip_html(&message.message));
                }
            }
            Event::Game(g) => {
                let kind = match g {
                    GameEvent::Init { .. } => "INIT".into(),
                    GameEvent::Update { .. } => "UPDATE".into(),
                    GameEvent::Inform { .. } => "INFORM".into(),
                    GameEvent::InformPersonal { .. } => "INFORM_PERSONAL".into(),
                    GameEvent::Error { .. } => "ERROR".into(),
                    GameEvent::Over { .. } => "GAME_OVER".into(),
                    GameEvent::EndInfo { .. } => "END_GAME_INFO".into(),
                    GameEvent::Prompt { prompt, .. } => format!("PROMPT_{:?}", prompt.kind),
                };
                *counts.entry(kind).or_default() += 1;
                let Some(s) = st.as_mut() else { continue };
                s.apply(g);
                match g {
                    GameEvent::Error { message, .. } => println!("PLAY GAME_ERROR {message}"),
                    GameEvent::InformPersonal { message, .. } => println!("PLAY personal: {message}"),
                    GameEvent::Over { message, .. } => {
                        println!("PLAY GAME_OVER: {}", strip_html(message));
                        result = Some(format!("game over: {}", strip_html(message)));
                    }
                    GameEvent::EndInfo { info, .. } => println!("PLAY END_GAME_INFO won={} {}", info.won, strip_html(&info.game_info)),
                    _ => {}
                }
                if s.turn() != last_turn {
                    last_turn = s.turn();
                    let me = s.me().map(|p| (p.life, p.battlefield.len(), p.hand_count)).unwrap_or_default();
                    let op = s.opponents().first().map(|p| (p.life, p.battlefield.len(), p.hand_count)).unwrap_or_default();
                    println!("PLAY turn {} active={} me(life,perms,hand)={me:?} ai={op:?}", s.turn(), s.view.as_ref().map(|v| v.active_player_name.clone()).unwrap_or_default());
                    if s.turn() > max_turns {
                        println!("PLAY reached turn {max_turns}: conceding");
                        c.concede_game(s.game_id)?;
                        result = Some(format!("stopped at turn {max_turns}"));
                        continue;
                    }
                }
                if let GameEvent::Prompt { prompt, .. } = g {
                    let ans = decide(s, &mut bot);
                    let show = match &ans {
                        Some(Answer::Uuid(id)) => format!("click {}", name_of(s, *id)),
                        Some(Answer::Bool(b)) => format!("{b}"),
                        Some(Answer::Int(n)) => format!("int {n}"),
                        Some(Answer::Str(x)) => format!("string {x:?}"),
                        None => "nothing".into(),
                    };
                    println!("PLAY t{} {:?} \"{}\" -> {show}", s.turn(), prompt.kind, strip_html(&prompt.message));
                    let gid = s.game_id;
                    s.answered();
                    answers += 1;
                    match ans {
                        Some(Answer::Uuid(id)) => c.send_uuid(gid, Some(id))?,
                        Some(Answer::Bool(b)) => c.send_bool(gid, b)?,
                        Some(Answer::Int(n)) => c.send_int(gid, n)?,
                        Some(Answer::Str(x)) => c.send_string(gid, Some(&x))?,
                        None => {}
                    }
                }
            }
            Event::UserRequest(r) => {
                *counts.entry("USER_REQUEST_DIALOG".into()).or_default() += 1;
                println!("PLAY user request: {} / {}", r.title, strip_html(&r.message));
            }
            Event::Callback { method, .. } => {
                *counts.entry(format!("UNHANDLED_{}", method.java_name())).or_default() += 1;
                println!("PLAY unhandled callback {}", method.java_name());
            }
            Event::TableMessage { method, .. } => {
                *counts.entry(method.java_name().to_string()).or_default() += 1;
            }
            Event::Disconnected(why) => bail!("disconnected: {why}"),
            _ => {}
        }
    }

    // Collect the trailing GAME_OVER / END_GAME_INFO after a concede.
    let tail = Instant::now() + Duration::from_secs(5);
    while let Ok(e) = ev.recv_deadline(tail) {
        if let Event::Game(g) = &e {
            match g {
                GameEvent::Over { message, .. } => {
                    *counts.entry("GAME_OVER".into()).or_default() += 1;
                    println!("PLAY GAME_OVER: {}", strip_html(message))
                }
                GameEvent::EndInfo { info, .. } => {
                    *counts.entry("END_GAME_INFO".into()).or_default() += 1;
                    println!("PLAY END_GAME_INFO won={} {}", info.won, strip_html(&info.game_info))
                }
                _ => {}
            }
        }
    }
    if let Some(s) = &st {
        let _ = c.quit_match(s.game_id);
    }
    let _ = c.leave_table(room, table.table_id);
    println!("PLAY result: {}", result.unwrap_or_default());
    println!("PLAY answered {answers} prompts; callbacks seen:");
    for (k, n) in &counts {
        println!("PLAY   {k:<28} {n}");
    }
    c.disconnect();
    if counts.keys().any(|k| k.starts_with("UNHANDLED_GAME")) {
        bail!("unhandled game callbacks");
    }
    if answers == 0 {
        bail!("never got a prompt");
    }
    println!("PLAY OK");
    Ok(())
}

fn name_of(s: &GameState, id: Uuid) -> String {
    let v = match &s.view {
        Some(v) => v,
        None => return id.to_string(),
    };
    for p in &v.players {
        if p.player_id == id {
            return format!("player {}", p.name);
        }
        if let Some(perm) = p.battlefield.get(&id) {
            return format!("{} ({})", perm.name, p.name);
        }
    }
    if let Some(c) = s.hand().into_iter().find(|c| c.id == id) {
        return format!("{} from hand", c.name);
    }
    if let Some(p) = &s.prompt {
        if let Some(c) = p.cards.iter().find(|c| c.id == id) {
            return c.name.clone();
        }
    }
    id.to_string()
}

fn strip_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut tag = false;
    for ch in s.chars() {
        match ch {
            '<' => tag = true,
            '>' => tag = false,
            c if !tag => out.push(c),
            _ => {}
        }
    }
    out
}
