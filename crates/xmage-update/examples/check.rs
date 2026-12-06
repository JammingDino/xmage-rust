//! `check.exe` — ask GitHub for a newer release, as the client does at startup.
//! Uses the baked-in token, or `XMAGE_UPDATE_TOKEN` from the environment.

fn main() -> anyhow::Result<()> {
    println!("UPDATE current={} enabled={}", xmage_update::current_version(), xmage_update::enabled());
    match xmage_update::check()? {
        Some(r) => println!("UPDATE available {} ({} bytes) {}", r.tag, r.size, r.html_url),
        None => println!("UPDATE up to date (or no release published)"),
    }
    Ok(())
}
