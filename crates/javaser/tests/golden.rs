//! Byte-level checks against streams produced by the JDK.
//! Fixtures are regenerated with `java tests/java/Fixtures.java gen tests/data`.

use javaser::*;
use std::path::PathBuf;

fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("data")
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(data_dir().join(format!("{name}.ser"))).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn read(name: &str) -> Value {
    from_bytes(&fixture(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// Re-encoding what we read must reproduce the JDK's exact bytes.
#[test]
fn reencode_is_byte_identical() {
    for name in [
        "integer", "long", "boolean", "string", "arraylist", "hashmap", "linkedhashmap", "date", "enum", "intarray",
        "stringarray", "hashset", "uuid",
        // "exception" is excluded: the JDK shares repeated strings by identity and
        // Throwable.cause points at itself; we decode both but re-encode as a tree.
    ] {
        let orig = fixture(name);
        let v = from_bytes(&orig).unwrap_or_else(|e| panic!("{name}: {e}"));
        let again = to_bytes(&v).unwrap();
        assert_eq!(hex::encode(&again), hex::encode(&orig), "{name}: {v:?}");
    }
}

#[test]
fn decoded_values() {
    assert_eq!(read("integer").as_i64(), Some(42));
    assert_eq!(read("long").as_i64(), Some(1234567890123));
    assert_eq!(read("boolean").as_bool(), Some(true));
    assert_eq!(read("string").as_str(), Some("h\u{e9}llo \u{0} \u{20ac} \u{1F600}"));
    let l = jdk::list_elements(&read("arraylist")).unwrap();
    assert_eq!(l.len(), 4);
    assert_eq!(l[0].as_str(), Some("a"));
    assert_eq!(l[1].as_i64(), Some(1));
    assert!(l[2].is_null());
    assert_eq!(l[3].as_f64(), Some(2.5));
    let m = jdk::map_entries(&read("hashmap")).unwrap();
    assert_eq!(m[0].0.as_str(), Some("id"));
    assert_eq!(jdk::uuid_value(&m[0].1).unwrap().to_string(), "01234567-89ab-cdef-fedc-ba9876543210");
    let lm = jdk::map_entries(&read("linkedhashmap")).unwrap();
    assert_eq!(lm.iter().map(|(k, _)| k.as_str().unwrap()).collect::<Vec<_>>(), ["one", "two"]);
    assert_eq!(jdk::date_millis(&read("date")), Some(1234567890123));
    assert_eq!(read("enum").as_enum(), Some("SECONDS"));
    assert_eq!(jdk::array_elements(&read("intarray")).unwrap().len(), 3);
    assert_eq!(jdk::list_elements(&read("hashset")).unwrap()[0].as_str(), Some("only"));
    let shared = jdk::list_elements(&read("sharedrefs")).unwrap();
    assert_eq!(shared[1].as_str(), Some("shared"));
    let ex = read("exception");
    assert_eq!(ex.field("detailMessage").and_then(|v| v.as_str()), Some("boom"));
}

/// Our builders must match the JDK's encoding of the same collections.
#[test]
fn builders_match_jdk() {
    let u = uuid::Uuid::from_u64_pair(0x0123456789abcdef, 0xfedcba9876543210);
    let hm = jdk::hash_map(vec![(Value::string("id"), jdk::uuid(u))]);
    assert_eq!(hex::encode(to_bytes(&hm).unwrap()), hex::encode(fixture("hashmap")));

    let lhm = jdk::linked_hash_map(vec![(Value::string("one"), Value::Int(1)), (Value::string("two"), Value::Int(2))]);
    assert_eq!(hex::encode(to_bytes(&lhm).unwrap()), hex::encode(fixture("linkedhashmap")));

    let al = jdk::array_list(vec![Value::string("a"), Value::Int(1), Value::Null, Value::Double(2.5)]);
    assert_eq!(hex::encode(to_bytes(&al).unwrap()), hex::encode(fixture("arraylist")));

    assert_eq!(hex::encode(to_bytes(&jdk::date(1234567890123)).unwrap()), hex::encode(fixture("date")));
    assert_eq!(hex::encode(to_bytes(&jdk::uuid(uuid::Uuid::from_u64_pair(1, 2))).unwrap()), hex::encode(fixture("uuid")));
    assert_eq!(hex::encode(to_bytes(&jdk::integer(42)).unwrap()), hex::encode(fixture("integer")));
    assert_eq!(hex::encode(to_bytes(&jdk::hash_set(vec![Value::string("only")])).unwrap()), hex::encode(fixture("hashset")));
    assert_eq!(hex::encode(to_bytes(&jdk::string_array(&["x", "y"])).unwrap()), hex::encode(fixture("stringarray")));
}

/// Write Rust-built streams for `java tests/java/Fixtures.java check tests/data`.
#[test]
fn write_rust_fixtures() {
    let dir = data_dir();
    let items: Vec<(&str, Value)> = vec![
        ("rust-list", jdk::array_list(vec![Value::string("a"), Value::Int(7), Value::Long(9)])),
        ("rust-map", jdk::linked_hash_map(vec![(Value::string("k"), jdk::uuid(uuid::Uuid::from_u64_pair(3, 4)))])),
        ("rust-set", jdk::hash_set(vec![Value::string("s")])),
        ("rust-date", jdk::date(0)),
        ("rust-enum", Value::Enum(jdk::enum_desc("java.util.concurrent.TimeUnit"), "MINUTES".into())),
        ("rust-string", Value::string("h\u{e9}llo \u{0} \u{1F600}")),
        ("rust-bytes", jdk::byte_array(vec![1, 2, 3])),
    ];
    for (n, v) in items {
        std::fs::write(dir.join(format!("{n}.ser")), to_bytes(&v).unwrap()).unwrap();
    }
}

#[test]
fn zipped_roundtrip() {
    let reg = Registry::with_jdk();
    let v = jdk::array_list(vec![Value::string("zipped")]);
    let z = zip_object(&reg, &v).unwrap();
    let bytes = to_bytes(&z).unwrap();
    let back = unzip_if_zipped(&from_bytes(&bytes).unwrap()).unwrap();
    assert_eq!(jdk::list_elements(&back).unwrap()[0].as_str(), Some("zipped"));
}
