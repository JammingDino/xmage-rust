//! Load a plugin directory and feed it one chat line.
//!
//! ```text
//! cargo run -p xmage-plugin-api --example plugin-cli -- plugins "/hello"
//! cargo run -p xmage-plugin-api --example plugin-cli -- plugins "/roll 20" --client --user alice
//! ```

use std::path::PathBuf;

use xmage_plugin_api::{ChatEvent, LobbyEvent, PluginHost, Side};

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        .init();

    let usage = "usage: plugin-cli <plugin-dir> <chat text> [--client] [--user NAME]";
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().ok_or_else(|| anyhow::anyhow!(usage))?);
    let text = args.next().ok_or_else(|| anyhow::anyhow!(usage))?;
    let mut side = Side::Server;
    let mut user = "tester".to_string();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--client" => side = Side::Client,
            "--server" => side = Side::Server,
            "--user" => user = args.next().ok_or_else(|| anyhow::anyhow!(usage))?,
            other => anyhow::bail!("unknown argument {other:?}\n{usage}"),
        }
    }

    let host = PluginHost::load_dir(&dir, side)?;
    println!("side: {side}");
    println!("plugins: {:?}", host.names());
    for (name, help) in host.commands() {
        println!("  /{name} - {help}");
    }
    host.on_lobby_event(&LobbyEvent::UserJoined(user.clone()));

    let replies = host.on_chat(&ChatEvent {
        chat_id: "cli".into(),
        user,
        text,
    });
    if replies.is_empty() {
        println!("(no replies)");
    }
    for r in replies {
        println!("reply: {r}");
    }
    Ok(())
}
