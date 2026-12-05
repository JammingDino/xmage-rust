//! Conversions between [`Value`] and Rust types, used by generated wire types.

use crate::jdk;
use crate::value::*;
use crate::{Error, Registry};
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;

/// Decode a Rust value from a Java value.
pub trait FromJava: Sized {
    fn from_java(v: &Value) -> Result<Self, Error>;
}

/// Encode a Rust value as a Java value. The registry supplies class descriptors.
pub trait ToJava {
    fn to_java(&self, reg: &Registry) -> Value;
}

fn mismatch(want: &str, got: &Value) -> Error {
    Error::Convert(format!("expected {want}, got {got:?}"))
}

macro_rules! int_impl {
    ($t:ty, $variant:ident, $boxed:literal) => {
        impl FromJava for $t {
            fn from_java(v: &Value) -> Result<Self, Error> {
                v.as_i64().map(|x| x as $t).ok_or_else(|| mismatch(stringify!($t), v))
            }
        }
        impl ToJava for $t {
            fn to_java(&self, _reg: &Registry) -> Value {
                Value::$variant(*self)
            }
        }
    };
}
int_impl!(i8, Byte, "java.lang.Byte");
int_impl!(i16, Short, "java.lang.Short");
int_impl!(i32, Int, "java.lang.Integer");
int_impl!(i64, Long, "java.lang.Long");

impl FromJava for u16 {
    fn from_java(v: &Value) -> Result<Self, Error> {
        v.as_i64().map(|x| x as u16).ok_or_else(|| mismatch("char", v))
    }
}
impl ToJava for u16 {
    fn to_java(&self, _reg: &Registry) -> Value {
        Value::Char(*self)
    }
}
impl FromJava for bool {
    fn from_java(v: &Value) -> Result<Self, Error> {
        v.as_bool().ok_or_else(|| mismatch("boolean", v))
    }
}
impl ToJava for bool {
    fn to_java(&self, _reg: &Registry) -> Value {
        Value::Bool(*self)
    }
}
impl FromJava for f32 {
    fn from_java(v: &Value) -> Result<Self, Error> {
        v.as_f64().map(|x| x as f32).ok_or_else(|| mismatch("float", v))
    }
}
impl ToJava for f32 {
    fn to_java(&self, _reg: &Registry) -> Value {
        Value::Float(*self)
    }
}
impl FromJava for f64 {
    fn from_java(v: &Value) -> Result<Self, Error> {
        v.as_f64().ok_or_else(|| mismatch("double", v))
    }
}
impl ToJava for f64 {
    fn to_java(&self, _reg: &Registry) -> Value {
        Value::Double(*self)
    }
}

impl FromJava for String {
    fn from_java(v: &Value) -> Result<Self, Error> {
        match v {
            Value::String(s) => Ok(s.to_string()),
            Value::Null => Ok(String::new()),
            _ => Err(mismatch("String", v)),
        }
    }
}
impl ToJava for String {
    fn to_java(&self, _reg: &Registry) -> Value {
        Value::string(self)
    }
}
impl ToJava for str {
    fn to_java(&self, _reg: &Registry) -> Value {
        Value::string(self)
    }
}

impl FromJava for Value {
    fn from_java(v: &Value) -> Result<Self, Error> {
        Ok(v.clone())
    }
}
impl ToJava for Value {
    fn to_java(&self, _reg: &Registry) -> Value {
        self.clone()
    }
}

impl<T: FromJava> FromJava for Option<T> {
    fn from_java(v: &Value) -> Result<Self, Error> {
        if v.is_null() { Ok(None) } else { T::from_java(v).map(Some) }
    }
}
impl<T: ToJava> ToJava for Option<T> {
    fn to_java(&self, reg: &Registry) -> Value {
        match self {
            Some(t) => t.to_java(reg),
            None => Value::Null,
        }
    }
}

impl<T: FromJava> FromJava for Box<T> {
    fn from_java(v: &Value) -> Result<Self, Error> {
        T::from_java(v).map(Box::new)
    }
}
impl<T: ToJava> ToJava for Box<T> {
    fn to_java(&self, reg: &Registry) -> Value {
        (**self).to_java(reg)
    }
}

/// Lists, sets, queues and object arrays all decode to `Vec`. Encodes as `java.util.ArrayList`.
impl<T: FromJava> FromJava for Vec<T> {
    fn from_java(v: &Value) -> Result<Self, Error> {
        if v.is_null() {
            return Ok(vec![]);
        }
        let elems = jdk::list_elements(v).ok_or_else(|| mismatch("collection", v))?;
        elems.iter().map(T::from_java).collect()
    }
}
impl<T: ToJava> ToJava for Vec<T> {
    fn to_java(&self, reg: &Registry) -> Value {
        jdk::array_list(self.iter().map(|e| e.to_java(reg)).collect())
    }
}

/// Maps decode to an ordered `Vec` of pairs (keeps Java iteration order). Encodes as `java.util.LinkedHashMap`.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct JMap<K, V>(pub Vec<(K, V)>);

impl<K, V> JMap<K, V> {
    pub fn iter(&self) -> impl Iterator<Item = &(K, V)> {
        self.0.iter()
    }
    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.0.iter().map(|(_, v)| v)
    }
    pub fn keys(&self) -> impl Iterator<Item = &K> {
        self.0.iter().map(|(k, _)| k)
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}
impl<K: PartialEq, V> JMap<K, V> {
    pub fn get(&self, k: &K) -> Option<&V> {
        self.0.iter().find(|(kk, _)| kk == k).map(|(_, v)| v)
    }
}
impl<K: Eq + Hash + Clone, V: Clone> JMap<K, V> {
    pub fn to_hash_map(&self) -> HashMap<K, V> {
        self.0.iter().cloned().collect()
    }
}

impl<K: FromJava, V: FromJava> FromJava for JMap<K, V> {
    fn from_java(v: &Value) -> Result<Self, Error> {
        if v.is_null() {
            return Ok(JMap(vec![]));
        }
        let entries = jdk::map_entries(v).ok_or_else(|| mismatch("map", v))?;
        entries
            .iter()
            .map(|(k, v)| Ok((K::from_java(k)?, V::from_java(v)?)))
            .collect::<Result<Vec<_>, Error>>()
            .map(JMap)
    }
}
impl<K: ToJava, V: ToJava> ToJava for JMap<K, V> {
    fn to_java(&self, reg: &Registry) -> Value {
        jdk::linked_hash_map(self.0.iter().map(|(k, v)| (k.to_java(reg), v.to_java(reg))).collect())
    }
}

/// `java.util.UUID` (also accepts a string form).
impl FromJava for uuid::Uuid {
    fn from_java(v: &Value) -> Result<Self, Error> {
        if let Some(u) = jdk::uuid_value(v) {
            return Ok(u);
        }
        if let Some(s) = v.as_str() {
            return uuid::Uuid::parse_str(s).map_err(|e| Error::Convert(e.to_string()));
        }
        if v.is_null() {
            return Ok(uuid::Uuid::nil());
        }
        Err(mismatch("UUID", v))
    }
}
impl ToJava for uuid::Uuid {
    fn to_java(&self, _reg: &Registry) -> Value {
        jdk::uuid(*self)
    }
}

/// `java.util.Date` as milliseconds since the epoch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub struct JDate(pub i64);

impl FromJava for JDate {
    fn from_java(v: &Value) -> Result<Self, Error> {
        if v.is_null() {
            return Ok(JDate(0));
        }
        jdk::date_millis(v).map(JDate).ok_or_else(|| mismatch("Date", v))
    }
}
impl ToJava for JDate {
    fn to_java(&self, _reg: &Registry) -> Value {
        jdk::date(self.0)
    }
}

/// `byte[]`.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Bytes(pub Vec<u8>);

impl FromJava for Bytes {
    fn from_java(v: &Value) -> Result<Self, Error> {
        match v {
            Value::Null => Ok(Bytes(vec![])),
            Value::Array(a) => match &a.elems {
                ArrayData::Byte(b) => Ok(Bytes(b.clone())),
                _ => Err(mismatch("byte[]", v)),
            },
            _ => Err(mismatch("byte[]", v)),
        }
    }
}
impl ToJava for Bytes {
    fn to_java(&self, _reg: &Registry) -> Value {
        jdk::byte_array(self.0.clone())
    }
}

/// Helper for generated code: decode a named field of an object, defaulting when absent.
pub fn field<T: FromJava + Default>(obj: &Object, name: &str) -> Result<T, Error> {
    match obj.get(name) {
        Some(v) => T::from_java(v).map_err(|e| Error::Convert(format!("{}.{}: {}", obj.class.name, name, e))),
        None => Ok(T::default()),
    }
}

/// Helper for generated code: build an object of a registered class from named field values.
/// Classes with a custom `writeObject` get an empty annotation (fine for classes that only
/// call `defaultWriteObject`).
pub fn build(reg: &Registry, class: &str, fields: Vec<(&str, Value)>) -> Value {
    match reg.get(class) {
        Some(desc) => Value::object(Object::with_fields(&desc, fields)),
        None => {
            // Unknown class: still produce something inspectable rather than panic.
            let desc = ClassDesc::new(class, 0, flags::SC_SERIALIZABLE, vec![], None);
            Value::object(Object::with_fields(&desc, fields))
        }
    }
}

/// Helper for generated code: an enum constant of a registered enum class.
pub fn enum_constant(reg: &Registry, class: &str, name: &str) -> Value {
    let desc = reg.get(class).unwrap_or_else(|| jdk::enum_desc(class));
    Value::Enum(desc, Arc::from(name))
}

/// Helper for generated code: the object behind a value, or a conversion error.
pub fn expect_object<'a>(v: &'a Value, class: &str) -> Result<&'a Object, Error> {
    v.as_object().ok_or_else(|| mismatch(class, v))
}
