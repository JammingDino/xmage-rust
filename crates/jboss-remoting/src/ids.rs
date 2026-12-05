//! Session / listener ids in the style of `org.jboss.util.id.GUID`
//! (e.g. `2s206j26-wiycc0-mx5rbmgm-1-mx5rbmhe-5`). Peers treat them as opaque.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

fn base36(mut n: u64) -> String {
    const D: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut s = vec![];
    while n > 0 {
        s.push(D[(n % 36) as usize]);
        n /= 36;
    }
    s.reverse();
    String::from_utf8(s).unwrap()
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn vm_prefix() -> &'static str {
    static P: OnceLock<String> = OnceLock::new();
    P.get_or_init(|| {
        let r = uuid::Uuid::new_v4().as_u128();
        format!("{}-{}-{}-1", base36((r as u64) & 0xFFF_FFFF_FFFF), base36(((r >> 64) as u64) & 0xFFF_FFFF), base36(now_ms()))
    })
}

/// A new process-unique id.
pub fn new_id() -> String {
    static N: AtomicU64 = AtomicU64::new(1);
    let n = N.fetch_add(1, Ordering::SeqCst);
    format!("{}-{}-{}", vm_prefix(), base36(now_ms()), n)
}
