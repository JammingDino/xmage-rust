//! Writer for the Java Object Serialization stream protocol (version 5).
//!
//! Objects are written as trees (no shared object back-references). Class
//! descriptors are shared within a stream (until [`ObjectWriter::reset`]),
//! as Java does, and handle numbers are counted exactly like Java's reader.

use crate::consts::*;
use crate::value::*;
use crate::Error;
use std::collections::HashMap;
use std::io::Write;
use std::sync::Arc;

pub struct ObjectWriter<W: Write> {
    w: W,
    next_handle: u32,
    descs: HashMap<String, u32>,
    /// Field type signatures already written (Java shares these interned strings).
    type_strings: HashMap<String, u32>,
    /// Top-level block data not yet emitted (like Java's block-data buffer).
    block: Vec<u8>,
}

impl<W: Write> ObjectWriter<W> {
    /// Wrap a stream and write the `AC ED 00 05` header.
    pub fn new(w: W) -> Result<Self, Error> {
        let mut ow = Self::without_header(w);
        ow.write_header()?;
        Ok(ow)
    }

    pub fn without_header(w: W) -> Self {
        ObjectWriter { w, next_handle: 0, descs: HashMap::new(), type_strings: HashMap::new(), block: vec![] }
    }

    pub fn write_header(&mut self) -> Result<(), Error> {
        self.raw(&STREAM_MAGIC.to_be_bytes())?;
        self.raw(&STREAM_VERSION.to_be_bytes())
    }

    pub fn get_ref(&self) -> &W {
        &self.w
    }
    pub fn get_mut(&mut self) -> &mut W {
        &mut self.w
    }
    pub fn into_inner(self) -> W {
        self.w
    }

    fn raw(&mut self, b: &[u8]) -> Result<(), Error> {
        self.w.write_all(b).map_err(Error::Io)
    }

    /// Queue top-level block data (`oos.write(...)`); emitted before the next object, reset or flush.
    pub fn write_block(&mut self, b: &[u8]) {
        self.block.extend_from_slice(b);
    }

    fn drain_block(&mut self) -> Result<(), Error> {
        if self.block.is_empty() {
            return Ok(());
        }
        let block = std::mem::take(&mut self.block);
        write_block_records(&mut self.w, &block)
    }

    /// `oos.reset()`: emit `TC_RESET` and forget shared descriptors.
    pub fn reset(&mut self) -> Result<(), Error> {
        self.drain_block()?;
        self.raw(&[TC_RESET])?;
        self.next_handle = 0;
        self.descs.clear();
        self.type_strings.clear();
        Ok(())
    }

    pub fn flush(&mut self) -> Result<(), Error> {
        self.drain_block()?;
        self.w.flush().map_err(Error::Io)
    }

    /// `oos.writeObject(v)` at top level.
    pub fn write_object(&mut self, v: &Value) -> Result<(), Error> {
        self.drain_block()?;
        self.value(v)
    }

    // ---- grammar ---------------------------------------------------------

    fn handle(&mut self) -> u32 {
        let h = self.next_handle;
        self.next_handle += 1;
        h
    }

    fn utf(&mut self, s: &str) -> Result<(), Error> {
        let b = encode_modified_utf8(s);
        if b.len() > 0xFFFF {
            return Err(Error::Format("UTF string too long".into()));
        }
        self.raw(&(b.len() as u16).to_be_bytes())?;
        self.raw(&b)
    }

    fn string(&mut self, s: &str) -> Result<(), Error> {
        let b = encode_modified_utf8(s);
        if b.len() <= 0xFFFF {
            self.raw(&[TC_STRING])?;
            self.raw(&(b.len() as u16).to_be_bytes())?;
        } else {
            self.raw(&[TC_LONGSTRING])?;
            self.raw(&(b.len() as u64).to_be_bytes())?;
        }
        self.raw(&b)?;
        self.handle();
        Ok(())
    }

    fn class_desc(&mut self, d: Option<&Arc<ClassDesc>>) -> Result<(), Error> {
        let Some(d) = d else {
            return self.raw(&[TC_NULL]);
        };
        if let Some(h) = self.descs.get(&d.name) {
            let h = BASE_WIRE_HANDLE + *h;
            self.raw(&[TC_REFERENCE])?;
            return self.raw(&h.to_be_bytes());
        }
        self.raw(&[TC_CLASSDESC])?;
        self.utf(&d.name)?;
        self.raw(&d.suid.to_be_bytes())?;
        let h = self.handle();
        self.descs.insert(d.name.clone(), h);
        self.raw(&[d.flags])?;
        self.raw(&(d.fields.len() as u16).to_be_bytes())?;
        for f in &d.fields {
            self.raw(&[f.type_code])?;
            self.utf(&f.name)?;
            if !f.is_primitive() {
                let sig = f.class_name.clone().unwrap_or_else(|| "Ljava/lang/Object;".into());
                if let Some(h) = self.type_strings.get(&sig) {
                    let h = BASE_WIRE_HANDLE + *h;
                    self.raw(&[TC_REFERENCE])?;
                    self.raw(&h.to_be_bytes())?;
                } else {
                    self.type_strings.insert(sig.clone(), self.next_handle);
                    self.string(&sig)?;
                }
            }
        }
        self.annotation(&d.annotations)?;
        self.class_desc(d.super_class.as_ref())
    }

    fn annotation(&mut self, contents: &[Content]) -> Result<(), Error> {
        for c in contents {
            match c {
                Content::Block(b) => write_block_records(&mut self.w, b)?,
                Content::Value(v) => self.value(v)?,
            }
        }
        self.raw(&[TC_ENDBLOCKDATA])
    }

    fn value(&mut self, v: &Value) -> Result<(), Error> {
        match v {
            Value::Null | Value::Cycle(_) => self.raw(&[TC_NULL]),
            Value::String(s) => self.string(s),
            Value::Enum(desc, name) => {
                self.raw(&[TC_ENUM])?;
                self.class_desc(Some(desc))?;
                self.handle();
                self.string(name)
            }
            Value::Class(desc) => {
                self.raw(&[TC_CLASS])?;
                self.class_desc(Some(desc))?;
                self.handle();
                Ok(())
            }
            Value::Array(a) => {
                self.raw(&[TC_ARRAY])?;
                self.class_desc(Some(&a.class))?;
                self.handle();
                match &a.elems {
                    ArrayData::Byte(b) => {
                        self.raw(&(b.len() as i32).to_be_bytes())?;
                        self.raw(b)
                    }
                    ArrayData::Bool(b) => {
                        self.raw(&(b.len() as i32).to_be_bytes())?;
                        let bytes: Vec<u8> = b.iter().map(|x| *x as u8).collect();
                        self.raw(&bytes)
                    }
                    ArrayData::Char(x) => self.prim_array(x.len(), x.iter().flat_map(|v| v.to_be_bytes())),
                    ArrayData::Short(x) => self.prim_array(x.len(), x.iter().flat_map(|v| v.to_be_bytes())),
                    ArrayData::Int(x) => self.prim_array(x.len(), x.iter().flat_map(|v| v.to_be_bytes())),
                    ArrayData::Long(x) => self.prim_array(x.len(), x.iter().flat_map(|v| v.to_be_bytes())),
                    ArrayData::Float(x) => self.prim_array(x.len(), x.iter().flat_map(|v| v.to_bits().to_be_bytes())),
                    ArrayData::Double(x) => self.prim_array(x.len(), x.iter().flat_map(|v| v.to_bits().to_be_bytes())),
                    ArrayData::Object(x) => {
                        self.raw(&(x.len() as i32).to_be_bytes())?;
                        for e in x {
                            self.value(e)?;
                        }
                        Ok(())
                    }
                }
            }
            Value::Object(o) => {
                self.raw(&[TC_OBJECT])?;
                self.class_desc(Some(&o.class))?;
                self.handle();
                let h = o.class.hierarchy();
                for (i, c) in h.iter().enumerate() {
                    let empty = ClassData::default();
                    let d = o.data.get(i).unwrap_or(&empty);
                    self.class_data(c, d)?;
                }
                Ok(())
            }
            // Bare primitives at object positions are boxed by the caller; write as null-safe error.
            other => Err(Error::Format(format!("cannot write primitive {other:?} as an object; box it first"))),
        }
    }

    fn prim_array(&mut self, n: usize, bytes: impl Iterator<Item = u8>) -> Result<(), Error> {
        self.raw(&(n as i32).to_be_bytes())?;
        let b: Vec<u8> = bytes.collect();
        self.raw(&b)
    }

    fn class_data(&mut self, c: &ClassDesc, d: &ClassData) -> Result<(), Error> {
        if c.is_externalizable() {
            return self.annotation(&d.annotation);
        }
        if c.flags & flags::SC_SERIALIZABLE == 0 {
            return Ok(());
        }
        for (i, f) in c.fields.iter().enumerate() {
            let v = d.fields.get(i).cloned().unwrap_or_else(|| Value::default_for(f.type_code));
            self.field(f, &v)?;
        }
        if c.has_write_method() {
            self.annotation(&d.annotation)?;
        }
        Ok(())
    }

    fn field(&mut self, f: &FieldDesc, v: &Value) -> Result<(), Error> {
        let bad = || Error::Format(format!("field {} ({}) got {:?}", f.name, f.type_code as char, v));
        match f.type_code {
            b'Z' => self.raw(&[v.as_bool().ok_or_else(bad)? as u8]),
            b'B' => self.raw(&[v.as_i64().ok_or_else(bad)? as i8 as u8]),
            b'C' => self.raw(&(v.as_i64().ok_or_else(bad)? as u16).to_be_bytes()),
            b'S' => self.raw(&(v.as_i64().ok_or_else(bad)? as i16).to_be_bytes()),
            b'I' => self.raw(&(v.as_i64().ok_or_else(bad)? as i32).to_be_bytes()),
            b'J' => self.raw(&v.as_i64().ok_or_else(bad)?.to_be_bytes()),
            b'F' => self.raw(&(v.as_f64().ok_or_else(bad)? as f32).to_bits().to_be_bytes()),
            b'D' => self.raw(&v.as_f64().ok_or_else(bad)?.to_bits().to_be_bytes()),
            _ => {
                // Auto-box primitives placed in reference fields.
                let boxed;
                let v = match v {
                    Value::Bool(_)
                    | Value::Byte(_)
                    | Value::Char(_)
                    | Value::Short(_)
                    | Value::Int(_)
                    | Value::Long(_)
                    | Value::Float(_)
                    | Value::Double(_) => {
                        boxed = crate::jdk::boxed(v);
                        &boxed
                    }
                    other => other,
                };
                self.value(v)
            }
        }
    }
}

fn write_block_records<W: Write>(w: &mut W, b: &[u8]) -> Result<(), Error> {
    for chunk in b.chunks(1024) {
        if chunk.len() <= 255 {
            w.write_all(&[TC_BLOCKDATA, chunk.len() as u8]).map_err(Error::Io)?;
        } else {
            w.write_all(&[TC_BLOCKDATALONG]).map_err(Error::Io)?;
            w.write_all(&(chunk.len() as i32).to_be_bytes()).map_err(Error::Io)?;
        }
        w.write_all(chunk).map_err(Error::Io)?;
    }
    Ok(())
}

/// Encode Java's "modified UTF-8".
pub fn encode_modified_utf8(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for u in s.encode_utf16() {
        match u {
            0x0001..=0x007F => out.push(u as u8),
            0x0000 | 0x0080..=0x07FF => {
                out.push(0xC0 | ((u >> 6) & 0x1F) as u8);
                out.push(0x80 | (u & 0x3F) as u8);
            }
            _ => {
                out.push(0xE0 | ((u >> 12) & 0x0F) as u8);
                out.push(0x80 | ((u >> 6) & 0x3F) as u8);
                out.push(0x80 | (u & 0x3F) as u8);
            }
        }
    }
    out
}
