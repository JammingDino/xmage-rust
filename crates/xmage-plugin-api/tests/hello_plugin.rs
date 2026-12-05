//! Loads the sample `hello` plugin (built by `plugins/build.cmd` / `build.sh`).
//! Skips with a message when `rust/plugins/hello.wasm` has not been built.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use xmage_plugin_api::{ChatEvent, LobbyEvent, PluginHost, Side};

fn plugin_dir() -> Option<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
    if dir.join("hello.wasm").is_file() {
        Some(dir)
    } else {
        eprintln!(
            "SKIPPED: {} not built; run rust/plugins/build.cmd (or build.sh)",
            dir.join("hello.wasm").display()
        );
        None
    }
}

fn chat(user: &str, text: &str) -> ChatEvent {
    ChatEvent {
        chat_id: "test-chat".into(),
        user: user.into(),
        text: text.into(),
    }
}

#[test]
fn hello_both_sides() {
    let Some(dir) = plugin_dir() else { return };
    for (side, label) in [(Side::Server, "server"), (Side::Client, "client")] {
        let host = PluginHost::load_dir(&dir, side).unwrap();
        assert!(host.names().iter().any(|n| n == "hello"), "{:?}", host.names());
        let replies = host.on_chat(&chat("alice", "/hello"));
        assert_eq!(replies, vec![format!("Hello, alice! (from {label} plugin)")]);
    }
}

#[test]
fn roll_in_range() {
    let Some(dir) = plugin_dir() else { return };
    let host = PluginHost::load_dir(&dir, Side::Server).unwrap();
    for _ in 0..20 {
        let r = host.on_chat(&chat("bob", "/roll 6"));
        assert_eq!(r.len(), 1, "{r:?}");
        let prefix = "bob rolls ";
        assert!(r[0].starts_with(prefix), "{r:?}");
        let rest = &r[0][prefix.len()..];
        let n: u64 = rest.split(' ').next().unwrap().parse().unwrap();
        assert!((1..=6).contains(&n), "{r:?}");
        assert!(rest.ends_with("(1-6)"), "{r:?}");
    }
    // Default is 1-100.
    let r = host.on_chat(&chat("bob", "/roll"));
    assert!(r[0].ends_with("(1-100)"), "{r:?}");
}

#[test]
fn ordinary_text_is_ignored() {
    let Some(dir) = plugin_dir() else { return };
    let host = PluginHost::load_dir(&dir, Side::Server).unwrap();
    assert!(host.on_chat(&chat("carol", "good game")).is_empty());
    assert!(host.on_chat(&chat("carol", "/unknown")).is_empty());
    host.on_lobby_event(&LobbyEvent::UserJoined("carol".into()));
    let cmds = host.commands();
    let names: Vec<_> = cmds.iter().map(|(n, _)| n.as_str()).collect();
    assert!(names.contains(&"hello") && names.contains(&"roll"), "{cmds:?}");
}

#[test]
fn shared_across_threads() {
    let Some(dir) = plugin_dir() else { return };
    let host = Arc::new(PluginHost::load_dir(&dir, Side::Server).unwrap());
    let handles: Vec<_> = (0..4)
        .map(|i| {
            let h = host.clone();
            std::thread::spawn(move || h.on_chat(&chat(&format!("u{i}"), "/hello")))
        })
        .collect();
    for (i, t) in handles.into_iter().enumerate() {
        assert_eq!(t.join().unwrap(), vec![format!("Hello, u{i}! (from server plugin)")]);
    }
}

#[test]
fn missing_dir_and_empty_host() {
    let host = PluginHost::load_dir(Path::new("definitely/not/here"), Side::Client).unwrap();
    assert!(host.names().is_empty());
    assert!(host.on_chat(&chat("x", "/hello")).is_empty());
    assert!(PluginHost::empty(Side::Server).commands().is_empty());
}

#[test]
fn bad_plugin_is_skipped() {
    let dir = std::env::temp_dir().join(format!("xmage-bad-plugin-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("garbage.wasm"), b"not wasm at all").unwrap();
    let host = PluginHost::load_dir(&dir, Side::Server).unwrap();
    assert!(host.names().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fuel_limit_traps_instead_of_running() {
    let Some(dir) = plugin_dir() else { return };
    let limits = xmage_plugin_api::PluginLimits { fuel_per_call: 1, ..Default::default() };
    // name() runs out of fuel during load, so the plugin is skipped rather than run unbounded.
    let host = PluginHost::load_dir_with_limits(&dir, Side::Server, limits).unwrap();
    assert!(host.names().is_empty(), "{:?}", host.names());
    assert!(host.on_chat(&chat("alice", "/hello")).is_empty());
}
