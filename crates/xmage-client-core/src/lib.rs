//! Typed XMage client over the JBoss bisocket transport: `MageServer` calls plus a
//! stream of pushed callbacks, decoded into [`Event`]s. Blocking API — call it
//! from a background thread (the GPUI client uses its background executor).

use anyhow::{anyhow, Context, Result};
use crossbeam_channel::{unbounded, Receiver, Sender};
use javaser::{FromJava, ToJava};
use jboss_remoting::{ClientEvent, ClientOptions, RemoteError, RemotingClient};
pub use jboss_remoting::{Proxy, ProxyKind};
use xmage_proto::mage::players::net::{SkipPrioritySteps, UserData, UserSkipPrioritySteps};

pub mod account;
pub mod deck;
pub mod game;
pub mod tables;
pub use game::{GameEvent, GameState, Prompt, PromptKind};
/// Raw Java values (e.g. the `data` of [`MageClient::send_action`]).
pub use javaser::Value;

/// A UUID as a Java value, for `send_action` data.
pub fn uuid_value(u: Uuid) -> Value {
    uuid(u)
}
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;
use xmage_proto::server_methods as m;

pub use xmage_proto::mage::interfaces::callback::{ClientCallback, ClientCallbackMethod};
pub use xmage_proto::mage::interfaces::ServerState;
pub use xmage_proto::mage::constants::TableState;
pub use xmage_proto::mage::utils::MageVersion;
pub use xmage_proto::mage::view::{
    ChatMessage, ChatMessage_MessageColor as MessageColor, ChatMessage_MessageType as MessageType, RoomUsersView, TableView, UsersView,
};

/// How to reach and log into a server.
#[derive(Clone, Debug)]
pub struct ConnectOptions {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    /// Version we claim; the Java server refuses clients whose major/minor/release differ.
    pub version: MageVersion,
    /// What other players see: flag and avatar (sent as `UserData`).
    pub profile: Profile,
    /// Connect through a SOCKS5 / HTTP CONNECT proxy.
    pub proxy: Option<Proxy>,
}

impl ConnectOptions {
    pub fn new(host: impl Into<String>, port: u16, user: impl Into<String>) -> Self {
        ConnectOptions {
            host: host.into(),
            port,
            user: user.into(),
            password: String::new(),
            version: default_version(),
            profile: Profile::default(),
            proxy: None,
        }
    }

    fn client_options(&self) -> ClientOptions {
        ClientOptions { proxy: self.proxy.clone(), ..ClientOptions::default() }
    }
}

/// The user-visible part of `UserData` the Java client lets you edit outside games.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    /// Flag image name without extension, as in the Java client (`world`, `nz`, `de`…).
    pub flag: String,
    /// Avatar id, [`MIN_AVATAR_ID`]..=[`MAX_AVATAR_ID`]; servers reset anything else to the default.
    pub avatar_id: i32,
    /// Game preferences sent in the same `UserData`.
    pub game: GamePrefs,
}

impl Default for Profile {
    fn default() -> Self {
        Profile { flag: "world".into(), avatar_id: DEFAULT_AVATAR_ID, game: GamePrefs::default() }
    }
}

/// Which steps to stop in (`SkipPrioritySteps`): `true` = stop and give me priority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StopSteps {
    pub upkeep: bool,
    pub draw: bool,
    pub main1: bool,
    pub before_combat: bool,
    pub end_of_combat: bool,
    pub main2: bool,
    pub end_of_turn: bool,
}

impl Default for StopSteps {
    /// Java client default (`PreferencesDialog.loadPhases`): stop in every step.
    fn default() -> Self {
        StopSteps { upkeep: true, draw: true, main1: true, before_combat: true, end_of_combat: true, main2: true, end_of_turn: true }
    }
}

/// The game part of the Java `PreferencesDialog` that goes into `UserData`.
/// Defaults are the Java client's with no saved preferences (`PreferencesDialog.loadPhases`
/// / `getUserData`), which differ from the server-side `UserData.getDefaultUserDataView`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GamePrefs {
    /// `manaPoolAutomatic`: pay costs from the pool automatically.
    pub mana_autopay: bool,
    /// `manaPoolAutomaticRestricted`: autopay only when one way to pay exists.
    pub mana_autopay_only_one: bool,
    pub use_first_mana_ability: bool,
    pub confirm_empty_mana_pool: bool,
    pub stop_on_declare_attackers: bool,
    pub stop_on_declare_blockers_with_zero: bool,
    pub stop_on_declare_blockers_with_any: bool,
    pub stop_on_all_main_phases: bool,
    pub stop_on_all_end_phases: bool,
    pub stop_on_new_stack_objects: bool,
    pub your_turn: StopSteps,
    pub opponent_turn: StopSteps,
    /// `passPriorityCast` / `passPriorityActivation`: pass priority automatically after casting / activating.
    pub pass_priority_cast: bool,
    pub pass_priority_activation: bool,
    pub auto_order_trigger: bool,
    /// 0 = never, 1 = when only one target is possible (default), 2 = always when possible.
    pub auto_target_level: i32,
    pub use_same_settings_for_replacement_effects: bool,
    pub allow_request_show_hand_cards: bool,
    pub ask_move_to_grave_order: bool,
}

impl Default for GamePrefs {
    fn default() -> Self {
        GamePrefs {
            mana_autopay: true,
            mana_autopay_only_one: true,
            use_first_mana_ability: false,
            confirm_empty_mana_pool: true,
            stop_on_declare_attackers: true,
            stop_on_declare_blockers_with_zero: false,
            stop_on_declare_blockers_with_any: true,
            stop_on_all_main_phases: false,
            stop_on_all_end_phases: false,
            stop_on_new_stack_objects: false,
            your_turn: StopSteps::default(),
            opponent_turn: StopSteps::default(),
            pass_priority_cast: false,
            pass_priority_activation: false,
            auto_order_trigger: true,
            auto_target_level: 1,
            use_same_settings_for_replacement_effects: true,
            allow_request_show_hand_cards: true,
            ask_move_to_grave_order: true,
        }
    }
}

/// `mage.constants.Constants` avatar range.
pub const MIN_AVATAR_ID: i32 = 10;
pub const MAX_AVATAR_ID: i32 = 32;
pub const DEFAULT_AVATAR_ID: i32 = 10;

impl Profile {
    /// A full `UserData` built from the flag, avatar and [`GamePrefs`], as
    /// `PreferencesDialog.getUserData()` does.
    pub fn user_data(&self, user_id_str: &str) -> UserData {
        let g = &self.game;
        let steps = |s: &StopSteps| {
            Some(Box::new(SkipPrioritySteps {
                upkeep: s.upkeep,
                draw: s.draw,
                main1: s.main1,
                before_combat: s.before_combat,
                end_of_combat: s.end_of_combat,
                main2: s.main2,
                end_of_turn: s.end_of_turn,
            }))
        };
        UserData {
            group_id: 1, // UserGroup.PLAYER
            avatar_id: if (MIN_AVATAR_ID..=MAX_AVATAR_ID).contains(&self.avatar_id) { self.avatar_id } else { DEFAULT_AVATAR_ID },
            allow_request_show_hand_cards: g.allow_request_show_hand_cards,
            confirm_empty_mana_pool: g.confirm_empty_mana_pool,
            user_skip_priority_steps: Some(Box::new(UserSkipPrioritySteps {
                stop_on_declare_attackers: g.stop_on_declare_attackers,
                stop_on_declare_blockers_with_zero_permanents: g.stop_on_declare_blockers_with_zero,
                stop_on_declare_blockers_with_any_permanents: g.stop_on_declare_blockers_with_any,
                stop_on_all_main_phases: g.stop_on_all_main_phases,
                stop_on_all_end_phases: g.stop_on_all_end_phases,
                stop_on_stack_new_objects: g.stop_on_new_stack_objects,
                your_turn: steps(&g.your_turn),
                opponent_turn: steps(&g.opponent_turn),
            })),
            flag_name: if self.flag.is_empty() { "world".into() } else { self.flag.clone() },
            ask_move_to_grave_order: g.ask_move_to_grave_order,
            mana_pool_automatic: g.mana_autopay,
            mana_pool_automatic_restricted: g.mana_autopay_only_one,
            pass_priority_cast: g.pass_priority_cast,
            pass_priority_activation: g.pass_priority_activation,
            auto_order_trigger: g.auto_order_trigger,
            auto_target_level: g.auto_target_level.clamp(0, 2),
            use_same_settings_for_replacement_effects: g.use_same_settings_for_replacement_effects,
            use_first_mana_ability: g.use_first_mana_ability,
            user_id_str: user_id_str.to_string(),
            ..UserData::default()
        }
    }
}

/// Like the Java client's `user.name:os.name:userNames:MAC`, minus the MAC.
pub fn user_id_str(user: &str) -> String {
    let os_user = std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default();
    format!("{os_user}:{}:,{user}:", std::env::consts::OS)
}

fn version_string(v: &MageVersion) -> String {
    format!("{}.{}.{}-{}", v.major, v.minor, v.release, v.release_info)
}

/// Open the transport without logging in (registration / password reset).
pub(crate) fn open_remote(opts: &ConnectOptions) -> Result<(Arc<RemotingClient>, Receiver<ClientEvent>)> {
    RemotingClient::connect(&opts.host, opts.port, opts.client_options())
        .map_err(remote_err)
        .with_context(|| match &opts.proxy {
            Some(p) => format!("connecting to {}:{} via proxy {}:{}", opts.host, opts.port, p.host, p.port),
            None => format!("connecting to {}:{}", opts.host, opts.port),
        })
}

/// The XMage version this build speaks (matches the schema it was generated from).
pub fn default_version() -> MageVersion {
    MageVersion { major: 1, minor: 4, release: 63, build_time: "rust".into(), release_info: "V2".into() }
}

/// Something the server pushed.
#[derive(Clone, Debug)]
pub enum Event {
    Chat { chat_id: Uuid, message: ChatMessage },
    /// `SERVER_MESSAGE` / `SHOW_USERMESSAGE`.
    ServerMessage { text: String },
    /// `JOINED_TABLE`: we have a seat at a table (or tournament) and should show its waiting panel.
    JoinedTable { room_id: Uuid, table_id: Uuid, tournament: bool },
    /// `START_GAME`: the match started; `player_id` is our player in `game_id`.
    StartGame { table_id: Uuid, game_id: Uuid, player_id: Uuid },
    /// `WATCHGAME`: the server accepted `roomWatchTable`; open a watcher view on `game_id`
    /// and call [`MageClient::watch_game`] (as Java's `GamePanel.watchGame` does).
    WatchGame { table_id: Uuid, parent_table_id: Uuid, game_id: Uuid },
    /// `START_TOURNAMENT` / `START_DRAFT` / `CONSTRUCT` / `SIDEBOARD` and other
    /// table-level messages we do not act on yet.
    TableMessage { method: ClientCallbackMethod, message: Box<xmage_proto::mage::view::TableClientMessage> },
    /// `GAME_*` and `END_GAME_INFO`.
    Game(GameEvent),
    /// `USER_REQUEST_DIALOG`: a question with up to three buttons, each mapped to a `PlayerAction`
    /// (concede confirmations, hand-reveal / rollback permission requests).
    UserRequest(Box<game::UserRequestMessage>),
    /// Any other callback, undecoded beyond the envelope.
    Callback { method: ClientCallbackMethod, object_id: Uuid, message_id: i32, data: Value },
    Disconnected(String),
}

/// A logged-in session.
pub struct MageClient {
    remote: Arc<RemotingClient>,
    user: String,
    closed: Arc<AtomicBool>,
    /// Recent ping round trips (ms) and the info string sent with the next ping, as Java's SessionImpl does.
    pings: std::sync::Mutex<(std::collections::VecDeque<u128>, String)>,
}

pub(crate) fn remote_err(e: RemoteError) -> anyhow::Error {
    match e {
        RemoteError::Exception { class, message, .. } if class == "mage.MageException" => anyhow!("{message}"),
        other => anyhow!(other),
    }
}

impl MageClient {
    /// Connect, log in and start the event pump and keep-alive pinger.
    pub fn connect(opts: &ConnectOptions) -> Result<(Arc<MageClient>, Receiver<Event>)> {
        let (remote, raw) = open_remote(opts)?;
        let user_id = user_id_str(&opts.user);
        let client = Arc::new(MageClient { remote, user: opts.user.clone(), closed: Arc::new(AtomicBool::new(false)), pings: Default::default() });
        let reg = xmage_proto::registry();
        let ok = client
            .call(
                &m::connect_user::METHOD,
                vec![
                    Value::string(&opts.user),
                    Value::string(&opts.password),
                    Value::string(client.session_id()),
                    Value::string(""),
                    opts.version.to_java(reg),
                    Value::string(&user_id),
                ],
            )
            .context("connectUser")?;
        if !bool::from_java(&ok).unwrap_or(false) {
            client.disconnect();
            return Err(anyhow!("server refused login for {}", opts.user));
        }
        // Like SessionImpl.connect: send the profile right after login.
        // Not fatal: an older/minimal server may not implement it.
        let ud = opts.profile.user_data(&user_id);
        if let Err(e) = client
            .call(
                &m::connect_set_user_data::METHOD,
                vec![
                    Value::string(client.session_id()),
                    ud.to_java(reg),
                    Value::string(&version_string(&opts.version)),
                    Value::string(&user_id),
                ],
            )
        {
            tracing::warn!("connectSetUserData failed (profile not sent): {e:#}");
        }
        let (tx, rx) = unbounded();
        spawn_pump(raw, tx, client.closed.clone());
        spawn_pinger(Arc::downgrade(&client));
        Ok((client, rx))
    }

    /// The XMage session id (what `sessionId` parameters take).
    pub fn session_id(&self) -> &str {
        &self.remote.csid
    }

    pub fn user(&self) -> &str {
        &self.user
    }

    pub fn is_connected(&self) -> bool {
        !self.closed.load(Ordering::SeqCst) && !self.remote.is_closed()
    }

    /// Raw call by method descriptor.
    pub fn call(&self, method: &m::Method, params: Vec<Value>) -> Result<Value> {
        self.remote.invoke(method.name, params, method.signature).map_err(remote_err)
    }

    fn call_as<T: FromJava>(&self, method: &m::Method, params: Vec<Value>) -> Result<T> {
        let v = self.call(method, params)?;
        T::from_java(&v).map_err(|e| anyhow!("{}: decoding result: {e}", method.name))
    }

    pub fn server_state(&self) -> Result<ServerState> {
        self.call_as(&m::get_server_state::METHOD, vec![])
    }

    pub fn main_room_id(&self) -> Result<Uuid> {
        self.call_as(&m::server_get_main_room_id::METHOD, vec![])
    }

    /// Users in a room (the server returns a one-element list of `RoomUsersView`).
    pub fn room_users(&self, room: Uuid) -> Result<RoomUsersView> {
        let v: Vec<RoomUsersView> = self.call_as(&m::room_get_users::METHOD, vec![uuid(room)])?;
        Ok(v.into_iter().next().unwrap_or_default())
    }

    pub fn room_tables(&self, room: Uuid) -> Result<Vec<TableView>> {
        self.call_as(&m::room_get_all_tables::METHOD, vec![uuid(room)])
    }

    pub fn chat_find_by_room(&self, room: Uuid) -> Result<Uuid> {
        self.call_as(&m::chat_find_by_room::METHOD, vec![uuid(room)])
    }

    pub fn chat_join(&self, chat: Uuid) -> Result<()> {
        self.call(&m::chat_join::METHOD, vec![uuid(chat), Value::string(self.session_id()), Value::string(&self.user)])?;
        Ok(())
    }

    pub fn chat_leave(&self, chat: Uuid) -> Result<()> {
        self.call(&m::chat_leave::METHOD, vec![uuid(chat), Value::string(self.session_id())])?;
        Ok(())
    }

    pub fn chat_send(&self, chat: Uuid, text: &str) -> Result<()> {
        self.call(&m::chat_send_message::METHOD, vec![uuid(chat), Value::string(&self.user), Value::string(text)])?;
        Ok(())
    }

    /// Change flag / avatar while connected (`connectSetUserData`, as the Java
    /// client does after saving preferences).
    pub fn set_profile(&self, profile: &Profile) -> Result<()> {
        let id = user_id_str(&self.user);
        self.call(
            &m::connect_set_user_data::METHOD,
            vec![Value::string(self.session_id()), profile.user_data(&id).to_java(xmage_proto::registry()), Value::Null, Value::Null],
        )?;
        Ok(())
    }

    /// Keep-alive ping. Sends the previous round trip as `"12ms (avg: 15ms)"`, like the Java client,
    /// which the server shows in the user list.
    pub fn ping(&self) -> Result<bool> {
        let info = self.pings.lock().unwrap().1.clone();
        let start = std::time::Instant::now();
        let ok = self.call_as(&m::ping::METHOD, vec![Value::string(self.session_id()), Value::string(info)])?;
        let ms = start.elapsed().as_millis();
        let mut p = self.pings.lock().unwrap();
        p.0.push_back(ms);
        if p.0.len() > 10 {
            p.0.pop_front();
        }
        let avg = p.0.iter().sum::<u128>() / p.0.len() as u128;
        let fmt = |v: u128| if v > 0 { format!("{v}ms") } else { "<1ms".into() };
        p.1 = format!("{} (avg: {})", fmt(ms), fmt(avg));
        Ok(ok)
    }

    pub fn disconnect(&self) {
        if !self.closed.swap(true, Ordering::SeqCst) {
            self.remote.disconnect();
        }
    }
}

impl Drop for MageClient {
    fn drop(&mut self) {
        self.disconnect();
    }
}

fn uuid(u: Uuid) -> Value {
    u.to_java(xmage_proto::registry())
}

/// Decode one pushed `ClientCallback` value into an [`Event`].
pub fn decode_callback(v: &Value) -> Result<Event> {
    let cb = ClientCallback::from_java(v).map_err(|e| anyhow!("bad ClientCallback: {e}"))?;
    let data = javaser::unzip_if_zipped(&cb.data).map_err(|e| anyhow!("unzipping callback: {e}"))?;
    let method = cb.method.unwrap_or_default();
    Ok(match method {
        ClientCallbackMethod::CHATMESSAGE => {
            let message = ChatMessage::from_java(&data).map_err(|e| anyhow!("bad ChatMessage: {e}"))?;
            Event::Chat { chat_id: cb.object_id, message }
        }
        ClientCallbackMethod::SERVER_MESSAGE | ClientCallbackMethod::SHOW_USERMESSAGE => {
            let text = match data.as_str() {
                Some(s) => s.to_string(),
                // SERVER_MESSAGE carries a ChatMessage.
                None if data.as_object().is_some() => ChatMessage::from_java(&data).map(|m| m.message).unwrap_or_else(|_| format!("{data:?}")),
                None => javaser::jdk::list_elements(&data)
                    .map(|l| l.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join("\n"))
                    .unwrap_or_else(|| format!("{data:?}")),
            };
            Event::ServerMessage { text }
        }
        ClientCallbackMethod::JOINED_TABLE => {
            let t = xmage_proto::mage::view::TableClientMessage::from_java(&data).map_err(|e| anyhow!("bad TableClientMessage: {e}"))?;
            Event::JoinedTable { room_id: t.room_id, table_id: t.current_table_id, tournament: t.flag }
        }
        ClientCallbackMethod::START_GAME => {
            let t = xmage_proto::mage::view::TableClientMessage::from_java(&data).map_err(|e| anyhow!("bad TableClientMessage: {e}"))?;
            Event::StartGame { table_id: t.current_table_id, game_id: t.game_id, player_id: t.player_id }
        }
        ClientCallbackMethod::WATCHGAME => {
            let t = xmage_proto::mage::view::TableClientMessage::from_java(&data).map_err(|e| anyhow!("bad TableClientMessage: {e}"))?;
            Event::WatchGame { table_id: t.current_table_id, parent_table_id: t.parent_table_id, game_id: cb.object_id }
        }
        ClientCallbackMethod::USER_REQUEST_DIALOG => {
            let r = game::UserRequestMessage::from_java(&data).map_err(|e| anyhow!("bad UserRequestMessage: {e}"))?;
            Event::UserRequest(Box::new(r))
        }
        method if game::is_game_callback(&method) => match game::decode_game_callback(&method, cb.object_id, cb.message_id, &data) {
            Some(r) => Event::Game(r?),
            None => Event::Callback { method, object_id: cb.object_id, message_id: cb.message_id, data },
        },
        method if is_table_message(&method) => match xmage_proto::mage::view::TableClientMessage::from_java(&data) {
            Ok(t) => Event::TableMessage { method, message: Box::new(t) },
            Err(_) => Event::Callback { method, object_id: cb.object_id, message_id: cb.message_id, data },
        },
        method => Event::Callback { method, object_id: cb.object_id, message_id: cb.message_id, data },
    })
}

fn is_table_message(m: &ClientCallbackMethod) -> bool {
    matches!(
        m.java_name(),
        "START_TOURNAMENT" | "START_DRAFT" | "SIDEBOARD" | "VIEW_SIDEBOARD" | "CONSTRUCT" | "SHOW_TOURNAMENT" | "REPLAY_GAME"
    )
}

fn spawn_pump(raw: Receiver<ClientEvent>, tx: Sender<Event>, closed: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("xmage-events".into())
        .spawn(move || {
            for ev in raw {
                let out = match ev {
                    ClientEvent::Callback(v) => match decode_callback(&v) {
                        Ok(e) => e,
                        Err(e) => {
                            tracing::warn!("{e}");
                            continue;
                        }
                    },
                    ClientEvent::Disconnected(why) => {
                        closed.store(true, Ordering::SeqCst);
                        Event::Disconnected(why)
                    }
                };
                if tx.send(out).is_err() {
                    return;
                }
            }
        })
        .expect("spawn event pump");
}

/// XMage clients ping every ~20 s so the server keeps the user active.
fn spawn_pinger(client: std::sync::Weak<MageClient>) {
    std::thread::Builder::new()
        .name("xmage-ping".into())
        .spawn(move || for n in 0.. {
            // Two quick pings first so the server has a measured round trip to show right away.
            std::thread::sleep(Duration::from_secs(if n < 2 { 1 } else { 20 }));
            let Some(c) = client.upgrade() else { return };
            if !c.is_connected() {
                return;
            }
            if let Err(e) = c.ping() {
                tracing::warn!("ping failed: {e}");
            }
        })
        .expect("spawn pinger");
}
