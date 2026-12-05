//! JBoss Remoting 2.5.4 `socket`/`bisocket` transport, wire-compatible with
//! XMage's Java client and server (Java serialization, invocation version 22).
//!
//! * [`conn`]: one framed socket.
//! * [`wire`]: InvocationRequest/Response, NameBasedInvocation, InvokerLocator…
//! * [`client`]: client invoker (pooled sockets, lease pings, bisocket callbacks).
//! * [`server`]: server invoker (primary + secondary ports, callback push).

pub mod client;
pub mod conn;
pub mod ids;
pub mod proxy;
pub mod server;
pub mod wire;

pub use client::{ClientEvent, ClientOptions, RemoteError, RemotingClient};
pub use conn::{Conn, ConnError};
pub use proxy::{Dialer, Proxy, ProxyKind};
pub use server::{Call, CallbackSender, CloseReason, Handler, RemotingServer, ServerOptions};
pub use wire::{InvocationRequest, InvocationResponse, Locator};

/// Subsystem name TransporterClient uses for `MageServer` calls (the upper-cased interface name).
pub const MAGE_SUBSYSTEM: &str = "MAGE.INTERFACES.MAGESERVER";
/// Subsystem XMage registers its callback handler client under.
pub const CALLBACK_SUBSYSTEM: &str = "CALLBACK";
