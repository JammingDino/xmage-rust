//! Game screen model: everything except drawing. No GPUI types, so the window
//! and `--headless-test` drive the same code.
//!
//! [`GameModel`] folds lobby [`Event`]s for one game (game callbacks, the game
//! chat / log, user-request dialogs) into `xmage_client_core::GameState`.
//! [`Answer`] is anything the player can send; [`send`] does it (blocking — call
//! off the UI thread). [`AutoPolicy`] answers every prompt with a simple rule
//! set; the headless test uses it to play a game against a computer player.

use std::collections::{HashMap, HashSet};

use anyhow::{Context as _, Result};
use uuid::Uuid;
use xmage_client_core::game::{self as g, CardView, ManaType, PermanentView, PhaseStep, PlayerAction, PlayerView, UserRequestMessage};
use xmage_client_core::{uuid_value, ChatMessage, Event, GameEvent, GameState, MageClient, MessageType, Prompt, PromptKind, Value};

use crate::model::ChatLine;
use crate::settings::GameSettings;

/// Something the player sends while a game is open.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// Click a card, permanent, player, target or ability.
    Click(Uuid),
    /// Left button (`true`) / right button (`false`).
    Bool(bool),
    Int(i32),
    /// A choice key, a multi-amount answer.
    Text(String),
    /// The prompt's special button.
    Special,
    /// Pay from our mana pool.
    Mana(ManaType),
    /// F-key passing (`PASS_PRIORITY_*`).
    Pass(PlayerAction),
    /// Any other player action, with `relatedUserId`-style data when given.
    Action(PlayerAction, Option<Uuid>),
    Concede,
    QuitMatch,
}

impl Answer {
    /// Does sending this answer the open prompt (so it should be hidden until the server asks again)?
    pub fn closes_prompt(&self) -> bool {
        match self {
            Answer::Click(_) | Answer::Bool(_) | Answer::Int(_) | Answer::Text(_) | Answer::Special | Answer::Mana(_) => true,
            Answer::Pass(a) => *a != PlayerAction::PASS_PRIORITY_CANCEL_ALL_ACTIONS,
            Answer::Action(..) | Answer::Concede | Answer::QuitMatch => false,
        }
    }

    /// For logs and the headless test.
    pub fn describe(&self, st: &GameState) -> String {
        match self {
            Answer::Click(id) => format!("click {}", object_name(st, *id).unwrap_or_else(|| id.to_string())),
            Answer::Pass(a) | Answer::Action(a, _) => a.java_name().to_string(),
            other => format!("{other:?}"),
        }
    }
}

/// Blocking: send `a` for `game`, where we are `me`.
pub fn send(client: &MageClient, game: Uuid, me: Uuid, a: &Answer) -> Result<()> {
    match a {
        Answer::Click(id) => client.send_uuid(game, Some(*id)),
        Answer::Bool(b) => client.send_bool(game, *b),
        Answer::Int(n) => client.send_int(game, *n),
        Answer::Text(s) => client.send_string(game, Some(s)),
        Answer::Special => client.send_string(game, Some("special")),
        Answer::Mana(m) => client.send_mana_type(game, me, m.clone()),
        Answer::Pass(how) => client.pass_priority(game, how.clone()),
        Answer::Action(action, data) => {
            let v = data.map(uuid_value).unwrap_or(Value::Null);
            client.send_action(game, action.clone(), v)
        }
        Answer::Concede => client.concede_game(game),
        Answer::QuitMatch => client.quit_match(game),
    }
    .with_context(|| format!("sending {a:?}"))
}

impl crate::model::Session {
    /// Blocking: what the Java client does on `START_GAME` — join the game
    /// (the server answers with `GAME_INIT`), join its chat for the log, and
    /// apply the in-game toggles from settings. Returns the game chat id.
    pub fn join_game(&self, game: Uuid, prefs: &GameSettings) -> Result<Uuid> {
        self.client.join_game(game).context("join game")?;
        let chat = self.client.chat_find_by_game(game).context("find the game chat")?;
        self.client.chat_join(chat).context("join the game chat")?;
        for a in settings_actions(prefs) {
            if let Err(e) = self.client.send_action(game, a.clone(), Value::Null) {
                tracing::warn!("{}: {e:#}", a.java_name());
            }
        }
        Ok(chat)
    }

    /// Blocking: what Java's `GamePanel.watchGame` does on `WATCHGAME` —
    /// `gameWatchStart`, then join the game chat. Returns the chat id.
    pub fn watch_game(&self, game: Uuid) -> Result<Uuid> {
        if !self.client.watch_game(game).context("start watching")? {
            anyhow::bail!("The server refused to let you watch this game");
        }
        let chat = self.client.chat_find_by_game(game).context("find the game chat")?;
        self.client.chat_join(chat).context("join the game chat")?;
        Ok(chat)
    }

    /// Blocking: `gameWatchStop` and leave the game chat.
    pub fn stop_watching(&self, game: Uuid, chat: Option<Uuid>) -> Result<()> {
        if let Some(c) = chat {
            let _ = self.client.chat_leave(c);
        }
        self.client.stop_watching(game).context("stop watching")
    }
}

/// What a `USER_REQUEST_DIALOG` button does, as `MageFrame.sendUserReplay` decides.
pub fn request_answer(r: &UserRequestMessage, action: Option<&PlayerAction>) -> Option<Answer> {
    match action? {
        PlayerAction::CLIENT_CONCEDE_GAME => Some(Answer::Concede),
        PlayerAction::CLIENT_CONCEDE_MATCH => Some(Answer::QuitMatch),
        // Client-side actions we have nothing to do for (downloads, exit…).
        a if a.java_name().starts_with("CLIENT_") => None,
        a => Some(Answer::Action(a.clone(), (!r.related_user_id.is_nil()).then_some(r.related_user_id))),
    }
}

/// The "Are you sure you want to concede?" dialog, built locally like `GamePanel.btnConcede`.
pub fn concede_request(game: Uuid) -> UserRequestMessage {
    UserRequestMessage {
        title: "Confirm concede".into(),
        message: "Are you sure you want to concede this game?".into(),
        button1_text: "No".into(),
        button1_action: None,
        button2_text: "Concede game".into(),
        button2_action: Some(PlayerAction::CLIENT_CONCEDE_GAME),
        button3_text: "Concede match".into(),
        button3_action: Some(PlayerAction::CLIENT_CONCEDE_MATCH),
        game_id: game,
        ..Default::default()
    }
}

/// Player actions that carry the in-game toggles from Settings → Game, sent right
/// after joining (the server also reads them from `UserData` at login).
pub fn settings_actions(s: &GameSettings) -> Vec<PlayerAction> {
    use PlayerAction as A;
    vec![
        if s.mana_autopay { A::MANA_AUTO_PAYMENT_ON } else { A::MANA_AUTO_PAYMENT_OFF },
        if s.mana_autopay_only_one { A::MANA_AUTO_PAYMENT_RESTRICTED_ON } else { A::MANA_AUTO_PAYMENT_RESTRICTED_OFF },
        if s.use_first_mana_ability { A::USE_FIRST_MANA_ABILITY_ON } else { A::USE_FIRST_MANA_ABILITY_OFF },
        if s.allow_request_show_hand_cards { A::PERMISSION_REQUESTS_ALLOWED_ON } else { A::PERMISSION_REQUESTS_ALLOWED_OFF },
    ]
}

/// Function keys, as the Java client binds them by default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hotkey {
    /// F2 / Enter: the left button when shown, else the right one.
    Ok,
    Pass(PassKind),
}

/// The `PASS_PRIORITY_*` keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassKind {
    CancelAll,
    NextTurn,
    TurnEndStep,
    NextTurnSkipStack,
    NextMain,
    MyNextTurn,
    EndStepBeforeMyTurn,
    StackResolved,
}

impl PassKind {
    pub const ALL: [PassKind; 8] = [
        PassKind::NextTurn,
        PassKind::TurnEndStep,
        PassKind::NextTurnSkipStack,
        PassKind::NextMain,
        PassKind::MyNextTurn,
        PassKind::StackResolved,
        PassKind::EndStepBeforeMyTurn,
        PassKind::CancelAll,
    ];

    /// The three big buttons of the right-edge and floating pass layouts.
    pub const PRIMARY: [PassKind; 3] = [PassKind::TurnEndStep, PassKind::NextTurn, PassKind::StackResolved];

    pub fn action(self) -> PlayerAction {
        use PlayerAction as A;
        match self {
            PassKind::CancelAll => A::PASS_PRIORITY_CANCEL_ALL_ACTIONS,
            PassKind::NextTurn => A::PASS_PRIORITY_UNTIL_NEXT_TURN,
            PassKind::TurnEndStep => A::PASS_PRIORITY_UNTIL_TURN_END_STEP,
            PassKind::NextTurnSkipStack => A::PASS_PRIORITY_UNTIL_NEXT_TURN_SKIP_STACK,
            PassKind::NextMain => A::PASS_PRIORITY_UNTIL_NEXT_MAIN_PHASE,
            PassKind::MyNextTurn => A::PASS_PRIORITY_UNTIL_MY_NEXT_TURN,
            PassKind::EndStepBeforeMyTurn => A::PASS_PRIORITY_UNTIL_END_STEP_BEFORE_MY_NEXT_TURN,
            PassKind::StackResolved => A::PASS_PRIORITY_UNTIL_STACK_RESOLVED,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            PassKind::CancelAll => "F3",
            PassKind::NextTurn => "F4",
            PassKind::TurnEndStep => "F5",
            PassKind::NextTurnSkipStack => "F6",
            PassKind::NextMain => "F7",
            PassKind::MyNextTurn => "F9",
            PassKind::EndStepBeforeMyTurn => "F11",
            PassKind::StackResolved => "F10",
        }
    }

    /// Button text.
    pub fn label(self) -> &'static str {
        match self {
            PassKind::CancelAll => "Stop skipping",
            PassKind::NextTurn => "Next turn",
            PassKind::TurnEndStep => "End step",
            PassKind::NextTurnSkipStack => "Skip stack",
            PassKind::NextMain => "Next main",
            PassKind::MyNextTurn => "My turn",
            PassKind::EndStepBeforeMyTurn => "End before me",
            PassKind::StackResolved => "Resolve stack",
        }
    }

    /// Tooltip / hotkey reference text.
    pub fn help(self) -> &'static str {
        match self {
            PassKind::CancelAll => "Cancel all skip actions",
            PassKind::NextTurn => "Pass until the next turn (stops when something goes on the stack)",
            PassKind::TurnEndStep => "Pass until the end step of this turn",
            PassKind::NextTurnSkipStack => "Pass until the next turn, even past new stack objects",
            PassKind::NextMain => "Pass until the next main phase",
            PassKind::MyNextTurn => "Pass until your next turn",
            PassKind::EndStepBeforeMyTurn => "Pass until the end step before your next turn",
            PassKind::StackResolved => "Pass until the stack has resolved",
        }
    }
}

/// Key name as GPUI reports it (`"f2"`, `"enter"`) → hotkey.
pub fn hotkey(key: &str) -> Option<Hotkey> {
    Some(match key {
        "f2" | "enter" => Hotkey::Ok,
        "f3" => Hotkey::Pass(PassKind::CancelAll),
        "f4" => Hotkey::Pass(PassKind::NextTurn),
        "f5" => Hotkey::Pass(PassKind::TurnEndStep),
        "f6" => Hotkey::Pass(PassKind::NextTurnSkipStack),
        "f7" => Hotkey::Pass(PassKind::NextMain),
        "f9" => Hotkey::Pass(PassKind::MyNextTurn),
        "f10" => Hotkey::Pass(PassKind::StackResolved),
        "f11" => Hotkey::Pass(PassKind::EndStepBeforeMyTurn),
        _ => return None,
    })
}

/// "Auto-skip when I can't act": answer `prompt` with pass (`send_bool(false)`)
/// only when it is a plain priority stop — a `Select` that is not required and
/// offers no attackers, blockers or targets — and nothing can be played. Never
/// a question, target, mana payment, choice, amount, ability or pile.
pub fn auto_skip(st: &GameState) -> Option<Answer> {
    let p = st.prompt.as_ref()?;
    if st.watching || p.kind != PromptKind::Select || p.required {
        return None;
    }
    let combat = [g::option::POSSIBLE_ATTACKERS, g::option::POSSIBLE_BLOCKERS, g::option::POSSIBLE_TARGETS];
    if combat.iter().any(|k| !p.option_uuids(k).is_empty()) || !p.targets.is_empty() || !p.cards.is_empty() {
        return None;
    }
    st.playable().is_empty().then_some(Answer::Bool(false))
}

/// A trigger's identity for remembered orders: where it comes from and what it says.
pub fn trigger_key(t: &g::TriggerChoice) -> String {
    format!("{}: {}", t.source, crate::model::strip_html(&t.rule))
}

/// The trigger to put on the stack next. `order` lists triggers by `key`, the first
/// resolving first; when it names every open trigger, the one it resolves last goes
/// on the stack now. `None` when the order doesn't cover them all.
pub fn pick_trigger<K: PartialEq>(order: &[K], triggers: &[g::TriggerChoice], key: impl Fn(&g::TriggerChoice) -> K) -> Option<Uuid> {
    let ranks: Option<Vec<usize>> = triggers.iter().map(|t| order.iter().position(|o| *o == key(t))).collect();
    triggers.iter().zip(ranks?).max_by_key(|(_, r)| *r).map(|(t, _)| t.id)
}

/// Save `order` (trigger keys, first resolves first) in place of any saved order for the same triggers.
pub fn remember_trigger_order(saved: &mut Vec<Vec<String>>, order: &[String]) {
    let mut keys: Vec<String> = Vec::new();
    for k in order {
        if !keys.contains(k) {
            keys.push(k.clone());
        }
    }
    let same = |o: &Vec<String>| o.len() == keys.len() && o.iter().all(|k| keys.contains(k));
    saved.retain(|o| !same(o));
    saved.push(keys);
}

/// What OK (F2 / Enter) sends for a prompt: the left button when it has one,
/// otherwise the right one. Amount / Choice need their input and return `None`.
pub fn ok_answer(p: &Prompt) -> Option<Answer> {
    if matches!(p.kind, PromptKind::Amount | PromptKind::MultiAmount | PromptKind::Choice) {
        return None;
    }
    let (left, right) = p.buttons();
    if !left.is_empty() {
        Some(Answer::Bool(true))
    } else if !right.is_empty() {
        Some(Answer::Bool(false))
    } else {
        None
    }
}

/// One game: its state, log, chat and any open request dialog.
pub struct GameModel {
    pub table_id: Uuid,
    pub state: GameState,
    /// The game's chat (log + talk), once found.
    pub chat_id: Option<Uuid>,
    /// `MessageType::GAME` lines.
    pub log: Vec<ChatLine>,
    /// Players talking.
    pub chat: Vec<ChatLine>,
    /// `USER_REQUEST_DIALOG` (or our own concede confirmation).
    pub request: Option<Box<UserRequestMessage>>,
    /// Chat lines that arrived before we knew our chat id.
    early: Vec<(Uuid, ChatMessage)>,
}

const LINE_LIMIT: usize = 2000;

impl GameModel {
    pub fn new(table_id: Uuid, game_id: Uuid, player_id: Uuid) -> Self {
        GameModel { table_id, state: GameState::new(game_id, player_id), chat_id: None, log: vec![], chat: vec![], request: None, early: vec![] }
    }

    /// A watcher's model (`WATCHGAME`): read-only, first player's perspective.
    pub fn watching(table_id: Uuid, game_id: Uuid) -> Self {
        GameModel { state: GameState::watching(game_id), ..Self::new(table_id, game_id, Uuid::nil()) }
    }

    pub fn is_watching(&self) -> bool {
        self.state.watching
    }

    /// Watchers: show the board from `player`'s side.
    pub fn set_perspective(&mut self, player: Uuid) {
        self.state.set_perspective(player);
    }

    /// Everyone in the game: (id, name).
    pub fn players(&self) -> Vec<(Uuid, String)> {
        self.state.view.as_ref().map(|v| v.players.iter().map(|p| (p.player_id, p.name.clone())).collect()).unwrap_or_default()
    }

    pub fn game_id(&self) -> Uuid {
        self.state.game_id
    }

    pub fn player_id(&self) -> Uuid {
        self.state.player_id
    }

    pub fn set_chat(&mut self, chat: Uuid) {
        self.chat_id = Some(chat);
        for (id, m) in std::mem::take(&mut self.early) {
            if id == chat {
                self.push_chat(&m);
            }
        }
    }

    fn push_chat(&mut self, m: &ChatMessage) {
        let line = ChatLine::from_message(m);
        let into = if m.message_type == Some(MessageType::GAME) { &mut self.log } else { &mut self.chat };
        into.push(line);
        if into.len() > LINE_LIMIT {
            into.drain(..into.len() - LINE_LIMIT);
        }
    }

    /// Fold an event in; true when anything shown changed.
    pub fn apply(&mut self, ev: &Event) -> bool {
        match ev {
            Event::Game(ge) => self.state.apply(ge),
            Event::Chat { chat_id, message } => match self.chat_id {
                Some(c) if c == *chat_id => {
                    self.push_chat(message);
                    true
                }
                Some(_) => false,
                None => {
                    if self.early.len() < 500 {
                        self.early.push((*chat_id, message.clone()));
                    }
                    false
                }
            },
            Event::UserRequest(r) if r.game_id.is_nil() || r.game_id == self.game_id() => {
                self.request = Some(r.clone());
                true
            }
            _ => false,
        }
    }

    pub fn is_over(&self) -> bool {
        self.state.over.is_some()
    }

    /// The result banner text.
    pub fn result(&self) -> Option<String> {
        if let Some(info) = &self.state.end_info {
            let head = if self.is_watching() { "Game over" } else if info.won { "You won" } else { "You lost" };
            let mut s = format!("{head} — {}", crate::model::strip_html(&info.game_info));
            if !info.match_info.is_empty() {
                s.push_str(&format!(" · {}", crate::model::strip_html(&info.match_info)));
            }
            return Some(s.trim_end_matches([' ', '·', '—']).to_string());
        }
        self.state.over.as_ref().map(|m| crate::model::strip_html(m))
    }
}

/// A player's battlefield split the way the screen lays it out.
#[derive(Default)]
pub struct Battlefield<'a> {
    pub lands: Vec<&'a PermanentView>,
    pub creatures: Vec<&'a PermanentView>,
    pub other: Vec<&'a PermanentView>,
}

/// Lands, creatures, everything else; attachments (auras, equipment) are drawn
/// with what they're attached to and left out here.
pub fn battlefield(p: &PlayerView) -> Battlefield<'_> {
    let mut b = Battlefield::default();
    for perm in p.battlefield.values() {
        if perm.attached_to_permanent {
            continue;
        }
        if g::perm_has_type(perm, "CREATURE") {
            b.creatures.push(perm);
        } else if g::perm_has_type(perm, "LAND") {
            b.lands.push(perm);
        } else {
            b.other.push(perm);
        }
    }
    b
}

/// Permanents attached to `perm` (auras, equipment), from any player's battlefield.
pub fn attachments<'a>(st: &'a GameState, perm: &PermanentView) -> Vec<&'a PermanentView> {
    let Some(v) = &st.view else { return vec![] };
    perm.attachments.iter().filter_map(|id| v.players.iter().find_map(|p| p.battlefield.get(id))).collect()
}

/// The steps the phase bar shows, in turn order.
pub const STEPS: [(PhaseStep, &str); 12] = [
    (PhaseStep::UNTAP, "Untap"),
    (PhaseStep::UPKEEP, "Upkeep"),
    (PhaseStep::DRAW, "Draw"),
    (PhaseStep::PRECOMBAT_MAIN, "Main 1"),
    (PhaseStep::BEGIN_COMBAT, "Combat"),
    (PhaseStep::DECLARE_ATTACKERS, "Attack"),
    (PhaseStep::DECLARE_BLOCKERS, "Block"),
    (PhaseStep::FIRST_COMBAT_DAMAGE, "First strike"),
    (PhaseStep::COMBAT_DAMAGE, "Damage"),
    (PhaseStep::END_COMBAT, "End combat"),
    (PhaseStep::POSTCOMBAT_MAIN, "Main 2"),
    (PhaseStep::END_TURN, "End"),
];

pub fn step_label(s: &PhaseStep) -> String {
    match s {
        PhaseStep::CLEANUP => "Cleanup".into(),
        other => STEPS.iter().find(|(p, _)| p == other).map(|(_, l)| l.to_string()).unwrap_or_else(|| crate::model::title_case(other.java_name())),
    }
}

/// `{2}{G}{G}` → `["2", "G", "G"]`; hybrid `{G/W}` stays `"G/W"`.
pub fn cost_symbols(cost: &str) -> Vec<String> {
    cost.split('{').filter_map(|s| s.split_once('}').map(|(sym, _)| sym.to_string())).filter(|s| !s.is_empty()).collect()
}

fn title_words(names: impl Iterator<Item = String>) -> String {
    names.map(|n| crate::model::title_case(&n)).collect::<Vec<_>>().join(" ")
}

/// "Legendary Creature — Elf Druid".
pub fn type_line(c: &CardView) -> String {
    let supers = title_words(c.super_types.iter().map(|t| t.java_name().to_string()));
    let types = title_words(c.card_types.iter().map(|t| t.java_name().to_string()));
    let subs = c.sub_types.as_ref().map(|s| title_words(s.items.iter().map(|t| t.java_name().to_string()))).unwrap_or_default();
    let head = [supers, types].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
    if subs.is_empty() {
        head
    } else {
        format!("{head} — {subs}")
    }
}

/// Same, for a permanent (its fields mirror `CardView`).
pub fn perm_type_line(p: &PermanentView) -> String {
    let types = title_words(p.card_types.iter().map(|t| t.java_name().to_string()));
    let subs = p.sub_types.as_ref().map(|s| title_words(s.items.iter().map(|t| t.java_name().to_string()))).unwrap_or_default();
    if subs.is_empty() {
        types
    } else {
        format!("{types} — {subs}")
    }
}

/// "2/2", or loyalty / defence, or nothing.
pub fn stats(power: &str, toughness: &str, loyalty: &str, defense: &str) -> Option<String> {
    // The server sends "0"/"0" for lands and other non-creatures; a real 0/0 creature dies at once.
    if (!power.is_empty() || !toughness.is_empty()) && (power, toughness) != ("0", "0") {
        Some(format!("{power}/{toughness}"))
    } else if !loyalty.is_empty() {
        Some(format!("[{loyalty}]"))
    } else if !defense.is_empty() {
        Some(format!("<{defense}>"))
    } else {
        None
    }
}

/// Name of whatever `id` is in the current view (a player, a permanent, a card
/// in hand, on the stack or in a prompt).
pub fn object_name(st: &GameState, id: Uuid) -> Option<String> {
    let v = st.view.as_ref()?;
    for p in &v.players {
        if p.player_id == id {
            return Some(p.name.clone());
        }
        if let Some(perm) = p.battlefield.get(&id) {
            return Some(perm.name.clone());
        }
    }
    st.hand()
        .into_iter()
        .chain(st.stack())
        .chain(st.prompt.iter().flat_map(|p| p.cards.iter().chain(p.cards2.iter())))
        .find(|c| c.id == id)
        .map(|c| c.name.clone())
        .or_else(|| st.prompt.as_ref()?.abilities.iter().find(|(a, _)| *a == id).map(|(_, t)| crate::model::strip_html(t)))
}

/// Mana in a pool as (type, amount) for the non-empty colours.
pub fn pool(p: &PlayerView) -> Vec<(ManaType, i32)> {
    let Some(m) = &p.mana_pool else { return vec![] };
    [(ManaType::WHITE, m.white), (ManaType::BLUE, m.blue), (ManaType::BLACK, m.black), (ManaType::RED, m.red), (ManaType::GREEN, m.green), (ManaType::COLORLESS, m.colorless)]
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .collect()
}

/// One-letter mana symbol for a pool button.
pub fn mana_letter(m: &ManaType) -> &'static str {
    match m {
        ManaType::WHITE => "W",
        ManaType::BLUE => "U",
        ManaType::BLACK => "B",
        ManaType::RED => "R",
        ManaType::GREEN => "G",
        _ => "C",
    }
}

/// Answers every prompt with simple rules: keep the opening hand, play a land
/// and then whatever is playable in our main phases, attack with everything
/// that can, never block, aim burn at the opponent, take the first option of
/// anything else. It cancels when a prompt keeps coming back unchanged, so it
/// can't loop forever.
#[derive(Default)]
pub struct AutoPolicy {
    /// Objects already clicked in this turn+step (a spell that couldn't be cast
    /// stays playable; don't try it again).
    tried: HashSet<Uuid>,
    /// Mana sources tapped for the current payment.
    mana_tried: HashSet<Uuid>,
    step_key: (i32, String),
    last: Option<(PromptKind, String)>,
    repeats: u32,
}

impl AutoPolicy {
    pub fn answer(&mut self, st: &GameState) -> Option<Answer> {
        let p = st.prompt.as_ref()?;
        let v = st.view.as_ref()?;
        let key = (v.turn, v.step.as_ref().map(|s| s.java_name().to_string()).unwrap_or_default());
        if key != self.step_key {
            self.step_key = key;
            self.tried.clear();
            self.mana_tried.clear();
        }
        let sig = (p.kind, p.message.clone());
        if self.last.as_ref() == Some(&sig) {
            self.repeats += 1;
        } else {
            self.repeats = 0;
            self.last = Some(sig);
        }
        let stuck = self.repeats >= 4;
        let (_, right) = p.buttons();
        let cancel = (!right.is_empty() || !p.required).then_some(Answer::Bool(false));
        let opponent = st.opponents().first().map(|o| o.player_id);
        let a = match p.kind {
            // "Mulligan?" → no. If a question keeps coming back (e.g. "pass with mana
            // in your pool?"), the other answer is the way forward.
            PromptKind::Ask => Answer::Bool(stuck),
            PromptKind::Select => {
                let attackers = p.option_uuids(g::option::POSSIBLE_ATTACKERS);
                if !attackers.is_empty() {
                    match attackers.into_iter().find(|id| !self.tried.contains(id)) {
                        Some(id) if !stuck => self.click(id),
                        _ => Answer::Bool(false),
                    }
                } else if st.is_my_turn() && st.stack().is_empty() && is_main(v.step.as_ref()) && !stuck {
                    // Hand cards, then a commander in the command zone; a land first, then the commander.
                    let command = st.me().map(g::command_zone).unwrap_or_default();
                    let playable: Vec<&CardView> = st.hand().into_iter().chain(&command).filter(|c| st.is_playable(c.id) && !self.tried.contains(&c.id)).collect();
                    let commander = playable.iter().find(|c| command.iter().any(|k| k.id == c.id));
                    let pick = playable.iter().find(|c| g::has_type(c, "LAND")).or(commander).or_else(|| playable.first());
                    match pick {
                        Some(c) => self.click(c.id),
                        None => Answer::Bool(false),
                    }
                } else {
                    Answer::Bool(false)
                }
            }
            PromptKind::Target => {
                let pick = opponent
                    .filter(|o| p.targets.contains(o))
                    .or_else(|| p.targets.iter().find(|t| !self.tried.contains(t)).copied())
                    .or_else(|| p.cards.first().map(|c| c.id));
                match pick {
                    Some(id) if !stuck => self.click(id),
                    _ => cancel.unwrap_or(Answer::Bool(false)),
                }
            }
            PromptKind::PlayMana => match st.playable().into_iter().find(|id| !self.mana_tried.contains(id)) {
                Some(id) if !stuck => {
                    self.mana_tried.insert(id);
                    Answer::Click(id)
                }
                _ => Answer::Bool(false),
            },
            PromptKind::PlayXMana => Answer::Bool(true),
            PromptKind::Amount => Answer::Int(p.min),
            PromptKind::MultiAmount => Answer::Text(p.amounts.iter().map(|m| m.default_value.clamp(m.min, m.max.max(m.min)).to_string()).collect::<Vec<_>>().join(" ")),
            PromptKind::Pile => Answer::Bool(true),
            PromptKind::Choice => match p.choice_items().into_iter().next() {
                Some((key, _)) if !stuck => Answer::Text(key),
                _ => Answer::Bool(false),
            },
            PromptKind::Ability => match p.abilities.first() {
                Some((id, _)) if !stuck => Answer::Click(*id),
                _ => Answer::Bool(false),
            },
        };
        Some(a)
    }

    fn click(&mut self, id: Uuid) -> Answer {
        self.tried.insert(id);
        Answer::Click(id)
    }
}

fn is_main(step: Option<&PhaseStep>) -> bool {
    matches!(step, Some(PhaseStep::PRECOMBAT_MAIN) | Some(PhaseStep::POSTCOMBAT_MAIN))
}

/// A small real deck for tests and the demo game (Magic 2010 red-green).
pub const TEST_DECK: &str = "NAME:Gruul test (M10)\n\
12 [M10:246] Forest\n\
12 [M10:242] Mountain\n\
4 [M10:189] Llanowar Elves\n\
4 [M10:203] Runeclaw Bear\n\
4 [M10:172] Centaur Courser\n\
4 [M10:173] Craw Wurm\n\
4 [M10:140] Goblin Piker\n\
4 [M10:130] Canyon Minotaur\n\
4 [M10:153] Raging Goblin\n\
4 [M10:146] Lightning Bolt\n\
4 [M10:184] Giant Growth\n";

/// A one-line picture of the game for logs: turn, step, life totals, hand.
pub fn summary(st: &GameState) -> String {
    let Some(v) = &st.view else { return "no view yet".into() };
    let players: Vec<String> = v
        .players
        .iter()
        .map(|p| {
            let b = battlefield(p);
            format!(
                "{} life={} hand={} lib={} lands={} creatures={} tapped={}/{}",
                p.name,
                p.life,
                p.hand_count,
                p.library_count,
                b.lands.len(),
                b.creatures.len(),
                b.lands.iter().filter(|x| x.tapped).count(),
                b.creatures.iter().filter(|x| x.tapped).count()
            )
        })
        .collect();
    format!(
        "turn={} step={} active={} my_hand={} | {}",
        v.turn,
        v.step.as_ref().map(step_label).unwrap_or_default(),
        v.active_player_name,
        st.hand().len(),
        players.join(" | ")
    )
}

pub fn is_game_event(ev: &Event) -> bool {
    matches!(ev, Event::Game(_) | Event::UserRequest(_))
}

/// Unused-variant guard so new `GameEvent`s show up here at compile time.
#[allow(dead_code)]
fn _exhaustive(e: &GameEvent) {
    match e {
        GameEvent::Init { .. }
        | GameEvent::Update { .. }
        | GameEvent::Inform { .. }
        | GameEvent::InformPersonal { .. }
        | GameEvent::Error { .. }
        | GameEvent::Prompt { .. }
        | GameEvent::Over { .. }
        | GameEvent::EndInfo { .. } => {}
    }
}

/// What changed between two game views that is worth a sound: kept small so
/// it can be taken before and after every event.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SoundSnapshot {
    started: bool,
    /// Permanent id → creature / artifact / other.
    perms: HashMap<Uuid, PermKind>,
    attackers: usize,
    blockers: usize,
    stack: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PermKind {
    Creature,
    Artifact,
    Other,
}

impl SoundSnapshot {
    pub fn of(st: &GameState) -> Self {
        let Some(v) = st.view.as_ref() else { return Self::default() };
        let kind = |p: &PermanentView| {
            if g::perm_has_type(p, "CREATURE") {
                PermKind::Creature
            } else if g::perm_has_type(p, "ARTIFACT") {
                PermKind::Artifact
            } else {
                PermKind::Other
            }
        };
        let count = |c: &Option<Box<g::CardsView>>| c.as_ref().map_or(0, |c| c.entries.0.len());
        SoundSnapshot {
            started: true,
            perms: v.players.iter().flat_map(|p| p.battlefield.iter().map(|(id, perm)| (*id, kind(perm)))).collect(),
            attackers: v.combat.iter().map(|g| count(&g.attackers)).sum(),
            blockers: v.combat.iter().map(|g| count(&g.blockers)).sum(),
            stack: st.stack().len(),
        }
    }

    /// The one sound for going from `self` to `next`, most important first
    /// (like the Java client: start, attack, block, summon, death, stack, other permanents).
    pub fn sound_to(&self, next: &SoundSnapshot) -> Option<crate::sound::Sound> {
        use crate::sound::Sound;
        if !self.started {
            return next.started.then_some(Sound::GameStart);
        }
        let added = |k: PermKind| next.perms.iter().any(|(id, &n)| n == k && !self.perms.contains_key(id));
        let died = self.perms.iter().any(|(id, &k)| k == PermKind::Creature && !next.perms.contains_key(id));
        if next.attackers > self.attackers {
            Some(Sound::Attack)
        } else if next.blockers > self.blockers {
            Some(Sound::Block)
        } else if added(PermKind::Creature) {
            Some(Sound::Summon)
        } else if died {
            Some(Sound::Died)
        } else if next.stack > self.stack {
            Some(Sound::StackNew)
        } else if added(PermKind::Artifact) {
            Some(Sound::AddArtifact)
        } else if added(PermKind::Other) {
            Some(Sound::AddPermanent)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sounds_follow_the_board() {
        use crate::sound::Sound;
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let empty = SoundSnapshot::default();
        let start = SoundSnapshot { started: true, ..Default::default() };
        assert_eq!(empty.sound_to(&start), Some(Sound::GameStart));
        assert_eq!(start.sound_to(&start), None);
        let land = SoundSnapshot { perms: HashMap::from([(a, PermKind::Other)]), ..start.clone() };
        assert_eq!(start.sound_to(&land), Some(Sound::AddPermanent));
        let bear = SoundSnapshot { perms: HashMap::from([(a, PermKind::Other), (b, PermKind::Creature)]), ..start.clone() };
        assert_eq!(land.sound_to(&bear), Some(Sound::Summon));
        assert_eq!(bear.sound_to(&land), Some(Sound::Died));
        let attacking = SoundSnapshot { attackers: 1, ..bear.clone() };
        assert_eq!(bear.sound_to(&attacking), Some(Sound::Attack));
        let stacked = SoundSnapshot { stack: 1, ..bear.clone() };
        assert_eq!(bear.sound_to(&stacked), Some(Sound::StackNew));
    }

    #[test]
    fn trigger_orders_pick_what_resolves_last() {
        let t = |n: u128, source: &str| g::TriggerChoice { id: Uuid::from_u128(n), source: source.into(), rule: "When <b>it</b> dies, draw.".into(), card: None };
        let (a, b, c) = (t(1, "Ana"), t(2, "Bo"), t(3, "Cy"));
        assert_eq!(trigger_key(&a), "Ana: When it dies, draw.");
        let order: Vec<String> = [&c, &a, &b].iter().map(|x| trigger_key(x)).collect();
        // Cy resolves first, Bo last: Bo goes on the stack first.
        assert_eq!(pick_trigger(&order, &[a.clone(), b.clone(), c.clone()], trigger_key), Some(b.id));
        assert_eq!(pick_trigger(&order, &[a.clone(), c.clone()], trigger_key), Some(a.id));
        // A trigger the order doesn't name: ask.
        assert_eq!(pick_trigger(&order, &[a.clone(), t(4, "Dee")], trigger_key), None);
        // By id, as within one batch.
        assert_eq!(pick_trigger(&[c.id, a.id], &[a.clone(), c.clone()], |x| x.id), Some(a.id));
        let mut saved = vec![vec!["x".to_string()], order.iter().rev().cloned().collect()];
        remember_trigger_order(&mut saved, &[order[0].clone(), order[0].clone(), order[1].clone(), order[2].clone()]);
        assert_eq!(saved, vec![vec!["x".to_string()], order]);
    }

    #[test]
    fn hotkeys_and_symbols() {
        assert_eq!(hotkey("f2"), Some(Hotkey::Ok));
        assert_eq!(hotkey("enter"), Some(Hotkey::Ok));
        assert_eq!(hotkey("f4"), Some(Hotkey::Pass(PassKind::NextTurn)));
        assert_eq!(hotkey("f8"), None);
        assert_eq!(PassKind::MyNextTurn.action(), PlayerAction::PASS_PRIORITY_UNTIL_MY_NEXT_TURN);
        assert_eq!(cost_symbols("{2}{G}{G/W}"), vec!["2", "G", "G/W"]);
        assert!(cost_symbols("").is_empty());
        assert_eq!(stats("2", "2", "", ""), Some("2/2".into()));
        assert_eq!(stats("", "", "3", ""), Some("[3]".into()));
        assert_eq!(stats("0", "0", "", ""), None);
        assert_eq!(stats("0", "3", "", ""), Some("0/3".into()));
        assert_eq!(step_label(&PhaseStep::PRECOMBAT_MAIN), "Main 1");
    }

    fn prompt(kind: PromptKind, required: bool) -> Box<Prompt> {
        Box::new(Prompt {
            kind,
            message_id: 1,
            message: "Play spells and abilities".into(),
            options: Default::default(),
            targets: vec![],
            required,
            cards: vec![],
            cards2: vec![],
            min: 0,
            max: 0,
            amounts: vec![],
            choice: None,
            abilities: vec![],
            triggers: vec![],
        })
    }

    #[test]
    fn auto_skip_only_passes_plain_priority_with_nothing_playable() {
        use xmage_client_core::game::{GameView, PlayableObjectsList};
        let mut st = GameState::new(Uuid::new_v4(), Uuid::new_v4());
        st.view = Some(Box::new(GameView::default()));
        assert_eq!(auto_skip(&st), None, "no prompt");
        st.prompt = Some(prompt(PromptKind::Select, false));
        assert_eq!(auto_skip(&st), Some(Answer::Bool(false)), "priority, nothing playable");
        // Something playable: leave it to the player.
        let mut playable = PlayableObjectsList::default();
        playable.objects.0.push((Uuid::new_v4(), Default::default()));
        st.view.as_mut().unwrap().can_play_objects = Some(Box::new(playable));
        assert_eq!(auto_skip(&st), None, "a card is playable");
        st.view.as_mut().unwrap().can_play_objects = None;
        // Never a required select or anything that isn't a plain select.
        st.prompt = Some(prompt(PromptKind::Select, true));
        assert_eq!(auto_skip(&st), None, "required select");
        for k in [PromptKind::Ask, PromptKind::Target, PromptKind::PlayMana, PromptKind::PlayXMana, PromptKind::Choice, PromptKind::Amount, PromptKind::MultiAmount, PromptKind::Ability, PromptKind::Pile] {
            st.prompt = Some(prompt(k, false));
            assert_eq!(auto_skip(&st), None, "{k:?}");
        }
        // A select offering targets (e.g. a player to attack) is a decision.
        let mut p = prompt(PromptKind::Select, false);
        p.targets.push(Uuid::new_v4());
        st.prompt = Some(p);
        assert_eq!(auto_skip(&st), None, "select with targets");
        // Watchers never answer.
        let mut w = GameState::watching(Uuid::new_v4());
        w.view = Some(Box::new(GameView::default()));
        w.prompt = Some(prompt(PromptKind::Select, false));
        assert_eq!(auto_skip(&w), None, "watcher");
        assert_eq!(hotkey("f10"), Some(Hotkey::Pass(PassKind::StackResolved)));
        assert_eq!(PassKind::StackResolved.action(), PlayerAction::PASS_PRIORITY_UNTIL_STACK_RESOLVED);
    }

    #[test]
    fn concede_dialog_maps_to_concede() {
        let r = concede_request(Uuid::new_v4());
        assert_eq!(request_answer(&r, r.button1_action.as_ref()), None);
        assert_eq!(request_answer(&r, r.button2_action.as_ref()), Some(Answer::Concede));
        assert_eq!(request_answer(&r, r.button3_action.as_ref()), Some(Answer::QuitMatch));
        let mut r2 = r.clone();
        r2.related_user_id = Uuid::new_v4();
        assert_eq!(
            request_answer(&r2, Some(&PlayerAction::ADD_PERMISSION_TO_SEE_HAND_CARDS)),
            Some(Answer::Action(PlayerAction::ADD_PERMISSION_TO_SEE_HAND_CARDS, Some(r2.related_user_id)))
        );
    }

    #[test]
    fn test_deck_parses() {
        let d = xmage_client_core::deck::parse_dck(TEST_DECK).unwrap();
        assert_eq!(xmage_client_core::deck::main_count(&d), 60);
    }

    #[test]
    fn chat_before_chat_id_is_kept() {
        let mut m = GameModel::new(Uuid::nil(), Uuid::new_v4(), Uuid::new_v4());
        let chat = Uuid::new_v4();
        let msg = ChatMessage { message: "Turn 1".into(), message_type: Some(MessageType::GAME), ..Default::default() };
        assert!(!m.apply(&Event::Chat { chat_id: chat, message: msg.clone() }));
        m.set_chat(chat);
        assert_eq!(m.log.len(), 1);
        assert!(m.apply(&Event::Chat { chat_id: chat, message: ChatMessage { message: "hi".into(), username: "a".into(), message_type: Some(MessageType::TALK), ..msg } }));
        assert_eq!(m.chat.len(), 1);
    }
}
