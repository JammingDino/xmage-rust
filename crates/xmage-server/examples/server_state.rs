//! Call `getServerState()` on an XMage server (Java or Rust), decode it as
//! `xmage_proto` `ServerState` and print a summary.
//!
//! `cargo run -p xmage-server --example server_state -- 127.0.0.1:17271 [--rust] [--raw]`
//!
//! `--rust` prints the decoded state as Rust source (the body of
//! `src/server_state.rs`), which is how the stock tables were captured.

use javaser::FromJava;
use jboss_remoting::{wire, Conn, InvocationRequest, InvocationResponse, MAGE_SUBSYSTEM};
use std::time::Duration;
use xmage_proto::mage::interfaces::ServerState;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let addr = args.iter().find(|a| !a.starts_with("--")).cloned().unwrap_or_else(|| "127.0.0.1:17171".into());
    let emit_rust = args.iter().any(|a| a == "--rust");
    let raw = args.iter().any(|a| a == "--raw");

    let mut c = Conn::connect(addr.as_str(), Duration::from_secs(5))?;
    let req = InvocationRequest {
        session_id: Some(jboss_remoting::ids::new_id()),
        subsystem: Some(MAGE_SUBSYSTEM.into()),
        arg: wire::name_based_invocation("getServerState", vec![], &[]),
        request_payload: wire::string_map(&[("generalizeSocketException", "true")]),
        ..Default::default()
    };
    c.send(&req.to_value())?;
    let resp = c.recv()?;
    let r = InvocationResponse::from_value(&resp).ok_or("not an InvocationResponse")?;
    if r.is_exception {
        return Err(format!("server threw: {:?}", r.result).into());
    }
    if raw {
        println!("{:#?}", r.result);
    }
    let st = ServerState::from_java(&r.result).map_err(|e| format!("decode ServerState: {e:?}"))?;
    if emit_rust {
        print!("{}", to_rust(&st));
        return Ok(());
    }
    let v = st.version.as_deref();
    println!(
        "ServerState from {addr}: version={:?} testMode={} cardsContentVersion={} expansionsContentVersion={}",
        v.map(|v| format!("{}.{}.{}-{} ({})", v.major, v.minor, v.release, v.release_info, v.build_time)),
        st.test_mode,
        st.cards_content_version,
        st.expansions_content_version
    );
    println!(
        "counts: gameTypes={} tournamentTypes={} playerTypes={} deckTypes={} draftCubes={}",
        st.game_types.len(),
        st.tournament_types.len(),
        st.player_types.len(),
        st.deck_types.len(),
        st.draft_cubes.len()
    );
    println!("gameTypes: {:?}", st.game_types.iter().map(|g| g.name.as_str()).collect::<Vec<_>>());
    println!("tournamentTypes: {:?}", st.tournament_types.iter().map(|t| t.name.as_str()).collect::<Vec<_>>());
    println!("playerTypes: {:?}", st.player_types);
    Ok(())
}

fn q(s: &str) -> String {
    format!("{s:?}")
}

fn to_rust(st: &ServerState) -> String {
    let mut o = String::new();
    o.push_str(&format!("pub const CARDS_CONTENT_VERSION: i64 = {};\n", st.cards_content_version));
    o.push_str(&format!("pub const EXPANSIONS_CONTENT_VERSION: i64 = {};\n\n", st.expansions_content_version));
    o.push_str("/// (name, minPlayers, maxPlayers, numTeams, playersPerTeam, useRange, useAttackOption)\n");
    o.push_str("pub const GAME_TYPES: &[GameTypeRow] = &[\n");
    for g in &st.game_types {
        o.push_str(&format!(
            "    ({}, {}, {}, {}, {}, {}, {}),\n",
            q(&g.name),
            g.min_players,
            g.max_players,
            g.num_teams,
            g.players_per_team,
            g.use_range,
            g.use_attack_option
        ));
    }
    o.push_str("];\n\n");
    o.push_str("pub const TOURNAMENT_TYPES: &[TournamentTypeRow] = &[\n");
    for t in &st.tournament_types {
        o.push_str(&format!(
            "    TournamentTypeRow {{ name: {}, min_players: {}, max_players: {}, num_boosters: {}, draft: {}, limited: {}, cube_booster: {}, elimination: {}, random: {}, reshuffled: {}, rich_man: {}, jumpstart: {} }},\n",
            q(&t.name),
            t.min_players,
            t.max_players,
            t.num_boosters,
            t.draft,
            t.limited,
            t.cube_booster,
            t.elimination,
            t.random,
            t.reshuffled,
            t.rich_man,
            t.jumpstart
        ));
    }
    o.push_str("];\n\n");
    o.push_str(&format!(
        "pub const PLAYER_TYPES: &[&str] = &[{}];\n\n",
        st.player_types.iter().map(|p| q(&format!("{p:?}"))).collect::<Vec<_>>().join(", ")
    ));
    for (name, list) in [("DECK_TYPES", &st.deck_types), ("DRAFT_CUBES", &st.draft_cubes)] {
        o.push_str(&format!("pub const {name}: &[&str] = &[\n"));
        for s in list {
            o.push_str(&format!("    {},\n", q(s)));
        }
        o.push_str("];\n\n");
    }
    o
}
