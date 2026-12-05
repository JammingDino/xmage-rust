//! Logging TCP proxy for capturing JBoss Remoting traffic.
//!
//! `cargo run -p jboss-remoting --example capture -- <listen-port> <target-host:port> <out-dir>`
//!
//! Every accepted connection N writes `<out-dir>/conn-N-c2s.bin` and `conn-N-s2c.bin`
//! (raw bytes per direction) plus a combined, timestamped `conn-N.log` of chunk sizes.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let listen: u16 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(17281);
    let target = args.get(2).cloned().unwrap_or_else(|| "127.0.0.1:17271".into());
    let out = PathBuf::from(args.get(3).cloned().unwrap_or_else(|| "captures".into()));
    std::fs::create_dir_all(&out)?;
    let l = TcpListener::bind(("0.0.0.0", listen))?;
    eprintln!("capture: 0.0.0.0:{listen} -> {target}, writing to {}", out.display());
    let counter = Arc::new(AtomicUsize::new(0));
    let start = Instant::now();
    for c in l.incoming() {
        let client = c?;
        let n = counter.fetch_add(1, Ordering::SeqCst);
        let server = TcpStream::connect(&target)?;
        client.set_nodelay(true)?;
        server.set_nodelay(true)?;
        eprintln!("conn {n}: {} -> {target}", client.peer_addr()?);
        let log = Arc::new(Mutex::new(std::fs::File::create(out.join(format!("conn-{n}.log")))?));
        pump(n, "c2s", client.try_clone()?, server.try_clone()?, &out, log.clone(), start)?;
        pump(n, "s2c", server, client, &out, log, start)?;
    }
    Ok(())
}

fn pump(
    n: usize,
    dir: &'static str,
    mut from: TcpStream,
    mut to: TcpStream,
    out: &std::path::Path,
    log: Arc<Mutex<std::fs::File>>,
    start: Instant,
) -> std::io::Result<()> {
    let mut file = std::fs::File::create(out.join(format!("conn-{n}-{dir}.bin")))?;
    std::thread::spawn(move || {
        let mut buf = [0u8; 65536];
        let mut offset = 0usize;
        loop {
            let k = match from.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(k) => k,
            };
            let _ = file.write_all(&buf[..k]);
            let _ = file.flush();
            let _ = writeln!(
                log.lock().unwrap(),
                "{:>8.3}s {dir} @{offset:<7} {k:>6} bytes  {}",
                start.elapsed().as_secs_f64(),
                hexprefix(&buf[..k])
            );
            offset += k;
            if to.write_all(&buf[..k]).is_err() {
                break;
            }
        }
        let _ = to.shutdown(std::net::Shutdown::Write);
        let _ = writeln!(log.lock().unwrap(), "{:>8.3}s {dir} closed", start.elapsed().as_secs_f64());
    });
    Ok(())
}

fn hexprefix(b: &[u8]) -> String {
    b.iter().take(24).map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
}
