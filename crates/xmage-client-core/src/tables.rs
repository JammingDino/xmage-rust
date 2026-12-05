//! Tables: create, join, leave, watch, start — what the Java client's
//! `NewTableDialog` / `JoinTableDialog` / `TablesPanel` do through `SessionImpl`.

use anyhow::{anyhow, Result};
use javaser::{FromJava, ToJava, Value};
use uuid::Uuid;
use xmage_proto::server_methods as m;

use crate::{uuid, MageClient};

pub use xmage_proto::mage::cards::decks::DeckCardLists;
pub use xmage_proto::mage::constants::{MatchBufferTime, MatchTimeLimit, MultiplayerAttackOption, RangeOfInfluence, SkillLevel};
pub use xmage_proto::mage::game::mulligan::MulliganType;
pub use xmage_proto::mage::game::r#match::MatchOptions;
pub use xmage_proto::mage::players::PlayerType;
pub use xmage_proto::mage::view::{GameTypeView, SeatView, TableClientMessage, TournamentTypeView};

/// The New Table dialog, in the shape the Java client fills `MatchOptions`.
#[derive(Clone, Debug)]
pub struct NewTable {
    pub name: String,
    /// `GameTypeView.name`, e.g. "Two Player Duel".
    pub game_type: String,
    /// One of `ServerState.deckTypes`, e.g. "Constructed - Freeform".
    pub deck_type: String,
    /// Seat 0 is the creator (always HUMAN); the rest in order.
    /// `HUMAN` seats wait for players; computer seats are filled with
    /// [`MageClient::join_table_ai`] after creating.
    pub seats: Vec<PlayerType>,
    pub wins_needed: i32,
    pub password: String,
    pub spectators_allowed: bool,
    pub rollback_turns_allowed: bool,
    pub rated: bool,
    pub free_mulligans: i32,
    pub skill: SkillLevel,
    pub attack_option: MultiplayerAttackOption,
    pub range: RangeOfInfluence,
    pub time_limit: MatchTimeLimit,
    pub buffer_time: MatchBufferTime,
    pub mulligan: MulliganType,
    pub quit_ratio: i32,
    pub minimum_rating: i32,
    pub edh_power_level: i32,
    /// Users that may not join (the Java client sends the ignore list).
    pub banned_users: Vec<String>,
}

impl Default for NewTable {
    fn default() -> Self {
        NewTable {
            name: String::new(),
            game_type: "Two Player Duel".into(),
            deck_type: "Constructed - Freeform".into(),
            seats: vec![PlayerType::HUMAN, PlayerType::HUMAN],
            wins_needed: 2,
            password: String::new(),
            spectators_allowed: true,
            rollback_turns_allowed: true,
            rated: false,
            free_mulligans: 0,
            skill: SkillLevel::from_java_name("CASUAL"),
            attack_option: MultiplayerAttackOption::LEFT,
            range: RangeOfInfluence::from_java_name("ALL"),
            time_limit: MatchTimeLimit::from_java_name("NONE"),
            buffer_time: MatchBufferTime::from_java_name("NONE"),
            mulligan: MulliganType::from_java_name("GAME_DEFAULT"),
            quit_ratio: 100,
            minimum_rating: 0,
            edh_power_level: 0,
            banned_users: vec![],
        }
    }
}

impl NewTable {
    pub fn match_options(&self) -> MatchOptions {
        let mut seats = self.seats.clone();
        if seats.is_empty() {
            seats.push(PlayerType::HUMAN);
        }
        seats[0] = PlayerType::HUMAN;
        MatchOptions {
            name: self.name.clone(),
            game_type: self.game_type.clone(),
            deck_type: self.deck_type.clone(),
            multi_player: false,
            limited: self.deck_type.starts_with("Limited") || self.deck_type.starts_with("Variant Magic - Freeform Unlimited Commander"),
            player_types: seats,
            wins_needed: self.wins_needed.max(1),
            password: self.password.clone(),
            spectators_allowed: self.spectators_allowed,
            rollback_turns_allowed: self.rollback_turns_allowed,
            rated: self.rated,
            free_mulligans: self.free_mulligans,
            skill_level: Some(self.skill.clone()),
            attack_option: Some(self.attack_option.clone()),
            range: Some(self.range.clone()),
            match_time_limit: Some(self.time_limit.clone()),
            match_buffer_time: Some(self.buffer_time.clone()),
            mulligan_type: Some(self.mulligan.clone()),
            quit_ratio: self.quit_ratio,
            minimum_rating: self.minimum_rating,
            edh_power_level: self.edh_power_level,
            banned_users: self.banned_users.clone(),
            ..MatchOptions::default()
        }
    }
}

/// `PlayerType` for display ("Human", "Computer - mad"…), as the Java client labels them.
pub fn player_type_label(p: &PlayerType) -> String {
    match p {
        PlayerType::HUMAN => "Human".into(),
        PlayerType::COMPUTER_MAD => "Computer - mad".into(),
        PlayerType::COMPUTER_MONTE_CARLO => "Computer - monte carlo".into(),
        PlayerType::COMPUTER_DRAFT_BOT => "Computer - draftbot".into(),
        PlayerType::Unknown(s) => s.clone(),
    }
}

impl MageClient {
    /// `roomCreateTable`: creates the table (owner is us) but does not seat us;
    /// follow with [`join_table`](Self::join_table) like the Java client does.
    pub fn create_table(&self, room: Uuid, t: &NewTable) -> Result<TableView> {
        let reg = xmage_proto::registry();
        self.call_as(&m::room_create_table::METHOD, vec![Value::string(self.session_id()), uuid(room), t.match_options().to_java(reg)])
    }

    fn join_as(&self, room: Uuid, table: Uuid, name: &str, kind: PlayerType, skill: i32, deck: &DeckCardLists, password: &str) -> Result<bool> {
        let reg = xmage_proto::registry();
        self.call_as(
            &m::room_join_table::METHOD,
            vec![
                Value::string(self.session_id()),
                uuid(room),
                uuid(table),
                Value::string(name),
                kind.to_java(reg),
                Value::Int(skill),
                deck.to_java(reg),
                Value::string(password),
            ],
        )
    }

    /// Take a seat with `deck`. `Ok(false)` means the server refused without a
    /// message (wrong password, table full); deck problems come back as errors.
    pub fn join_table(&self, room: Uuid, table: Uuid, deck: &DeckCardLists, password: &str) -> Result<bool> {
        let me = self.user().to_string();
        self.join_as(room, table, &me, PlayerType::HUMAN, 1, deck, password)
    }

    /// Seat a computer player (owner only), e.g. "Computer 2" with `COMPUTER_MAD`.
    pub fn join_table_ai(&self, room: Uuid, table: Uuid, name: &str, kind: PlayerType, skill: i32, deck: &DeckCardLists) -> Result<bool> {
        self.join_as(room, table, name, kind, skill, deck, "")
    }

    /// `roomLeaveTableOrTournament`. As owner of a waiting table this removes it.
    pub fn leave_table(&self, room: Uuid, table: Uuid) -> Result<()> {
        let ok: bool = self.call_as(&m::room_leave_table_or_tournament::METHOD, vec![Value::string(self.session_id()), uuid(room), uuid(table)])?;
        if ok { Ok(()) } else { Err(anyhow!("the server did not let us leave the table")) }
    }

    pub fn watch_table(&self, room: Uuid, table: Uuid) -> Result<bool> {
        self.call_as(&m::room_watch_table::METHOD, vec![Value::string(self.session_id()), uuid(room), uuid(table)])
    }

    /// Owner: start the match once every seat is taken.
    pub fn start_match(&self, room: Uuid, table: Uuid) -> Result<bool> {
        self.call_as(&m::match_start::METHOD, vec![Value::string(self.session_id()), uuid(room), uuid(table)])
    }

    /// Owner: remove the table.
    pub fn remove_table(&self, room: Uuid, table: Uuid) -> Result<()> {
        self.call(&m::table_remove::METHOD, vec![Value::string(self.session_id()), uuid(room), uuid(table)])?;
        Ok(())
    }

    pub fn is_table_owner(&self, room: Uuid, table: Uuid) -> Result<bool> {
        self.call_as(&m::table_is_owner::METHOD, vec![Value::string(self.session_id()), uuid(room), uuid(table)])
    }

    /// Current view of one table (seats, state). `None` once it is gone.
    pub fn table(&self, room: Uuid, table: Uuid) -> Result<Option<TableView>> {
        let v = self.call(&m::room_get_table_by_id::METHOD, vec![uuid(room), uuid(table)])?;
        if v.is_null() {
            return Ok(None);
        }
        TableView::from_java(&v).map(Some).map_err(|e| anyhow!("roomGetTableById: decoding result: {e}"))
    }

    pub fn chat_find_by_table(&self, table: Uuid) -> Result<Uuid> {
        self.call_as(&m::chat_find_by_table::METHOD, vec![uuid(table)])
    }
}

use crate::TableView;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_options_force_owner_seat_human() {
        let t = NewTable { name: "x".into(), seats: vec![PlayerType::COMPUTER_MAD, PlayerType::COMPUTER_MAD], ..NewTable::default() };
        let o = t.match_options();
        assert_eq!(o.player_types, vec![PlayerType::HUMAN, PlayerType::COMPUTER_MAD]);
        assert_eq!(o.range, Some(RangeOfInfluence::from_java_name("ALL")));
        // Encodes without panicking.
        let _ = o.to_java(xmage_proto::registry());
    }
}
