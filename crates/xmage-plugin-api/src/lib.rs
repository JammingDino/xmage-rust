//! XMage plugin API.
//!
//! Plugins are WebAssembly components implementing the `xmage-plugin` world
//! defined in `wit/xmage-plugin.wit`. This crate provides the plain event types
//! (always available) and, behind the default-on `host` feature, a
//! [`PluginHost`] that loads and runs plugins with wasmtime.

use std::fmt;

/// Path of the WIT package directory, for plugin authors using `wit-bindgen`.
pub const WIT_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/wit");

/// Which process a plugin host lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Server,
    Client,
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Side::Server => "server",
            Side::Client => "client",
        })
    }
}

/// A chat message delivered to plugins. The side is supplied by the host.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChatEvent {
    pub chat_id: String,
    pub user: String,
    pub text: String,
}

/// Lobby events forwarded to plugins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LobbyEvent {
    UserJoined(String),
    UserLeft(String),
    TableCreated(String),
    TableRemoved(String),
}

#[cfg(feature = "host")]
mod host;

#[cfg(feature = "host")]
pub use host::{PluginHost, PluginLimits};
