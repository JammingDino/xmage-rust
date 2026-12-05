//! Sample XMage plugin: answers `/hello` and `/roll [N]` in chat.
//!
//! Build: `cargo build --release --target wasm32-wasip2` (or `../build.cmd` / `../build.sh`).

wit_bindgen::generate!({
    path: "../../crates/xmage-plugin-api/wit",
    world: "xmage-plugin",
});

use xmage::plugin::host::{self, LogLevel};
// `ChatEvent`, `LobbyEvent` and `CommandInfo` come into scope via the world's `use`.
use xmage::plugin::types::Side;

struct Hello;

impl Guest for Hello {
    fn name() -> String {
        "hello".to_string()
    }

    fn on_chat(event: ChatEvent) -> Vec<String> {
        let text = event.text.trim();
        let Some(cmd) = text.strip_prefix('/') else {
            return Vec::new();
        };
        let mut parts = cmd.split_whitespace();
        match parts.next() {
            Some("hello") => {
                let side = match event.side {
                    Side::Server => "server",
                    Side::Client => "client",
                };
                vec![format!("Hello, {}! (from {side} plugin)", event.user)]
            }
            Some("roll") => {
                let max = parts
                    .next()
                    .and_then(|s| s.parse::<u64>().ok())
                    .filter(|&n| n >= 1)
                    .unwrap_or(100);
                let n = roll(max);
                vec![format!("{} rolls {n} (1-{max})", event.user)]
            }
            _ => Vec::new(),
        }
    }

    fn on_lobby_event(event: LobbyEvent) {
        let msg = match event {
            LobbyEvent::UserJoined(u) => format!("user joined: {u}"),
            LobbyEvent::UserLeft(u) => format!("user left: {u}"),
            LobbyEvent::TableCreated(t) => format!("table created: {t}"),
            LobbyEvent::TableRemoved(t) => format!("table removed: {t}"),
        };
        host::log(LogLevel::Debug, &msg);
    }

    fn commands() -> Vec<CommandInfo> {
        vec![
            CommandInfo {
                name: "hello".into(),
                help: "Say hello".into(),
            },
            CommandInfo {
                name: "roll".into(),
                help: "/roll [N] - roll a number from 1 to N (default 100)".into(),
            },
        ]
    }
}

/// Random-ish 1..=max: splitmix64 over the host clock plus a per-instance counter.
fn roll(max: u64) -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut z = host::now_millis()
        .wrapping_add(COUNTER.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    z % max + 1
}

export!(Hello);
