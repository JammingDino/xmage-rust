//! `--headless-test HOST PORT USER`: drive the same model the window uses, without a window.
//!
//! Runs against a throw-away `client.toml` (never the user's): settings
//! roundtrip, presets and the saved-server list, then connects through the saved
//! server (profile + proxy from settings), checks chat echo, a client plugin,
//! the local ignore commands and ignore filtering, and a profile update.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Context as _;

use xmage_client_core::tables::PlayerType;
use xmage_client_core::ConnectOptions;

use crate::model::{self, Applied, LineKind, LobbyState, LoginDefaults, Sent, Session, TableFilter};
use crate::settings::{self, Appearance, ClientSettings, DeckSource, NewTableSettings, ProfileSettings, SavedServer, Theme, PRESETS};
use crate::game::model::{Answer, AutoPolicy, GameModel};
use crate::table_model::{self, NewTableForm};

const PROBE: &str = "gpui headless test";
const IGNORED_PROBE: &str = "gpui ignored probe";

/// `watch_only` (`--watch`): connect, then only the watcher phase.
pub fn run(host: &str, port: &str, user: &str, watch_only: bool) -> anyhow::Result<()> {
    let path = temp_settings_path();
    // Before anything touches settings::shared(): use the temp file, not %APPDATA%.
    std::env::set_var("XMAGE_CLIENT_TOML", &path);
    let result = run_inner(host, port, user, &path, watch_only);
    let _ = std::fs::remove_dir_all(path.parent().unwrap_or(&path));
    result
}

fn temp_settings_path() -> PathBuf {
    std::env::temp_dir().join(format!("xmage-gpui-headless-{}", std::process::id())).join("client.toml")
}

fn run_inner(host: &str, port: &str, user: &str, path: &std::path::Path, watch_only: bool) -> anyhow::Result<()> {
    let key = check_settings(host, port, user, path)?;

    let started = Instant::now();
    let plugins = model::plugins();
    println!("GPUI-TEST plugins dir={} names={:?} load_ms={}", plugins.dir.display(), plugins.names(), started.elapsed().as_millis());
    if let Some(e) = &plugins.error {
        anyhow::bail!("client plugins failed to load: {e}");
    }

    // Connect the way the connect screen does: from the saved server entry.
    let shared = settings::shared();
    anyhow::ensure!(shared.path == path, "shared settings use {} instead of the temp file", shared.path.display());
    let s = shared.snapshot();
    let idx = s.find(&key).with_context(|| format!("saved server {key} missing"))?;
    let server = s.servers[idx].clone();
    let password = server.stored_password(&LoginDefaults::from_config()).unwrap_or_default();
    let opts = s.connect_options(&server, &password);
    anyhow::ensure!(opts.profile.flag == "nz" && opts.profile.avatar_id == 17, "profile not taken from settings: {:?}", opts.profile);
    anyhow::ensure!(opts.proxy.is_none(), "unexpected proxy {:?}", opts.proxy);
    let (session, events) = Session::open(&opts)?;
    let (_, saved) = shared.update(|s| s.touch(idx));
    saved?;
    let back = ClientSettings::load_from(path)?.context("settings file vanished")?;
    anyhow::ensure!(back.last_server.as_deref() == Some(key.as_str()) && back.servers[idx].last_used > 0, "touch() not persisted");
    println!("GPUI-TEST saved-server connect ok key={key} profile={}/{} last_used={}", opts.profile.flag, opts.profile.avatar_id, back.servers[idx].last_used);

    let result = if watch_only {
        check_watch(&session, &events, &opts)
    } else {
        exercise(&session, &events)
            .and_then(|()| check_tables(&session, &events, &opts))
            .and_then(|()| check_game(&session, &events))
            .and_then(|()| check_watch(&session, &events, &opts))
    };
    session.close();
    result
}

/// Roundtrip, presets and list operations on the temp file. Returns the key of
/// the saved server for HOST PORT USER.
fn check_settings(host: &str, port: &str, user: &str, path: &std::path::Path) -> anyhow::Result<String> {
    let defaults = LoginDefaults::from_config();
    let (mut s, err) = ClientSettings::load_or_seed(path, &defaults);
    anyhow::ensure!(err.is_none(), "seeding failed: {err:?}");
    anyhow::ensure!(s.servers.len() == 1 && s.servers[0].host == defaults.host, "first run did not seed from config.toml");

    // Presets: every one must make a valid saved server.
    let mut names = Vec::new();
    for (label, phost, pport) in PRESETS {
        let p = SavedServer::from_form(label, phost, &pport.to_string(), user, false)?;
        names.push(format!("{label}={}", p.address()));
        s.upsert(None, p);
    }
    anyhow::ensure!(PRESETS.len() == 5 && names.contains(&"XMAGE.DE=xmage.de:17171".to_string()), "presets wrong: {names:?}");

    let target = SavedServer::from_form("headless target", host, port, user, false)?;
    let key = target.key();
    let idx = match s.find(&key) {
        Some(i) => i,
        None => s.upsert(None, target),
    };
    let dup = s.duplicate(idx).context("duplicate")?;
    anyhow::ensure!(s.servers[dup].name.ends_with("(copy)"), "duplicate name");
    s.remove(dup);
    s.touch(idx);
    anyhow::ensure!(s.sorted().first() == Some(&idx), "most recently used server not first");
    s.profile = ProfileSettings { flag: "nz".into(), avatar_id: 17 };
    s.appearance = Appearance { theme: Theme::Light, font_scale: 1.2 };
    s.chat.add_ignore("example.invalid:1", "Spammer");
    // Reset last_used so the real connect below has to set it.
    s.servers[idx].last_used = 0;
    s.save_to(path)?;
    let text = std::fs::read_to_string(path)?;
    let back = ClientSettings::load_from(path)?.context("saved file missing")?;
    anyhow::ensure!(back == s, "roundtrip changed the settings");
    anyhow::ensure!(!text.lines().any(|l| l.trim_start().starts_with("password")), "a password field was written");
    println!("GPUI-TEST settings roundtrip ok path={} bytes={} servers={} sorted_first={:?}", path.display(), text.len(), back.servers.len(), back.servers[back.sorted()[0]].key());
    println!("GPUI-TEST presets ok {names:?}");
    Ok(key)
}

fn exercise(session: &Session, events: &crossbeam_channel::Receiver<xmage_client_core::Event>) -> anyhow::Result<()> {
    let mut state = LobbyState { server: session.server.clone(), ..Default::default() };
    state.set_snapshot(session.load_lobby());
    if let Some(e) = &state.last_refresh_error {
        anyhow::bail!("loading lobby failed: {e}");
    }
    println!(
        "GPUI-TEST connected server={} user={} users={:?} tables={}",
        session.server,
        session.user(),
        state.snapshot.users.iter().map(|u| u.name.as_str()).collect::<Vec<_>>(),
        state.snapshot.tables.len()
    );
    anyhow::ensure!(session.send_chat(PROBE)? == Sent::Server, "chat hook swallowed the probe message");
    let me = session.user().to_string();
    wait_for(session, events, &mut state, 15, |st| st.chat.iter().any(|l| l.kind == LineKind::Talk && l.user.as_deref() == Some(me.as_str()) && l.text.contains(PROBE)))
        .with_context(|| format!("no echo of {PROBE:?}"))?;

    check_plugin(session, &mut state)?;
    check_ignore(session, events, &mut state)?;

    // Refresh through the same path the lobby timer uses. The Java server rebuilds
    // its room user list on a timer, so give it a few seconds to list us.
    let until = Instant::now() + Duration::from_secs(12);
    loop {
        state.set_snapshot(session.load_lobby());
        if let Some(e) = &state.last_refresh_error {
            anyhow::bail!("refresh failed: {e}");
        }
        if state.snapshot.users.iter().any(|u| u.name == me) || Instant::now() >= until {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    let flag = state.snapshot.users.iter().find(|u| u.name == me).map(|u| u.flag.clone());
    println!(
        "GPUI-TEST users={:?} self_listed={} listed_flag={flag:?}",
        state.snapshot.users.iter().map(|u| format!("{} games={:?} ping={:?} online={:?}", u.name, u.games, u.ping, u.online)).collect::<Vec<_>>(),
        flag.is_some()
    );

    // Profile change while connected, as Settings → Save does.
    let new_profile = ProfileSettings { flag: "de".into(), avatar_id: 18 }.to_core(&settings::shared().snapshot().game);
    match session.client.set_profile(&new_profile) {
        Ok(()) => println!("GPUI-TEST set_profile ok flag=de"),
        Err(e) => anyhow::bail!("set_profile failed: {e:#}"),
    }
    println!("GPUI-TEST ok users={} tables={}", state.snapshot.users.len(), state.snapshot.tables.len());
    Ok(())
}

/// Pump `events` through the lobby model until it reports what `want` accepts.
fn wait_applied(session: &Session, events: &crossbeam_channel::Receiver<xmage_client_core::Event>, what: &str, secs: u64, want: impl Fn(&Applied) -> bool) -> anyhow::Result<()> {
    let mut state = LobbyState::default();
    let deadline = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < deadline {
        let Some(batch) = model::drain_events(events, Duration::from_millis(250)) else { anyhow::bail!("event channel closed") };
        for ev in batch {
            let applied = state.apply_event(ev, session.chat);
            if want(&applied) {
                return Ok(());
            }
            if let Applied::Disconnected(why) = applied {
                anyhow::bail!("disconnected: {why}");
            }
        }
    }
    anyhow::bail!("timed out after {secs}s waiting for {what}")
}

/// The table flow through the same model code the window uses: A creates a
/// passworded table (basic lands), B (a second session in this process) finds
/// it in the lobby list, is refused with a wrong password, joins, both see the
/// seats, both leave. Then A creates a table against a computer player.
/// Skipped with a note when the server has no tables (the Rust server).
fn check_tables(a: &Session, a_events: &crossbeam_channel::Receiver<xmage_client_core::Event>, opts: &ConnectOptions) -> anyhow::Result<()> {
    let info = match a.server_info() {
        Ok(i) => i,
        Err(e) if table_model::not_implemented(&e) => {
            println!("GPUI-TEST tables skipped (server has no tables): {e:#}");
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    println!(
        "GPUI-TEST tables server: game_types={} deck_types={} seat_choices={:?}",
        info.game_types.len(),
        info.deck_types.len(),
        info.seat_choices().iter().map(xmage_client_core::tables::player_type_label).collect::<Vec<_>>()
    );
    let mut form = NewTableForm::from_settings(&NewTableSettings::default(), &info);
    form.name = "gpui headless table".into();
    form.password = "pw".into();
    form.deck = DeckSource::BasicLands;
    let table = match a.create_table(&form) {
        Ok(id) => id,
        Err(e) if table_model::not_implemented(&e) => {
            println!("GPUI-TEST tables skipped (create_table not implemented by this server): {e:#}");
            return Ok(());
        }
        Err(e) => return Err(e.context("create table")),
    };
    println!("GPUI-TEST table created id={table} game={:?} deck_type={:?} seats={}", form.game_type, form.deck_type, form.seats.len());
    wait_applied(a, a_events, "A JOINED_TABLE", 10, |ap| *ap == Applied::JoinedTable(table))?;
    let owner = a.is_table_owner(table)?;
    let w = a.waiting(table)?.context("table vanished after create")?;
    println!("GPUI-TEST A joined (JOINED_TABLE) owner={owner} name={:?} state={:?} players={:?}", w.name, w.state_text, w.players());
    anyhow::ensure!(owner && w.taken() == 1 && w.passworded, "unexpected waiting snapshot {w:?}");

    let mut b_opts = opts.clone();
    b_opts.user = format!("{}2", opts.user);
    b_opts.password = String::new();
    let (b, b_events) = Session::open(&b_opts).context("second session")?;
    let r = (|| -> anyhow::Result<()> {
        // The server caches room tables for a few seconds.
        let started = Instant::now();
        let row = loop {
            let snap = b.load_lobby()?;
            if let Some(row) = snap.visible_tables(TableFilter::Waiting).into_iter().find(|t| t.id == table) {
                break row.clone();
            }
            anyhow::ensure!(started.elapsed() < Duration::from_secs(15), "B never saw the table in the lobby list");
            std::thread::sleep(Duration::from_millis(500));
        };
        println!(
            "GPUI-TEST B sees table after {}ms: name={:?} owner={:?} seats={:?} state={:?} passworded={} waiting={}",
            started.elapsed().as_millis(),
            row.name,
            row.owner,
            row.seats,
            row.state,
            row.passworded,
            row.waiting
        );
        anyhow::ensure!(row.passworded && row.waiting, "row flags wrong");
        match b.join_table(table, &DeckSource::BasicLands, "wrong") {
            Ok(()) => anyhow::bail!("join with a wrong password succeeded"),
            Err(e) => println!("GPUI-TEST B wrong password refused: {e:#}"),
        }
        b.join_table(table, &DeckSource::BasicLands, "pw").context("B join")?;
        wait_applied(&b, &b_events, "B JOINED_TABLE", 10, |ap| *ap == Applied::JoinedTable(table))?;
        let w = a.waiting(table)?.context("table vanished after B joined")?;
        let kinds: Vec<String> = w.seats.iter().map(|s| s.kind.clone()).collect();
        println!("GPUI-TEST seats now players={:?} kinds={kinds:?} state={:?} ready={}", w.players(), w.state_text, w.ready());
        anyhow::ensure!(w.players().contains(&a.user().to_string()) && w.players().contains(&b.user().to_string()), "both players not seated");
        anyhow::ensure!(!b.is_table_owner(table)?, "B thinks it owns the table");
        if let Some(secs) = std::env::var("GPUI_TEST_HOLD_SECS").ok().and_then(|s| s.parse::<u64>().ok()) {
            println!("GPUI-TEST holding the table for {secs}s");
            std::thread::sleep(Duration::from_secs(secs));
        }
        b.leave_table(table).context("B leave")?;
        let w = a.waiting(table)?.context("table vanished after B left")?;
        println!("GPUI-TEST B left; players={:?} state={:?}", w.players(), w.state_text);
        Ok(())
    })();
    b.close();
    if let Err(e) = r {
        let _ = a.leave_table(table);
        return Err(e);
    }
    a.leave_table(table).context("A leave")?;
    let gone = (0..10).any(|_| {
        let g = matches!(a.waiting(table), Ok(None));
        if !g {
            std::thread::sleep(Duration::from_millis(500));
        }
        g
    });
    println!("GPUI-TEST A (owner) left; table gone={gone}");
    anyhow::ensure!(gone, "table still exists after the owner left");

    // Against a computer player, as the New Table dialog seats one.
    let mut ai = NewTableForm::from_settings(&NewTableSettings::default(), &info);
    ai.name = "gpui headless vs AI".into();
    ai.seats = vec![PlayerType::HUMAN, PlayerType::COMPUTER_MAD];
    let id = a.create_table(&ai).context("create AI table")?;
    wait_applied(a, a_events, "A JOINED_TABLE (AI table)", 10, |ap| *ap == Applied::JoinedTable(id))?;
    let w = a.waiting(id)?.context("AI table vanished")?;
    let seats: Vec<String> = w.seats.iter().map(|s| format!("{} / {}", s.player.as_deref().unwrap_or("empty"), s.kind)).collect();
    println!("GPUI-TEST AI table seats={seats:?} state={:?} ready={}", w.state_text, w.ready());
    a.leave_table(id).context("leave AI table")?;
    anyhow::ensure!(w.players().contains(&table_model::computer_name(1)) && w.ready(), "computer player not seated or table not ready");
    println!("GPUI-TEST tables ok");
    Ok(())
}

/// A whole game against a computer player through the game screen's model:
/// create a 1-win Two Player Duel with the built-in red-green deck and a
/// COMPUTER_MAD seat, start it, take START_GAME, join the game and its chat,
/// then answer every prompt with [`AutoPolicy`] until the game ends or turn 6,
/// where we concede and quit the match.
fn check_game(a: &Session, events: &crossbeam_channel::Receiver<xmage_client_core::Event>) -> anyhow::Result<()> {
    use std::collections::BTreeMap;
    use xmage_client_core::Event;

    let info = match a.server_info() {
        Ok(i) => i,
        Err(e) if table_model::not_implemented(&e) => {
            println!("GPUI-TEST game skipped (server has no tables): {e:#}");
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    let mut form = NewTableForm::from_settings(&NewTableSettings::default(), &info);
    form.name = "gpui headless game".into();
    form.wins = 1;
    form.deck = DeckSource::TestDeck;
    form.seats = vec![PlayerType::HUMAN, PlayerType::COMPUTER_MAD];
    let table = a.create_table(&form).context("create game table")?;
    wait_applied(a, events, "JOINED_TABLE (game table)", 10, |ap| *ap == Applied::JoinedTable(table))?;
    let ready = (0..20).any(|_| {
        let r = a.waiting(table).ok().flatten().is_some_and(|w| w.ready());
        if !r {
            std::thread::sleep(Duration::from_millis(250));
        }
        r
    });
    anyhow::ensure!(ready, "game table never became ready to start");
    a.start_match(table).context("start match")?;
    println!("GPUI-TEST game table {table} started: {:?} / {:?}, deck {:?} vs Computer - mad", form.game_type, form.deck_type, table_model::deck_label(&form.deck));

    // START_GAME through the lobby model, exactly as the window opens the game screen.
    let mut lobby = LobbyState::default();
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut early: Vec<Event> = Vec::new();
    let (game, player) = 'wait: loop {
        anyhow::ensure!(Instant::now() < deadline, "no START_GAME within 30s");
        let Some(batch) = model::drain_events(events, Duration::from_millis(250)) else { anyhow::bail!("event channel closed") };
        for ev in batch {
            if crate::game::model::is_game_event(&ev) || matches!(ev, Event::Chat { chat_id, .. } if chat_id != a.chat) {
                early.push(ev);
                continue;
            }
            match lobby.apply_event(ev, a.chat) {
                Applied::GameStarted { table: t, game, player } if t == table => break 'wait (game, player),
                Applied::Disconnected(why) => anyhow::bail!("disconnected: {why}"),
                _ => {}
            }
        }
    };
    println!("GPUI-TEST START_GAME game={game} player={player}");
    let game_started = Instant::now();

    let mut gm = GameModel::new(table, game, player);
    for ev in &early {
        gm.apply(ev);
    }
    let chat = a.join_game(game, &settings::shared().snapshot().game).context("join game")?;
    gm.set_chat(chat);
    println!("GPUI-TEST joined game; chat={chat}");

    let mut policy = AutoPolicy::default();
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut answers = 0usize;
    let mut last_turn = -1;
    let mut conceded = false;
    let mut max_lands = 0usize;
    let mut max_creatures = 0usize;
    let mut cast: Vec<String> = Vec::new();
    let mut over_at: Option<Instant> = None;
    let started = Instant::now();
    let limit = Duration::from_secs(420);
    loop {
        if started.elapsed() > limit {
            anyhow::bail!("game did not finish in {}s: {}", limit.as_secs(), crate::game::model::summary(&gm.state));
        }
        let Some(batch) = model::drain_events(events, Duration::from_millis(200)) else { anyhow::bail!("event channel closed") };
        for ev in batch {
            match &ev {
                Event::Disconnected(why) => anyhow::bail!("disconnected: {why}"),
                Event::UserRequest(r) => println!("GPUI-TEST user request {:?}: {:?}", r.title, r.message),
                Event::Game(xmage_client_core::GameEvent::Error { message, .. }) => println!("GPUI-TEST game error: {}", model::strip_html(message)),
                _ => {}
            }
            gm.apply(&ev);
        }
        let st = &gm.state;
        if let (Some(me), Some(_)) = (st.me(), st.view.as_ref()) {
            let b = crate::game::model::battlefield(me);
            max_lands = max_lands.max(b.lands.len());
            max_creatures = max_creatures.max(b.creatures.len());
        }
        if st.turn() != last_turn {
            last_turn = st.turn();
            println!("GPUI-TEST turn (+{:.1}s): {}", game_started.elapsed().as_secs_f32(), crate::game::model::summary(st));
        }
        if gm.is_over() {
            let since = *over_at.get_or_insert_with(Instant::now);
            if st.end_info.is_some() || since.elapsed() > Duration::from_secs(10) {
                break;
            }
            continue;
        }
        if st.turn() >= 6 && !conceded {
            conceded = true;
            println!("GPUI-TEST turn {} reached: conceding", st.turn());
            crate::game::model::send(&a.client, game, player, &Answer::Concede)?;
            continue;
        }
        if conceded {
            continue;
        }
        let Some(ans) = policy.answer(st) else { continue };
        let kind = st.prompt.as_ref().map(|p| format!("{:?}", p.kind)).unwrap_or_default();
        let msg = st.prompt.as_ref().map(|p| model::strip_html(&p.message)).unwrap_or_default();
        let what = ans.describe(st);
        if let Answer::Click(id) = &ans {
            if st.hand().iter().any(|c| c.id == *id) {
                cast.push(what.trim_start_matches("click ").to_string());
            }
        }
        *kinds.entry(kind.clone()).or_default() += 1;
        answers += 1;
        if answers <= 40 || answers % 25 == 0 {
            println!("GPUI-TEST prompt #{answers} {kind} {msg:?} -> {what}");
        }
        crate::game::model::send(&a.client, game, player, &ans).with_context(|| format!("answering {kind} {msg:?}"))?;
        gm.state.answered();
    }
    let result = gm.result().unwrap_or_default();
    // Wall time from START_GAME to GAME_OVER (not to the END_GAME_INFO wait after it).
    let played = over_at.unwrap_or_else(Instant::now).duration_since(game_started);
    println!(
        "GPUI-TEST game over after {:.1}s and {} turns (concede at turn 6): {result:?}",
        played.as_secs_f32(),
        gm.state.turn()
    );
    println!("GPUI-TEST answered {answers} prompts {kinds:?}; played from hand {cast:?}; max my lands={max_lands} creatures={max_creatures}");
    let log = &gm.log;
    println!("GPUI-TEST game log lines={} chat lines={}", log.len(), gm.chat.len());
    for l in log.iter().take(4).chain(log.iter().skip(log.len().saturating_sub(4))) {
        println!("GPUI-TEST   log: {}", l.text);
    }
    // Quit the match (already over after one game; the server may say so) and leave the chat.
    match crate::game::model::send(&a.client, game, player, &Answer::QuitMatch) {
        Ok(()) => println!("GPUI-TEST quit match ok"),
        Err(e) => println!("GPUI-TEST quit match: {e:#}"),
    }
    let _ = a.client.chat_leave(chat);
    anyhow::ensure!(gm.state.end_info.is_some(), "no END_GAME_INFO");
    anyhow::ensure!(answers > 0 && !log.is_empty(), "no prompts answered or no game log");
    anyhow::ensure!(max_lands > 0, "never got a land onto the battlefield");
    println!("GPUI-TEST game ok table={}", gm.table_id);
    Ok(())
}

/// Watching through the GUI's state machine. A second session (USER + "h")
/// hosts HUMAN vs COMPUTER_MAD with spectators allowed and answers its prompts
/// with [`AutoPolicy`] on a thread (seat 0 is always the human creator, so an
/// AI-only table is impossible). We `roomWatchTable`, take `WATCHGAME` through
/// [`LobbyState`] as the lobby does, `gameWatchStart` + game chat, print each
/// turn's label, switch perspective once, then `gameWatchStop`.
fn check_watch(a: &Session, events: &crossbeam_channel::Receiver<xmage_client_core::Event>, opts: &ConnectOptions) -> anyhow::Result<()> {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use xmage_client_core::Event;

    let info = match a.server_info() {
        Ok(i) => i,
        Err(e) if table_model::not_implemented(&e) => {
            println!("GPUI-TEST watch skipped (server has no tables): {e:#}");
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    let mut host_opts = ConnectOptions::new(opts.host.clone(), opts.port, format!("{}h", opts.user));
    host_opts.profile = opts.profile.clone();
    let (h, h_events) = Session::open(&host_opts).context("host connect")?;
    let mut form = NewTableForm::from_settings(&NewTableSettings::default(), &info);
    form.name = "gpui watch test".into();
    form.wins = 1;
    form.spectators = true;
    form.deck = DeckSource::TestDeck;
    form.seats = vec![PlayerType::HUMAN, PlayerType::COMPUTER_MAD];
    let table = h.create_table(&form).context("host: create table")?;
    let ready = (0..20).any(|_| {
        let r = h.waiting(table).ok().flatten().is_some_and(|w| w.ready());
        if !r {
            std::thread::sleep(Duration::from_millis(250));
        }
        r
    });
    anyhow::ensure!(ready, "watch table never became ready");
    let stop = Arc::new(AtomicBool::new(false));
    let host_thread = {
        let (h, stop) = (h.clone(), stop.clone());
        std::thread::spawn(move || host_play(&h, &h_events, &stop))
    };
    h.start_match(table).context("host: start match")?;
    println!("GPUI-TEST watch table {table} started by {}h (spectators allowed)", opts.user);

    // Screenshot hook: `GPUI_TEST_HOST_ONLY_SECS=N` just hosts (and plays) the
    // game for N seconds so a GUI can watch it with `--lobby watch-first`.
    let host_only = std::env::var("GPUI_TEST_HOST_ONLY_SECS").ok().and_then(|s| s.parse::<u64>().ok());
    let result = (|| -> anyhow::Result<()> {
        if let Some(secs) = host_only {
            println!("GPUI-TEST watch host-only: holding the game {secs}s");
            std::thread::sleep(Duration::from_secs(secs));
            return Ok(());
        }
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            match a.watch_table(table) {
                Ok(()) => break,
                Err(e) if Instant::now() > deadline => return Err(e.context("roomWatchTable")),
                Err(_) => std::thread::sleep(Duration::from_millis(500)),
            }
        }
        println!("GPUI-TEST watch roomWatchTable ok");
        let mut lobby = LobbyState::default();
        let mut gm: Option<GameModel> = None;
        let mut pending: Vec<Event> = Vec::new();
        let (mut last_turn, mut named, mut switched, mut updates) = (-1, 0, false, 0usize);
        let deadline = Instant::now() + Duration::from_secs(240);
        loop {
            anyhow::ensure!(Instant::now() < deadline, "watch timed out (updates={updates})");
            let Some(batch) = model::drain_events(events, Duration::from_millis(200)) else { anyhow::bail!("event channel closed") };
            for ev in batch {
                if crate::game::model::is_game_event(&ev) || matches!(ev, Event::Chat { chat_id, .. } if chat_id != a.chat) {
                    match gm.as_mut() {
                        Some(g) => {
                            if g.apply(&ev) {
                                updates += 1;
                            }
                        }
                        None => pending.push(ev),
                    }
                    continue;
                }
                match lobby.apply_event(ev, a.chat) {
                    Applied::WatchGame { table: t, game } if t == table && gm.is_none() => {
                        println!("GPUI-TEST watch WATCHGAME game={game}");
                        let mut g = GameModel::watching(table, game);
                        let chat = a.watch_game(game).context("gameWatchStart")?;
                        g.set_chat(chat);
                        for e in pending.drain(..) {
                            g.apply(&e);
                        }
                        println!("GPUI-TEST watch gameWatchStart ok; chat={chat}");
                        gm = Some(g);
                    }
                    Applied::Disconnected(why) => anyhow::bail!("disconnected: {why}"),
                    _ => {}
                }
            }
            let Some(g) = gm.as_mut() else { continue };
            anyhow::ensure!(g.state.prompt.is_none(), "a watcher was given a prompt");
            let turn = g.state.view.as_ref().map(|v| v.turn).unwrap_or(-1);
            if turn != last_turn && turn >= 0 {
                last_turn = turn;
                let label = g.state.turn_label();
                let me = g.state.me().map(|p| p.name.clone()).unwrap_or_default();
                println!("GPUI-TEST watch {} (perspective {me})", lower_first(&label));
                anyhow::ensure!(!label.contains(" · 's turn"), "unnamed turn label {label:?}");
                if !g.state.active_player_name().is_empty() {
                    named += 1;
                }
                if !switched && turn >= 2 {
                    if let Some((id, name)) = g.players().into_iter().find(|(id, _)| *id != g.player_id()) {
                        g.set_perspective(id);
                        switched = true;
                        let opp: Vec<String> = g.state.opponents().iter().map(|p| p.name.clone()).collect();
                        println!("GPUI-TEST watch perspective -> {name} (opponents now {opp:?})");
                    }
                }
                if turn >= 5 {
                    break;
                }
            }
            if g.is_over() {
                println!("GPUI-TEST watch game over: {:?}", g.result());
                break;
            }
        }
        let g = gm.context("no WATCHGAME")?;
        a.stop_watching(g.game_id(), g.chat_id).context("gameWatchStop")?;
        println!("GPUI-TEST watch stop_watching ok: {updates} updates, {named} named turns, log lines={}", g.log.len());
        anyhow::ensure!(named > 0 && switched, "watch incomplete (named={named}, switched={switched})");
        Ok(())
    })();
    stop.store(true, Ordering::Relaxed);
    let host_result = host_thread.join().map_err(|_| anyhow::anyhow!("host thread panicked"))?;
    let _ = h.leave_table(table);
    h.close();
    result?;
    host_result.context("host")?;
    println!("GPUI-TEST watch ok");
    Ok(())
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().chain(c).collect(),
        None => String::new(),
    }
}

/// The watch test's host: join the game on START_GAME and answer with
/// [`AutoPolicy`] until the game ends or `stop`, then concede and quit.
fn host_play(h: &Session, events: &crossbeam_channel::Receiver<xmage_client_core::Event>, stop: &std::sync::atomic::AtomicBool) -> anyhow::Result<()> {
    use xmage_client_core::Event;
    let mut gm: Option<GameModel> = None;
    let mut policy = AutoPolicy::default();
    // Screenshot hook: `GPUI_TEST_HOST_CHAT=1` says something in the game chat each turn.
    let chatty = std::env::var_os("GPUI_TEST_HOST_CHAT").is_some();
    let (mut chat, mut said_turn) = (None, -1);
    let deadline = Instant::now() + Duration::from_secs(300);
    while Instant::now() < deadline {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            if let Some(g) = &gm {
                if !g.is_over() {
                    let _ = crate::game::model::send(&h.client, g.game_id(), g.player_id(), &Answer::Concede);
                    std::thread::sleep(Duration::from_millis(800));
                }
                let _ = crate::game::model::send(&h.client, g.game_id(), g.player_id(), &Answer::QuitMatch);
            }
            return Ok(());
        }
        let Some(batch) = model::drain_events(events, Duration::from_millis(200)) else { anyhow::bail!("host event channel closed") };
        for ev in batch {
            match &ev {
                Event::StartGame { table_id, game_id, player_id } if gm.is_none() => {
                    chat = Some(h.join_game(*game_id, &settings::shared().snapshot().game)?);
                    gm = Some(GameModel::new(*table_id, *game_id, *player_id));
                }
                Event::Disconnected(why) => anyhow::bail!("host disconnected: {why}"),
                _ => {
                    if let Some(g) = gm.as_mut() {
                        g.apply(&ev);
                    }
                }
            }
        }
        let Some(g) = gm.as_mut() else { continue };
        if g.is_over() {
            continue;
        }
        let turn = g.state.turn();
        if chatty && turn > said_turn && turn >= 1 {
            if let Some(c) = chat {
                said_turn = turn;
                let line = ["gl hf!", "nice draw", "hmm, thinking…", "your move", "good game so far"][(turn as usize) % 5];
                let _ = h.client.chat_send(c, line);
            }
        }
        if let Some(ans) = policy.answer(&g.state) {
            // Play at a human-ish pace so the watcher sees the turns go by
            // (`GPUI_TEST_HOST_DELAY_MS` slows it for screenshots).
            let delay = std::env::var("GPUI_TEST_HOST_DELAY_MS").ok().and_then(|s| s.parse().ok()).unwrap_or(150);
            std::thread::sleep(Duration::from_millis(delay));
            crate::game::model::send(&h.client, g.game_id(), g.player_id(), &ans)?;
            g.state.answered();
        }
    }
    Ok(())
}

/// Pump events into `state` until `done` holds or `secs` pass. Prints new lines.
fn wait_for(
    session: &Session,
    events: &crossbeam_channel::Receiver<xmage_client_core::Event>,
    state: &mut LobbyState,
    secs: u64,
    done: impl Fn(&LobbyState) -> bool,
) -> anyhow::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(secs);
    let mut seen = state.chat.len();
    loop {
        if done(state) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            anyhow::bail!("timed out after {secs}s");
        }
        let Some(batch) = model::drain_events(events, Duration::from_millis(250)) else {
            anyhow::bail!("event channel closed");
        };
        for ev in batch {
            if let Applied::Disconnected(why) = state.apply_event(ev, session.chat) {
                anyhow::bail!("disconnected: {why}");
            }
        }
        for line in &state.chat[seen.min(state.chat.len())..] {
            println!("GPUI-TEST chat [{}] {:?} {}: {}", line.time, line.kind, line.user.as_deref().unwrap_or("-"), line.text);
        }
        seen = state.chat.len();
    }
}

/// `/hello` must be answered locally by a client plugin and never reach the server.
fn check_plugin(session: &Session, state: &mut LobbyState) -> anyhow::Result<()> {
    let lines = match session.send_chat("/hello")? {
        Sent::Local(lines) => lines,
        other => anyhow::bail!("/hello was not handled by a client plugin: {other:?}"),
    };
    for l in &lines {
        state.push(l.clone());
    }
    let reply = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" | ");
    println!("GPUI-TEST plugin reply={reply:?}");
    anyhow::ensure!(lines.iter().all(|l| l.kind == LineKind::Plugin), "plugin reply not marked as a plugin line");
    anyhow::ensure!(reply.contains("Hello"), "plugin reply has no \"Hello\"");
    Ok(())
}

fn local_reply(session: &Session, cmd: &str) -> anyhow::Result<String> {
    match session.send_chat(cmd)? {
        Sent::Local(lines) => Ok(lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" | ")),
        other => anyhow::bail!("{cmd} was not handled locally: {other:?}"),
    }
}

/// `/ignore` ourselves, check our next line is hidden, then `/unignore`.
fn check_ignore(session: &Session, events: &crossbeam_channel::Receiver<xmage_client_core::Event>, state: &mut LobbyState) -> anyhow::Result<()> {
    let me = session.user().to_string();
    let r = local_reply(session, &format!("/ignore {me}"))?;
    anyhow::ensure!(r.starts_with("Ignoring"), "/ignore reply {r:?}");
    let list = local_reply(session, "/ignorelist")?;
    anyhow::ensure!(list.contains(&me), "/ignorelist reply {list:?}");
    let saved = ClientSettings::load_from(&settings::shared().path)?.context("settings file")?;
    anyhow::ensure!(saved.chat.is_ignored(&session.server, &me), "ignore not saved to client.toml");

    let hidden_before = state.hidden;
    anyhow::ensure!(session.send_chat(IGNORED_PROBE)? == Sent::Server, "probe not sent");
    wait_for(session, events, state, 10, |st| st.hidden > hidden_before).context("ignored line never arrived")?;
    anyhow::ensure!(!state.chat.iter().any(|l| l.text.contains(IGNORED_PROBE)), "ignored user's line was shown");

    let r = local_reply(session, &format!("/unignore {me}"))?;
    anyhow::ensure!(r.starts_with("No longer"), "/unignore reply {r:?}");
    println!("GPUI-TEST ignore ok hidden={} list={list:?}", state.hidden - hidden_before);
    Ok(())
}
