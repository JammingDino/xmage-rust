//! XMage card data for the Rust client.
//!
//! * [`CardDb`] — every card printing known to XMage, loaded from the compact index
//!   `cards.idx` written by `xmage-sync cards` (which exports XMage's H2 card db).
//! * [`ImageStore`] — card / token images from the Java client's image folder
//!   (`<SET>.zip` per set, `TOK.zip` for tokens), using the same file naming as
//!   Mage.Client's `CardImageUtils`.
//!
//! Paths: both default locations are relative to the directory holding `config.toml`
//! ([`DEFAULT_INDEX`], [`DEFAULT_IMAGES_DIR`]); callers resolve them against the config root.

mod db;
mod images;

pub use db::{CardDb, CardInfo};
pub use images::{prepare_card_name_for_file, ImageStore};

/// Default card index location, relative to the config root.
pub const DEFAULT_INDEX: &str = "data/cards.idx";

/// Default image folder (the stock Java client's), relative to the config root.
pub const DEFAULT_IMAGES_DIR: &str = "../xmage/mage-client/plugins/images";
