//! End-to-end check of `connectSetUserData`: log in with a profile (flag/avatar)
//! and confirm `roomGetUsers` reports that flag for us.
//!
//!     cargo run -p xmage-server --example profile_flag -- HOST:PORT [USER] [FLAG]

use anyhow::{bail, Context, Result};
use xmage_client_core::{ConnectOptions, MageClient, Profile};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let addr = args.first().map(String::as_str).unwrap_or("127.0.0.1:17171");
    let user = args.get(1).cloned().unwrap_or_else(|| "flagcheck".into());
    let flag = args.get(2).cloned().unwrap_or_else(|| "nz".into());
    let (host, port) = addr.rsplit_once(':').context("expected HOST:PORT")?;

    let mut opts = ConnectOptions::new(host, port.parse()?, &user);
    opts.profile = Profile { flag: flag.clone(), avatar_id: 1021, ..Profile::default() };
    let (client, _events) = MageClient::connect(&opts)?;
    let room = client.main_room_id()?;
    // The Java server rebuilds its room user list on a timer, so poll for a while.
    let mut found = None;
    for _ in 0..15 {
        let users = client.room_users(room)?;
        if let Some(me) = users.users_view.iter().find(|u| u.user_name == user) {
            for u in &users.users_view {
                println!("{:<16} flag={:<8} ping={}", u.user_name, u.flag_name, u.info_ping);
            }
            found = Some(me.clone());
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    let me = found.context("we are not in room_users")?;
    client.disconnect();
    if me.flag_name != flag {
        bail!("FAIL: flagName {:?}, expected {:?}", me.flag_name, flag);
    }
    println!("OK: {user} has flagName {:?}", me.flag_name);
    Ok(())
}
