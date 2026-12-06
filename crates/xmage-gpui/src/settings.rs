//! Client settings: saved servers, profile, proxy, appearance and chat, kept in
//! `%APPDATA%\xmage-rust\client.toml` (override with `XMAGE_CLIENT_TOML`).
//!
//! Passwords are never written to the file. They live in the OS credential
//! store (Windows Credential Manager) under service `xmage-rust`, see [`secrets`].
//! No GPUI types here: the window and `--headless-test` share it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};

use crate::model::LoginDefaults;

/// Quick-pick servers, as in the Java client's connect dialog.
pub const PRESETS: &[(&str, &str, u16)] = &[
    ("LOCAL", "localhost", 17171),
    ("XMAGE.DE", "xmage.de", 17171),
    ("US", "us.xmage.today", 17171),
    ("EU", "eu.xmage.today", 17171),
    ("BETA", "beta.xmage.today", 17171),
];

/// Public server status page.
pub const STATUS_URL: &str = "http://xmage.today/servers/";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedServer {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub remember_password: bool,
    /// Unix millis of the last successful connect; 0 = never.
    pub last_used: i64,
}

impl Default for SavedServer {
    fn default() -> Self {
        SavedServer { name: String::new(), host: "localhost".into(), port: 17171, user: String::new(), remember_password: false, last_used: 0 }
    }
}

impl SavedServer {
    /// `user@host:port` — identifies the entry and its credential.
    pub fn key(&self) -> String {
        format!("{}@{}:{}", self.user, self.host, self.port)
    }

    /// `host:port`, the key for per-server chat settings.
    pub fn address(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    /// Validate the connect form into an entry (`last_used` = 0).
    pub fn from_form(name: &str, host: &str, port: &str, user: &str, remember_password: bool) -> Result<Self> {
        let host = host.trim();
        let user = user.trim();
        anyhow::ensure!(!host.is_empty(), "Enter a server host");
        anyhow::ensure!(!host.contains(char::is_whitespace), "The host can't contain spaces");
        anyhow::ensure!(!user.is_empty(), "Enter a username");
        let port: u16 = port.trim().parse().map_err(|_| anyhow::anyhow!("Port must be a number from 1 to 65535"))?;
        anyhow::ensure!(port != 0, "Port must be a number from 1 to 65535");
        Ok(SavedServer { name: name.trim().to_string(), host: host.to_string(), port, user: user.to_string(), remember_password, last_used: 0 })
    }

    /// The password to log in with: the stored one if remembered, else the
    /// `config.toml` password when this is the configured server and user.
    pub fn stored_password(&self, defaults: &LoginDefaults) -> Option<String> {
        if self.remember_password {
            if let Some(p) = secrets::get(&self.key()) {
                return Some(p);
            }
        }
        let configured = defaults.host.eq_ignore_ascii_case(&self.host) && defaults.port == self.port && defaults.user == self.user;
        (configured && !defaults.password.is_empty()).then(|| defaults.password.clone())
    }

    pub fn display_name(&self) -> String {
        if self.name.trim().is_empty() {
            self.address()
        } else {
            self.name.clone()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileSettings {
    pub flag: String,
    pub avatar_id: i32,
}

impl Default for ProfileSettings {
    fn default() -> Self {
        ProfileSettings { flag: "world".into(), avatar_id: DEFAULT_AVATAR_ID }
    }
}

pub use xmage_client_core::{DEFAULT_AVATAR_ID, MAX_AVATAR_ID, MIN_AVATAR_ID};

/// Servers reset avatar ids outside this range to the default.
pub fn valid_avatar(id: i32) -> bool {
    (MIN_AVATAR_ID..=MAX_AVATAR_ID).contains(&id)
}

impl ProfileSettings {
    /// The profile sent to the server: flag, avatar and the game preferences.
    pub fn to_core(&self, game: &GameSettings) -> xmage_client_core::Profile {
        xmage_client_core::Profile { flag: self.flag.clone(), avatar_id: self.avatar_id, game: game.to_core() }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyKind {
    #[default]
    None,
    Http,
    Socks,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxySettings {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub remember_password: bool,
}

impl Default for ProxySettings {
    fn default() -> Self {
        ProxySettings { kind: ProxyKind::None, host: String::new(), port: 1080, user: String::new(), remember_password: false }
    }
}

impl ProxySettings {
    /// Credential key for the proxy password.
    pub fn key(&self) -> String {
        format!("proxy:{}@{}:{}", self.user, self.host, self.port)
    }

    /// The proxy to hand to client-core, if one is configured.
    pub fn to_core(&self, password: &str) -> Option<xmage_client_core::Proxy> {
        let kind = match self.kind {
            ProxyKind::None => return None,
            ProxyKind::Http => xmage_client_core::ProxyKind::Http,
            ProxyKind::Socks => xmage_client_core::ProxyKind::Socks5,
        };
        if self.host.trim().is_empty() {
            return None;
        }
        Some(xmage_client_core::Proxy { kind, host: self.host.trim().to_string(), port: self.port, user: self.user.clone(), password: password.to_string() })
    }

    /// Stored proxy password, or the one typed this session.
    pub fn password(&self) -> String {
        if self.remember_password {
            if let Some(p) = secrets::get(&self.key()) {
                return p;
            }
        }
        SESSION_PROXY_PASSWORD.lock().map(|p| p.clone()).unwrap_or_default()
    }
}

/// Proxy password typed in Settings without "remember": kept for this run only.
pub static SESSION_PROXY_PASSWORD: Mutex<String> = Mutex::new(String::new());

/// Colour theme (palettes in `theme.rs`). Old files with `"dark"` / `"light"` load unchanged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Theme {
    #[default]
    Dark,
    Light,
    Midnight,
    Forest,
    #[serde(alias = "contrast", alias = "highcontrast")]
    HighContrast,
    Arena,
    Parchment,
}

/// Where the pass-priority buttons sit on the game screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PassButtons {
    /// In the prompt bar, beside the question.
    #[default]
    Bottom,
    /// A vertical strip along the right edge of the board.
    Right,
    /// A cluster above the hand, bottom-right (Arena-like).
    Floating,
}

impl PassButtons {
    pub const ALL: [PassButtons; 3] = [PassButtons::Bottom, PassButtons::Right, PassButtons::Floating];
    pub fn label(self) -> &'static str {
        match self {
            PassButtons::Bottom => "Bottom bar",
            PassButtons::Right => "Right edge",
            PassButtons::Floating => "Floating",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HandStyle {
    /// Cards side by side.
    #[default]
    Flat,
    /// Overlapping cards fanned on an arc; hover lifts, drag up plays.
    Arena,
}

impl HandStyle {
    pub const ALL: [HandStyle; 2] = [HandStyle::Flat, HandStyle::Arena];
    pub fn label(self) -> &'static str {
        match self {
            HandStyle::Flat => "Flat row",
            HandStyle::Arena => "Arena fan",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TableLayout {
    /// Opponent on top, stack in the middle, you below, log on the right.
    #[default]
    Classic,
    /// Avatars and life in the centre, creatures toward the centre line,
    /// floating stack, phase list on the left, log collapsed.
    Arena,
}

impl TableLayout {
    pub const ALL: [TableLayout; 2] = [TableLayout::Classic, TableLayout::Arena];
    pub fn label(self) -> &'static str {
        match self {
            TableLayout::Classic => "Classic",
            TableLayout::Arena => "Arena",
        }
    }
}

/// How the game screen looks and behaves (client-side only, never sent to the server).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TableSettings {
    pub layout: TableLayout,
    pub hand: HandStyle,
    pub pass_buttons: PassButtons,
    /// Pass priority automatically when nothing can be played (never for a
    /// question, a target, mana payment or attackers/blockers).
    pub auto_skip: bool,
    /// Log/chat side panel collapsed; `None` = the layout's default (Arena collapsed).
    pub log_collapsed: Option<bool>,
    /// Battlefield card size, 1.0 = default ([`CARD_SCALE_RANGE`]).
    pub card_scale: f32,
    /// Hand card size, 1.0 = default.
    pub hand_scale: f32,
    /// Game sounds (the Java client's `sounds/*.wav`).
    pub sounds: bool,
    /// Remembered trigger orders: each a list of trigger keys ("Source: rules
    /// text"), first resolves first. A set of triggers all named by one order is
    /// put on the stack without asking.
    pub trigger_orders: Vec<Vec<String>>,
}

pub const CARD_SCALE_RANGE: (f32, f32) = (0.6, 1.6);

impl Default for TableSettings {
    fn default() -> Self {
        TableSettings {
            layout: TableLayout::default(),
            hand: HandStyle::default(),
            pass_buttons: PassButtons::default(),
            auto_skip: false,
            log_collapsed: None,
            card_scale: 1.0,
            hand_scale: 1.0,
            sounds: true,
            trigger_orders: vec![],
        }
    }
}

impl TableSettings {
    pub fn log_collapsed(&self) -> bool {
        self.log_collapsed.unwrap_or(self.layout == TableLayout::Arena)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub theme: Theme,
    pub font_scale: f32,
}

impl Default for Appearance {
    fn default() -> Self {
        Appearance { theme: Theme::Dark, font_scale: 1.0 }
    }
}

pub const FONT_SCALE_RANGE: (f32, f32) = (0.8, 1.6);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatSettings {
    pub timestamps: bool,
    /// `host:port` -> ignored user names (lower-case comparison).
    pub ignore: BTreeMap<String, Vec<String>>,
}

impl Default for ChatSettings {
    fn default() -> Self {
        ChatSettings { timestamps: true, ignore: BTreeMap::new() }
    }
}

impl ChatSettings {
    pub fn ignored(&self, server: &str) -> &[String] {
        self.ignore.get(server).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn is_ignored(&self, server: &str, user: &str) -> bool {
        self.ignored(server).iter().any(|u| u.eq_ignore_ascii_case(user))
    }

    /// False if already ignored.
    pub fn add_ignore(&mut self, server: &str, user: &str) -> bool {
        let user = user.trim();
        if user.is_empty() || self.is_ignored(server, user) {
            return false;
        }
        let list = self.ignore.entry(server.to_string()).or_default();
        list.push(user.to_string());
        list.sort_by_key(|u| u.to_lowercase());
        true
    }

    /// False if not ignored.
    pub fn remove_ignore(&mut self, server: &str, user: &str) -> bool {
        let Some(list) = self.ignore.get_mut(server) else { return false };
        let before = list.len();
        list.retain(|u| !u.eq_ignore_ascii_case(user.trim()));
        let removed = list.len() != before;
        if list.is_empty() {
            self.ignore.remove(server);
        }
        removed
    }
}

/// Where a deck comes from: the built-in basic-land test deck or a `.dck` file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeckSource {
    #[default]
    BasicLands,
    /// A built-in 60-card deck of real cards (Magic 2010 red-green).
    TestDeck,
    File(PathBuf),
}

/// Last values used in the New Table dialog (like the Java client's
/// `newTable*` preferences), plus the last deck used to join. The table
/// password is not stored.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewTableSettings {
    pub name: String,
    pub game_type: String,
    pub deck_type: String,
    /// Seat player types by Java name, seat 1 (you) included.
    pub seats: Vec<String>,
    pub wins: i32,
    pub spectators: bool,
    pub rollback: bool,
    /// Computer players' skill (Java default 2).
    pub ai_skill: i32,
    pub deck: DeckSource,
    /// `None`: computer seats use your deck.
    pub ai_deck: Option<DeckSource>,
    /// Computer seats with a deck of their own, by seat index ("1" is the
    /// first seat after yours); the rest play `ai_deck`.
    pub seat_decks: BTreeMap<String, DeckSource>,
    /// Deck last used to join someone else's table.
    pub join_deck: DeckSource,
}

impl Default for NewTableSettings {
    fn default() -> Self {
        NewTableSettings {
            name: String::new(),
            game_type: "Two Player Duel".into(),
            deck_type: "Constructed - Freeform".into(),
            seats: vec!["HUMAN".into(), "HUMAN".into()],
            wins: 2,
            spectators: true,
            rollback: true,
            ai_skill: 2,
            deck: DeckSource::BasicLands,
            ai_deck: None,
            seat_decks: BTreeMap::new(),
            join_deck: DeckSource::BasicLands,
        }
    }
}

/// Where the game gives you priority (`mage.players.net.SkipPrioritySteps`):
/// `true` = stop there. One set for your turn, one for opponents' turns.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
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
    /// client-core's defaults (the Java `PreferencesDialog` values), so they can't drift apart.
    fn default() -> Self {
        Self::from_core(&xmage_client_core::StopSteps::default())
    }
}

/// Game preferences, field for field like the Java client's `UserData` /
/// `UserSkipPrioritySteps` (defaults from `PreferencesDialog`). Sent to the
/// server with the profile.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameSettings {
    /// Pay mana costs automatically.
    pub mana_autopay: bool,
    /// …but only when exactly one way to pay exists.
    pub mana_autopay_only_one: bool,
    /// Tap a source for its first mana ability without asking.
    pub use_first_mana_ability: bool,
    /// Ask before passing with mana left in the pool.
    pub confirm_empty_mana_pool: bool,
    /// Let opponents ask to see your hand.
    pub allow_request_show_hand_cards: bool,
    /// Order your simultaneous triggers automatically when they are the same.
    pub auto_order_trigger: bool,
    /// Auto-choose targets when the choice is obvious: 0 Off, 1 Most (Java default), 2 All.
    pub auto_target_level: i32,
    /// Remember replacement-effect order choices for identical effects.
    pub use_same_settings_for_replacement_effects: bool,
    /// Ask in which order cards go to the graveyard.
    pub ask_move_to_grave_order: bool,
    /// Pass priority automatically after casting / activating.
    pub pass_priority_cast: bool,
    pub pass_priority_activation: bool,
    /// Stop on declare attackers even while skipping.
    pub stop_on_declare_attackers: bool,
    pub stop_on_declare_blockers_with_zero_permanents: bool,
    pub stop_on_declare_blockers_with_any_permanents: bool,
    pub stop_on_all_main_phases: bool,
    pub stop_on_all_end_phases: bool,
    pub stop_on_stack_new_objects: bool,
    pub your_turn: StopSteps,
    pub opponent_turn: StopSteps,
}

impl Default for GameSettings {
    /// client-core's `GamePrefs::default()` (the Java `PreferencesDialog` values).
    fn default() -> Self {
        Self::from_core(&xmage_client_core::GamePrefs::default())
    }
}

impl StopSteps {
    pub fn from_core(s: &xmage_client_core::StopSteps) -> Self {
        StopSteps {
            upkeep: s.upkeep,
            draw: s.draw,
            main1: s.main1,
            before_combat: s.before_combat,
            end_of_combat: s.end_of_combat,
            main2: s.main2,
            end_of_turn: s.end_of_turn,
        }
    }

    pub fn to_core(&self) -> xmage_client_core::StopSteps {
        xmage_client_core::StopSteps {
            upkeep: self.upkeep,
            draw: self.draw,
            main1: self.main1,
            before_combat: self.before_combat,
            end_of_combat: self.end_of_combat,
            main2: self.main2,
            end_of_turn: self.end_of_turn,
        }
    }
}

impl GameSettings {
    pub fn from_core(g: &xmage_client_core::GamePrefs) -> Self {
        GameSettings {
            mana_autopay: g.mana_autopay,
            mana_autopay_only_one: g.mana_autopay_only_one,
            use_first_mana_ability: g.use_first_mana_ability,
            confirm_empty_mana_pool: g.confirm_empty_mana_pool,
            allow_request_show_hand_cards: g.allow_request_show_hand_cards,
            auto_order_trigger: g.auto_order_trigger,
            auto_target_level: g.auto_target_level,
            use_same_settings_for_replacement_effects: g.use_same_settings_for_replacement_effects,
            ask_move_to_grave_order: g.ask_move_to_grave_order,
            pass_priority_cast: g.pass_priority_cast,
            pass_priority_activation: g.pass_priority_activation,
            stop_on_declare_attackers: g.stop_on_declare_attackers,
            stop_on_declare_blockers_with_zero_permanents: g.stop_on_declare_blockers_with_zero,
            stop_on_declare_blockers_with_any_permanents: g.stop_on_declare_blockers_with_any,
            stop_on_all_main_phases: g.stop_on_all_main_phases,
            stop_on_all_end_phases: g.stop_on_all_end_phases,
            stop_on_stack_new_objects: g.stop_on_new_stack_objects,
            your_turn: StopSteps::from_core(&g.your_turn),
            opponent_turn: StopSteps::from_core(&g.opponent_turn),
        }
    }

    /// Into client-core's `GamePrefs` (sent in `UserData`).
    pub fn to_core(&self) -> xmage_client_core::GamePrefs {
        xmage_client_core::GamePrefs {
            mana_autopay: self.mana_autopay,
            mana_autopay_only_one: self.mana_autopay_only_one,
            use_first_mana_ability: self.use_first_mana_ability,
            confirm_empty_mana_pool: self.confirm_empty_mana_pool,
            stop_on_declare_attackers: self.stop_on_declare_attackers,
            stop_on_declare_blockers_with_zero: self.stop_on_declare_blockers_with_zero_permanents,
            stop_on_declare_blockers_with_any: self.stop_on_declare_blockers_with_any_permanents,
            stop_on_all_main_phases: self.stop_on_all_main_phases,
            stop_on_all_end_phases: self.stop_on_all_end_phases,
            stop_on_new_stack_objects: self.stop_on_stack_new_objects,
            your_turn: self.your_turn.to_core(),
            opponent_turn: self.opponent_turn.to_core(),
            pass_priority_cast: self.pass_priority_cast,
            pass_priority_activation: self.pass_priority_activation,
            auto_order_trigger: self.auto_order_trigger,
            auto_target_level: self.auto_target_level,
            use_same_settings_for_replacement_effects: self.use_same_settings_for_replacement_effects,
            allow_request_show_hand_cards: self.allow_request_show_hand_cards,
            ask_move_to_grave_order: self.ask_move_to_grave_order,
        }
    }
}

pub const AUTO_TARGET_LEVELS: [(i32, &str); 3] =
    [(0, "Off"), (1, "Most"), (2, "All")];

/// Everything in `client.toml`. Plain values come before tables so TOML can serialise it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClientSettings {
    /// Connect to `last_server` at startup without showing the connect screen.
    pub auto_connect: bool,
    /// [`SavedServer::key`] of the last server used.
    pub last_server: Option<String>,
    pub profile: ProfileSettings,
    pub proxy: ProxySettings,
    pub appearance: Appearance,
    pub chat: ChatSettings,
    pub new_table: NewTableSettings,
    pub game: GameSettings,
    /// Game screen layout and behaviour (`[table]`).
    pub table: TableSettings,
    pub servers: Vec<SavedServer>,
}

impl Default for ClientSettings {
    fn default() -> Self {
        ClientSettings {
            auto_connect: false,
            last_server: None,
            profile: ProfileSettings::default(),
            proxy: ProxySettings::default(),
            appearance: Appearance::default(),
            chat: ChatSettings::default(),
            new_table: NewTableSettings::default(),
            game: GameSettings::default(),
            table: TableSettings::default(),
            servers: Vec::new(),
        }
    }
}

pub fn now_millis() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

impl ClientSettings {
    /// `%APPDATA%\xmage-rust\client.toml`, or `$XMAGE_CLIENT_TOML` if set.
    pub fn default_path() -> PathBuf {
        if let Some(p) = std::env::var_os("XMAGE_CLIENT_TOML") {
            return PathBuf::from(p);
        }
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("xmage-rust").join("client.toml")
    }

    /// First run: one server seeded from `config.toml`.
    pub fn seeded(defaults: &LoginDefaults) -> Self {
        let mut s = ClientSettings::default();
        let server = SavedServer {
            name: if defaults.host == "localhost" || defaults.host == "127.0.0.1" { "Local server".into() } else { defaults.host.clone() },
            host: defaults.host.clone(),
            port: defaults.port,
            user: defaults.user.clone(),
            remember_password: false,
            last_used: 0,
        };
        s.last_server = Some(server.key());
        s.servers.push(server);
        s
    }

    pub fn parse(text: &str) -> Result<Self> {
        let mut s: ClientSettings = toml::from_str(text)?;
        s.normalise();
        Ok(s)
    }

    pub fn to_toml(&self) -> Result<String> {
        Ok(toml::to_string_pretty(self)?)
    }

    /// `Ok(None)` when the file does not exist.
    pub fn load_from(path: &Path) -> Result<Option<Self>> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(Some(Self::parse(&text).with_context(|| format!("parse {}", path.display()))?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("read {}", path.display())),
        }
    }

    /// Load, or seed and write on first run. A broken file is kept aside as
    /// `client.toml.bad` and replaced by a seeded one; the error is returned for display.
    pub fn load_or_seed(path: &Path, defaults: &LoginDefaults) -> (Self, Option<String>) {
        match Self::load_from(path) {
            Ok(Some(s)) => (s, None),
            Ok(None) => {
                let s = Self::seeded(defaults);
                let err = s.save_to(path).err().map(|e| format!("{e:#}"));
                (s, err)
            }
            Err(e) => {
                let _ = std::fs::rename(path, path.with_extension("toml.bad"));
                let s = Self::seeded(defaults);
                let _ = s.save_to(path);
                (s, Some(format!("Settings were unreadable and have been reset: {e:#}")))
            }
        }
    }

    /// Atomic-ish write: temp file then rename.
    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        }
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, self.to_toml()?).with_context(|| format!("write {}", tmp.display()))?;
        std::fs::rename(&tmp, path).with_context(|| format!("replace {}", path.display()))?;
        Ok(())
    }

    fn normalise(&mut self) {
        let (lo, hi) = FONT_SCALE_RANGE;
        if !self.appearance.font_scale.is_finite() {
            self.appearance.font_scale = 1.0;
        }
        self.appearance.font_scale = self.appearance.font_scale.clamp(lo, hi);
        if self.profile.flag.trim().is_empty() {
            self.profile.flag = "world".into();
        }
        // Older files carry the Java client's 51 (or other ids servers reject).
        if !valid_avatar(self.profile.avatar_id) {
            self.profile.avatar_id = DEFAULT_AVATAR_ID;
        }
        self.game.auto_target_level = self.game.auto_target_level.clamp(0, 2);
    }

    /// Everything needed to connect to `server`: profile and proxy from these settings.
    pub fn connect_options(&self, server: &SavedServer, password: &str) -> xmage_client_core::ConnectOptions {
        let mut o = xmage_client_core::ConnectOptions::new(server.host.clone(), server.port, server.user.clone());
        o.password = password.to_string();
        o.profile = self.profile.to_core(&self.game);
        o.proxy = self.proxy.to_core(&self.proxy.password());
        o
    }

    /// Indices into `servers`, most recently used first, then by name.
    pub fn sorted(&self) -> Vec<usize> {
        let mut idx: Vec<usize> = (0..self.servers.len()).collect();
        idx.sort_by(|&a, &b| {
            let (a, b) = (&self.servers[a], &self.servers[b]);
            b.last_used.cmp(&a.last_used).then_with(|| a.display_name().to_lowercase().cmp(&b.display_name().to_lowercase()))
        });
        idx
    }

    pub fn find(&self, key: &str) -> Option<usize> {
        self.servers.iter().position(|s| s.key() == key)
    }

    /// The server `last_server` points at, else the most recently used.
    pub fn last(&self) -> Option<usize> {
        self.last_server.as_deref().and_then(|k| self.find(k)).or_else(|| self.sorted().first().copied())
    }

    /// Insert or replace (`index = None` adds). Returns the entry's index.
    pub fn upsert(&mut self, index: Option<usize>, server: SavedServer) -> usize {
        match index.filter(|&i| i < self.servers.len()) {
            Some(i) => {
                if self.last_server.as_deref() == Some(&self.servers[i].key()) {
                    self.last_server = Some(server.key());
                }
                self.servers[i] = server;
                i
            }
            None => {
                self.servers.push(server);
                self.servers.len() - 1
            }
        }
    }

    /// Copy of entry `i` named "… (copy)", never used. Returns the new index.
    pub fn duplicate(&mut self, i: usize) -> Option<usize> {
        let mut s = self.servers.get(i)?.clone();
        s.name = format!("{} (copy)", s.display_name());
        s.last_used = 0;
        Some(self.upsert(None, s))
    }

    pub fn remove(&mut self, i: usize) -> Option<SavedServer> {
        if i >= self.servers.len() {
            return None;
        }
        let s = self.servers.remove(i);
        if self.last_server.as_deref() == Some(&s.key()) {
            self.last_server = None;
        }
        Some(s)
    }

    /// Record a successful connect.
    pub fn touch(&mut self, i: usize) {
        if let Some(s) = self.servers.get_mut(i) {
            s.last_used = now_millis();
            self.last_server = Some(s.key());
        }
    }
}

/// The settings the window works with, loaded once.
pub struct Shared {
    pub path: PathBuf,
    pub settings: Mutex<ClientSettings>,
    /// Problem loading or seeding the file, shown on the connect screen.
    pub load_error: Option<String>,
}

static SHARED: OnceLock<Shared> = OnceLock::new();

pub fn shared() -> &'static Shared {
    SHARED.get_or_init(|| {
        let path = ClientSettings::default_path();
        let (settings, load_error) = ClientSettings::load_or_seed(&path, &LoginDefaults::from_config());
        Shared { path, settings: Mutex::new(settings), load_error }
    })
}

impl Shared {
    pub fn get(&self) -> MutexGuard<'_, ClientSettings> {
        self.settings.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn snapshot(&self) -> ClientSettings {
        self.get().clone()
    }

    /// Change and write the file.
    pub fn update<R>(&self, f: impl FnOnce(&mut ClientSettings) -> R) -> (R, Result<()>) {
        let mut g = self.get();
        let r = f(&mut g);
        let saved = g.save_to(&self.path);
        (r, saved)
    }
}

/// Passwords in the OS credential store (service `xmage-rust`).
pub mod secrets {
    use anyhow::Result;

    pub const SERVICE: &str = "xmage-rust";

    fn entry(key: &str) -> Result<keyring::Entry> {
        Ok(keyring::Entry::new(SERVICE, key)?)
    }

    /// `None` if nothing is stored (or the store is unavailable).
    pub fn get(key: &str) -> Option<String> {
        entry(key).ok()?.get_password().ok()
    }

    pub fn set(key: &str, password: &str) -> Result<()> {
        if password.is_empty() {
            return delete(key);
        }
        entry(key)?.set_password(password)?;
        Ok(())
    }

    /// Succeeds if there was nothing to delete.
    pub fn delete(key: &str) -> Result<()> {
        match entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> LoginDefaults {
        LoginDefaults { host: "localhost".into(), port: 17171, user: "levi".into(), password: "secret".into() }
    }

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xmage-gpui-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("client.toml")
    }

    fn sample() -> ClientSettings {
        let mut s = ClientSettings::seeded(&defaults());
        s.auto_connect = true;
        s.profile = ProfileSettings { flag: "nz".into(), avatar_id: 17 };
        s.proxy = ProxySettings { kind: ProxyKind::Socks, host: "proxy.lan".into(), port: 1080, user: "p".into(), remember_password: true };
        s.appearance = Appearance { theme: Theme::Light, font_scale: 1.25 };
        s.chat.add_ignore("localhost:17171", "Spammer");
        s.new_table.deck = DeckSource::File(PathBuf::from(r"C:\decks\mono red.dck"));
        s.new_table.ai_deck = Some(DeckSource::BasicLands);
        s.new_table.seat_decks.insert("2".into(), DeckSource::TestDeck);
        s.new_table.seats = vec!["HUMAN".into(), "COMPUTER_MAD".into()];
        s.upsert(None, SavedServer { name: "EU".into(), host: "eu.xmage.today".into(), port: 17171, user: "levi".into(), remember_password: true, last_used: 5 });
        s
    }

    #[test]
    fn roundtrip_through_file() {
        let path = temp_path("roundtrip");
        let s = sample();
        s.save_to(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("secret"), "password must never be written: {text}");
        let back = ClientSettings::load_from(&path).unwrap().unwrap();
        assert_eq!(back, s);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn first_run_seeds_from_config() {
        let path = temp_path("seed");
        let (s, err) = ClientSettings::load_or_seed(&path, &defaults());
        assert!(err.is_none(), "{err:?}");
        assert_eq!(s.servers.len(), 1);
        assert_eq!(s.servers[0].key(), "levi@localhost:17171");
        assert_eq!(s.last(), Some(0));
        assert!(path.exists());
        // Second load reads the file instead of seeding again.
        let (again, _) = ClientSettings::load_or_seed(&path, &LoginDefaults { user: "other".into(), ..defaults() });
        assert_eq!(again.servers[0].user, "levi");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn broken_file_is_reset_and_kept() {
        let path = temp_path("broken");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "servers = 12 [[[").unwrap();
        let (s, err) = ClientSettings::load_or_seed(&path, &defaults());
        assert!(err.is_some());
        assert_eq!(s.servers.len(), 1);
        assert!(path.with_extension("toml.bad").exists());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn partial_file_gets_defaults() {
        let s = ClientSettings::parse("auto_connect = true\n[appearance]\nfont_scale = 9.0\n").unwrap();
        assert!(s.auto_connect);
        assert_eq!(s.profile, ProfileSettings::default());
        assert_eq!(s.appearance.font_scale, FONT_SCALE_RANGE.1);
        assert!(s.chat.timestamps);
    }

    #[test]
    fn avatar_out_of_range_migrates_to_default() {
        assert_eq!(ProfileSettings::default().avatar_id, 10);
        let s = ClientSettings::parse("[profile]\nflag = \"nz\"\navatar_id = 51\n").unwrap();
        assert_eq!(s.profile.avatar_id, DEFAULT_AVATAR_ID);
        let s = ClientSettings::parse("[profile]\navatar_id = 32\n").unwrap();
        assert_eq!(s.profile.avatar_id, 32);
    }

    #[test]
    fn themes_and_table_settings_load() {
        for (text, t) in [("dark", Theme::Dark), ("light", Theme::Light), ("high-contrast", Theme::HighContrast), ("contrast", Theme::HighContrast), ("parchment", Theme::Parchment)] {
            let s = ClientSettings::parse(&format!("[appearance]\ntheme = \"{text}\"\n")).unwrap();
            assert_eq!(s.appearance.theme, t, "{text}");
        }
        let mut s = ClientSettings::default();
        s.appearance.theme = Theme::Arena;
        s.table = TableSettings { layout: TableLayout::Arena, hand: HandStyle::Arena, pass_buttons: PassButtons::Floating, auto_skip: true, log_collapsed: None, card_scale: 1.2, hand_scale: 0.8, sounds: false, trigger_orders: vec![vec!["A: x".into(), "B: y".into()]] };
        let back = ClientSettings::parse(&s.to_toml().unwrap()).unwrap();
        assert_eq!(back.appearance.theme, Theme::Arena);
        assert_eq!(back.table, s.table);
        assert!(back.table.log_collapsed(), "Arena layout collapses the log by default");
        assert!(!TableSettings::default().log_collapsed());
    }

    #[test]
    fn game_defaults_follow_client_core() {
        let core = xmage_client_core::GamePrefs::default();
        let g = GameSettings::default();
        assert_eq!(GameSettings::from_core(&g.to_core()), g);
        assert_eq!(format!("{:?}", g.to_core()), format!("{core:?}"));
        // A `[game]` table with only some keys keeps the rest at client-core's defaults.
        let s = ClientSettings::parse("[game]\nmana_autopay = false\n").unwrap();
        assert!(!s.game.mana_autopay);
        assert_eq!(s.game.your_turn, StopSteps::from_core(&core.your_turn));
        assert_eq!(s.game.pass_priority_cast, core.pass_priority_cast);
    }

    #[test]
    fn server_list_operations() {
        let mut s = sample();
        assert_eq!(s.sorted(), vec![1, 0]);
        s.touch(0);
        assert_eq!(s.sorted(), vec![0, 1]);
        assert_eq!(s.last_server.as_deref(), Some("levi@localhost:17171"));
        let d = s.duplicate(1).unwrap();
        assert_eq!(s.servers[d].name, "EU (copy)");
        assert_eq!(s.servers[d].last_used, 0);
        // Renaming the user of the last server keeps it the last server.
        let mut edited = s.servers[0].clone();
        edited.user = "bob".into();
        s.upsert(Some(0), edited);
        assert_eq!(s.last_server.as_deref(), Some("bob@localhost:17171"));
        s.remove(0);
        assert_eq!(s.last_server, None);
        assert_eq!(s.servers.len(), 2);
    }

    #[test]
    fn ignore_list() {
        let mut c = ChatSettings::default();
        assert!(c.add_ignore("h:1", "Bob"));
        assert!(!c.add_ignore("h:1", "bob"));
        assert!(c.is_ignored("h:1", "BOB"));
        assert!(!c.is_ignored("h:2", "bob"));
        assert!(c.remove_ignore("h:1", "bob"));
        assert!(c.ignore.is_empty());
    }

    #[test]
    #[ignore = "touches the real Windows Credential Manager"]
    fn keyring_roundtrip() {
        let key = format!("test-{}@example.invalid:1", std::process::id());
        secrets::set(&key, "pw").unwrap();
        assert_eq!(secrets::get(&key).as_deref(), Some("pw"));
        secrets::delete(&key).unwrap();
        assert_eq!(secrets::get(&key), None);
    }
}
