//! Print every class descriptor found in captured streams (name, suid, flags, fields).
//! `cargo run -p jboss-remoting --example descs -- <capture.bin>...`

use javaser::{Content, ObjectReader, Registry};

fn main() {
    let mut reg = Registry::new();
    for path in std::env::args().skip(1) {
        let bytes = std::fs::read(&path).expect("read");
        let mut cur = std::io::Cursor::new(&bytes[..]);
        let Ok(mut r) = ObjectReader::new(&mut cur) else { continue };
        while let Ok(c) = r.read_content() {
            if let Content::Value(v) = c {
                reg.learn(&v);
            }
        }
    }
    let mut names: Vec<_> = reg.names().map(|s| s.to_string()).collect();
    names.sort();
    for n in names {
        let d = reg.get(&n).unwrap();
        let fields: Vec<String> = d
            .fields
            .iter()
            .map(|f| match &f.class_name {
                Some(c) => format!("{}:{}", f.name, c),
                None => format!("{}:{}", f.name, f.type_code as char),
            })
            .collect();
        println!(
            "{} suid={} flags=0x{:02x} super={} fields=[{}]",
            d.name,
            d.suid,
            d.flags,
            d.super_class.as_ref().map(|s| s.name.as_str()).unwrap_or("-"),
            fields.join(", ")
        );
    }
}
