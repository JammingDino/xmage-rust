//! Bakes the release token and version into the binary.
//!
//! * `XMAGE_UPDATE_TOKEN` (CI secret): a read-only GitHub token for the private
//!   repo's releases. Stored XOR-masked so it is not a plain string in the exe;
//!   that only stops casual `strings` — anyone with the exe can still recover it.
//! * `XMAGE_VERSION` (CI, from the tag `vX.Y.Z`): overrides the crate version.

use std::io::Write;

fn main() {
    println!("cargo:rerun-if-env-changed=XMAGE_UPDATE_TOKEN");
    println!("cargo:rerun-if-env-changed=XMAGE_VERSION");

    let token = std::env::var("XMAGE_UPDATE_TOKEN").unwrap_or_default();
    let key = mask_key(token.len());
    let masked: Vec<u8> = token.bytes().zip(key).map(|(b, k)| b ^ k).collect();
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("token.bin");
    std::fs::File::create(out).unwrap().write_all(&masked).unwrap();

    let version = std::env::var("XMAGE_VERSION").unwrap_or_default();
    let version = version.trim().trim_start_matches('v');
    let version = if version.is_empty() { std::env::var("CARGO_PKG_VERSION").unwrap() } else { version.to_string() };
    println!("cargo:rustc-env=XMAGE_BUILD_VERSION={version}");
}

// Keep in sync with `src/lib.rs::mask_key`.
fn mask_key(n: usize) -> impl Iterator<Item = u8> {
    let mut s: u32 = 0x9e37_79b9;
    (0..n).map(move |_| {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        (s >> 11) as u8
    })
}
