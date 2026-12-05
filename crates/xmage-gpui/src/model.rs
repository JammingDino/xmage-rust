//! View-model for the lobby: everything except drawing. No GPUI types here, so
//! the window and `--headless-test` share one code path.
//!
//! `MageClient` is blocking: every function that talks to the server must be
//! called off the UI thread.

use anyhow::{Context as _, Result};
use crossbeam_channel::Receiver;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use uuid::Uuid;
use xmage_client_core::{ChatMessage, ConnectOptions, Event, MageClient, MessageType, TableState, TableView, UsersView};
use xmage_plugin_api::{PluginHost, Side};

use crate::chat::{self, Outgoing};

/// Client-side WASM plugins, loaded once at startup.
pub struct ClientPlugins {
    pub host: Option<PluginHost>,
    pub dir: std::path::PathBuf,
    /// Why loading failed, if it did. Chat still works without plugins.
    pub error: Option<String>,
}

impl ClientPlugins {
    fn load() -> Self {
        let dir = xmage_config::Config::load().plugins_dir();
        match PluginHost::load_dir(&dir, Side::Client) {
            Ok(h) => ClientPlugins { host: Some(h), dir, error: None },
            Err(e) => ClientPlugins { host: None, dir, error: Some(format!("{e:#}")) },
        }
    }

    pub fn names(&self) -> Vec<String> {
        self.host.as_ref().map(|h| h.names()).unwrap_or_default()
    }

    /// One-line summary for the chat log / test output.
    pub fn describe(&self) -> String {
        match (&self.host, &self.error) {
            (_, Some(e)) => format!("Client plugins not loaded from {}: {e}", self.dir.display()),
            (Some(h), None) => {
                let cmds: Vec<String> = h.commands().into_iter().map(|(c, _)| c).collect();
                format!("Client plugins: {:?} commands: {:?}", h.names(), cmds)
            }
            (None, None) => "No client plugins".into(),
        }
    }
}

static PLUGINS: OnceLock<Arc<ClientPlugins>> = OnceLock::new();

/// The process-wide client plugin host. The first call loads it (blocking);
/// `main` calls this at startup.
pub fn plugins() -> Arc<ClientPlugins> {
    PLUGINS.get_or_init(|| Arc::new(ClientPlugins::load())).clone()
}

/// Result of [`Session::send_chat`].
#[derive(Debug, PartialEq)]
pub enum Sent {
    /// Nothing to send (blank line).
    Nothing,
    /// Went to the server.
    Server,
    /// Handled locally by a client plugin; these lines should be shown.
    Local(Vec<ChatLine>),
}

/// `config.toml` defaults: seed the first saved server and supply its password.
#[derive(Clone, Debug)]
pub struct LoginDefaults {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
}

impl LoginDefaults {
    pub fn from_config() -> Self {
        let c = xmage_config::Config::load();
        LoginDefaults { host: c.server.host, port: c.server.port, user: c.client.username, password: c.client.password }
    }
}

/// A logged-in session with the main room's chat joined.
pub struct Session {
    pub client: Arc<MageClient>,
    pub room: Uuid,
    pub chat: Uuid,
    pub server: String,
}

impl Session {
    /// Blocking: connect, log in, find the main room and join its chat.
    pub fn open(opts: &ConnectOptions) -> Result<(Arc<Session>, Receiver<Event>)> {
        let (client, events) = MageClient::connect(opts).with_context(|| format!("Could not connect to {}:{}", opts.host, opts.port))?;
        let setup = (|| -> Result<(Uuid, Uuid)> {
            let room = client.main_room_id().context("main room")?;
            let chat = client.chat_find_by_room(room).context("find room chat")?;
            client.chat_join(chat).context("join room chat")?;
            Ok((room, chat))
        })();
        match setup {
            Ok((room, chat)) => {
                let server = format!("{}:{}", opts.host, opts.port);
                Ok((Arc::new(Session { client, room, chat, server }), events))
            }
            Err(e) => {
                client.disconnect();
                Err(e)
            }
        }
    }

    pub fn user(&self) -> &str {
        self.client.user()
    }

    /// Blocking: fetch users and tables of the main room.
    pub fn load_lobby(&self) -> Result<LobbySnapshot> {
        let users = self.client.room_users(self.room).context("room users")?;
        let tables = self.client.room_tables(self.room).context("room tables")?;
        Ok(LobbySnapshot::from_views(&users.users_view, &tables))
    }

    /// Blocking: send a line to the main room chat, through the plugin hook.
    pub fn send_chat(&self, text: &str) -> Result<Sent> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(Sent::Nothing);
        }
        if text.starts_with('/') {
            let shared = crate::settings::shared();
            let (handled, saved) = shared.update(|s| chat::ignore_command(text, &self.server, &mut s.chat));
            if let Some((lines, _changed)) = handled {
                let mut out: Vec<ChatLine> = lines.into_iter().map(ChatLine::local).collect();
                if let Err(e) = saved {
                    out.push(ChatLine::local(format!("Could not save settings: {e:#}")));
                }
                return Ok(Sent::Local(out));
            }
        }
        match chat::outgoing_chat(&plugins(), &self.chat.to_string(), self.user(), text) {
            Outgoing::Send(out) => {
                self.client.chat_send(self.chat, &out).context("send chat")?;
                Ok(Sent::Server)
            }
            Outgoing::Local(replies) => Ok(Sent::Local(replies.into_iter().map(ChatLine::plugin).collect())),
        }
    }

    /// Blocking: log out.
    pub fn close(&self) {
        let _ = self.client.chat_leave(self.chat);
        self.client.disconnect();
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct UserRow {
    pub name: String,
    pub games: String,
    pub ping: String,
    pub online: String,
    pub flag: String,
}

/// Splits the server's ping info (Java `User.getPingInfo()`), e.g.
/// `"12ms (avg: 15ms)  (online: 1:05; seen: 3 sec ago)"`, into (`"12ms"`, `"1:05"`).
/// Disconnected/offline users come back as (`""`, `"discon. 12 secs"`/`"Offline"`).
pub fn split_ping(info: &str) -> (String, String) {
    let info = info.trim();
    if let Some(rest) = info.strip_prefix("(discon. ") {
        return (String::new(), format!("discon. {}", rest.trim_end_matches(')')));
    }
    let online = info.split_once("online: ").map(|(_, r)| r.split([';', ')']).next().unwrap_or("").to_string()).unwrap_or_default();
    let ping = info.split_whitespace().next().filter(|p| p.ends_with("ms")).unwrap_or("");
    (ping.to_string(), if online.is_empty() && !info.contains('(') { info.to_string() } else { online })
}

#[derive(Clone, Debug, PartialEq)]
pub struct TableRow {
    pub id: Uuid,
    pub name: String,
    pub game_type: String,
    pub deck_type: String,
    pub owner: String,
    pub seats: String,
    pub state: String,
    pub waiting: bool,
    /// A game is being played (watchable when `spectators`).
    pub running: bool,
    pub passworded: bool,
    pub spectators: bool,
}

/// Which tables the lobby lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TableFilter {
    /// Only tables still waiting for players.
    #[default]
    Waiting,
    All,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LobbySnapshot {
    pub users: Vec<UserRow>,
    pub tables: Vec<TableRow>,
}

impl LobbySnapshot {
    pub fn from_views(users: &[UsersView], tables: &[TableView]) -> Self {
        let mut users: Vec<UserRow> = users
            .iter()
            .map(|u| {
                let (ping, online) = split_ping(&u.info_ping);
                UserRow { name: u.user_name.clone(), games: u.info_games.clone(), ping, online, flag: u.flag_name.clone() }
            })
            .collect();
        users.sort_by_key(|u| u.name.to_lowercase());
        let mut tables: Vec<TableRow> = tables
            .iter()
            .map(|t| {
                let state = match (&t.table_state, t.table_state_text.is_empty()) {
                    (_, false) => t.table_state_text.clone(),
                    (Some(s), true) => title_case(&format!("{s:?}")),
                    (None, true) => String::new(),
                };
                TableRow {
                    id: t.table_id,
                    name: t.table_name.clone(),
                    game_type: t.game_type.to_string(),
                    deck_type: t.deck_type.clone(),
                    owner: t.controller_name.clone(),
                    seats: t.seats_info.clone(),
                    state,
                    waiting: t.table_state == Some(TableState::WAITING),
                    running: matches!(t.table_state, Some(TableState::DUELING) | Some(TableState::SIDEBOARDING)),
                    passworded: t.passworded,
                    spectators: t.spectators_allowed,
                }
            })
            .collect();
        tables.sort_by(|a, b| b.waiting.cmp(&a.waiting).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        LobbySnapshot { users, tables }
    }

    pub fn visible_tables(&self, filter: TableFilter) -> Vec<&TableRow> {
        self.tables.iter().filter(|t| filter == TableFilter::All || t.waiting).collect()
    }

    pub fn table(&self, id: Uuid) -> Option<&TableRow> {
        self.tables.iter().find(|t| t.id == id)
    }
}

/// `READY_TO_START` -> `Ready to start`.
pub fn title_case(s: &str) -> String {
    let lower = s.replace('_', " ").to_lowercase();
    let mut c = lower.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    /// A user talking.
    Talk,
    /// Whisper to or from us.
    Whisper,
    /// Server/status text without a speaker.
    Status,
    /// Local notice (connection, errors).
    Local,
    /// Local reply from a client plugin.
    Plugin,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChatLine {
    /// Local `HH:MM`.
    pub time: String,
    pub user: Option<String>,
    pub text: String,
    pub kind: LineKind,
}

impl ChatLine {
    pub fn from_message(m: &ChatMessage) -> Self {
        let kind = match m.message_type {
            Some(MessageType::TALK) => LineKind::Talk,
            Some(MessageType::WHISPER_FROM) | Some(MessageType::WHISPER_TO) => LineKind::Whisper,
            _ if m.username.is_empty() => LineKind::Status,
            Some(MessageType::USER_INFO) | Some(MessageType::STATUS) => LineKind::Status,
            _ => LineKind::Talk,
        };
        let user = if m.username.is_empty() || kind == LineKind::Status { None } else { Some(m.username.clone()) };
        ChatLine { time: hhmm(m.time.0), user, text: strip_html(&m.message), kind }
    }

    pub fn local(text: impl Into<String>) -> Self {
        ChatLine { time: hhmm(now_millis()), user: None, text: text.into(), kind: LineKind::Local }
    }

    pub fn plugin(reply: String) -> Self {
        ChatLine { kind: LineKind::Plugin, ..ChatLine::local(format!("[plugin] {reply}")) }
    }
}

fn now_millis() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Java millis -> local `HH:MM` (falls back to now for a zero date).
fn hhmm(millis: i64) -> String {
    use chrono::{Local, TimeZone};
    let millis = if millis <= 0 { now_millis() } else { millis };
    match Local.timestamp_millis_opt(millis).single() {
        Some(t) => t.format("%H:%M").to_string(),
        None => String::new(),
    }
}

/// Server messages carry Swing HTML (`<font color=...>`); show plain text.
pub fn strip_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

/// What an event means for the lobby, after it has been applied.
#[derive(Debug, PartialEq)]
pub enum Applied {
    Nothing,
    ChatAdded,
    /// `JOINED_TABLE`: we have a seat; show the waiting panel.
    JoinedTable(Uuid),
    /// `START_GAME` for a table we sit at: open the game screen.
    GameStarted { table: Uuid, game: Uuid, player: Uuid },
    /// `WATCHGAME` after `roomWatchTable`: open the game screen as a watcher.
    WatchGame { table: Uuid, game: Uuid },
    Disconnected(String),
}

/// The lobby's live state: latest snapshot plus the chat log.
#[derive(Default)]
pub struct LobbyState {
    pub snapshot: LobbySnapshot,
    pub chat: Vec<ChatLine>,
    pub last_refresh_error: Option<String>,
    /// `host:port`, for the per-server ignore list. Empty = no filtering.
    pub server: String,
    /// Lines dropped because the speaker is ignored.
    pub hidden: usize,
}

/// Oldest lines are dropped past this.
const CHAT_LIMIT: usize = 1000;

impl LobbyState {
    pub fn apply_event(&mut self, ev: Event, room_chat: Uuid) -> Applied {
        match ev {
            Event::Chat { chat_id, message } if chat_id == room_chat => {
                let line = ChatLine::from_message(&message);
                if let Some(user) = &line.user {
                    if !self.server.is_empty() && crate::settings::shared().get().chat.is_ignored(&self.server, user) {
                        self.hidden += 1;
                        return Applied::Nothing;
                    }
                }
                self.push(line);
                Applied::ChatAdded
            }
            Event::Chat { .. } => Applied::Nothing,
            Event::ServerMessage { text } => {
                self.push(ChatLine { kind: LineKind::Status, ..ChatLine::local(strip_html(&text)) });
                Applied::ChatAdded
            }
            Event::Disconnected(why) => Applied::Disconnected(why),
            Event::JoinedTable { table_id, .. } => Applied::JoinedTable(table_id),
            Event::StartGame { table_id, game_id, player_id } => Applied::GameStarted { table: table_id, game: game_id, player: player_id },
            Event::WatchGame { table_id, game_id, .. } => Applied::WatchGame { table: table_id, game: game_id },
            // Other callbacks (tournaments, games) are not the lobby's business.
            _ => Applied::Nothing,
        }
    }

    pub fn push(&mut self, line: ChatLine) {
        self.chat.push(line);
        if self.chat.len() > CHAT_LIMIT {
            let excess = self.chat.len() - CHAT_LIMIT;
            self.chat.drain(..excess);
        }
    }

    pub fn set_snapshot(&mut self, r: Result<LobbySnapshot>) -> bool {
        match r {
            Ok(s) => {
                self.last_refresh_error = None;
                let changed = s != self.snapshot;
                self.snapshot = s;
                changed
            }
            Err(e) => {
                self.last_refresh_error = Some(format!("{e:#}"));
                true
            }
        }
    }
}

/// Wait up to `wait` for the first event, then take whatever else is queued.
/// `None` when the channel is closed.
pub fn drain_events(rx: &Receiver<Event>, wait: Duration) -> Option<Vec<Event>> {
    use crossbeam_channel::RecvTimeoutError;
    let first = match rx.recv_timeout(wait) {
        Ok(e) => e,
        Err(RecvTimeoutError::Timeout) => return Some(Vec::new()),
        Err(RecvTimeoutError::Disconnected) => return None,
    };
    let mut v = vec![first];
    v.extend(rx.try_iter().take(500));
    Some(v)
}

/// How often the lobby re-reads users and tables.
pub const REFRESH_EVERY: Duration = Duration::from_secs(5);

#[cfg(test)]
mod tests {
    use super::split_ping;

    #[test]
    fn splits_java_ping_info() {
        let s = |a: &str| split_ping(a);
        assert_eq!(s("12ms (avg: 15ms)  (online: 1:05; seen: 3 sec ago)"), ("12ms".into(), "1:05".into()));
        assert_eq!(s("<1ms (avg: <1ms)  (online: 0:00; seen: 0 sec ago)"), ("<1ms".into(), "0:00".into()));
        assert_eq!(s("  (online: 0:02; seen: 9 sec ago)"), ("".into(), "0:02".into()));
        assert_eq!(s(" (discon. 12 secs)"), ("".into(), "discon. 12 secs".into()));
        assert_eq!(s(" Offline"), ("".into(), "Offline".into()));
    }
}
