//! Bakes the release version into the binary: `XMAGE_VERSION` (CI, from the
//! tag `vX.Y.Z`) overrides the crate version.

fn main() {
    println!("cargo:rerun-if-env-changed=XMAGE_VERSION");
    let version = std::env::var("XMAGE_VERSION").unwrap_or_default();
    let version = version.trim().trim_start_matches('v');
    let version = if version.is_empty() { std::env::var("CARGO_PKG_VERSION").unwrap() } else { version.to_string() };
    println!("cargo:rustc-env=XMAGE_BUILD_VERSION={version}");
}
