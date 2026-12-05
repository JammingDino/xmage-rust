//! Reader for the Java Object Serialization stream protocol (version 5).

use crate::consts::*;
use crate::value::*;
use crate::Error;
use std::io::Read;
use std::sync::Arc;

enum Handle {
    Desc(Arc<ClassDesc>),
    Value(Value),
    /// Object or descriptor still being read.
    Pending,
}

/// Reads objects from a stream. Works on live sockets: it never reads past
/// the end of the item being decoded.
pub struct ObjectReader<R: Read> {
    r: R,
    handles: Vec<Handle>,
    /// Unconsumed bytes of the current top-level block-data record.
    block: Vec<u8>,
    block_pos: usize,
    depth: u32,
}

impl<R: Read> ObjectReader<R> {
    /// Wrap a stream and consume the `AC ED 00 05` header.
    pub fn new(r: R) -> Result<Self, Error> {
        let mut rd = Self::without_header(r);
        rd.read_header()?;
        Ok(rd)
    }

    /// Wrap a stream whose header has already been consumed (or will be read later).
    pub fn without_header(r: R) -> Self {
        ObjectReader { r, handles: vec![], block: vec![], block_pos: 0, depth: 0 }
    }

    pub fn read_header(&mut self) -> Result<(), Error> {
        let magic = self.u16()?;
        let version = self.u16()?;
        if magic != STREAM_MAGIC || version != STREAM_VERSION {
            return Err(Error::Format(format!("bad stream header {magic:04x} {version:04x}")));
        }
        Ok(())
    }

    pub fn get_ref(&self) -> &R {
        &self.r
    }
    pub fn get_mut(&mut self) -> &mut R {
        &mut self.r
    }
    pub fn into_inner(self) -> R {
        self.r
    }

    // ---- primitive reads -------------------------------------------------

    fn u8(&mut self) -> Result<u8, Error> {
        let mut b = [0u8; 1];
        self.r.read_exact(&mut b).map_err(eof)?;
        Ok(b[0])
    }
    fn bytes<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let mut b = [0u8; N];
        self.r.read_exact(&mut b).map_err(eof)?;
        Ok(b)
    }
    fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_be_bytes(self.bytes()?))
    }
    fn i32(&mut self) -> Result<i32, Error> {
        Ok(i32::from_be_bytes(self.bytes()?))
    }
    fn i64(&mut self) -> Result<i64, Error> {
        Ok(i64::from_be_bytes(self.bytes()?))
    }
    fn vec(&mut self, n: usize) -> Result<Vec<u8>, Error> {
        let mut v = vec![0u8; n];
        self.r.read_exact(&mut v).map_err(eof)?;
        Ok(v)
    }
    fn utf(&mut self) -> Result<String, Error> {
        let n = self.u16()? as usize;
        let b = self.vec(n)?;
        Ok(decode_modified_utf8(&b))
    }

    // ---- top-level API ---------------------------------------------------

    /// Read one byte of top-level block data (e.g. what `oos.write(int)` wrote).
    /// `TC_RESET` markers before the block are honoured.
    pub fn read_block_byte(&mut self) -> Result<u8, Error> {
        let b = self.read_block_bytes(1)?;
        Ok(b[0])
    }

    /// Read `n` bytes of top-level block data, spanning block records as needed.
    pub fn read_block_bytes(&mut self, n: usize) -> Result<Vec<u8>, Error> {
        let mut out = Vec::with_capacity(n);
        while out.len() < n {
            if self.block_pos >= self.block.len() {
                self.refill_block()?;
            }
            let take = (n - out.len()).min(self.block.len() - self.block_pos);
            out.extend_from_slice(&self.block[self.block_pos..self.block_pos + take]);
            self.block_pos += take;
        }
        Ok(out)
    }

    fn refill_block(&mut self) -> Result<(), Error> {
        loop {
            let tc = self.u8()?;
            match tc {
                TC_RESET => self.handles.clear(),
                TC_BLOCKDATA => {
                    let n = self.u8()? as usize;
                    self.block = self.vec(n)?;
                    self.block_pos = 0;
                    if n > 0 {
                        return Ok(());
                    }
                }
                TC_BLOCKDATALONG => {
                    let n = self.i32()? as usize;
                    self.block = self.vec(n)?;
                    self.block_pos = 0;
                    if n > 0 {
                        return Ok(());
                    }
                }
                other => return Err(Error::Format(format!("expected block data, found tc 0x{other:02x}"))),
            }
        }
    }

    /// Bytes of block data left over from the last block record.
    pub fn pending_block_bytes(&self) -> usize {
        self.block.len() - self.block_pos
    }

    /// Read the next top-level object (`readObject()`). `TC_RESET` is handled
    /// transparently. Unread block data is an error.
    pub fn read_object(&mut self) -> Result<Value, Error> {
        if self.pending_block_bytes() > 0 {
            return Err(Error::Format(format!("{} unread block-data bytes before object", self.pending_block_bytes())));
        }
        loop {
            let tc = self.u8()?;
            if tc == TC_RESET {
                self.handles.clear();
                continue;
            }
            return self.content_after_tc(tc);
        }
    }

    /// Read the next top-level item, either block data or an object.
    pub fn read_content(&mut self) -> Result<Content, Error> {
        if self.pending_block_bytes() > 0 {
            let b = self.block[self.block_pos..].to_vec();
            self.block_pos = self.block.len();
            return Ok(Content::Block(b));
        }
        loop {
            let tc = self.u8()?;
            match tc {
                TC_RESET => self.handles.clear(),
                TC_BLOCKDATA => {
                    let n = self.u8()? as usize;
                    return Ok(Content::Block(self.vec(n)?));
                }
                TC_BLOCKDATALONG => {
                    let n = self.i32()? as usize;
                    return Ok(Content::Block(self.vec(n)?));
                }
                _ => return Ok(Content::Value(self.content_after_tc(tc)?)),
            }
        }
    }

    // ---- grammar ---------------------------------------------------------

    fn new_handle(&mut self, h: Handle) -> u32 {
        self.handles.push(h);
        (self.handles.len() - 1) as u32
    }

    fn content_after_tc(&mut self, tc: u8) -> Result<Value, Error> {
        self.depth += 1;
        if self.depth > 2000 {
            return Err(Error::Format("object graph too deep".into()));
        }
        let r = self.content_inner(tc);
        self.depth -= 1;
        r
    }

    fn content_inner(&mut self, tc: u8) -> Result<Value, Error> {
        match tc {
            TC_NULL => Ok(Value::Null),
            TC_REFERENCE => {
                let h = self.i32()? as u32;
                let idx = h.wrapping_sub(BASE_WIRE_HANDLE) as usize;
                match self.handles.get(idx) {
                    Some(Handle::Value(v)) => Ok(v.clone()),
                    Some(Handle::Desc(d)) => Ok(Value::Class(d.clone())),
                    Some(Handle::Pending) => Ok(Value::Cycle(h)),
                    None => Err(Error::Format(format!("bad handle 0x{h:x}"))),
                }
            }
            TC_STRING => {
                let s: Arc<str> = Arc::from(self.utf()?);
                let v = Value::String(s);
                self.new_handle(Handle::Value(v.clone()));
                Ok(v)
            }
            TC_LONGSTRING => {
                let n = self.i64()? as usize;
                let b = self.vec(n)?;
                let v = Value::String(Arc::from(decode_modified_utf8(&b)));
                self.new_handle(Handle::Value(v.clone()));
                Ok(v)
            }
            TC_CLASS => {
                let tc = self.u8()?;
                let desc = self.class_desc_after_tc(tc)?.ok_or_else(|| Error::Format("null class in TC_CLASS".into()))?;
                let v = Value::Class(desc);
                self.new_handle(Handle::Value(v.clone()));
                Ok(v)
            }
            TC_CLASSDESC | TC_PROXYCLASSDESC => {
                let d = self.class_desc_after_tc(tc)?;
                Ok(d.map(Value::Class).unwrap_or(Value::Null))
            }
            TC_ENUM => {
                let tc = self.u8()?;
                let desc = self.class_desc_after_tc(tc)?.ok_or_else(|| Error::Format("null enum class".into()))?;
                let h = self.new_handle(Handle::Pending) as usize;
                let name = match self.read_inner_value()? {
                    Value::String(s) => s,
                    other => return Err(Error::Format(format!("enum constant name not a string: {other:?}"))),
                };
                let v = Value::Enum(desc, name);
                self.handles[h] = Handle::Value(v.clone());
                Ok(v)
            }
            TC_ARRAY => {
                let tc = self.u8()?;
                let desc = self.class_desc_after_tc(tc)?.ok_or_else(|| Error::Format("null array class".into()))?;
                let h = self.new_handle(Handle::Pending) as usize;
                let n = self.i32()?;
                if n < 0 {
                    return Err(Error::Format("negative array length".into()));
                }
                let n = n as usize;
                let elem = desc.name.as_bytes().get(1).copied().unwrap_or(b'L');
                let elems = match elem {
                    b'B' => ArrayData::Byte(self.vec(n)?),
                    b'Z' => ArrayData::Bool(self.vec(n)?.into_iter().map(|b| b != 0).collect()),
                    b'C' => ArrayData::Char((0..n).map(|_| self.u16()).collect::<Result<_, _>>()?),
                    b'S' => ArrayData::Short((0..n).map(|_| self.u16().map(|x| x as i16)).collect::<Result<_, _>>()?),
                    b'I' => ArrayData::Int((0..n).map(|_| self.i32()).collect::<Result<_, _>>()?),
                    b'J' => ArrayData::Long((0..n).map(|_| self.i64()).collect::<Result<_, _>>()?),
                    b'F' => ArrayData::Float((0..n).map(|_| self.i32().map(|x| f32::from_bits(x as u32))).collect::<Result<_, _>>()?),
                    b'D' => ArrayData::Double((0..n).map(|_| self.i64().map(|x| f64::from_bits(x as u64))).collect::<Result<_, _>>()?),
                    _ => {
                        let mut v = Vec::with_capacity(n.min(1 << 16));
                        for _ in 0..n {
                            v.push(self.read_inner_value()?);
                        }
                        ArrayData::Object(v)
                    }
                };
                let v = Value::Array(Arc::new(Array { class: desc, elems }));
                self.handles[h] = Handle::Value(v.clone());
                Ok(v)
            }
            TC_OBJECT => {
                let tc = self.u8()?;
                let desc = self.class_desc_after_tc(tc)?.ok_or_else(|| Error::Format("null object class".into()))?;
                let h = self.new_handle(Handle::Pending) as usize;
                let mut data = Vec::new();
                for c in desc.hierarchy() {
                    data.push(self.class_data(&c)?);
                }
                let v = Value::Object(Arc::new(Object { class: desc, data }));
                self.handles[h] = Handle::Value(v.clone());
                Ok(v)
            }
            TC_EXCEPTION => {
                self.handles.clear();
                let ex = self.read_inner_value()?;
                self.handles.clear();
                Err(Error::StreamException(Box::new(ex)))
            }
            other => Err(Error::Format(format!("unexpected type code 0x{other:02x}"))),
        }
    }

    /// Read an object-valued item (inside fields, arrays, annotations).
    fn read_inner_value(&mut self) -> Result<Value, Error> {
        let tc = self.u8()?;
        self.content_after_tc(tc)
    }

    fn class_desc_after_tc(&mut self, tc: u8) -> Result<Option<Arc<ClassDesc>>, Error> {
        match tc {
            TC_NULL => Ok(None),
            TC_REFERENCE => {
                let h = self.i32()? as u32;
                let idx = h.wrapping_sub(BASE_WIRE_HANDLE) as usize;
                match self.handles.get(idx) {
                    Some(Handle::Desc(d)) => Ok(Some(d.clone())),
                    Some(Handle::Value(Value::Class(d))) => Ok(Some(d.clone())),
                    _ => Err(Error::Format(format!("handle 0x{h:x} is not a class descriptor"))),
                }
            }
            TC_CLASSDESC => {
                let name = self.utf()?;
                let suid = self.i64()?;
                let h = self.new_handle(Handle::Pending) as usize;
                let flags = self.u8()?;
                let nfields = self.u16()? as usize;
                let mut fields = Vec::with_capacity(nfields);
                for _ in 0..nfields {
                    let type_code = self.u8()?;
                    let fname = self.utf()?;
                    let class_name = if matches!(type_code, b'L' | b'[') {
                        match self.read_inner_value()? {
                            Value::String(s) => Some(s.to_string()),
                            other => return Err(Error::Format(format!("field type not a string: {other:?}"))),
                        }
                    } else {
                        None
                    };
                    fields.push(FieldDesc { name: fname, type_code, class_name });
                }
                let annotations = self.annotation()?;
                let stc = self.u8()?;
                let super_class = self.class_desc_after_tc(stc)?;
                let d = Arc::new(ClassDesc { name, suid, flags, fields, annotations, super_class });
                self.handles[h] = Handle::Desc(d.clone());
                Ok(Some(d))
            }
            TC_PROXYCLASSDESC => {
                let h = self.new_handle(Handle::Pending) as usize;
                let n = self.i32()?;
                let mut names = vec![];
                for _ in 0..n {
                    names.push(self.utf()?);
                }
                let annotations = self.annotation()?;
                let stc = self.u8()?;
                let super_class = self.class_desc_after_tc(stc)?;
                let d = Arc::new(ClassDesc {
                    name: format!("$Proxy[{}]", names.join(",")),
                    suid: 0,
                    flags: flags::SC_SERIALIZABLE,
                    fields: vec![],
                    annotations,
                    super_class,
                });
                self.handles[h] = Handle::Desc(d.clone());
                Ok(Some(d))
            }
            other => Err(Error::Format(format!("expected class descriptor, found tc 0x{other:02x}"))),
        }
    }

    /// Block-data contents up to and including `TC_ENDBLOCKDATA`.
    fn annotation(&mut self) -> Result<Vec<Content>, Error> {
        let mut out: Vec<Content> = vec![];
        loop {
            let tc = self.u8()?;
            match tc {
                TC_ENDBLOCKDATA => return Ok(out),
                TC_BLOCKDATA | TC_BLOCKDATALONG => {
                    let n = if tc == TC_BLOCKDATA { self.u8()? as usize } else { self.i32()? as usize };
                    let b = self.vec(n)?;
                    if let Some(Content::Block(prev)) = out.last_mut() {
                        prev.extend_from_slice(&b);
                    } else {
                        out.push(Content::Block(b));
                    }
                }
                TC_RESET => self.handles.clear(),
                _ => out.push(Content::Value(self.content_after_tc(tc)?)),
            }
        }
    }

    fn class_data(&mut self, c: &Arc<ClassDesc>) -> Result<ClassData, Error> {
        let mut cd = ClassData::default();
        if c.is_externalizable() {
            if c.flags & flags::SC_BLOCK_DATA == 0 {
                return Err(Error::Format(format!("{}: externalizable without block data is unsupported", c.name)));
            }
            cd.annotation = self.annotation()?;
            return Ok(cd);
        }
        if c.flags & flags::SC_SERIALIZABLE == 0 {
            return Ok(cd);
        }
        for f in &c.fields {
            let v = match f.type_code {
                b'B' => Value::Byte(self.u8()? as i8),
                b'Z' => Value::Bool(self.u8()? != 0),
                b'C' => Value::Char(self.u16()?),
                b'S' => Value::Short(self.u16()? as i16),
                b'I' => Value::Int(self.i32()?),
                b'J' => Value::Long(self.i64()?),
                b'F' => Value::Float(f32::from_bits(self.i32()? as u32)),
                b'D' => Value::Double(f64::from_bits(self.i64()? as u64)),
                b'L' | b'[' => self.read_inner_value()?,
                other => return Err(Error::Format(format!("bad field type code {other}"))),
            };
            cd.fields.push(v);
        }
        if c.has_write_method() {
            cd.annotation = self.annotation()?;
        }
        Ok(cd)
    }
}

fn eof(e: std::io::Error) -> Error {
    Error::Io(e)
}

/// Decode Java's "modified UTF-8".
pub fn decode_modified_utf8(b: &[u8]) -> String {
    let mut units: Vec<u16> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c & 0x80 == 0 {
            units.push(c as u16);
            i += 1;
        } else if c & 0xE0 == 0xC0 && i + 1 < b.len() {
            units.push((((c & 0x1F) as u16) << 6) | (b[i + 1] & 0x3F) as u16);
            i += 2;
        } else if c & 0xF0 == 0xE0 && i + 2 < b.len() {
            units.push((((c & 0x0F) as u16) << 12) | (((b[i + 1] & 0x3F) as u16) << 6) | (b[i + 2] & 0x3F) as u16);
            i += 3;
        } else {
            units.push(0xFFFD);
            i += 1;
        }
    }
    String::from_utf16_lossy(&units)
}
