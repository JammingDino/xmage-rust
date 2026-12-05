//! In-memory model of a Java Object Serialization stream.
//!
//! The model is a tree: back-references (`TC_REFERENCE`) to objects that are
//! already fully read resolve to a clone of that value (cheap: objects are
//! `Arc`-shared). A reference to an object that is still being read (a cycle)
//! becomes [`Value::Cycle`].

use std::fmt;
use std::sync::Arc;

/// `ObjectStreamConstants` class-descriptor flags.
pub mod flags {
    pub const SC_WRITE_METHOD: u8 = 0x01;
    pub const SC_SERIALIZABLE: u8 = 0x02;
    pub const SC_EXTERNALIZABLE: u8 = 0x04;
    pub const SC_BLOCK_DATA: u8 = 0x08;
    pub const SC_ENUM: u8 = 0x10;
}

/// One serializable field as it appears in a class descriptor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldDesc {
    pub name: String,
    /// Type code: one of `B C D F I J S Z` (primitives) or `L` / `[` (references).
    pub type_code: u8,
    /// For `L`/`[` fields, the JVM type signature, e.g. `Ljava/lang/String;`.
    pub class_name: Option<String>,
}

impl FieldDesc {
    pub fn prim(name: &str, type_code: u8) -> Self {
        FieldDesc { name: name.into(), type_code, class_name: None }
    }
    pub fn obj(name: &str, signature: &str) -> Self {
        let tc = if signature.starts_with('[') { b'[' } else { b'L' };
        FieldDesc { name: name.into(), type_code: tc, class_name: Some(signature.into()) }
    }
    pub fn is_primitive(&self) -> bool {
        !matches!(self.type_code, b'L' | b'[')
    }
}

/// A class descriptor (`TC_CLASSDESC`). Proxy descriptors are not supported.
#[derive(Clone, Debug, PartialEq)]
pub struct ClassDesc {
    pub name: String,
    pub suid: i64,
    pub flags: u8,
    /// Fields in stream order (primitives first, then references, each sorted by name).
    pub fields: Vec<FieldDesc>,
    /// Class annotation contents (normally empty).
    pub annotations: Vec<Content>,
    pub super_class: Option<Arc<ClassDesc>>,
}

impl ClassDesc {
    pub fn new(name: &str, suid: i64, flags: u8, fields: Vec<FieldDesc>, super_class: Option<Arc<ClassDesc>>) -> Arc<Self> {
        Arc::new(ClassDesc { name: name.into(), suid, flags, fields, annotations: vec![], super_class })
    }
    pub fn has_write_method(&self) -> bool {
        self.flags & flags::SC_WRITE_METHOD != 0
    }
    pub fn is_enum(&self) -> bool {
        self.flags & flags::SC_ENUM != 0
    }
    pub fn is_externalizable(&self) -> bool {
        self.flags & flags::SC_EXTERNALIZABLE != 0
    }
    /// The class hierarchy from the top-most serializable superclass down to `self`
    /// (the order class data appears in the stream).
    pub fn hierarchy(self: &Arc<Self>) -> Vec<Arc<ClassDesc>> {
        let mut v = vec![];
        let mut cur = Some(self.clone());
        while let Some(c) = cur {
            cur = c.super_class.clone();
            v.push(c);
        }
        v.reverse();
        v
    }
    /// True if `self` or a superclass has this name.
    pub fn is_a(&self, name: &str) -> bool {
        let mut cur = Some(self);
        while let Some(c) = cur {
            if c.name == name {
                return true;
            }
            cur = c.super_class.as_deref();
        }
        false
    }
}

/// Data written for one class in an object's hierarchy.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ClassData {
    /// Default field values, parallel to the descriptor's `fields`.
    pub fields: Vec<Value>,
    /// Extra data written by a custom `writeObject` (or by `writeExternal`),
    /// up to but excluding `TC_ENDBLOCKDATA`.
    pub annotation: Vec<Content>,
}

/// A serialized (non-array, non-enum, non-string) object.
#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    pub class: Arc<ClassDesc>,
    /// One entry per class in `class.hierarchy()`, in the same order.
    pub data: Vec<ClassData>,
}

impl Object {
    /// Build an object whose whole hierarchy has only default fields (no annotations).
    /// `fields` are given by name, for any class in the hierarchy; missing ones are
    /// defaulted (0 / false / null).
    pub fn with_fields(class: &Arc<ClassDesc>, fields: Vec<(&str, Value)>) -> Object {
        let mut data = vec![];
        for c in class.hierarchy() {
            let mut cd = ClassData::default();
            for f in &c.fields {
                let v = fields
                    .iter()
                    .find(|(n, _)| *n == f.name)
                    .map(|(_, v)| v.clone())
                    .unwrap_or_else(|| Value::default_for(f.type_code));
                cd.fields.push(v);
            }
            data.push(cd);
        }
        Object { class: class.clone(), data }
    }

    /// Look up a default field by name, most-derived class first.
    pub fn get(&self, name: &str) -> Option<&Value> {
        let h = self.class.hierarchy();
        for (c, d) in h.iter().zip(self.data.iter()).rev() {
            if let Some(i) = c.fields.iter().position(|f| f.name == name) {
                return d.fields.get(i);
            }
        }
        None
    }

    pub fn set(&mut self, name: &str, value: Value) -> bool {
        let h = self.class.hierarchy();
        for (c, d) in h.iter().zip(self.data.iter_mut()).rev() {
            if let Some(i) = c.fields.iter().position(|f| f.name == name) {
                d.fields[i] = value;
                return true;
            }
        }
        false
    }

    /// The class data for the class with this exact name in the hierarchy.
    pub fn class_data(&self, class_name: &str) -> Option<&ClassData> {
        let h = self.class.hierarchy();
        h.iter().position(|c| c.name == class_name).and_then(|i| self.data.get(i))
    }

    pub fn class_data_mut(&mut self, class_name: &str) -> Option<&mut ClassData> {
        let h = self.class.hierarchy();
        h.iter().position(|c| c.name == class_name).and_then(move |i| self.data.get_mut(i))
    }

    pub fn class_name(&self) -> &str {
        &self.class.name
    }
}

/// One item inside block-data mode: raw bytes or an object.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Block(Vec<u8>),
    Value(Value),
}

/// Any value that can appear in a stream or in a field.
#[derive(Clone, PartialEq, Default)]
pub enum Value {
    #[default]
    Null,
    Bool(bool),
    Byte(i8),
    Char(u16),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    String(Arc<str>),
    Object(Arc<Object>),
    Array(Arc<Array>),
    Enum(Arc<ClassDesc>, Arc<str>),
    /// A `TC_CLASS` (a `java.lang.Class` instance).
    Class(Arc<ClassDesc>),
    /// A back-reference to an object still being deserialized (cyclic graph).
    Cycle(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Array {
    pub class: Arc<ClassDesc>,
    pub elems: ArrayData,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ArrayData {
    Bool(Vec<bool>),
    Byte(Vec<u8>),
    Char(Vec<u16>),
    Short(Vec<i16>),
    Int(Vec<i32>),
    Long(Vec<i64>),
    Float(Vec<f32>),
    Double(Vec<f64>),
    Object(Vec<Value>),
}

impl Value {
    pub fn string(s: impl AsRef<str>) -> Value {
        Value::String(Arc::from(s.as_ref()))
    }
    pub fn object(o: Object) -> Value {
        Value::Object(Arc::new(o))
    }
    pub fn default_for(type_code: u8) -> Value {
        match type_code {
            b'Z' => Value::Bool(false),
            b'B' => Value::Byte(0),
            b'C' => Value::Char(0),
            b'S' => Value::Short(0),
            b'I' => Value::Int(0),
            b'J' => Value::Long(0),
            b'F' => Value::Float(0.0),
            b'D' => Value::Double(0.0),
            _ => Value::Null,
        }
    }
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_object(&self) -> Option<&Object> {
        match self {
            Value::Object(o) => Some(o),
            _ => None,
        }
    }
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            Value::Object(o) if o.class.name == "java.lang.Boolean" => o.get("value")?.as_bool(),
            _ => None,
        }
    }
    /// Integer value of any integral primitive or boxed integral.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Byte(v) => Some(*v as i64),
            Value::Short(v) => Some(*v as i64),
            Value::Int(v) => Some(*v as i64),
            Value::Long(v) => Some(*v),
            Value::Char(v) => Some(*v as i64),
            Value::Object(o) if o.class.is_a("java.lang.Number") => o.get("value")?.as_i64(),
            _ => None,
        }
    }
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Float(v) => Some(*v as f64),
            Value::Double(v) => Some(*v),
            Value::Object(o) if o.class.is_a("java.lang.Number") => o.get("value")?.as_f64(),
            other => other.as_i64().map(|v| v as f64),
        }
    }
    /// Name of an enum constant.
    pub fn as_enum(&self) -> Option<&str> {
        match self {
            Value::Enum(_, n) => Some(n),
            _ => None,
        }
    }
    /// Java class name of a reference value (`None` for null / primitives).
    pub fn class_name(&self) -> Option<&str> {
        match self {
            Value::String(_) => Some("java.lang.String"),
            Value::Object(o) => Some(&o.class.name),
            Value::Array(a) => Some(&a.class.name),
            Value::Enum(c, _) => Some(&c.name),
            Value::Class(_) => Some("java.lang.Class"),
            _ => None,
        }
    }
    /// Field of an object value, if this is an object with that field.
    pub fn field(&self, name: &str) -> Option<&Value> {
        self.as_object()?.get(name)
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Null => write!(f, "null"),
            Value::Bool(v) => write!(f, "{v}"),
            Value::Byte(v) => write!(f, "{v}b"),
            Value::Char(v) => write!(f, "'{}'", char::from_u32(*v as u32).unwrap_or('?')),
            Value::Short(v) => write!(f, "{v}s"),
            Value::Int(v) => write!(f, "{v}"),
            Value::Long(v) => write!(f, "{v}L"),
            Value::Float(v) => write!(f, "{v}f"),
            Value::Double(v) => write!(f, "{v}d"),
            Value::String(s) => write!(f, "{s:?}"),
            Value::Enum(c, n) => write!(f, "{}.{}", short(&c.name), n),
            Value::Class(c) => write!(f, "class {}", c.name),
            Value::Cycle(h) => write!(f, "<cycle #{h}>"),
            Value::Array(a) => {
                write!(f, "{}", a.class.name)?;
                match &a.elems {
                    ArrayData::Byte(b) => write!(f, "[{} bytes]", b.len()),
                    ArrayData::Object(v) => f.debug_list().entries(v).finish(),
                    other => write!(f, "{other:?}"),
                }
            }
            Value::Object(o) => {
                let mut s = f.debug_struct(short(&o.class.name));
                for (c, d) in o.class.hierarchy().iter().zip(&o.data) {
                    for (fd, v) in c.fields.iter().zip(&d.fields) {
                        s.field(&fd.name, v);
                    }
                    if !d.annotation.is_empty() {
                        s.field("<annotation>", &d.annotation);
                    }
                }
                s.finish()
            }
        }
    }
}

fn short(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}
