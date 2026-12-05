//! Small hand-written helpers used by the generated code.

use javaser::jdk;
use javaser::{ArrayData, ClassDesc, Content, Error, FromJava, Object, Registry, ToJava, Value};
use std::sync::Arc;

/// Box a top-level `Integer`/`Long`/`Boolean`... field value (`None` stays null).
pub fn boxed(v: &Value) -> Value {
    jdk::boxed(v)
}

/// A `java.util.Set` field: written as a `LinkedHashSet` (assignable to `Set`/`HashSet`).
pub fn set_to_java<T: ToJava>(reg: &Registry, items: &[T]) -> Value {
    jdk::linked_hash_set(items.iter().map(|e| e.to_java(reg)).collect())
}

/// An object-array field (`String[]`, `PlayerType[]`, `Object[]`...): written as a real
/// Java array whose descriptor comes from the registry (falls back to a synthetic one).
pub fn array_to_java<T: ToJava>(reg: &Registry, array_class: &str, items: &[T]) -> Value {
    let class = reg
        .get(array_class)
        .unwrap_or_else(|| ClassDesc::new(array_class, 0, javaser::flags::SC_SERIALIZABLE, vec![], None));
    let elems = items.iter().map(|e| jdk::boxed(&e.to_java(reg))).collect();
    Value::Array(Arc::new(javaser::Array { class, elems: ArrayData::Object(elems) }))
}

/// Decode a field declared in a specific class of the hierarchy (used when a subclass
/// field shadows a superclass field of the same name).
pub fn field_in<T: FromJava + Default>(obj: &Object, class: &str, name: &str) -> Result<T, Error> {
    let h = obj.class.hierarchy();
    let Some(i) = h.iter().position(|c| c.name == class) else { return Ok(T::default()) };
    let Some(fi) = h[i].fields.iter().position(|f| f.name == name) else { return Ok(T::default()) };
    match obj.data.get(i).and_then(|d| d.fields.get(fi)) {
        Some(v) => T::from_java(v).map_err(|e| Error::Convert(format!("{}.{}: {}", class, name, e))),
        None => Ok(T::default()),
    }
}

/// Like [`javaser::conv::build`] but each value names its declaring class.
pub fn build_exact(reg: &Registry, class: &str, fields: Vec<(&str, &str, Value)>) -> Value {
    let desc = reg
        .get(class)
        .unwrap_or_else(|| ClassDesc::new(class, 0, javaser::flags::SC_SERIALIZABLE, vec![], None));
    let mut o = Object::with_fields(&desc, vec![]);
    for (c, d) in desc.hierarchy().iter().zip(o.data.iter_mut()) {
        for (i, f) in c.fields.iter().enumerate() {
            if let Some((_, _, v)) = fields.iter().find(|(dc, n, _)| *dc == c.name && *n == f.name) {
                d.fields[i] = v.clone();
            }
        }
    }
    Value::object(o)
}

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

/// Entries of a mage class that extends `java.util.HashMap` / `LinkedHashMap` (e.g. `CardsView`).
pub fn map_super_entries<K: FromJava, V: FromJava>(o: &Object) -> Result<javaser::JMap<K, V>, Error> {
    let vals = annotation_values(o, "java.util.HashMap");
    let mut out = Vec::with_capacity(vals.len() / 2);
    let mut it = vals.iter();
    while let (Some(k), Some(v)) = (it.next(), it.next()) {
        out.push((K::from_java(k)?, V::from_java(v)?));
    }
    Ok(javaser::JMap(out))
}

/// Elements of a mage class that extends `java.util.ArrayList` (e.g. `SubTypes`).
pub fn list_super_items<T: FromJava>(o: &Object) -> Result<Vec<T>, Error> {
    annotation_values(o, "java.util.ArrayList").iter().map(T::from_java).collect()
}

fn hash_capacity(n: usize) -> i32 {
    let mut cap = 16usize;
    while (cap as f64) * 0.75 < n as f64 {
        cap *= 2;
    }
    cap as i32
}

fn with_object(v: Value, f: impl FnOnce(&mut Object)) -> Value {
    match v {
        Value::Object(mut a) => {
            f(Arc::make_mut(&mut a));
            Value::Object(a)
        }
        other => other,
    }
}

/// Fill in the `HashMap` part (fields + `writeObject` data) of a map-subclass object.
pub fn with_map_super<K: ToJava, V: ToJava>(reg: &Registry, v: Value, entries: &javaser::JMap<K, V>) -> Value {
    with_object(v, |o| {
        let cap = hash_capacity(entries.len());
        o.set("loadFactor", Value::Float(0.75));
        o.set("threshold", Value::Int((cap as f64 * 0.75) as i32));
        if let Some(cd) = o.class_data_mut("java.util.HashMap") {
            let mut ann = vec![Content::Block([cap.to_be_bytes(), (entries.len() as i32).to_be_bytes()].concat())];
            for (k, v) in entries.iter() {
                ann.push(Content::Value(jdk::boxed(&k.to_java(reg))));
                ann.push(Content::Value(jdk::boxed(&v.to_java(reg))));
            }
            cd.annotation = ann;
        }
    })
}

/// Fill in the `ArrayList` part (size + `writeObject` data) of a list-subclass object.
pub fn with_list_super<T: ToJava>(reg: &Registry, v: Value, items: &[T]) -> Value {
    with_object(v, |o| {
        o.set("size", Value::Int(items.len() as i32));
        if let Some(cd) = o.class_data_mut("java.util.ArrayList") {
            let mut ann = vec![Content::Block((items.len() as i32).to_be_bytes().to_vec())];
            ann.extend(items.iter().map(|e| Content::Value(jdk::boxed(&e.to_java(reg)))));
            cd.annotation = ann;
        }
    })
}
