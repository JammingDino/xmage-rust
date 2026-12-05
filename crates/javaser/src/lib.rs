//! Java Object Serialization (stream protocol version 5) for Rust.
//!
//! * [`ObjectReader`] / [`ObjectWriter`] speak the byte format, incremental and
//!   socket-friendly (they never read past the item being decoded).
//! * [`Value`] is a tree model of what is on the wire.
//! * [`FromJava`] / [`ToJava`] convert to and from Rust types; generated wire types
//!   in `xmage-proto` implement them.
//! * [`jdk`] knows the JDK classes that appear on the wire (boxes, collections, UUID…).

pub mod conv;
pub mod jdk;
pub mod reader;
pub mod value;
pub mod writer;

pub use conv::{Bytes, FromJava, JDate, JMap, ToJava};
pub use reader::ObjectReader;
pub use value::*;
pub use writer::ObjectWriter;

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::Arc;

pub mod consts {
    pub const STREAM_MAGIC: u16 = 0xACED;
    pub const STREAM_VERSION: u16 = 5;
    pub const BASE_WIRE_HANDLE: u32 = 0x7E0000;
    pub const TC_NULL: u8 = 0x70;
    pub const TC_REFERENCE: u8 = 0x71;
    pub const TC_CLASSDESC: u8 = 0x72;
    pub const TC_OBJECT: u8 = 0x73;
    pub const TC_STRING: u8 = 0x74;
    pub const TC_ARRAY: u8 = 0x75;
    pub const TC_CLASS: u8 = 0x76;
    pub const TC_BLOCKDATA: u8 = 0x77;
    pub const TC_ENDBLOCKDATA: u8 = 0x78;
    pub const TC_RESET: u8 = 0x79;
    pub const TC_BLOCKDATALONG: u8 = 0x7A;
    pub const TC_EXCEPTION: u8 = 0x7B;
    pub const TC_LONGSTRING: u8 = 0x7C;
    pub const TC_PROXYCLASSDESC: u8 = 0x7D;
    pub const TC_ENUM: u8 = 0x7E;
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    #[error("malformed stream: {0}")]
    Format(String),
    #[error("writer aborted with exception: {0:?}")]
    StreamException(Box<Value>),
    #[error("conversion: {0}")]
    Convert(String),
}

impl Error {
    /// True when the underlying stream ended or was closed.
    pub fn is_eof(&self) -> bool {
        matches!(self, Error::Io(e) if matches!(e.kind(),
            std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset |
            std::io::ErrorKind::ConnectionAborted | std::io::ErrorKind::BrokenPipe))
    }
}

/// Class descriptors by Java class name, used when writing objects.
#[derive(Clone, Default)]
pub struct Registry {
    classes: HashMap<String, Arc<ClassDesc>>,
}

impl Registry {
    pub fn new() -> Self {
        Registry::default()
    }

    /// A registry pre-seeded with the built-in JDK descriptors.
    pub fn with_jdk() -> Self {
        let mut r = Registry::new();
        for d in jdk::all_descs() {
            r.insert(d);
        }
        r
    }

    pub fn insert(&mut self, d: Arc<ClassDesc>) {
        self.classes.insert(d.name.clone(), d);
    }

    pub fn get(&self, name: &str) -> Option<Arc<ClassDesc>> {
        self.classes.get(name).cloned()
    }

    pub fn len(&self) -> usize {
        self.classes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.classes.is_empty()
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.classes.keys().map(|s| s.as_str())
    }

    /// Learn descriptors from a value read off the wire (useful for echoing
    /// classes we have no schema for). Existing entries win.
    pub fn learn(&mut self, v: &Value) {
        fn learn_desc(r: &mut Registry, d: &Arc<ClassDesc>) {
            if !r.classes.contains_key(&d.name) {
                r.insert(d.clone());
            }
            if let Some(s) = &d.super_class {
                learn_desc(r, s);
            }
        }
        match v {
            Value::Object(o) => {
                learn_desc(self, &o.class);
                for d in &o.data {
                    for f in &d.fields {
                        self.learn(f);
                    }
                    for c in &d.annotation {
                        if let Content::Value(v) = c {
                            self.learn(v);
                        }
                    }
                }
            }
            Value::Array(a) => {
                learn_desc(self, &a.class);
                if let ArrayData::Object(x) = &a.elems {
                    for e in x {
                        self.learn(e);
                    }
                }
            }
            Value::Enum(d, _) | Value::Class(d) => learn_desc(self, d),
            _ => {}
        }
    }
}

/// Serialize one object as a complete stream (header + object).
pub fn to_bytes(v: &Value) -> Result<Vec<u8>, Error> {
    let mut w = ObjectWriter::new(Vec::new())?;
    w.write_object(v)?;
    w.flush()?;
    Ok(w.into_inner())
}

/// Deserialize the first object of a complete stream.
pub fn from_bytes(b: &[u8]) -> Result<Value, Error> {
    let mut r = ObjectReader::new(b)?;
    r.read_object()
}

/// `mage.remote.traffic.ZippedObjectImpl`: its `data` byte[] is a gzipped
/// serialization stream. Returns the unzipped object if `v` is such a wrapper,
/// otherwise `v` itself.
pub fn unzip_if_zipped(v: &Value) -> Result<Value, Error> {
    let Some(o) = v.as_object() else { return Ok(v.clone()) };
    if !o.class.name.ends_with("ZippedObjectImpl") {
        return Ok(v.clone());
    }
    let data = match o.get("data") {
        Some(Value::Array(a)) => match &a.elems {
            ArrayData::Byte(b) => b.clone(),
            _ => return Err(Error::Format("ZippedObject.data is not byte[]".into())),
        },
        Some(Value::Null) | None => return Ok(Value::Null),
        _ => return Err(Error::Format("ZippedObject.data is not byte[]".into())),
    };
    let mut gz = flate2::read::GzDecoder::new(&data[..]);
    let mut raw = vec![];
    gz.read_to_end(&mut raw)?;
    from_bytes(&raw)
}

/// Wrap `v` in a `mage.remote.traffic.ZippedObjectImpl` (descriptor from `reg`
/// if present; the real one has serialVersionUID 1 and a single `byte[] data`).
pub fn zip_object(reg: &Registry, v: &Value) -> Result<Value, Error> {
    let raw = to_bytes(v)?;
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&raw)?;
    let data = gz.finish()?;
    let desc = reg
        .get("mage.remote.traffic.ZippedObjectImpl")
        .unwrap_or_else(|| ClassDesc::new("mage.remote.traffic.ZippedObjectImpl", 1, flags::SC_SERIALIZABLE, vec![FieldDesc::obj("data", "[B")], None));
    Ok(Value::object(Object::with_fields(&desc, vec![("data", jdk::byte_array(data))])))
}
