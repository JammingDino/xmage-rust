//! XMage wire types, generated from `schema/xmage-wire.json`.
//!
//! * [`registry()`] — exact class descriptors for every class in the schema.
//! * `mage::...` / `org::jboss::...` — one struct per concrete serializable class and one
//!   enum per Java enum, implementing [`javaser::FromJava`] / [`javaser::ToJava`].
//! * [`server_methods`] — `MageServer` method names and JBoss signatures.
//! * [`callback_methods`] — `ClientCallbackMethod` constants and their payload classes.
//!
//! Regenerate: `tools/schema-extract/run.cmd` (Java, writes the schema), then
//! `cargo run -p xmage-proto --bin xmage-proto-gen` (writes `src/generated.rs`).
//! (If `generated.rs` is ever left uncompilable, empty it first: the generator binary
//! lives in this crate, so the library must build for it to run.)

mod generated;
pub mod support;

pub use generated::*;

#[cfg(test)]
mod tests;
