//! Lobby-level XMage server, wire-compatible with the stock Java client.
//! `xmage-server [--host H] [--port P] [--secondary-port S]` (defaults from config.toml [server]).

mod lobby;
mod server_state;

use clap::Parser;
use jboss_remoting::{RemotingServer, ServerOptions};
use std::sync::Arc;

#[derive(Parser, Debug)]
#[command(about = "Rust XMage server (lobby, tables list, chat)")]
struct Args {
    /// Address to bind (default 0.0.0.0).
    #[arg(long)]
    host: Option<String>,
    /// Primary port (default: config.toml [server].port, 17171).
    #[arg(long)]
    port: Option<u16>,
    /// Callback (bisocket secondary) port; default primary + 1.
    #[arg(long)]
    secondary_port: Option<u16>,
    /// Host name/IP to advertise for the callback port (default: the address each client dialled).
    #[arg(long)]
    advertise: Option<String>,
    /// Directory of `*.wasm` plugins (default: config.toml [plugins].dir).
    #[arg(long)]
    plugins: Option<std::path::PathBuf>,
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let args = Args::parse();
    let cfg = xmage_config::Config::load();
    let port = args.port.unwrap_or(cfg.server.port);
    let opts = ServerOptions {
        bind_host: args.host.unwrap_or_else(|| "0.0.0.0".into()),
        port,
        secondary_port: args.secondary_port.unwrap_or(port.wrapping_add(1)),
        lease_period_ms: 5000,
        advertise_host: args.advertise,
    };
    let lobby = Arc::new(lobby::Lobby::new(xmage_proto::mage::utils::MageVersion {
        major: 1,
        minor: 4,
        release: 63,
        build_time: "rust".into(),
        release_info: "V2".into(),
    }));
    let plugin_dir = args.plugins.unwrap_or_else(|| cfg.plugins_dir());
    let plugins = Arc::new(xmage_plugin_api::PluginHost::load_dir(&plugin_dir, xmage_plugin_api::Side::Server)?);
    tracing::info!("plugins from {}: {:?}", plugin_dir.display(), plugins.names());
    let cmds: Vec<String> = plugins.commands().into_iter().map(|(c, _)| format!("/{}", c.trim_start_matches('/'))).collect();
    if !cmds.is_empty() {
        lobby.set_help_suffix(format!(", plugins: {}", cmds.join(", ")));
    }
    {
        let plugins = plugins.clone();
        lobby.add_command_hook(Box::new(move |user, chat, text| {
            let replies = plugins.on_chat(&xmage_plugin_api::ChatEvent {
                chat_id: chat.to_string(),
                user: user.to_string(),
                text: text.to_string(),
            });
            if replies.is_empty() { None } else { Some(replies) }
        }));
    }
    let server = RemotingServer::bind(opts, lobby.clone())?;
    tracing::info!(
        "XMage Rust server ready on port {} (callbacks {}), main room {}, chat {}",
        server.port(),
        server.secondary_port(),
        lobby.main_room,
        lobby.main_chat
    );
    loop {
        std::thread::park();
    }
}
