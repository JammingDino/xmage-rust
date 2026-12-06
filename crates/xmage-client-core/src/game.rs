//! Games: the `GAME_*` callbacks decoded into [`GameEvent`]s, the player
//! responses the Java client sends through `SessionImpl` (`sendPlayerUUID`,
//! `sendPlayerBoolean`, …), and [`GameState`], a small tracker that keeps the
//! latest `GameView` and the open prompt for one game.
//!
//! How the Java client answers each prompt (`FeedbackPanel` / `GamePanel`):
//! - **Select** (priority, declare attackers/blockers): click a card/permanent/player → [`MageClient::send_uuid`];
//!   the "Done"/"Pass" button → `send_bool(false)`.
//! - **Ask** (yes/no): `send_bool(true/false)`.
//! - **Target**: click a target → `send_uuid`; Cancel (only when not `required`) → `send_bool(false)`.
//!   A non-empty `cards` list means "pick from this dialog" (e.g. trigger order, library search).
//! - **PlayMana**: click a land/mana source → `send_uuid`, a mana pool symbol → `send_mana_type`, Cancel → `send_bool(false)`.
//! - **PlayXMana**: OK (done paying X) → `send_bool(true)`, Cancel → `send_bool(false)`.
//! - **Amount**: `send_int(n)`, or `send_bool(false)` to cancel. **MultiAmount**: `send_string("1 2 0")`.
//! - **Pile**: `send_bool(true)` for pile 1, `false` for pile 2.
//! - **Choice**: `send_string(choice)` (with key choices, the key). **Ability**: `send_uuid(ability id)`, cancel `send_bool(false)`.
//! - Concede the game: [`MageClient::concede_game`]; concede the match: [`MageClient::quit_match`].

use anyhow::{anyhow, Result};
use javaser::{FromJava, ToJava, Value};
use uuid::Uuid;
use xmage_proto::server_methods as m;

use crate::{uuid, MageClient};

pub use xmage_proto::mage::choices::ChoiceImpl;
pub use xmage_proto::mage::constants::{ManaType, PhaseStep, PlayerAction, TurnPhase, Zone};
pub use xmage_proto::mage::players::{PlayableObjectStats, PlayableObjectsList};
pub use xmage_proto::mage::util::MultiAmountMessage;
pub use xmage_proto::mage::view::{
    AbilityPickerView, AbilityView, CardView, CardsView, CombatGroupView, CounterView, ExileView, GameClientMessage, GameEndView, GameView,
    ManaPoolView, PermanentView, PlayerView, UserRequestMessage,
};

/// Option keys the server puts in `GameClientMessage.options` (`mage.constants.Constants.Option`).
pub mod option {
    pub const POSSIBLE_ATTACKERS: &str = "possibleAttackers";
    pub const POSSIBLE_BLOCKERS: &str = "possibleBlockers";
    /// Card dialogs (library search, discard…): the legal picks among `Prompt::cards`.
    pub const POSSIBLE_TARGETS: &str = "possibleTargets";
    pub const SPECIAL_BUTTON: &str = "specialButton";
    pub const ORIGINAL_ID: &str = "originalId";
    pub const SECOND_MESSAGE: &str = "secondMessage";
    pub const HINT_TEXT: &str = "hintText";
    pub const AUTO_ANSWER_MESSAGE: &str = "autoAnswerMessage";
    pub const LEFT_BUTTON_TEXT: &str = "UI.left.btn.text";
    pub const RIGHT_BUTTON_TEXT: &str = "UI.right.btn.text";
    pub const QUERY_TYPE: &str = "queryType";
    pub const TARGET_ZONE: &str = "targetZone";
}

/// Which dialog the server is waiting on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PromptKind {
    /// `GAME_ASK`: yes / no.
    Ask,
    /// `GAME_SELECT`: priority, or declaring attackers / blockers.
    Select,
    /// `GAME_TARGET`.
    Target,
    /// `GAME_PLAY_MANA`.
    PlayMana,
    /// `GAME_PLAY_XMANA`.
    PlayXMana,
    /// `GAME_GET_AMOUNT`.
    Amount,
    /// `GAME_GET_MULTI_AMOUNT`.
    MultiAmount,
    /// `GAME_CHOOSE_PILE`.
    Pile,
    /// `GAME_CHOOSE_CHOICE`.
    Choice,
    /// `GAME_CHOOSE_ABILITY`.
    Ability,
}

impl PromptKind {
    /// Buttons the Java client shows for this prompt: (left, right). Empty = hidden.
    /// `left` sends `true`, `right` sends `false` (see the module docs).
    pub fn default_buttons(self, required: bool) -> (&'static str, &'static str) {
        match self {
            PromptKind::Ask => ("Yes", "No"),
            PromptKind::Select => ("", "Done"),
            PromptKind::Target if required => ("", ""),
            PromptKind::Target => ("", "Cancel"),
            PromptKind::PlayMana => ("", "Cancel"),
            PromptKind::PlayXMana => ("OK", "Cancel"),
            PromptKind::Amount | PromptKind::MultiAmount | PromptKind::Choice => ("OK", "Cancel"),
            PromptKind::Pile => ("Pile 1", "Pile 2"),
            PromptKind::Ability => ("", "Cancel"),
        }
    }
}

/// An open question from the server. Exactly one is open at a time; any newer
/// prompt or `GAME_UPDATE` from our own answer replaces it.
#[derive(Clone, Debug)]
pub struct Prompt {
    pub kind: PromptKind,
    pub message_id: i32,
    pub message: String,
    /// `GameClientMessage.options` (see [`option`]).
    pub options: javaser::JMap<String, Value>,
    /// Target: the ids that may be chosen.
    pub targets: Vec<Uuid>,
    /// Target: the choice cannot be cancelled. Pile: unused.
    pub required: bool,
    /// Target: cards to pick from in a dialog (trigger order, library search…). Pile: pile 1.
    pub cards: Vec<CardView>,
    /// Pile: pile 2.
    pub cards2: Vec<CardView>,
    /// Amount / MultiAmount bounds.
    pub min: i32,
    pub max: i32,
    /// MultiAmount: one entry per number to give.
    pub amounts: Vec<MultiAmountMessage>,
    /// Choice: the choice dialog.
    pub choice: Option<Box<ChoiceImpl>>,
    /// Ability: (ability id, text) in the server's order.
    pub abilities: Vec<(Uuid, String)>,
    /// Target with `queryType = PICK_ABILITY` ("Pick triggered ability (goes to the
    /// stack first)"): the triggers to order, one per entry of `cards`.
    pub triggers: Vec<TriggerChoice>,
}

/// A triggered ability waiting to go on the stack.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TriggerChoice {
    /// What to send (`send_uuid`) to put it on the stack next.
    pub id: Uuid,
    /// The card or permanent it comes from.
    pub source: String,
    /// Its rules text (may hold HTML-ish markup).
    pub rule: String,
    pub card: Option<CardView>,
}

/// The triggers of a PICK_ABILITY target prompt: its `cardsView1` holds
/// `AbilityView`s, which carry the source's name and card (lost when read as `CardView`s).
fn trigger_choices(data: &Value) -> Vec<TriggerChoice> {
    let Some(cards) = data.as_object().and_then(|o| o.get("cardsView1")).and_then(Value::as_object) else { return vec![] };
    let Ok(entries) = xmage_proto::support::map_super_entries::<Uuid, AbilityView>(cards) else { return vec![] };
    entries
        .0
        .into_iter()
        .map(|(id, a)| TriggerChoice {
            id,
            source: if a.source_name.is_empty() { a.name.clone() } else { a.source_name.clone() },
            rule: a.rules.first().cloned().unwrap_or_default(),
            card: a.source_card.map(|c| *c),
        })
        .collect()
}

impl Prompt {
    fn new(kind: PromptKind, message_id: i32) -> Self {
        Prompt {
            kind,
            message_id,
            message: String::new(),
            options: Default::default(),
            targets: vec![],
            required: false,
            cards: vec![],
            cards2: vec![],
            min: 0,
            max: 0,
            amounts: vec![],
            choice: None,
            abilities: vec![],
            triggers: vec![],
        }
    }

    fn from_message(kind: PromptKind, message_id: i32, m: &GameClientMessage) -> Self {
        Prompt {
            message: m.message.clone(),
            options: m.options.clone(),
            targets: m.targets.clone(),
            required: m.flag,
            cards: cards_of(m.cards_view1.as_deref()),
            cards2: cards_of(m.cards_view2.as_deref()),
            min: m.min,
            max: m.max,
            amounts: m.messages.clone(),
            choice: if m.choice.is_null() { None } else { ChoiceImpl::from_java(&m.choice).ok().map(Box::new) },
            ..Prompt::new(kind, message_id)
        }
    }

    pub fn option(&self, key: &str) -> Option<&Value> {
        self.options.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn option_str(&self, key: &str) -> Option<String> {
        self.option(key).and_then(|v| v.as_str()).map(str::to_string)
    }

    /// A `List<UUID>` / `Set<UUID>` option such as [`option::POSSIBLE_ATTACKERS`].
    pub fn option_uuids(&self, key: &str) -> Vec<Uuid> {
        self.option(key)
            .and_then(|v| javaser::jdk::list_elements(v))
            .map(|l| l.iter().filter_map(|x| Uuid::from_java(x).ok()).collect())
            .unwrap_or_default()
    }

    /// `(left, right)` button labels, honouring the server's `UI.*.btn.text` overrides.
    pub fn buttons(&self) -> (String, String) {
        let (l, r) = self.kind.default_buttons(self.required);
        (
            self.option_str(option::LEFT_BUTTON_TEXT).unwrap_or_else(|| l.to_string()),
            self.option_str(option::RIGHT_BUTTON_TEXT).unwrap_or_else(|| r.to_string()),
        )
    }

    /// The special button's text, when the server offers one.
    pub fn special_button(&self) -> Option<String> {
        self.option_str(option::SPECIAL_BUTTON)
    }

    /// Choice: the options to show, as (value to send, label).
    pub fn choice_items(&self) -> Vec<(String, String)> {
        let Some(c) = &self.choice else { return vec![] };
        if !c.key_choices.is_empty() {
            c.key_choices.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
        } else {
            c.choices.iter().map(|s| (s.clone(), s.clone())).collect()
        }
    }
}

fn cards_of(v: Option<&CardsView>) -> Vec<CardView> {
    v.map(|c| c.entries.values().cloned().collect()).unwrap_or_default()
}

/// A game callback, decoded. `game_id` is the callback's object id.
#[derive(Clone, Debug)]
pub enum GameEvent {
    /// `GAME_INIT`: the first full view.
    Init { game_id: Uuid, view: Box<GameView> },
    /// `GAME_UPDATE`.
    Update { game_id: Uuid, view: Box<GameView> },
    /// `GAME_UPDATE_AND_INFORM`: new view plus a status line ("Waiting for …").
    Inform { game_id: Uuid, view: Option<Box<GameView>>, message: String },
    /// `GAME_INFORM_PERSONAL`: a message box for us only.
    InformPersonal { game_id: Uuid, message: String },
    /// `GAME_ERROR`.
    Error { game_id: Uuid, message: String },
    /// Any dialog (`GAME_ASK`, `GAME_SELECT`, `GAME_TARGET`, mana, choose…).
    Prompt { game_id: Uuid, view: Option<Box<GameView>>, prompt: Box<Prompt> },
    /// `GAME_OVER`: this game ended (the match may continue).
    Over { game_id: Uuid, view: Option<Box<GameView>>, message: String },
    /// `END_GAME_INFO`: the result screen data.
    EndInfo { game_id: Uuid, info: Box<GameEndView> },
}

impl GameEvent {
    pub fn game_id(&self) -> Uuid {
        match self {
            GameEvent::Init { game_id, .. }
            | GameEvent::Update { game_id, .. }
            | GameEvent::Inform { game_id, .. }
            | GameEvent::InformPersonal { game_id, .. }
            | GameEvent::Error { game_id, .. }
            | GameEvent::Prompt { game_id, .. }
            | GameEvent::Over { game_id, .. }
            | GameEvent::EndInfo { game_id, .. } => *game_id,
        }
    }

    /// The view carried by this event, if any.
    pub fn view(&self) -> Option<&GameView> {
        match self {
            GameEvent::Init { view, .. } | GameEvent::Update { view, .. } => Some(view),
            GameEvent::Inform { view, .. } | GameEvent::Prompt { view, .. } | GameEvent::Over { view, .. } => view.as_deref(),
            _ => None,
        }
    }
}

fn gcm(data: &Value) -> Result<GameClientMessage> {
    GameClientMessage::from_java(data).map_err(|e| anyhow!("bad GameClientMessage: {e}"))
}

fn game_view(data: &Value) -> Result<Box<GameView>> {
    GameView::from_java(data).map(Box::new).map_err(|e| anyhow!("bad GameView: {e}"))
}

fn text(data: &Value) -> String {
    match data.as_str() {
        Some(s) => s.to_string(),
        None if data.is_null() => String::new(),
        None => GameClientMessage::from_java(data).map(|m| m.message).unwrap_or_else(|_| format!("{data:?}")),
    }
}

/// Callbacks [`decode_game_callback`] handles.
pub fn is_game_callback(method: &crate::ClientCallbackMethod) -> bool {
    let n = method.java_name();
    (n.starts_with("GAME_") && n != "GAME_REDRAW_GUI") || n == "END_GAME_INFO"
}

/// Decode a `GAME_*` / `END_GAME_INFO` callback. `None` when `method` is not a game callback.
pub fn decode_game_callback(method: &crate::ClientCallbackMethod, game_id: Uuid, message_id: i32, data: &Value) -> Option<Result<GameEvent>> {
    use crate::ClientCallbackMethod as M;
    let prompt = |kind: PromptKind| -> Result<GameEvent> {
        let m = gcm(data)?;
        let mut p = Prompt::from_message(kind, message_id, &m);
        if kind == PromptKind::Target && p.option(option::QUERY_TYPE).and_then(Value::as_enum) == Some("PICK_ABILITY") {
            p.triggers = trigger_choices(data);
        }
        Ok(GameEvent::Prompt { game_id, view: m.game_view, prompt: Box::new(p) })
    };
    Some(match method {
        M::GAME_INIT => game_view(data).map(|view| GameEvent::Init { game_id, view }),
        M::GAME_UPDATE => game_view(data).map(|view| GameEvent::Update { game_id, view }),
        M::GAME_UPDATE_AND_INFORM => gcm(data).map(|m| GameEvent::Inform { game_id, view: m.game_view, message: m.message }),
        M::GAME_INFORM_PERSONAL => Ok(GameEvent::InformPersonal { game_id, message: text(data) }),
        M::GAME_ERROR => Ok(GameEvent::Error { game_id, message: text(data) }),
        M::GAME_ASK => prompt(PromptKind::Ask),
        M::GAME_SELECT => prompt(PromptKind::Select),
        M::GAME_TARGET => prompt(PromptKind::Target),
        M::GAME_PLAY_MANA => prompt(PromptKind::PlayMana),
        M::GAME_PLAY_XMANA => prompt(PromptKind::PlayXMana),
        M::GAME_GET_AMOUNT => prompt(PromptKind::Amount),
        M::GAME_GET_MULTI_AMOUNT => prompt(PromptKind::MultiAmount),
        M::GAME_CHOOSE_PILE => prompt(PromptKind::Pile),
        M::GAME_CHOOSE_CHOICE => prompt(PromptKind::Choice),
        M::GAME_CHOOSE_ABILITY => AbilityPickerView::from_java(data).map_err(|e| anyhow!("bad AbilityPickerView: {e}")).map(|a| {
            let mut p = Prompt::new(PromptKind::Ability, message_id);
            p.message = a.message.clone();
            p.abilities = a.choices.iter().map(|(k, v)| (*k, v.clone())).collect();
            GameEvent::Prompt { game_id, view: a.game_view, prompt: Box::new(p) }
        }),
        M::GAME_OVER => gcm(data).map(|m| GameEvent::Over { game_id, view: m.game_view, message: m.message }),
        M::END_GAME_INFO => GameEndView::from_java(data)
            .map(|info| GameEvent::EndInfo { game_id, info: Box::new(info) })
            .map_err(|e| anyhow!("bad GameEndView: {e}")),
        _ => return None,
    })
}

impl MageClient {
    /// `gameJoin`: call after `START_GAME`; the server then sends `GAME_INIT`.
    pub fn join_game(&self, game: Uuid) -> Result<()> {
        self.call(&m::game_join::METHOD, vec![uuid(game), Value::string(self.session_id())])?;
        Ok(())
    }

    /// The game's chat (game log + player chat). Join it with [`chat_join`](Self::chat_join).
    pub fn chat_find_by_game(&self, game: Uuid) -> Result<Uuid> {
        self.call_as(&m::chat_find_by_game::METHOD, vec![uuid(game)])
    }

    /// Click on a card, permanent, player or ability. `None` asks the server to resend the current state.
    pub fn send_uuid(&self, game: Uuid, id: Option<Uuid>) -> Result<()> {
        let v = id.map(uuid).unwrap_or(Value::Null);
        self.call(&m::send_player_uuid::METHOD, vec![uuid(game), Value::string(self.session_id()), v])?;
        Ok(())
    }

    /// OK / Yes (`true`), Cancel / No / Done / Pass (`false`).
    pub fn send_bool(&self, game: Uuid, b: bool) -> Result<()> {
        self.call(&m::send_player_boolean::METHOD, vec![uuid(game), Value::string(self.session_id()), Value::Bool(b)])?;
        Ok(())
    }

    pub fn send_int(&self, game: Uuid, n: i32) -> Result<()> {
        self.call(&m::send_player_integer::METHOD, vec![uuid(game), Value::string(self.session_id()), Value::Int(n)])?;
        Ok(())
    }

    /// A choice, a multi-amount answer, or `"special"` for the special button.
    pub fn send_string(&self, game: Uuid, s: Option<&str>) -> Result<()> {
        let v = s.map(Value::string).unwrap_or(Value::Null);
        self.call(&m::send_player_string::METHOD, vec![uuid(game), Value::string(self.session_id()), v])?;
        Ok(())
    }

    /// Pay with mana from `player`'s pool.
    pub fn send_mana_type(&self, game: Uuid, player: Uuid, mana: ManaType) -> Result<()> {
        let reg = xmage_proto::registry();
        self.call(
            &m::send_player_mana_type::METHOD,
            vec![uuid(game), uuid(player), Value::string(self.session_id()), mana.to_java(reg)],
        )?;
        Ok(())
    }

    /// `sendPlayerAction` with optional data (a UUID, a String or an Integer depending on the action).
    pub fn send_action(&self, game: Uuid, action: PlayerAction, data: Value) -> Result<()> {
        let reg = xmage_proto::registry();
        self.call(&m::send_player_action::METHOD, vec![action.to_java(reg), uuid(game), Value::string(self.session_id()), data])?;
        Ok(())
    }

    /// Pass priority in one of the F-key ways (`PASS_PRIORITY_UNTIL_*`, `PASS_PRIORITY_CANCEL_ALL_ACTIONS`).
    pub fn pass_priority(&self, game: Uuid, how: PlayerAction) -> Result<()> {
        self.send_action(game, how, Value::Null)
    }

    /// Concede this game (the match continues if more wins are needed).
    pub fn concede_game(&self, game: Uuid) -> Result<()> {
        self.send_action(game, PlayerAction::CONCEDE, Value::Null)
    }

    /// Concede the whole match (`matchQuit`).
    pub fn quit_match(&self, game: Uuid) -> Result<()> {
        self.call(&m::match_quit::METHOD, vec![uuid(game), Value::string(self.session_id())])?;
        Ok(())
    }

    /// Start watching a game (`gameWatchStart`); the server answers with `WATCHGAME` and game updates.
    pub fn watch_game(&self, game: Uuid) -> Result<bool> {
        self.call_as(&m::game_watch_start::METHOD, vec![uuid(game), Value::string(self.session_id())])
    }

    pub fn stop_watching(&self, game: Uuid) -> Result<()> {
        self.call(&m::game_watch_stop::METHOD, vec![uuid(game), Value::string(self.session_id())])?;
        Ok(())
    }
}

/// The client's picture of one game: the latest view and the open prompt.
#[derive(Clone, Debug, Default)]
pub struct GameState {
    pub game_id: Uuid,
    /// Our player in this game (from `START_GAME`). When watching, the player whose
    /// perspective is shown ("me"); see [`GameState::set_perspective`].
    pub player_id: Uuid,
    /// A watcher view (`gameWatchStart`): read-only, never prompted.
    pub watching: bool,
    pub view: Option<Box<GameView>>,
    /// The dialog the server waits on; `None` while the opponent acts.
    pub prompt: Option<Box<Prompt>>,
    /// Last `GAME_UPDATE_AND_INFORM` status line.
    pub status: String,
    /// Errors and personal messages, newest last.
    pub messages: Vec<String>,
    /// Set by `GAME_OVER`.
    pub over: Option<String>,
    pub end_info: Option<Box<GameEndView>>,
    /// Highest `message_id` seen on a prompt (outdated prompts are dropped, as in `CallbackClientImpl`).
    last_prompt_id: i32,
}

impl GameState {
    pub fn new(game_id: Uuid, player_id: Uuid) -> Self {
        GameState { game_id, player_id, ..Default::default() }
    }

    /// A watcher's state: the first player's perspective until [`set_perspective`](Self::set_perspective).
    pub fn watching(game_id: Uuid) -> Self {
        GameState { game_id, watching: true, ..Default::default() }
    }

    /// Watchers: show the board from this player's side.
    pub fn set_perspective(&mut self, player_id: Uuid) {
        self.player_id = player_id;
    }

    /// The active player's name. `GameView.activePlayerName` is empty early in the game
    /// (before the first turn starts), so fall back to `activePlayerId` among the players,
    /// then `PlayerView.isActive`. Empty only before anyone has a turn (starting-player
    /// choice and mulligans); see [`turn_label`](Self::turn_label).
    pub fn active_player_name(&self) -> String {
        let Some(v) = &self.view else { return String::new() };
        if !v.active_player_name.is_empty() {
            return v.active_player_name.clone();
        }
        v.players
            .iter()
            .find(|p| p.player_id == v.active_player_id && !p.player_id.is_nil())
            .or_else(|| v.players.iter().find(|p| p.is_active))
            .map(|p| p.name.clone())
            .unwrap_or_default()
    }

    /// "Turn 3 · Alice's turn" / "Turn 3 · your turn" / "Turn 1 · game starting" (before
    /// the first turn has an active player). Watchers see names, never "your".
    pub fn turn_label(&self) -> String {
        let Some(v) = &self.view else { return String::new() };
        let name = self.active_player_name();
        let who = if name.is_empty() {
            "game starting".to_string()
        } else if !self.watching && self.me().is_some_and(|m| m.name == name) {
            "your turn".to_string()
        } else {
            format!("{name}'s turn")
        };
        format!("Turn {} · {who}", v.turn.max(1))
    }

    /// True when `player_id`'s turn is now.
    pub fn is_active(&self, player_id: Uuid) -> bool {
        self.view.as_ref().is_some_and(|v| v.active_player_id == player_id && !player_id.is_nil())
    }

    /// Fold an event for this game in. Returns false if it belongs to another game.
    pub fn apply(&mut self, ev: &GameEvent) -> bool {
        if ev.game_id() != self.game_id {
            return false;
        }
        if let Some(v) = ev.view() {
            if self.watching && !v.players.iter().any(|p| p.player_id == self.player_id) {
                self.player_id = v.players.first().map(|p| p.player_id).unwrap_or_default();
            }
            self.view = Some(Box::new(v.clone()));
        }
        if self.watching {
            // Watchers are never asked anything; ignore stray prompts.
            if let GameEvent::Prompt { .. } = ev {
                return true;
            }
        }
        match ev {
            GameEvent::Init { .. } => {}
            // An update after our answer closes the prompt; a new prompt follows if needed.
            GameEvent::Update { .. } => {}
            GameEvent::Inform { message, .. } => {
                self.status = message.clone();
                self.prompt = None;
            }
            GameEvent::InformPersonal { message, .. } | GameEvent::Error { message, .. } => self.messages.push(message.clone()),
            GameEvent::Prompt { prompt, .. } => {
                if prompt.message_id >= self.last_prompt_id {
                    self.last_prompt_id = prompt.message_id;
                    self.prompt = Some(prompt.clone());
                }
            }
            GameEvent::Over { message, .. } => {
                self.over = Some(message.clone());
                self.prompt = None;
            }
            GameEvent::EndInfo { info, .. } => self.end_info = Some(info.clone()),
        }
        true
    }

    /// Call after sending an answer: the prompt is closed until the server asks again.
    pub fn answered(&mut self) {
        self.prompt = None;
    }

    pub fn me(&self) -> Option<&PlayerView> {
        self.view.as_ref()?.players.iter().find(|p| p.player_id == self.player_id)
    }

    pub fn opponents(&self) -> Vec<&PlayerView> {
        self.view.as_ref().map(|v| v.players.iter().filter(|p| p.player_id != self.player_id).collect()).unwrap_or_default()
    }

    pub fn hand(&self) -> Vec<&CardView> {
        self.view.as_ref().and_then(|v| v.my_hand.as_deref()).map(|h| h.entries.values().collect()).unwrap_or_default()
    }

    /// Top of the stack first.
    pub fn stack(&self) -> Vec<&CardView> {
        self.view.as_ref().and_then(|v| v.stack.as_deref()).map(|s| s.entries.values().collect()).unwrap_or_default()
    }

    /// Objects the server says we can play/activate right now (hand cards, permanents with abilities…).
    pub fn playable(&self) -> Vec<Uuid> {
        self.view.as_ref().and_then(|v| v.can_play_objects.as_deref()).map(|p| p.objects.keys().copied().collect()).unwrap_or_default()
    }

    pub fn is_playable(&self, id: Uuid) -> bool {
        self.view
            .as_ref()
            .and_then(|v| v.can_play_objects.as_deref())
            .is_some_and(|p| p.objects.keys().any(|k| *k == id))
    }

    /// Ids the open prompt accepts a click on: targets, possible attackers/blockers, or playable objects.
    pub fn clickable(&self) -> Vec<Uuid> {
        let Some(p) = &self.prompt else { return vec![] };
        match p.kind {
            // With a card dialog (library search, discard…) `cards` holds everything shown and the
            // `possibleTargets` option the legal picks (HumanPlayer.chooseTarget); otherwise `targets`.
            PromptKind::Target => {
                let mut ids = p.targets.clone();
                for id in p.option_uuids(option::POSSIBLE_TARGETS) {
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
                if ids.is_empty() {
                    ids.extend(p.cards.iter().map(|c| c.id));
                }
                ids
            }
            PromptKind::Select => {
                let mut ids = p.option_uuids(option::POSSIBLE_ATTACKERS);
                ids.extend(p.option_uuids(option::POSSIBLE_BLOCKERS));
                ids.extend(self.playable());
                ids
            }
            PromptKind::PlayMana | PromptKind::PlayXMana => self.playable(),
            PromptKind::Ability => p.abilities.iter().map(|(id, _)| *id).collect(),
            _ => vec![],
        }
    }

    pub fn turn(&self) -> i32 {
        self.view.as_ref().map(|v| v.turn).unwrap_or(0)
    }

    pub fn is_my_turn(&self) -> bool {
        self.view.as_ref().is_some_and(|v| v.active_player_id == self.player_id)
    }
}

/// `"{2}{R}"`-style cost of a card (`manaCostLeftStr` + right half for split cards).
pub fn mana_cost(c: &CardView) -> String {
    let mut s: String = c.mana_cost_left_str.concat();
    if !c.mana_cost_right_str.is_empty() {
        s.push_str(" // ");
        s.push_str(&c.mana_cost_right_str.concat());
    }
    s
}

/// A player's command zone (commanders, emblems, dungeons, planes) as card views.
/// `PlayerView.commandList` holds several `CommandObjectView` classes; they all
/// carry `id`, `name`, `rules` and the printing, which is all a card face needs.
pub fn command_zone(p: &PlayerView) -> Vec<CardView> {
    p.command_list.iter().filter_map(|v| CardView::from_java(v).ok()).filter(|c| !c.id.is_nil()).collect()
}

/// Is this permanent/card of `t` (e.g. `"LAND"`, `"CREATURE"`)?
pub fn has_type(c: &CardView, t: &str) -> bool {
    c.card_types.iter().any(|x| x.java_name() == t)
}

/// Same, for a permanent.
pub fn perm_has_type(p: &PermanentView, t: &str) -> bool {
    p.card_types.iter().any(|x| x.java_name() == t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_follow_java_feedback_panel() {
        assert_eq!(PromptKind::Ask.default_buttons(false), ("Yes", "No"));
        assert_eq!(PromptKind::Select.default_buttons(false), ("", "Done"));
        assert_eq!(PromptKind::Target.default_buttons(true), ("", ""));
        let mut p = Prompt::new(PromptKind::Select, 1);
        p.options = javaser::JMap(vec![(option::RIGHT_BUTTON_TEXT.to_string(), Value::string("Pass"))]);
        assert_eq!(p.buttons(), (String::new(), "Pass".to_string()));
    }

    #[test]
    fn state_keeps_newest_prompt() {
        let g = Uuid::new_v4();
        let mut st = GameState::new(g, Uuid::new_v4());
        let ev = |id| GameEvent::Prompt { game_id: g, view: None, prompt: Box::new(Prompt::new(PromptKind::Ask, id)) };
        st.apply(&ev(5));
        st.apply(&ev(3));
        assert_eq!(st.prompt.as_ref().unwrap().message_id, 5);
        assert!(!st.apply(&GameEvent::Error { game_id: Uuid::new_v4(), message: "x".into() }));
    }
}
