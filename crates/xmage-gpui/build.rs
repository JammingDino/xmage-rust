// Embeds the window/taskbar icon. GPUI's Windows backend loads icon resource ID 1 from the exe.
fn main() {
    println!("cargo:rerun-if-changed=assets/xmage.rc");
    println!("cargo:rerun-if-changed=assets/icon-mage.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/xmage.rc", embed_resource::NONE).manifest_optional().unwrap();
    }
}
