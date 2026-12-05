//! Decode a captured one-direction byte stream (from the `capture` example):
//! a Java serialization header followed by block-data and objects.
//!
//! `cargo run -p jboss-remoting --example dump -- captures/x/conn-1-c2s.bin [max-chars-per-item]`

use javaser::{Content, ObjectReader};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = &args[1];
    let max: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1500);
    let bytes = std::fs::read(path).expect("read capture");
    println!("{path}: {} bytes", bytes.len());
    if bytes.len() < 4 || bytes[0] != 0xAC {
        println!("not a serialization stream; first bytes: {:02x?}", &bytes[..bytes.len().min(64)]);
        return;
    }
    let mut cur = std::io::Cursor::new(&bytes[..]);
    let mut r = ObjectReader::new(&mut cur).expect("header");
    let mut i = 0;
    loop {
        let before = r.get_ref().position();
        match r.read_content() {
            Ok(Content::Block(b)) => println!("#{i} @{before} BLOCK {:02x?}", b),
            Ok(Content::Value(v)) => {
                let s = format!("{v:?}");
                let s: String = s.chars().take(max).collect();
                println!("#{i} @{before} OBJECT {s}");
            }
            Err(e) => {
                if !e.is_eof() {
                    let pos = r.get_ref().position() as usize;
                    println!("#{i} @{before} ERROR {e} (at {pos}, next bytes {:02x?})", &bytes[pos..bytes.len().min(pos + 32)]);
                }
                break;
            }
        }
        i += 1;
    }
}
