//! Lobby-level XMage server state: sessions, users, the main room, its table list
//! and chat rooms, plus the `MageServer` method dispatch.

use javaser::{conv::JDate, FromJava, ToJava, Value};
use jboss_remoting::{wire, Call, CallbackSender, CloseReason, Handler};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use uuid::Uuid;
use xmage_proto::mage::interfaces::callback::{ClientCallback, ClientCallbackMethod};
use xmage_proto::mage::interfaces::ServerState;
use xmage_proto::mage::players::net::UserData;
use xmage_proto::mage::utils::MageVersion;
use xmage_proto::mage::view::{
    ChatMessage, ChatMessage_MessageColor as Color, ChatMessage_MessageType as MsgType, RoomUsersView, TableView, UsersView,
};

/// Hook for chat commands (`/...`): `(user, chat, full text)` -> replies to show the sender,
/// or None if unhandled.
pub type CommandHook = Box<dyn Fn(&str, Uuid, &str) -> Option<Vec<String>> + Send + Sync>;

struct Session {
    sender: CallbackSender,
    user: Option<String>,
    next_message_id: i32,
    peer: Option<SocketAddr>,
    connected: Instant,
    ping_info: String,
    last_seen: Instant,
    /// Profile/preferences from `connectSetUserData` (flag, avatar, ...).
    user_data: Option<UserData>,
    client_version: String,
    user_id_str: String,
}

// mage.constants.Constants
const MIN_AVATAR_ID: i32 = 10;
const MAX_AVATAR_ID: i32 = 32;
const DEFAULT_AVATAR_ID: i32 = 10;

#[derive(Default)]
struct Chat {
    /// Member session ids, in join order.
    members: Vec<String>,
}

#[derive(Default)]
struct State {
    sessions: HashMap<String, Session>,
    /// user name -> session id
    users: HashMap<String, String>,
    chats: HashMap<Uuid, Chat>,
}

pub struct Lobby {
    pub version: MageVersion,
    pub main_room: Uuid,
    pub main_chat: Uuid,
    state: Mutex<State>,
    tables: Mutex<Vec<TableView>>,
    commands: Mutex<Vec<CommandHook>>,
    help_suffix: Mutex<String>,
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn escape_html(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '&' => o.push_str("&amp;"),
            '"' => o.push_str("&quot;"),
            _ => o.push(c),
        }
    }
    o
}

fn reg() -> &'static javaser::Registry {
    xmage_proto::registry()
}

fn mage_err(msg: impl AsRef<str>) -> Value {
    wire::mage_exception(msg.as_ref())
}

impl Lobby {
    pub fn new(version: MageVersion) -> Lobby {
        let main_chat = Uuid::new_v4();
        let mut st = State::default();
        st.chats.insert(main_chat, Chat::default());
        Lobby {
            version,
            main_room: Uuid::new_v4(),
            main_chat,
            state: Mutex::new(st),
            tables: Mutex::new(vec![]),
            commands: Mutex::new(vec![]),
            help_suffix: Mutex::new(String::new()),
        }
    }

    /// Register a `/command` handler (plugins).
    pub fn add_command_hook(&self, hook: CommandHook) {
        self.commands.lock().push(hook);
    }

    /// Extra `/help` text (plugin commands).
    pub fn set_help_suffix(&self, text: String) {
        *self.help_suffix.lock() = text;
    }

    fn extra_help(&self) -> String {
        self.help_suffix.lock().clone()
    }

    pub fn user_names(&self) -> Vec<String> {
        let mut v: Vec<String> = self.state.lock().users.keys().cloned().collect();
        v.sort();
        v
    }

    fn server_state(&self) -> ServerState {
        crate::server_state::stock(&self.version, false)
    }

    fn user_of(&self, csid: &str) -> Option<String> {
        self.state.lock().sessions.get(csid).and_then(|s| s.user.clone())
    }

    /// Push a chat message to every member of `chat`.
    pub fn broadcast(&self, chat: Uuid, user: Option<&str>, text: &str, color: Color, kind: MsgType) {
        let msg = ChatMessage {
            color: Some(color),
            message: text.to_string(),
            message_type: Some(kind),
            sound_to_play: None,
            time: JDate(now_ms()),
            turn_info: String::new(),
            username: user.unwrap_or_default().to_string(),
        };
        let mut data = msg.to_java(reg());
        if user.is_none() {
            // Java sends null for status lines; the client renders them without a name.
            if let Value::Object(o) = &mut data {
                std::sync::Arc::make_mut(o).set("username", Value::Null);
            }
        }
        if let Value::Object(o) = &mut data {
            std::sync::Arc::make_mut(o).set("turnInfo", Value::Null);
        }
        let members = self.state.lock().chats.get(&chat).map(|c| c.members.clone()).unwrap_or_default();
        for m in members {
            self.push(&m, ClientCallbackMethod::CHATMESSAGE, chat, data.clone());
        }
    }

    /// An info line only the given session sees (USER_INFO, like Java's broadcastInfoToUser).
    fn info_to(&self, csid: &str, chat: Uuid, text: &str) {
        let msg = ChatMessage {
            color: Some(Color::BLUE),
            message: text.to_string(),
            message_type: Some(MsgType::USER_INFO),
            time: JDate(now_ms()),
            ..Default::default()
        };
        let mut data = msg.to_java(reg());
        if let Value::Object(o) = &mut data {
            let o = std::sync::Arc::make_mut(o);
            o.set("username", Value::Null);
            o.set("turnInfo", Value::Null);
            o.set("soundToPlay", Value::Null);
        }
        self.push(csid, ClientCallbackMethod::CHATMESSAGE, chat, data);
    }

    fn push(&self, csid: &str, method: ClientCallbackMethod, object_id: Uuid, data: Value) {
        let mut st = self.state.lock();
        let Some(s) = st.sessions.get_mut(csid) else { return };
        s.next_message_id += 1;
        let cb = ClientCallback { message_id: s.next_message_id, data, method: Some(method), object_id };
        s.sender.send(cb.to_java(reg()));
    }

    fn connect_user(&self, call: &Call) -> Result<Value, Value> {
        let name = call.str_param(0).unwrap_or("").trim().to_string();
        let csid = call.str_param(2).unwrap_or("").to_string();
        let version = MageVersion::from_java(call.param(4)).unwrap_or_default();
        if (version.major, version.minor, version.release) != (self.version.major, self.version.minor, self.version.release) {
            return Err(mage_err(format!(
                "Wrong client version {}.{}.{}, expecting version {}.{}.{}",
                version.major, version.minor, version.release, self.version.major, self.version.minor, self.version.release
            )));
        }
        if name.len() < 3 || name.len() > 14 {
            return Err(mage_err("User name must be 3 to 14 characters"));
        }
        let mut st = self.state.lock();
        if !st.sessions.contains_key(&csid) {
            return Err(mage_err("Session not found (callback listener missing)"));
        }
        if let Some(other) = st.users.get(&name) {
            if other != &csid && st.sessions.contains_key(other) {
                return Err(mage_err(format!("User name {name} already in use")));
            }
        }
        st.users.insert(name.clone(), csid.clone());
        if let Some(s) = st.sessions.get_mut(&csid) {
            s.user = Some(name.clone());
            // Last param is userIdStr (MAC/OS id string; null from older clients).
            if let Some(id) = call.str_param(5) {
                s.user_id_str = id.to_string();
            }
        }
        tracing::info!("user {name} connected (session {csid})");
        Ok(Value::Bool(true))
    }

    /// `connectSetUserData(sessionId, userData, clientVersion, userIdStr)`, like Java's
    /// `Session.setUserData`: false until the session has logged in; a null clientVersion
    /// (profile change from settings) keeps the old one; out-of-range avatars are reset.
    fn set_user_data(&self, call: &Call) -> Result<Value, Value> {
        let csid = call.str_param(0).unwrap_or("");
        let mut st = self.state.lock();
        // Java's executeWithResult returns the negative result (false) for an invalid session.
        let Some(s) = st.sessions.get_mut(csid) else { return Ok(Value::Bool(false)) };
        if s.user.is_none() {
            return Ok(Value::Bool(false));
        }
        let mut ud = UserData::from_java(call.param(1))
            .map_err(|e| mage_err(format!("connectSetUserData: bad UserData: {e}")))?;
        if ud.avatar_id < MIN_AVATAR_ID || ud.avatar_id > MAX_AVATAR_ID {
            ud.avatar_id = DEFAULT_AVATAR_ID;
        }
        if let Some(v) = call.str_param(2) {
            s.client_version = v.to_string();
        }
        s.user_id_str = call.str_param(3).unwrap_or("").to_string();
        tracing::debug!("session {csid} userIdStr {:?}", s.user_id_str);
        tracing::info!(
            "user {} profile: flag {:?}, avatar {}, client {:?}",
            s.user.as_deref().unwrap_or("?"),
            ud.flag_name,
            ud.avatar_id,
            s.client_version
        );
        s.user_data = Some(ud);
        Ok(Value::Bool(true))
    }

    fn room_users(&self) -> RoomUsersView {
        let st = self.state.lock();
        let mut users: Vec<UsersView> = st
            .users
            .iter()
            .filter_map(|(name, csid)| {
                let s = st.sessions.get(csid)?;
                let mins = s.connected.elapsed().as_secs() / 60;
                // Same shape as Java's User.getPingInfo().
                let info_ping =
                    format!("{}  (online: {}:{:02}; seen: {} sec ago)", s.ping_info, mins / 60, mins % 60, s.last_seen.elapsed().as_secs());
                Some(UsersView {
                    user_name: name.clone(),
                    flag_name: s
                        .user_data
                        .as_ref()
                        .map(|u| u.flag_name.as_str())
                        .filter(|f| !f.is_empty())
                        .unwrap_or("world")
                        .to_string(),
                    info_games: String::new(),
                    info_ping,
                    match_history: String::new(),
                    tourney_history: String::new(),
                    ..Default::default()
                })
            })
            .collect();
        users.sort_by(|a, b| a.user_name.to_lowercase().cmp(&b.user_name.to_lowercase()));
        RoomUsersView { number_active_games: 0, number_game_threads: 0, number_max_games: 0, users_view: users }
    }

    fn chat_join(&self, chat: Uuid, csid: &str, user: &str) -> Result<Value, Value> {
        {
            let mut st = self.state.lock();
            let Some(c) = st.chats.get_mut(&chat) else { return Err(mage_err("Chat not found")) };
            if !c.members.iter().any(|m| m == csid) {
                c.members.push(csid.to_string());
            }
        }
        self.broadcast(chat, None, &format!("{user} has joined"), Color::BLUE, MsgType::STATUS);
        Ok(Value::Null)
    }

    fn chat_leave(&self, chat: Uuid, csid: &str, reason: &str) {
        let user = self.user_of(csid);
        let was = {
            let mut st = self.state.lock();
            st.chats.get_mut(&chat).map(|c| {
                let n = c.members.len();
                c.members.retain(|m| m != csid);
                n != c.members.len()
            })
        };
        if was == Some(true) && !reason.is_empty() {
            if let Some(u) = user {
                self.broadcast(chat, None, &format!("{u}{reason}"), Color::BLUE, MsgType::STATUS);
            }
        }
    }

    fn chat_send(&self, chat: Uuid, user: &str, text: &str) -> Result<Value, Value> {
        if text.starts_with('/') || text.starts_with('\\') {
            let csid = self.state.lock().users.get(user).cloned();
            if let Some(csid) = csid {
                let cmd = text.trim_start_matches(['/', '\\']);
                let mut replies = None;
                for hook in self.commands.lock().iter() {
                    if let Some(r) = hook(user, chat, text) {
                        replies = Some(r);
                        break;
                    }
                }
                if let Some(r) = replies {
                    // Plugin answers are public (e.g. dice rolls): everyone in the chat sees them.
                    for line in r {
                        self.broadcast(chat, None, &escape_html(&line), Color::BLUE, MsgType::STATUS);
                    }
                    return Ok(Value::Null);
                }
                let replies: Vec<String> = match cmd.split_whitespace().next().unwrap_or("").to_lowercase().as_str() {
                    "help" | "h" => vec![format!("Rust server commands: /help, /users{}", self.extra_help())],
                    "users" | "w" => vec![format!("Online: {}", self.user_names().join(", "))],
                    other => vec![format!("Unknown command /{other} — try /help")],
                };
                for r in replies {
                    self.info_to(&csid, chat, &r);
                }
                return Ok(Value::Null);
            }
        }
        if text.chars().count() > 500 {
            return Err(mage_err("Message too long"));
        }
        self.broadcast(chat, Some(user), &escape_html(text), Color::BLUE, MsgType::TALK);
        Ok(Value::Null)
    }

    fn not_implemented(&self, call: &Call) -> Result<Value, Value> {
        tracing::info!("not implemented: {}({})", call.method, call.sig.join(", "));
        Err(mage_err(format!("{} is not implemented by the Rust server yet (lobby and chat only)", call.method)))
    }
}

fn uuid_param(call: &Call, i: usize) -> Option<Uuid> {
    Uuid::from_java(call.param(i)).ok().filter(|u| !u.is_nil())
}

impl Handler for Lobby {
    fn invoke(&self, call: &Call) -> Result<Value, Value> {
        tracing::debug!("call {}", call.method);
        match call.method.as_str() {
            "connectUser" => self.connect_user(call),
            "connectAdmin" => Err(mage_err("Admin console is not supported by the Rust server")),
            "connectSetUserData" => self.set_user_data(call),
            "getServerState" => Ok(self.server_state().to_java(reg())),
            "ping" => {
                let csid = call.str_param(0).unwrap_or("");
                let mut st = self.state.lock();
                match st.sessions.get_mut(csid) {
                    Some(s) => {
                        if let Some(info) = call.str_param(1) {
                            s.ping_info = info.to_string();
                        }
                        s.last_seen = Instant::now();
                        Ok(Value::Bool(s.user.is_some()))
                    }
                    None => Ok(Value::Bool(false)),
                }
            }
            "serverGetMainRoomId" => Ok(self.main_room.to_java(reg())),
            "serverGetPromotionMessages" => Ok(javaser::jdk::array_list(vec![])),
            "serverAddFeedbackMessage" => Ok(Value::Null),
            "roomGetUsers" => Ok(javaser::jdk::array_list(vec![self.room_users().to_java(reg())])),
            "roomGetAllTables" => Ok(self.tables.lock().to_java(reg())),
            "roomGetFinishedMatches" => Ok(javaser::jdk::array_list(vec![])),
            "roomGetTableById" => Ok(Value::Null),
            "chatFindByRoom" => Ok(if uuid_param(call, 0) == Some(self.main_room) { self.main_chat.to_java(reg()) } else { Value::Null }),
            "chatFindByTable" | "chatFindByGame" | "chatFindByTournament" => Ok(Value::Null),
            "chatJoin" => {
                let chat = uuid_param(call, 0).ok_or_else(|| mage_err("chatJoin: missing chat id"))?;
                let csid = call.str_param(1).unwrap_or("").to_string();
                let user = call.str_param(2).map(str::to_string).or_else(|| self.user_of(&csid)).unwrap_or_default();
                self.chat_join(chat, &csid, &user)
            }
            "chatLeave" => {
                if let Some(chat) = uuid_param(call, 0) {
                    self.chat_leave(chat, call.str_param(1).unwrap_or(""), "");
                }
                Ok(Value::Null)
            }
            "chatSendMessage" => {
                let chat = uuid_param(call, 0).ok_or_else(|| mage_err("chatSendMessage: missing chat id"))?;
                self.chat_send(chat, call.str_param(1).unwrap_or(""), call.str_param(2).unwrap_or(""))
            }
            "adminGetUsers" => Ok(javaser::jdk::array_list(vec![])),
            _ => self.not_implemented(call),
        }
    }

    fn session_created(&self, csid: &str, sender: CallbackSender, peer: Option<SocketAddr>) {
        self.state.lock().sessions.insert(
            csid.to_string(),
            Session {
                sender,
                user: None,
                next_message_id: 0,
                peer,
                connected: Instant::now(),
                ping_info: String::new(),
                last_seen: Instant::now(),
                user_data: None,
                client_version: String::new(),
                user_id_str: String::new(),
            },
        );
    }

    fn session_closed(&self, csid: &str, reason: CloseReason) {
        let suffix = match reason {
            CloseReason::Disconnected => " has left XMage",
            CloseReason::LostConnection => " has lost connection",
            CloseReason::Kicked => " was disconnected by admin",
            CloseReason::Shutdown => "",
        };
        let chats: Vec<Uuid> = {
            let st = self.state.lock();
            st.chats.iter().filter(|(_, c)| c.members.iter().any(|m| m == csid)).map(|(k, _)| *k).collect()
        };
        // Remove from chats first so the leaver isn't pushed its own leave line.
        let user = self.user_of(csid);
        for chat in &chats {
            self.state.lock().chats.get_mut(chat).map(|c| c.members.retain(|m| m != csid));
        }
        if let Some(u) = &user {
            if !suffix.is_empty() {
                for chat in chats {
                    self.broadcast(chat, None, &format!("{u}{suffix}"), Color::BLUE, MsgType::STATUS);
                }
            }
        }
        let mut st = self.state.lock();
        if let Some(s) = st.sessions.remove(csid) {
            if let Some(u) = s.user {
                if st.users.get(&u).map(|c| c == csid).unwrap_or(false) {
                    st.users.remove(&u);
                }
                tracing::info!("user {u} disconnected ({reason:?}, peer {:?})", s.peer);
            }
        }
    }
}
