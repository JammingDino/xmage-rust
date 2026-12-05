//! The `ServerState` the stock Java server (1.4.63) answers `getServerState` with:
//! game types, tournament types, player types, deck types and draft cubes, so the
//! Swing client and the GPUI client can build their "New table" dialogs.
//!
//! Captured from a running stock server with
//! `cargo run -p xmage-server --example server_state -- 127.0.0.1:17271 --rust`
//! (rust/.ref/java-server; its log: `Loaded game types: 17, tourneys: 21, players: 3, cubes: 23, decks: 52`).
//! After an upstream update, re-run that and replace everything below the marker.

use xmage_proto::mage::interfaces::ServerState;
use xmage_proto::mage::players::PlayerType;
use xmage_proto::mage::utils::MageVersion;
use xmage_proto::mage::view::{GameTypeView, TournamentTypeView};

/// (name, minPlayers, maxPlayers, numTeams, playersPerTeam, useRange, useAttackOption)
pub type GameTypeRow = (&'static str, i32, i32, i32, i32, bool, bool);

pub struct TournamentTypeRow {
    pub name: &'static str,
    pub min_players: i32,
    pub max_players: i32,
    pub num_boosters: i32,
    pub draft: bool,
    pub limited: bool,
    pub cube_booster: bool,
    pub elimination: bool,
    pub random: bool,
    pub reshuffled: bool,
    pub rich_man: bool,
    pub jumpstart: bool,
}

/// The full stock `ServerState` for this server's version.
pub fn stock(version: &MageVersion, test_mode: bool) -> ServerState {
    ServerState {
        cards_content_version: CARDS_CONTENT_VERSION,
        expansions_content_version: EXPANSIONS_CONTENT_VERSION,
        test_mode,
        deck_types: DECK_TYPES.iter().map(|s| s.to_string()).collect(),
        draft_cubes: DRAFT_CUBES.iter().map(|s| s.to_string()).collect(),
        game_types: GAME_TYPES
            .iter()
            .map(|&(name, min_players, max_players, num_teams, players_per_team, use_range, use_attack_option)| GameTypeView {
                name: name.into(),
                min_players,
                max_players,
                num_teams,
                players_per_team,
                use_range,
                use_attack_option,
            })
            .collect(),
        player_types: player_types(),
        tournament_types: TOURNAMENT_TYPES
            .iter()
            .map(|t| TournamentTypeView {
                name: t.name.into(),
                min_players: t.min_players,
                max_players: t.max_players,
                num_boosters: t.num_boosters,
                draft: t.draft,
                limited: t.limited,
                cube_booster: t.cube_booster,
                elimination: t.elimination,
                random: t.random,
                reshuffled: t.reshuffled,
                rich_man: t.rich_man,
                jumpstart: t.jumpstart,
            })
            .collect(),
        version: Some(Box::new(version.clone())),
    }
}

/// `PLAYER_TYPES` as the generated enum (unknown names survive as `Unknown`).
pub fn player_types() -> Vec<PlayerType> {
    PLAYER_TYPES
        .iter()
        .map(|n| match *n {
            "HUMAN" => PlayerType::HUMAN,
            "COMPUTER_DRAFT_BOT" => PlayerType::COMPUTER_DRAFT_BOT,
            "COMPUTER_MONTE_CARLO" => PlayerType::COMPUTER_MONTE_CARLO,
            "COMPUTER_MAD" => PlayerType::COMPUTER_MAD,
            other => PlayerType::Unknown(other.to_string()),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use javaser::{FromJava, ToJava};

    #[test]
    fn stock_counts_and_roundtrip() {
        let v = MageVersion { major: 1, minor: 4, release: 63, build_time: "rust".into(), release_info: "V2".into() };
        let st = stock(&v, false);
        assert_eq!(
            (st.game_types.len(), st.tournament_types.len(), st.player_types.len(), st.deck_types.len(), st.draft_cubes.len()),
            (17, 21, 3, 52, 23)
        );
        let bytes = javaser::to_bytes(&st.to_java(xmage_proto::registry())).unwrap();
        let st2 = ServerState::from_java(&javaser::from_bytes(&bytes).unwrap()).unwrap();
        assert_eq!(st2.game_types.len(), 17);
        assert_eq!(st2.game_types[1].name, "Free For All");
        assert_eq!((st2.game_types[1].min_players, st2.game_types[1].max_players), (3, 10));
        assert_eq!(st2.tournament_types[20].name, "Jumpstart Elimination (Custom)");
        assert!(st2.tournament_types[20].jumpstart);
        assert_eq!(st2.player_types.len(), 3);
        assert!(matches!(st2.player_types[2], PlayerType::COMPUTER_MAD));
        assert_eq!(st2.deck_types.last().map(String::as_str), Some("Limited"));
        assert_eq!(st2.draft_cubes.len(), 23);
        assert_eq!(st2.cards_content_version, CARDS_CONTENT_VERSION);
        assert_eq!(st2.version.unwrap().release, 63);
    }
}

// ---- captured from the stock Java server (do not edit by hand) ----

pub const CARDS_CONTENT_VERSION: i64 = 241;
pub const EXPANSIONS_CONTENT_VERSION: i64 = 18;

/// (name, minPlayers, maxPlayers, numTeams, playersPerTeam, useRange, useAttackOption)
pub const GAME_TYPES: &[GameTypeRow] = &[
    ("Two Player Duel", 2, 2, 0, 0, false, false),
    ("Free For All", 3, 10, 0, 0, true, true),
    ("Commander Two Player Duel", 2, 2, 0, 0, false, false),
    ("Commander Free For All", 3, 10, 0, 0, true, true),
    ("Tiny Leaders Two Player Duel", 2, 2, 0, 0, false, false),
    ("Canadian Highlander Two Player Duel", 2, 2, 0, 0, false, false),
    ("Penny Dreadful Commander Free For All", 3, 10, 0, 0, true, true),
    ("Freeform Commander Two Player Duel", 2, 2, 0, 0, false, false),
    ("Freeform Commander Free For All", 3, 10, 0, 0, true, true),
    ("Freeform Unlimited Commander", 2, 10, 0, 0, true, true),
    ("Oathbreaker Two Player Duel", 2, 2, 0, 0, false, false),
    ("Oathbreaker Free For All", 3, 10, 0, 0, true, true),
    ("Brawl Two Player Duel", 2, 2, 0, 0, false, false),
    ("Brawl Free For All", 3, 10, 0, 0, true, true),
    ("Momir Basic Two Player Duel", 2, 2, 0, 0, false, false),
    ("Momir Basic Free For All", 3, 10, 0, 0, true, true),
    ("Custom Pillar of the Paruns Two Player Duel", 2, 2, 0, 0, false, false),
];

pub const TOURNAMENT_TYPES: &[TournamentTypeRow] = &[
    TournamentTypeRow { name: "Constructed Elimination", min_players: 4, max_players: 16, num_boosters: 0, draft: false, limited: false, cube_booster: false, elimination: true, random: false, reshuffled: false, rich_man: false, jumpstart: false },
    TournamentTypeRow { name: "Constructed Swiss", min_players: 4, max_players: 16, num_boosters: 0, draft: false, limited: false, cube_booster: false, elimination: false, random: false, reshuffled: false, rich_man: false, jumpstart: false },
    TournamentTypeRow { name: "Booster Draft Elimination", min_players: 4, max_players: 16, num_boosters: 3, draft: true, limited: true, cube_booster: false, elimination: true, random: false, reshuffled: false, rich_man: false, jumpstart: false },
    TournamentTypeRow { name: "Booster Draft Elimination (Cube)", min_players: 4, max_players: 16, num_boosters: 3, draft: true, limited: true, cube_booster: true, elimination: true, random: false, reshuffled: false, rich_man: false, jumpstart: false },
    TournamentTypeRow { name: "Booster Draft Elimination (Random)", min_players: 4, max_players: 16, num_boosters: 3, draft: true, limited: true, cube_booster: false, elimination: true, random: true, reshuffled: false, rich_man: false, jumpstart: false },
    TournamentTypeRow { name: "Booster Draft Elimination (Reshuffled)", min_players: 4, max_players: 16, num_boosters: 3, draft: true, limited: true, cube_booster: false, elimination: true, random: false, reshuffled: true, rich_man: false, jumpstart: false },
    TournamentTypeRow { name: "Booster Draft Elimination (Rich Man)", min_players: 2, max_players: 16, num_boosters: 1, draft: true, limited: true, cube_booster: false, elimination: true, random: false, reshuffled: false, rich_man: true, jumpstart: false },
    TournamentTypeRow { name: "Booster Draft Elimination (Rich Man Cube)", min_players: 2, max_players: 16, num_boosters: 1, draft: true, limited: true, cube_booster: true, elimination: true, random: false, reshuffled: false, rich_man: false, jumpstart: false },
    TournamentTypeRow { name: "Booster Draft Swiss", min_players: 4, max_players: 16, num_boosters: 3, draft: true, limited: true, cube_booster: false, elimination: false, random: false, reshuffled: false, rich_man: false, jumpstart: false },
    TournamentTypeRow { name: "Booster Draft Swiss (Cube)", min_players: 4, max_players: 16, num_boosters: 3, draft: true, limited: true, cube_booster: true, elimination: false, random: false, reshuffled: false, rich_man: false, jumpstart: false },
    TournamentTypeRow { name: "Booster Draft Swiss (Random)", min_players: 4, max_players: 16, num_boosters: 3, draft: true, limited: true, cube_booster: false, elimination: false, random: true, reshuffled: false, rich_man: false, jumpstart: false },
    TournamentTypeRow { name: "Booster Draft Swiss (Reshuffled)", min_players: 4, max_players: 16, num_boosters: 3, draft: true, limited: true, cube_booster: false, elimination: false, random: false, reshuffled: true, rich_man: false, jumpstart: false },
    TournamentTypeRow { name: "Booster Draft Swiss (Rich Man)", min_players: 2, max_players: 16, num_boosters: 1, draft: true, limited: true, cube_booster: false, elimination: false, random: false, reshuffled: false, rich_man: true, jumpstart: false },
    TournamentTypeRow { name: "Booster Draft Swiss (Rich Man Cube)", min_players: 2, max_players: 16, num_boosters: 1, draft: true, limited: true, cube_booster: true, elimination: false, random: false, reshuffled: false, rich_man: false, jumpstart: false },
    TournamentTypeRow { name: "Sealed Elimination", min_players: 2, max_players: 16, num_boosters: 6, draft: false, limited: true, cube_booster: false, elimination: true, random: false, reshuffled: false, rich_man: false, jumpstart: false },
    TournamentTypeRow { name: "Sealed Elimination (Cube)", min_players: 2, max_players: 16, num_boosters: 6, draft: false, limited: true, cube_booster: true, elimination: true, random: false, reshuffled: false, rich_man: false, jumpstart: false },
    TournamentTypeRow { name: "Sealed Swiss", min_players: 2, max_players: 16, num_boosters: 6, draft: false, limited: true, cube_booster: false, elimination: false, random: false, reshuffled: false, rich_man: false, jumpstart: false },
    TournamentTypeRow { name: "Sealed Swiss (Cube)", min_players: 2, max_players: 16, num_boosters: 6, draft: false, limited: true, cube_booster: true, elimination: false, random: false, reshuffled: false, rich_man: false, jumpstart: false },
    TournamentTypeRow { name: "Jumpstart Elimination", min_players: 2, max_players: 16, num_boosters: 0, draft: false, limited: true, cube_booster: false, elimination: true, random: false, reshuffled: false, rich_man: false, jumpstart: true },
    TournamentTypeRow { name: "Jumpstart Swiss", min_players: 2, max_players: 16, num_boosters: 0, draft: false, limited: true, cube_booster: false, elimination: false, random: false, reshuffled: false, rich_man: false, jumpstart: true },
    TournamentTypeRow { name: "Jumpstart Elimination (Custom)", min_players: 2, max_players: 16, num_boosters: 0, draft: false, limited: true, cube_booster: false, elimination: true, random: false, reshuffled: false, rich_man: false, jumpstart: true },
];

pub const PLAYER_TYPES: &[&str] = &["HUMAN", "COMPUTER_DRAFT_BOT", "COMPUTER_MAD"];

pub const DECK_TYPES: &[&str] = &[
    "Constructed - Standard",
    "Constructed - Extended",
    "Constructed - Frontier",
    "Constructed - Pioneer",
    "Constructed - Modern",
    "Constructed - Modern - No Banned List",
    "Constructed - Eternal",
    "Constructed - Legacy",
    "Constructed - Vintage",
    "Constructed - Pauper",
    "Constructed - Historic",
    "Constructed - Historical Type 2",
    "Constructed - Super Type 2",
    "Constructed - Australian Highlander",
    "Constructed - Canadian Highlander",
    "Constructed - European Highlander",
    "Constructed - Old School 93/94",
    "Constructed - Old School 93/94 - Italian Rules",
    "Constructed - Old School 93/94 - Channel Fireball Rules",
    "Constructed - Old School 93/94 - EudoGames Rules",
    "Constructed - Old School 93/94 - EC Rules",
    "Constructed - Premodern",
    "Constructed - Freeform",
    "Constructed - Freeform Unlimited",
    "Variant Magic - Commander",
    "Variant Magic - Duel Commander",
    "Variant Magic - MTGO 1v1 Commander",
    "Variant Magic - Centurion Commander",
    "Variant Magic - Tiny Leaders",
    "Variant Magic - Momir Basic",
    "Variant Magic - Penny Dreadful Commander",
    "Variant Magic - Freeform Commander",
    "Variant Magic - Freeform Unlimited Commander",
    "Variant Magic - Brawl",
    "Variant Magic - Oathbreaker",
    "Block Constructed - Amonkhet",
    "Block Constructed - Battle for Zendikar",
    "Block Constructed - Innistrad",
    "Block Constructed - Ixalan",
    "Block Constructed - Kaladesh",
    "Block Constructed - Kamigawa",
    "Block Constructed - Khans of Tarkir",
    "Block Constructed - Lorwyn",
    "Block Constructed - Return to Ravnica",
    "Block Constructed - Scars of Mirrodin",
    "Block Constructed - Shadowmoor",
    "Block Constructed - Shadows over Innistrad",
    "Block Constructed - Shards of Alara",
    "Block Constructed - Theros",
    "Block Constructed - Zendikar",
    "Block Constructed Custom - Star Wars",
    "Limited",
];

pub const DRAFT_CUBES: &[&str] = &[
    "Cube From Deck (your custom cube)",
    "MTGO Legacy Cube (2021 August)",
    "MTGO Vintage Cube (2025 October)",
    "Legendary Cube",
    "Legendary Cube April 2016",
    "Modern Cube 2017",
    "MTGO Khans Expanded Cube",
    "MTGO Cube March 2014",
    "MTGA Cube 2020 April",
    "SCG Con Cube 2018 December",
    "The Peasant's Toolbox",
    "www.mtgcube.com",
    "The Pauper Cube (2025 May)",
    "Ben's Cube",
    "Cube Tutor 360 Pauper",
    "Cube Tutor 720",
    "Eric Klug's Pro Tour Cube",
    "Guillaume Matignon's Jenny's/Johnny's Cube",
    "Jim Davis's Cube",
    "Jospeh Vasoli's Peasant Cube",
    "Sam Black's No Search Cube",
    "Timothee Simonot's Twisted Color Pie Cube",
    "elmikkino's Mono Blue Cube",
];

