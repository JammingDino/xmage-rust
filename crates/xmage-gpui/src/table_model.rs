//! Tables without drawing: the New Table form, joining, and the waiting-table
//! snapshot. No GPUI types, so the window and `--headless-test` share it.
//! Everything that talks to the server is blocking — call it off the UI thread.

use anyhow::{bail, Context as _, Result};
use uuid::Uuid;
use xmage_client_core::deck::{self, DeckCardLists};
use xmage_client_core::tables::{player_type_label, GameTypeView, NewTable, PlayerType};
use xmage_client_core::{ServerState, TableState, TableView};

use crate::model::Session;
use crate::settings::{DeckSource, NewTableSettings};

/// Wins needed, as the Java dialog's spinner allows.
pub const WINS_RANGE: (i32, i32) = (1, 5);
/// Computer player skill.
pub const SKILL_RANGE: (i32, i32) = (1, 10);

pub fn load_deck(src: &DeckSource) -> Result<DeckCardLists> {
    match src {
        DeckSource::BasicLands => deck::parse_dck(deck::basic_lands_dck()),
        DeckSource::TestDeck => deck::parse_dck(crate::game::model::TEST_DECK),
        DeckSource::File(p) => deck::load_dck(p),
    }
}

/// Short name for a deck source.
pub fn deck_label(src: &DeckSource) -> String {
    match src {
        DeckSource::BasicLands => "Basic lands (test)".into(),
        DeckSource::TestDeck => "Red-green (built-in)".into(),
        DeckSource::File(p) => p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string()),
    }
}

/// "Name — 60 cards, 15 sideboard", or why the deck can't be read.
pub fn deck_summary(src: &DeckSource) -> Result<String> {
    let d = load_deck(src)?;
    let side: i32 = d.sideboard.iter().map(|c| c.amount).sum();
    let name = if d.name.is_empty() { deck_label(src) } else { d.name.clone() };
    Ok(if side > 0 { format!("{name} — {} cards, {side} sideboard", deck::main_count(&d)) } else { format!("{name} — {} cards", deck::main_count(&d)) })
}

/// True when the server answered that it does not support the call (the Rust
/// server has no tables yet).
pub fn not_implemented(e: &anyhow::Error) -> bool {
    format!("{e:#}").to_lowercase().contains("not implemented")
}

/// What the server offers for new tables.
#[derive(Clone, Debug, Default)]
pub struct ServerInfo {
    pub game_types: Vec<GameTypeView>,
    pub deck_types: Vec<String>,
    pub player_types: Vec<PlayerType>,
}

impl ServerInfo {
    pub fn from_state(s: ServerState) -> Self {
        ServerInfo { game_types: s.game_types, deck_types: s.deck_types, player_types: s.player_types }
    }

    pub fn game_type(&self, name: &str) -> Option<&GameTypeView> {
        self.game_types.iter().find(|g| g.name == name)
    }

    /// What a seat other than yours can be: Human, then the computer types
    /// (the draft bot only plays drafts).
    pub fn seat_choices(&self) -> Vec<PlayerType> {
        let mut v = vec![PlayerType::HUMAN];
        for p in &self.player_types {
            if !v.contains(p) && *p != PlayerType::COMPUTER_DRAFT_BOT {
                v.push(p.clone());
            }
        }
        if v.len() == 1 {
            v.push(PlayerType::COMPUTER_MAD);
        }
        v
    }
}

pub fn computer_name(seat: usize) -> String {
    format!("Computer {}", seat + 1)
}

pub fn is_computer(p: &PlayerType) -> bool {
    *p != PlayerType::HUMAN
}

/// The New Table dialog's values.
#[derive(Clone, Debug, PartialEq)]
pub struct NewTableForm {
    pub name: String,
    pub game_type: String,
    pub deck_type: String,
    /// Seat 0 is you (always Human).
    pub seats: Vec<PlayerType>,
    pub wins: i32,
    pub password: String,
    pub spectators: bool,
    pub rollback: bool,
    pub ai_skill: i32,
    pub deck: DeckSource,
    /// `None`: computer seats play your deck.
    pub ai_deck: Option<DeckSource>,
    /// Per seat (same length as `seats`): a computer's own deck; `None` plays `ai_deck`.
    pub seat_decks: Vec<Option<DeckSource>>,
}

impl NewTableForm {
    pub fn from_settings(s: &NewTableSettings, info: &ServerInfo) -> Self {
        let mut f = NewTableForm {
            name: s.name.clone(),
            game_type: s.game_type.clone(),
            deck_type: s.deck_type.clone(),
            seats: s.seats.iter().map(|n| PlayerType::from_java_name(n)).collect(),
            wins: s.wins,
            password: String::new(),
            spectators: s.spectators,
            rollback: s.rollback,
            ai_skill: s.ai_skill,
            deck: s.deck.clone(),
            ai_deck: s.ai_deck.clone(),
            seat_decks: (0..s.seats.len()).map(|i| s.seat_decks.get(&i.to_string()).cloned()).collect(),
        };
        f.fit(info);
        f
    }

    /// Back into settings (keeps `join_deck`; never the password).
    pub fn to_settings(&self, old: &NewTableSettings) -> NewTableSettings {
        NewTableSettings {
            name: self.name.trim().to_string(),
            game_type: self.game_type.clone(),
            deck_type: self.deck_type.clone(),
            seats: self.seats.iter().map(|p| p.java_name().to_string()).collect(),
            wins: self.wins,
            spectators: self.spectators,
            rollback: self.rollback,
            ai_skill: self.ai_skill,
            deck: self.deck.clone(),
            ai_deck: self.ai_deck.clone(),
            seat_decks: self.seat_decks.iter().enumerate().filter_map(|(i, d)| Some((i.to_string(), d.clone()?))).collect(),
            join_deck: old.join_deck.clone(),
        }
    }

    /// Make the values valid for this server: known game and deck type, seat
    /// count within the game type's range, seat 1 Human, numbers in range.
    pub fn fit(&mut self, info: &ServerInfo) {
        if !info.game_types.is_empty() && info.game_type(&self.game_type).is_none() {
            self.game_type = info.game_type("Two Player Duel").unwrap_or(&info.game_types[0]).name.clone();
        }
        if !info.deck_types.is_empty() && !info.deck_types.contains(&self.deck_type) {
            let freeform = info.deck_types.iter().find(|d| d.as_str() == "Constructed - Freeform");
            self.deck_type = freeform.unwrap_or(&info.deck_types[0]).clone();
        }
        let choices = info.seat_choices();
        for p in self.seats.iter_mut() {
            if !choices.contains(p) {
                *p = PlayerType::HUMAN;
            }
        }
        let (lo, hi) = self.seat_range(info);
        let n = self.seats.len().clamp(lo, hi);
        self.seats.resize(n, PlayerType::HUMAN);
        self.seat_decks.resize(n, None);
        if let Some(first) = self.seats.first_mut() {
            *first = PlayerType::HUMAN;
        }
        self.wins = self.wins.clamp(WINS_RANGE.0, WINS_RANGE.1);
        self.ai_skill = self.ai_skill.clamp(SKILL_RANGE.0, SKILL_RANGE.1);
    }

    /// Players allowed by the selected game type (2..2 if unknown).
    pub fn seat_range(&self, info: &ServerInfo) -> (usize, usize) {
        match info.game_type(&self.game_type) {
            Some(g) => {
                let lo = g.min_players.max(1) as usize;
                (lo, (g.max_players.max(1) as usize).max(lo))
            }
            None => (2, 2),
        }
    }

    pub fn set_game_type(&mut self, name: &str, info: &ServerInfo) {
        self.game_type = name.to_string();
        self.fit(info);
    }

    /// Add or remove seats at the end, within the game type's range.
    pub fn set_seat_count(&mut self, n: usize, info: &ServerInfo) {
        let (lo, hi) = self.seat_range(info);
        self.seats.resize(n.clamp(lo, hi), PlayerType::HUMAN);
        self.seat_decks.resize(self.seats.len(), None);
    }

    /// The deck computer seat `i` plays: its own, else `ai_deck`, else `None` (yours).
    pub fn computer_deck(&self, i: usize) -> Option<&DeckSource> {
        self.seat_decks.get(i).and_then(Option::as_ref).or(self.ai_deck.as_ref())
    }

    pub fn has_computers(&self) -> bool {
        self.seats.iter().skip(1).any(is_computer)
    }

    /// The name, or "`me`'s table" when blank.
    pub fn display_name(&self, me: &str) -> String {
        let n = self.name.trim();
        if n.is_empty() {
            format!("{me}'s table")
        } else {
            n.to_string()
        }
    }

    pub fn to_new_table(&self, me: &str) -> NewTable {
        NewTable {
            name: self.display_name(me),
            game_type: self.game_type.clone(),
            deck_type: self.deck_type.clone(),
            seats: self.seats.clone(),
            wins_needed: self.wins,
            password: self.password.clone(),
            spectators_allowed: self.spectators,
            rollback_turns_allowed: self.rollback,
            ..NewTable::default()
        }
    }
}

/// One seat of a table, for display.
#[derive(Clone, Debug, PartialEq)]
pub struct SeatRow {
    /// `None` = empty seat.
    pub player: Option<String>,
    pub kind: String,
    pub flag: String,
}

/// A table we sit at, as the waiting panel shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct WaitingSnapshot {
    pub id: Uuid,
    pub name: String,
    pub game_type: String,
    pub deck_type: String,
    pub owner: String,
    pub state: Option<TableState>,
    pub state_text: String,
    pub passworded: bool,
    pub seats: Vec<SeatRow>,
}

impl WaitingSnapshot {
    pub fn from_view(t: &TableView) -> Self {
        let seats = t
            .seats
            .iter()
            .map(|s| SeatRow {
                player: (!s.player_name.is_empty()).then(|| s.player_name.clone()),
                kind: s.player_type.as_ref().map(player_type_label).unwrap_or_default(),
                flag: s.flag_name.clone(),
            })
            .collect();
        let state_text = match (&t.table_state, t.table_state_text.is_empty()) {
            (_, false) => t.table_state_text.clone(),
            (Some(s), true) => crate::model::title_case(s.java_name()),
            (None, true) => String::new(),
        };
        WaitingSnapshot {
            id: t.table_id,
            name: t.table_name.clone(),
            game_type: t.game_type.clone(),
            deck_type: t.deck_type.clone(),
            owner: t.controller_name.clone(),
            state: t.table_state.clone(),
            state_text,
            passworded: t.passworded,
            seats,
        }
    }

    pub fn ready(&self) -> bool {
        self.state == Some(TableState::READY_TO_START)
    }

    pub fn taken(&self) -> usize {
        self.seats.iter().filter(|s| s.player.is_some()).count()
    }

    pub fn players(&self) -> Vec<String> {
        self.seats.iter().filter_map(|s| s.player.clone()).collect()
    }
}

impl Session {
    pub fn server_info(&self) -> Result<ServerInfo> {
        Ok(ServerInfo::from_state(self.client.server_state().context("server state")?))
    }

    /// Like the Java New Table dialog: create, seat us, then seat each computer
    /// player as "Computer N". If any step fails the table is removed again.
    pub fn create_table(&self, form: &NewTableForm) -> Result<Uuid> {
        let mine = load_deck(&form.deck).context("Your deck")?;
        // Read every computer's deck before creating anything, so a bad file leaves no table behind.
        let mut ai = Vec::new();
        for (i, _) in form.seats.iter().enumerate().skip(1).filter(|(_, p)| is_computer(p)) {
            let d = match form.computer_deck(i) {
                Some(src) => load_deck(src).with_context(|| format!("{}'s deck", computer_name(i)))?,
                None => mine.clone(),
            };
            ai.push((i, d));
        }
        let me = self.user().to_string();
        let table = self.client.create_table(self.room, &form.to_new_table(&me))?;
        let id = table.table_id;
        let seated = (|| -> Result<()> {
            if !self.client.join_table(self.room, id, &mine, &form.password)? {
                bail!("The server did not seat you at your own table");
            }
            for (i, deck) in &ai {
                let name = computer_name(*i);
                if !self.client.join_table_ai(self.room, id, &name, form.seats[*i].clone(), form.ai_skill, deck).with_context(|| format!("Seating {name}"))? {
                    bail!("The server refused to seat {name}");
                }
            }
            Ok(())
        })();
        if let Err(e) = seated {
            let _ = self.client.remove_table(self.room, id);
            return Err(e);
        }
        Ok(id)
    }

    /// Take a seat at someone's table. Deck problems come back as the server's message.
    pub fn join_table(&self, table: Uuid, deck: &DeckSource, password: &str) -> Result<()> {
        let d = load_deck(deck).context("Your deck")?;
        if !self.client.join_table(self.room, table, &d, password)? {
            bail!("The server refused the seat — wrong password, or the table is full or started");
        }
        Ok(())
    }

    /// `None` once the table is gone.
    pub fn waiting(&self, table: Uuid) -> Result<Option<WaitingSnapshot>> {
        Ok(self.client.table(self.room, table)?.map(|t| WaitingSnapshot::from_view(&t)))
    }

    pub fn is_table_owner(&self, table: Uuid) -> Result<bool> {
        self.client.is_table_owner(self.room, table)
    }

    pub fn leave_table(&self, table: Uuid) -> Result<()> {
        self.client.leave_table(self.room, table)
    }

    pub fn start_match(&self, table: Uuid) -> Result<()> {
        if !self.client.start_match(self.room, table)? {
            bail!("The server would not start the match (are all seats taken?)");
        }
        Ok(())
    }

    pub fn remove_table(&self, table: Uuid) -> Result<()> {
        self.client.remove_table(self.room, table)
    }

    pub fn watch_table(&self, table: Uuid) -> Result<()> {
        if !self.client.watch_table(self.room, table)? {
            bail!("The server does not allow watching this table");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> ServerInfo {
        let gt = |name: &str, lo, hi| GameTypeView { name: name.into(), min_players: lo, max_players: hi, ..Default::default() };
        ServerInfo {
            game_types: vec![gt("Two Player Duel", 2, 2), gt("Free For All", 3, 10)],
            deck_types: vec!["Constructed - Standard".into(), "Constructed - Freeform".into()],
            player_types: vec![PlayerType::HUMAN, PlayerType::COMPUTER_MAD, PlayerType::COMPUTER_DRAFT_BOT],
        }
    }

    #[test]
    fn form_fits_server_and_seat_range() {
        let s = NewTableSettings { game_type: "Gone".into(), deck_type: "Nope".into(), seats: vec!["COMPUTER_MAD".into()], wins: 9, ..Default::default() };
        let mut f = NewTableForm::from_settings(&s, &info());
        assert_eq!(f.game_type, "Two Player Duel");
        assert_eq!(f.deck_type, "Constructed - Freeform");
        assert_eq!(f.seats, vec![PlayerType::HUMAN, PlayerType::HUMAN]);
        assert_eq!(f.wins, 5);
        f.set_game_type("Free For All", &info());
        assert_eq!(f.seats.len(), 3);
        f.set_seat_count(40, &info());
        assert_eq!(f.seats.len(), 10);
        f.seats[1] = PlayerType::COMPUTER_MAD;
        assert!(f.has_computers());
        f.seat_decks[1] = Some(DeckSource::TestDeck);
        assert_eq!(f.computer_deck(1), Some(&DeckSource::TestDeck));
        assert_eq!(f.computer_deck(2), None, "no own deck, no computer deck: yours");
        f.set_game_type("Two Player Duel", &info());
        assert_eq!(f.seats, vec![PlayerType::HUMAN, PlayerType::COMPUTER_MAD]);
        assert_eq!(f.seat_decks, vec![None, Some(DeckSource::TestDeck)]);
        assert_eq!(info().seat_choices(), vec![PlayerType::HUMAN, PlayerType::COMPUTER_MAD]);
        let back = f.to_settings(&NewTableSettings::default());
        assert_eq!(back.seats, vec!["HUMAN".to_string(), "COMPUTER_MAD".to_string()]);
        assert_eq!(back.seat_decks.get("1"), Some(&DeckSource::TestDeck));
        assert_eq!(NewTableForm::from_settings(&back, &info()).seat_decks, f.seat_decks);
        let t = f.to_new_table("levi");
        assert_eq!(t.name, "levi's table");
    }

    #[test]
    fn basic_lands_deck_loads() {
        assert_eq!(deck_summary(&DeckSource::BasicLands).unwrap(), "Basic lands — 60 cards");
        assert_eq!(deck_summary(&DeckSource::TestDeck).unwrap(), "Gruul test (M10) — 60 cards");
        assert!(deck_summary(&DeckSource::File("Z:/no/such.dck".into())).is_err());
    }
}
