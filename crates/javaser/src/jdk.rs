//! Helpers for the JDK classes that appear on the wire: boxes, collections,
//! maps, `UUID`, `Date`. Readers accept the common concrete implementations;
//! builders emit `ArrayList` / `LinkedHashMap` / `HashSet` etc. with the real
//! JDK descriptors (serialVersionUIDs are stable across JDK versions).

use crate::value::*;
use std::sync::{Arc, OnceLock};

const SER: u8 = flags::SC_SERIALIZABLE;
const SER_W: u8 = flags::SC_SERIALIZABLE | flags::SC_WRITE_METHOD;

macro_rules! desc_fn {
    ($fn_name:ident, $build:expr) => {
        pub fn $fn_name() -> Arc<ClassDesc> {
            static D: OnceLock<Arc<ClassDesc>> = OnceLock::new();
            D.get_or_init(|| $build).clone()
        }
    };
}

desc_fn!(number_desc, ClassDesc::new("java.lang.Number", -8742448824652078965, SER, vec![], None));
desc_fn!(integer_desc, ClassDesc::new("java.lang.Integer", 1360826667806852920, SER, vec![FieldDesc::prim("value", b'I')], Some(number_desc())));
desc_fn!(long_desc, ClassDesc::new("java.lang.Long", 4290774380558885855, SER, vec![FieldDesc::prim("value", b'J')], Some(number_desc())));
desc_fn!(short_desc, ClassDesc::new("java.lang.Short", 7515723908773894738, SER, vec![FieldDesc::prim("value", b'S')], Some(number_desc())));
desc_fn!(byte_desc, ClassDesc::new("java.lang.Byte", -7183698231559129828, SER, vec![FieldDesc::prim("value", b'B')], Some(number_desc())));
desc_fn!(float_desc, ClassDesc::new("java.lang.Float", -2671257302660747028, SER, vec![FieldDesc::prim("value", b'F')], Some(number_desc())));
desc_fn!(double_desc, ClassDesc::new("java.lang.Double", -9172774392245257468, SER, vec![FieldDesc::prim("value", b'D')], Some(number_desc())));
desc_fn!(boolean_desc, ClassDesc::new("java.lang.Boolean", -3665804199014368530, SER, vec![FieldDesc::prim("value", b'Z')], None));
desc_fn!(character_desc, ClassDesc::new("java.lang.Character", 3786198910865385080, SER, vec![FieldDesc::prim("value", b'C')], None));
desc_fn!(enum_base_desc, ClassDesc::new("java.lang.Enum", 0, flags::SC_SERIALIZABLE | flags::SC_ENUM, vec![], None));
desc_fn!(array_list_desc, ClassDesc::new("java.util.ArrayList", 8683452581122892189, SER_W, vec![FieldDesc::prim("size", b'I')], None));
desc_fn!(linked_list_desc, ClassDesc::new("java.util.LinkedList", 876323262645176354, SER_W, vec![], None));
desc_fn!(
    hash_map_desc,
    ClassDesc::new("java.util.HashMap", 362498820763181265, SER_W, vec![FieldDesc::prim("loadFactor", b'F'), FieldDesc::prim("threshold", b'I')], None)
);
desc_fn!(
    linked_hash_map_desc,
    ClassDesc::new("java.util.LinkedHashMap", 3801124242820219131, SER, vec![FieldDesc::prim("accessOrder", b'Z')], Some(hash_map_desc()))
);
desc_fn!(hash_set_desc, ClassDesc::new("java.util.HashSet", -5024744406713321676, SER_W, vec![], None));
desc_fn!(linked_hash_set_desc, ClassDesc::new("java.util.LinkedHashSet", -2851667679971038690, SER, vec![], Some(hash_set_desc())));
desc_fn!(
    uuid_desc,
    ClassDesc::new("java.util.UUID", -4856846361193249489, SER, vec![FieldDesc::prim("leastSigBits", b'J'), FieldDesc::prim("mostSigBits", b'J')], None)
);
desc_fn!(date_desc, ClassDesc::new("java.util.Date", 7523967970034938905, SER_W, vec![], None));
desc_fn!(byte_array_desc, ClassDesc::new("[B", -5984413125824719648, SER, vec![], None));
desc_fn!(string_array_desc, ClassDesc::new("[Ljava.lang.String;", -5921575005990323385, SER, vec![], None));
desc_fn!(object_array_desc, ClassDesc::new("[Ljava.lang.Object;", -8012369246846506644, SER, vec![], None));

/// All built-in descriptors (used to seed a [`crate::Registry`]).
pub fn all_descs() -> Vec<Arc<ClassDesc>> {
    vec![
        number_desc(),
        integer_desc(),
        long_desc(),
        short_desc(),
        byte_desc(),
        float_desc(),
        double_desc(),
        boolean_desc(),
        character_desc(),
        enum_base_desc(),
        array_list_desc(),
        linked_list_desc(),
        hash_map_desc(),
        linked_hash_map_desc(),
        hash_set_desc(),
        linked_hash_set_desc(),
        uuid_desc(),
        date_desc(),
        byte_array_desc(),
        string_array_desc(),
        object_array_desc(),
    ]
}

/// Descriptor for an enum class we have no schema for (enum descriptors carry no
/// fields and always have serialVersionUID 0, so this is exact).
pub fn enum_desc(class: &str) -> Arc<ClassDesc> {
    ClassDesc::new(class, 0, flags::SC_SERIALIZABLE | flags::SC_ENUM, vec![], Some(enum_base_desc()))
}

// ---- boxes -------------------------------------------------------------------

/// Box a primitive value (`Value::Int(3)` -> `java.lang.Integer(3)`); others unchanged.
pub fn boxed(v: &Value) -> Value {
    let (d, inner) = match v {
        Value::Bool(_) => (boolean_desc(), v.clone()),
        Value::Byte(_) => (byte_desc(), v.clone()),
        Value::Char(_) => (character_desc(), v.clone()),
        Value::Short(_) => (short_desc(), v.clone()),
        Value::Int(_) => (integer_desc(), v.clone()),
        Value::Long(_) => (long_desc(), v.clone()),
        Value::Float(_) => (float_desc(), v.clone()),
        Value::Double(_) => (double_desc(), v.clone()),
        other => return other.clone(),
    };
    Value::object(Object::with_fields(&d, vec![("value", inner)]))
}

pub fn boolean(b: bool) -> Value {
    boxed(&Value::Bool(b))
}
pub fn integer(i: i32) -> Value {
    boxed(&Value::Int(i))
}
pub fn long(i: i64) -> Value {
    boxed(&Value::Long(i))
}

/// Unbox `java.lang.Integer` etc. to the primitive variant (others unchanged).
pub fn unboxed(v: &Value) -> Value {
    if let Value::Object(o) = v {
        if o.class.name.starts_with("java.lang.") && o.class.fields.len() == 1 && o.class.fields[0].name == "value" {
            if let Some(x) = o.get("value") {
                return x.clone();
            }
        }
    }
    v.clone()
}

// ---- UUID / Date -----------------------------------------------------------

pub fn uuid(u: uuid::Uuid) -> Value {
    let (hi, lo) = u.as_u64_pair();
    Value::object(Object::with_fields(&uuid_desc(), vec![("leastSigBits", Value::Long(lo as i64)), ("mostSigBits", Value::Long(hi as i64))]))
}

pub fn uuid_value(v: &Value) -> Option<uuid::Uuid> {
    let o = v.as_object()?;
    if o.class.name != "java.util.UUID" {
        return None;
    }
    let hi = o.get("mostSigBits")?.as_i64()? as u64;
    let lo = o.get("leastSigBits")?.as_i64()? as u64;
    Some(uuid::Uuid::from_u64_pair(hi, lo))
}

pub fn date(millis: i64) -> Value {
    let mut o = Object::with_fields(&date_desc(), vec![]);
    o.data[0].annotation = vec![Content::Block(millis.to_be_bytes().to_vec())];
    Value::object(o)
}

pub fn date_millis(v: &Value) -> Option<i64> {
    let o = v.as_object()?;
    if !o.class.is_a("java.util.Date") {
        return None;
    }
    let cd = o.class_data("java.util.Date")?;
    match cd.annotation.first()? {
        Content::Block(b) if b.len() >= 8 => Some(i64::from_be_bytes(b[..8].try_into().ok()?)),
        _ => None,
    }
}

// ---- arrays ------------------------------------------------------------------

pub fn byte_array(b: Vec<u8>) -> Value {
    Value::Array(Arc::new(Array { class: byte_array_desc(), elems: ArrayData::Byte(b) }))
}

pub fn string_array(items: &[&str]) -> Value {
    Value::Array(Arc::new(Array {
        class: string_array_desc(),
        elems: ArrayData::Object(items.iter().map(Value::string).collect()),
    }))
}

pub fn object_array(items: Vec<Value>) -> Value {
    Value::Array(Arc::new(Array { class: object_array_desc(), elems: ArrayData::Object(items) }))
}

pub fn array_elements(v: &Value) -> Option<Vec<Value>> {
    let Value::Array(a) = v else { return None };
    Some(match &a.elems {
        ArrayData::Object(x) => x.clone(),
        ArrayData::Bool(x) => x.iter().map(|v| Value::Bool(*v)).collect(),
        ArrayData::Byte(x) => x.iter().map(|v| Value::Byte(*v as i8)).collect(),
        ArrayData::Char(x) => x.iter().map(|v| Value::Char(*v)).collect(),
        ArrayData::Short(x) => x.iter().map(|v| Value::Short(*v)).collect(),
        ArrayData::Int(x) => x.iter().map(|v| Value::Int(*v)).collect(),
        ArrayData::Long(x) => x.iter().map(|v| Value::Long(*v)).collect(),
        ArrayData::Float(x) => x.iter().map(|v| Value::Float(*v)).collect(),
        ArrayData::Double(x) => x.iter().map(|v| Value::Double(*v)).collect(),
    })
}

// ---- collections ---------------------------------------------------------------

/// Objects written in a class's custom-`writeObject` annotation.
fn annotation_values(o: &Object, class: &str) -> Vec<Value> {
    o.class_data(class)
        .map(|cd| {
            cd.annotation
                .iter()
                .filter_map(|c| match c {
                    Content::Value(v) => Some(v.clone()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Elements of any common `java.util.Collection` or an object array.
///
/// Subclasses of the known collections (e.g. `mage.util.SubTypes extends
/// ArrayList<SubType>`) are read through the nearest known ancestor in the
/// descriptor's super chain.
pub fn list_elements(v: &Value) -> Option<Vec<Value>> {
    if let Value::Array(_) = v {
        return array_elements(v);
    }
    let o = v.as_object()?;
    let mut cur = Some(&*o.class);
    while let Some(c) = cur {
        if let Some(vals) = known_list_elements(o, c.name.as_str()) {
            return Some(vals);
        }
        cur = c.super_class.as_deref();
    }
    if o.class.is_a("java.util.EnumSet") {
        return o.get("elements").and_then(array_elements);
    }
    // Unmodifiable / synchronized / checked wrappers keep the backing collection in `c` or `list`.
    for f in ["list", "c", "s", "ss"] {
        if let Some(inner) = o.get(f) {
            if !inner.is_null() {
                if let Some(v) = list_elements(inner) {
                    return Some(v);
                }
            }
        }
    }
    None
}

/// Elements of `o` read as the known JDK collection class `name` (which is `o`'s
/// class or one of its ancestors); None if `name` is not a known collection.
fn known_list_elements(o: &Object, name: &str) -> Option<Vec<Value>> {
    match name {
        "java.util.ArrayList" | "java.util.LinkedList" | "java.util.Vector" | "java.util.ArrayDeque" | "java.util.PriorityQueue"
        | "java.util.concurrent.CopyOnWriteArrayList" | "java.util.concurrent.ConcurrentLinkedQueue"
        | "java.util.concurrent.ConcurrentLinkedDeque" | "java.util.concurrent.LinkedBlockingQueue"
        | "java.util.concurrent.CopyOnWriteArraySet" => {
            if name == "java.util.Vector" {
                return o.get("elementData").and_then(array_elements).map(|mut v| {
                    let n = o.get("elementCount").and_then(|c| c.as_i64()).unwrap_or(v.len() as i64) as usize;
                    v.truncate(n);
                    v
                });
            }
            if name == "java.util.concurrent.CopyOnWriteArraySet" {
                return o.get("al").and_then(list_elements);
            }
            let mut vals = annotation_values(o, name);
            // ConcurrentLinkedQueue/Deque terminate with a null.
            if name.contains("Concurrent") && matches!(vals.last(), Some(Value::Null)) {
                vals.pop();
            }
            Some(vals)
        }
        "java.util.HashSet" | "java.util.LinkedHashSet" => Some(annotation_values(o, "java.util.HashSet")),
        "java.util.TreeSet" => Some(annotation_values(o, "java.util.TreeSet")),
        "java.util.Arrays$ArrayList" => o.get("a").and_then(array_elements),
        "java.util.Collections$EmptyList" | "java.util.Collections$EmptySet" => Some(vec![]),
        "java.util.Collections$SingletonList" | "java.util.Collections$SingletonSet" => o.get("element").map(|e| vec![e.clone()]),
        "java.util.ImmutableCollections$ListN" | "java.util.ImmutableCollections$List12" | "java.util.ImmutableCollections$SetN"
        | "java.util.CollSer" => {
            // Java 9+ List.of / Set.of serialize via CollSer with an Object[] in its annotation.
            let vals = annotation_values(o, "java.util.CollSer");
            Some(vals)
        }
        _ => None,
    }
}

/// Entries of any common `java.util.Map`, in serialized order.
///
/// Subclasses of the known maps (e.g. `mage.view.CardsView extends
/// LinkedHashMap<UUID, CardView>`) are read through the nearest known ancestor.
pub fn map_entries(v: &Value) -> Option<Vec<(Value, Value)>> {
    let o = v.as_object()?;
    let mut cur = Some(&*o.class);
    while let Some(c) = cur {
        if let Some(p) = known_map_entries(o, c.name.as_str()) {
            return Some(p);
        }
        cur = c.super_class.as_deref();
    }
    // Unmodifiable / synchronized wrappers keep the backing map in `m` or `sm`.
    for f in ["m", "sm"] {
        if let Some(inner) = o.get(f) {
            if let Some(p) = map_entries(inner) {
                return Some(p);
            }
        }
    }
    None
}

/// Entries of `o` read as the known JDK map class `name` (`o`'s class or an
/// ancestor); None if `name` is not a known map.
fn known_map_entries(o: &Object, name: &str) -> Option<Vec<(Value, Value)>> {
    let pairs = |vals: Vec<Value>| -> Vec<(Value, Value)> {
        let mut out = vec![];
        let mut it = vals.into_iter();
        while let (Some(k), Some(v)) = (it.next(), it.next()) {
            out.push((k, v));
        }
        out
    };
    match name {
        "java.util.HashMap" | "java.util.LinkedHashMap" => Some(pairs(annotation_values(o, "java.util.HashMap"))),
        "java.util.TreeMap" => Some(pairs(annotation_values(o, "java.util.TreeMap"))),
        "java.util.Hashtable" | "java.util.Properties" => Some(pairs(annotation_values(o, "java.util.Hashtable"))),
        "java.util.IdentityHashMap" => Some(pairs(annotation_values(o, name))),
        "java.util.concurrent.ConcurrentHashMap"
        | "java.util.concurrent.ConcurrentSkipListMap"
        | "EDU.oswego.cs.dl.util.concurrent.ConcurrentHashMap"
        | "EDU.oswego.cs.dl.util.concurrent.ConcurrentReaderHashMap" => {
            let mut p = pairs(annotation_values(o, name));
            if matches!(p.last(), Some((Value::Null, Value::Null))) {
                p.pop();
            }
            Some(p)
        }
        "java.util.EnumMap" => Some(pairs(annotation_values(o, name))),
        "java.util.Collections$EmptyMap" => Some(vec![]),
        "java.util.Collections$SingletonMap" => Some(vec![(o.get("k")?.clone(), o.get("v")?.clone())]),
        "java.util.ImmutableCollections$MapN" | "java.util.ImmutableCollections$Map1" | "java.util.CollSer" => {
            let vals: Vec<Value> = annotation_values(o, "java.util.CollSer");
            Some(pairs(vals))
        }
        _ => None,
    }
}

fn block_i32(x: i32) -> Content {
    Content::Block(x.to_be_bytes().to_vec())
}

/// `new ArrayList<>(elems)`.
pub fn array_list(elems: Vec<Value>) -> Value {
    let mut o = Object::with_fields(&array_list_desc(), vec![("size", Value::Int(elems.len() as i32))]);
    let mut ann = vec![block_i32(elems.len() as i32)];
    ann.extend(elems.into_iter().map(|e| Content::Value(boxed(&e))));
    o.data[0].annotation = ann;
    Value::object(o)
}

fn hash_capacity(n: usize) -> i32 {
    let mut cap = 16usize;
    while (cap as f64) * 0.75 < n as f64 {
        cap *= 2;
    }
    cap as i32
}

/// A `HashMap` (or subclass: `LinkedHashMap`, or a class such as
/// `mage.view.CardsView` whose descriptor has `java.util.HashMap` in its super
/// chain) holding these entries. Subclass-level fields keep their defaults; set
/// them afterwards with [`Object::set`] if needed. Panics if `desc` is not a
/// `HashMap` subclass.
pub fn hash_map_object(desc: &Arc<ClassDesc>, entries: Vec<(Value, Value)>) -> Value {
    let cap = hash_capacity(entries.len());
    let mut o = Object::with_fields(desc, vec![("loadFactor", Value::Float(0.75)), ("threshold", Value::Int((cap as f64 * 0.75) as i32))]);
    let mut ann = vec![Content::Block([cap.to_be_bytes(), (entries.len() as i32).to_be_bytes()].concat())];
    for (k, v) in entries {
        ann.push(Content::Value(boxed(&k)));
        ann.push(Content::Value(boxed(&v)));
    }
    o.class_data_mut("java.util.HashMap").unwrap().annotation = ann;
    Value::object(o)
}

/// `new HashMap<>()` with these entries.
pub fn hash_map(entries: Vec<(Value, Value)>) -> Value {
    hash_map_object(&hash_map_desc(), entries)
}

/// `new LinkedHashMap<>()` with these entries (iteration order preserved).
pub fn linked_hash_map(entries: Vec<(Value, Value)>) -> Value {
    hash_map_object(&linked_hash_map_desc(), entries)
}

fn hash_set_object(desc: &Arc<ClassDesc>, elems: Vec<Value>) -> Value {
    let cap = hash_capacity(elems.len());
    let mut o = Object::with_fields(desc, vec![]);
    let mut header = vec![];
    header.extend_from_slice(&cap.to_be_bytes());
    header.extend_from_slice(&0.75f32.to_bits().to_be_bytes());
    header.extend_from_slice(&(elems.len() as i32).to_be_bytes());
    let mut ann = vec![Content::Block(header)];
    ann.extend(elems.into_iter().map(|e| Content::Value(boxed(&e))));
    o.class_data_mut("java.util.HashSet").unwrap().annotation = ann;
    Value::object(o)
}

pub fn hash_set(elems: Vec<Value>) -> Value {
    hash_set_object(&hash_set_desc(), elems)
}

pub fn linked_hash_set(elems: Vec<Value>) -> Value {
    hash_set_object(&linked_hash_set_desc(), elems)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(v: &Value) -> Value {
        crate::from_bytes(&crate::to_bytes(v).unwrap()).unwrap()
    }

    fn s(v: &Value) -> Option<String> {
        match v {
            Value::String(x) => Some(x.to_string()),
            _ => None,
        }
    }

    #[test]
    fn list_and_map_subclasses_fall_back_to_ancestor() {
        // mage.util.SubTypes extends ArrayList<SubType>
        let sub_list = ClassDesc::new("mage.util.SubTypes", 1, SER, vec![], Some(array_list_desc()));
        let mut o = Object::with_fields(&sub_list, vec![("size", Value::Int(2))]);
        o.class_data_mut("java.util.ArrayList").unwrap().annotation =
            vec![block_i32(2), Content::Value(Value::string("Elf")), Content::Value(Value::string("Wizard"))];
        let got = list_elements(&roundtrip(&Value::object(o))).expect("ArrayList subclass");
        assert_eq!(got.iter().filter_map(s).collect::<Vec<_>>(), ["Elf", "Wizard"]);

        // A set two levels down (x.MySet -> LinkedHashSet -> HashSet).
        let sub_set = ClassDesc::new("x.MySet", 7, SER, vec![], Some(linked_hash_set_desc()));
        let set = list_elements(&roundtrip(&hash_set_object(&sub_set, vec![Value::Int(5)]))).expect("HashSet subclass");
        assert_eq!(set.len(), 1);
        assert_eq!(unboxed(&set[0]).as_i64(), Some(5));

        // mage.view.CardsView extends LinkedHashMap<UUID, CardView>, with a field of its own.
        let cards_view =
            ClassDesc::new("mage.view.CardsView", 1, SER, vec![FieldDesc::prim("extra", b'I')], Some(linked_hash_map_desc()));
        let id = uuid::Uuid::from_u128(42);
        let m = hash_map_object(&cards_view, vec![(uuid(id), Value::string("card")), (Value::string("k2"), Value::Int(9))]);
        let back = roundtrip(&m);
        assert_eq!(back.as_object().unwrap().class.name, "mage.view.CardsView");
        let entries = map_entries(&back).expect("LinkedHashMap subclass");
        assert_eq!(entries.len(), 2);
        assert_eq!(uuid_value(&entries[0].0), Some(id));
        assert_eq!(s(&entries[0].1).as_deref(), Some("card"));
        assert_eq!(s(&entries[1].0).as_deref(), Some("k2"));
        assert_eq!(unboxed(&entries[1].1).as_i64(), Some(9));

        // Unrelated classes still yield None.
        let other = ClassDesc::new("x.NotACollection", 1, SER, vec![], None);
        assert!(list_elements(&Value::object(Object::with_fields(&other, vec![]))).is_none());
        assert!(map_entries(&Value::object(Object::with_fields(&other, vec![]))).is_none());
    }
}
