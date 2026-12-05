//! Code generator: `schema/xmage-wire.json` -> `crates/xmage-proto/src/generated.rs`.
//!
//! Usage: `cargo run -p xmage-proto --bin xmage-proto-gen [schema.json] [out.rs]`
//! (defaults: `<workspace>/schema/xmage-wire.json`, `crates/xmage-proto/src/generated.rs`).
//!
//! Regenerate the schema first with `tools/schema-extract/run.cmd` after an upstream update.

use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::PathBuf;

// ----------------------------------------------------------------------------- schema

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Schema {
    generated_from: String,
    mage_version: Option<String>,
    classes: Vec<Class>,
    mage_server: Vec<Method>,
    callback_methods: Vec<Callback>,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Class {
    name: String,
    suid: i64,
    flags: u8,
    #[serde(rename = "super")]
    super_: Option<String>,
    generic_super: Option<String>,
    #[serde(rename = "abstract")]
    abstract_: bool,
    #[serde(rename = "enum")]
    enum_: bool,
    #[serde(default)]
    array: bool,
    fields: Vec<Field>,
    enum_constants: Option<Vec<String>>,
    has_write_object: bool,
}

#[derive(Deserialize, Clone)]
struct Field {
    name: String,
    code: String,
    sig: Option<String>,
    generic: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Method {
    name: String,
    params: Vec<Param>,
    returns: String,
    returns_generic: String,
    throws: Vec<String>,
}

#[derive(Deserialize)]
struct Param {
    #[serde(rename = "type")]
    type_: String,
    generic: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Callback {
    name: String,
    #[serde(rename = "type")]
    type_: Option<String>,
    code: Option<String>,
    data_class: Option<String>,
}

// ----------------------------------------------------------------------------- java generic types

#[derive(Debug, Clone)]
enum JType {
    Prim(String),
    Class(String, Vec<JType>),
    Array(Box<JType>),
    /// Type variable, wildcard without bound, or anything unparseable.
    Unknown,
}

fn parse_type(s: &str) -> JType {
    let toks = tokenize(s);
    let mut pos = 0;
    let t = parse_t(&toks, &mut pos);
    if pos != toks.len() {
        return JType::Unknown;
    }
    t
}

fn tokenize(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_alphanumeric() || c == '_' || c == '.' || c == '$' {
            cur.push(c);
        } else {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            if c == '[' && i + 1 < chars.len() && chars[i + 1] == ']' {
                out.push("[]".into());
                i += 1;
            } else if !c.is_whitespace() {
                out.push(c.to_string());
            }
        }
        i += 1;
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn parse_t(toks: &[String], pos: &mut usize) -> JType {
    let Some(tok) = toks.get(*pos).cloned() else { return JType::Unknown };
    *pos += 1;
    let mut t = if tok == "?" {
        if toks.get(*pos).map(|s| s.as_str()) == Some("extends") {
            *pos += 1;
            parse_t(toks, pos)
        } else if toks.get(*pos).map(|s| s.as_str()) == Some("super") {
            *pos += 1;
            parse_t(toks, pos);
            JType::Unknown
        } else {
            JType::Unknown
        }
    } else if matches!(tok.as_str(), "boolean" | "byte" | "char" | "short" | "int" | "long" | "float" | "double") {
        JType::Prim(tok)
    } else if tok.contains('.') {
        let mut args = vec![];
        if toks.get(*pos).map(|s| s.as_str()) == Some("<") {
            *pos += 1;
            loop {
                args.push(parse_t(toks, pos));
                match toks.get(*pos).map(|s| s.as_str()) {
                    Some(",") => *pos += 1,
                    Some(">") => {
                        *pos += 1;
                        break;
                    }
                    _ => return JType::Unknown,
                }
            }
        }
        JType::Class(tok, args)
    } else {
        // type variable
        JType::Unknown
    };
    while toks.get(*pos).map(|s| s.as_str()) == Some("[]") {
        *pos += 1;
        t = JType::Array(Box::new(t));
    }
    t
}

// ----------------------------------------------------------------------------- naming

const KEYWORDS: &[&str] = &[
    "as", "break", "const", "continue", "crate", "else", "enum", "extern", "false", "fn", "for", "if", "impl", "in",
    "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super",
    "trait", "true", "type", "unsafe", "use", "where", "while", "async", "await", "dyn", "abstract", "become", "box",
    "do", "final", "macro", "override", "priv", "typeof", "unsized", "virtual", "yield", "try", "gen",
];

fn snake(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if c.is_uppercase() {
            let prev = if i > 0 { Some(chars[i - 1]) } else { None };
            let next = chars.get(i + 1).copied();
            let boundary = match prev {
                Some(p) if p.is_lowercase() || p.is_ascii_digit() => true,
                Some(p) if p.is_uppercase() => next.map(|n| n.is_lowercase()).unwrap_or(false),
                _ => false,
            };
            if boundary && !out.ends_with('_') {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        } else if c == '$' {
            out.push('_');
        } else {
            out.push(c);
        }
    }
    if KEYWORDS.contains(&out.as_str()) {
        out.push('_');
    }
    out
}

fn mod_ident(seg: &str) -> String {
    if KEYWORDS.contains(&seg) {
        format!("r#{seg}")
    } else {
        seg.to_string()
    }
}

/// (package segments, rust type name)
fn split_class(name: &str) -> (Vec<String>, String) {
    let mut parts: Vec<&str> = name.split('.').collect();
    let simple = parts.pop().unwrap();
    (parts.iter().map(|s| s.to_string()).collect(), simple.replace('$', "_"))
}

fn rust_path(name: &str) -> String {
    let (pkg, simple) = split_class(name);
    let mut p = String::from("crate::generated");
    for s in pkg {
        p.push_str("::");
        p.push_str(&mod_ident(&s));
    }
    p.push_str("::");
    p.push_str(&simple);
    p
}

fn lit(s: &str) -> String {
    format!("{s:?}")
}

// ----------------------------------------------------------------------------- type mapping

#[derive(Clone, Copy, PartialEq)]
enum Coll {
    List,
    Set,
    Map,
    None,
}

fn collection_kind(raw: &str) -> Coll {
    match raw {
        "java.util.List" | "java.util.Collection" | "java.util.ArrayList" | "java.util.LinkedList" | "java.util.Queue"
        | "java.util.Deque" | "java.lang.Iterable" | "java.util.concurrent.CopyOnWriteArrayList" => Coll::List,
        "java.util.Set" | "java.util.HashSet" | "java.util.LinkedHashSet" => Coll::Set,
        "java.util.Map" | "java.util.HashMap" | "java.util.LinkedHashMap" => Coll::Map,
        _ => Coll::None,
    }
}

/// How a field value is encoded back to Java.
enum Encode {
    /// `self.x.to_java(reg)`
    Plain,
    /// Top-level boxed primitive: `support::boxed(self.x.to_java(reg))`
    Boxed,
    /// `java.util.Set` field: encode as LinkedHashSet.
    Set,
    /// Object array with this descriptor name, e.g. `[Ljava.lang.String;`.
    Array(String),
}

struct Gen<'a> {
    classes: BTreeMap<String, &'a Class>,
}

impl<'a> Gen<'a> {
    fn is_generated_struct(&self, name: &str) -> bool {
        match self.classes.get(name) {
            Some(c) => is_wire_struct(c),
            None => false,
        }
    }
    fn is_generated_enum(&self, name: &str) -> bool {
        match self.classes.get(name) {
            Some(c) => c.enum_ && is_mage(&c.name),
            None => false,
        }
    }

    /// Rust type for a Java type. `top` = field level (nullable things become Option).
    fn rust_type(&self, t: &JType, top: bool) -> String {
        match t {
            JType::Prim(p) => prim(p).to_string(),
            JType::Unknown => "javaser::Value".into(),
            JType::Array(inner) => match &**inner {
                JType::Prim(p) if p == "byte" => "javaser::Bytes".into(),
                JType::Prim(_) => "javaser::Value".into(),
                other => format!("Vec<{}>", self.rust_type(other, false)),
            },
            JType::Class(raw, args) => {
                if let Some(b) = boxed_prim(raw) {
                    return if top { format!("Option<{b}>") } else { b.to_string() };
                }
                match raw.as_str() {
                    "java.lang.String" => return "String".into(),
                    "java.util.UUID" => return "uuid::Uuid".into(),
                    "java.util.Date" => return "javaser::JDate".into(),
                    _ => {}
                }
                match collection_kind(raw) {
                    Coll::List | Coll::Set => {
                        let e = args.first().map(|a| self.rust_type(a, false)).unwrap_or_else(|| "javaser::Value".into());
                        return format!("Vec<{e}>");
                    }
                    Coll::Map => {
                        let (k, v) = if args.len() == 2 {
                            (self.rust_type(&args[0], false), self.rust_type(&args[1], false))
                        } else {
                            ("javaser::Value".into(), "javaser::Value".into())
                        };
                        return format!("javaser::JMap<{k}, {v}>");
                    }
                    Coll::None => {}
                }
                if self.is_generated_enum(raw) {
                    let p = rust_path(raw);
                    return if top { format!("Option<{p}>") } else { p };
                }
                if self.is_generated_struct(raw) {
                    let p = rust_path(raw);
                    return if top { format!("Option<Box<{p}>>") } else { p };
                }
                "javaser::Value".into()
            }
        }
    }

    fn field_plan(&self, f: &Field) -> (String, Encode) {
        if f.code != "L" && f.code != "[" {
            return (prim_code(&f.code).to_string(), Encode::Plain);
        }
        let jt = f.generic.as_deref().map(parse_type).unwrap_or(JType::Unknown);
        // Prefer the stream signature when the generic is a bare type variable.
        let jt = match jt {
            JType::Unknown => sig_to_type(f.sig.as_deref().unwrap_or("Ljava/lang/Object;")),
            other => other,
        };
        let rt = self.rust_type(&jt, true);
        let enc = match &jt {
            JType::Array(inner) if !matches!(&**inner, JType::Prim(_)) && rt.starts_with("Vec<") => {
                Encode::Array(f.sig.clone().unwrap_or_default().replace('/', "."))
            }
            JType::Class(raw, _) if boxed_prim(raw).is_some() => Encode::Boxed,
            JType::Class(raw, _) if collection_kind(raw) == Coll::Set => Encode::Set,
            _ => Encode::Plain,
        };
        // Declared field type is a concrete collection we can't faithfully rebuild: keep raw value.
        if let JType::Class(raw, _) = &jt {
            if let Some(sig) = &f.sig {
                let decl = sig.trim_start_matches('L').trim_end_matches(';').replace('/', ".");
                if decl != *raw && collection_kind(raw) != Coll::None {
                    return ("javaser::Value".into(), Encode::Plain);
                }
            }
        }
        (rt, enc)
    }
}

fn sig_to_type(sig: &str) -> JType {
    if let Some(rest) = sig.strip_prefix('[') {
        return JType::Array(Box::new(sig_to_type(rest)));
    }
    if let Some(cls) = sig.strip_prefix('L') {
        return JType::Class(cls.trim_end_matches(';').replace('/', "."), vec![]);
    }
    match sig {
        "Z" => JType::Prim("boolean".into()),
        "B" => JType::Prim("byte".into()),
        "C" => JType::Prim("char".into()),
        "S" => JType::Prim("short".into()),
        "I" => JType::Prim("int".into()),
        "J" => JType::Prim("long".into()),
        "F" => JType::Prim("float".into()),
        "D" => JType::Prim("double".into()),
        _ => JType::Unknown,
    }
}

fn prim(p: &str) -> &'static str {
    match p {
        "boolean" => "bool",
        "byte" => "i8",
        "char" => "u16",
        "short" => "i16",
        "int" => "i32",
        "long" => "i64",
        "float" => "f32",
        "double" => "f64",
        _ => "javaser::Value",
    }
}

fn prim_code(c: &str) -> &'static str {
    match c {
        "Z" => "bool",
        "B" => "i8",
        "C" => "u16",
        "S" => "i16",
        "I" => "i32",
        "J" => "i64",
        "F" => "f32",
        "D" => "f64",
        _ => "javaser::Value",
    }
}

fn boxed_prim(raw: &str) -> Option<&'static str> {
    Some(match raw {
        "java.lang.Boolean" => "bool",
        "java.lang.Byte" => "i8",
        "java.lang.Character" => "u16",
        "java.lang.Short" => "i16",
        "java.lang.Integer" => "i32",
        "java.lang.Long" => "i64",
        "java.lang.Float" => "f32",
        "java.lang.Double" => "f64",
        _ => return None,
    })
}

fn is_mage(name: &str) -> bool {
    name.starts_with("mage.") || name.starts_with("org.jboss.")
}

fn is_wire_struct(c: &Class) -> bool {
    is_mage(&c.name) && !c.enum_ && !c.abstract_ && !c.array
}

/// Java collection superclass a mage class extends (directly or via another mage class).
enum CollSuper {
    None,
    /// LinkedHashMap / HashMap; (k, v) generic args.
    Map(JType, JType, String),
    /// ArrayList; element type.
    List(JType),
}

// ----------------------------------------------------------------------------- main

fn main() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let args: Vec<String> = std::env::args().collect();
    let schema_path = args.get(1).map(PathBuf::from).unwrap_or_else(|| manifest.join("../../schema/xmage-wire.json"));
    let out_path = args.get(2).map(PathBuf::from).unwrap_or_else(|| manifest.join("src/generated.rs"));
    let text = std::fs::read_to_string(&schema_path).unwrap_or_else(|e| panic!("read {}: {e}", schema_path.display()));
    let schema: Schema = serde_json::from_str(&text).expect("parse schema json");
    let code = generate(&schema);
    std::fs::write(&out_path, &code).expect("write generated.rs");
    // Best effort pretty-printing.
    let fmt = std::process::Command::new("rustfmt").arg("--edition").arg("2021").arg(&out_path).status();
    if !matches!(fmt, Ok(s) if s.success()) {
        eprintln!("note: rustfmt not run / failed; output left unformatted");
    }
    println!(
        "generated {} ({} classes, {} structs, {} enums, {} server methods, {} callbacks)",
        out_path.display(),
        schema.classes.len(),
        schema.classes.iter().filter(|c| is_wire_struct(c)).count(),
        schema.classes.iter().filter(|c| c.enum_ && is_mage(&c.name)).count(),
        schema.mage_server.len(),
        schema.callback_methods.len()
    );
}

fn generate(schema: &Schema) -> String {
    let gen = Gen { classes: schema.classes.iter().map(|c| (c.name.clone(), c)).collect() };
    let mut out = String::new();
    writeln!(out, "// @generated by xmage-proto-gen from schema/xmage-wire.json. DO NOT EDIT.").unwrap();
    writeln!(out, "// Source: {}", schema.generated_from).unwrap();
    writeln!(out, "#![allow(non_camel_case_types, non_snake_case, clippy::all, unused_imports, dead_code)]\n").unwrap();
    writeln!(out, "use javaser::{{FromJava as _, ToJava as _}};\n").unwrap();
    writeln!(out, "/// XMage version the schema was extracted from.").unwrap();
    writeln!(out, "pub const MAGE_VERSION: &str = {};", lit(schema.mage_version.as_deref().unwrap_or(""))).unwrap();
    writeln!(out, "pub const GENERATED_FROM: &str = {};\n", lit(&schema.generated_from)).unwrap();

    gen_registry(&gen, &mut out);

    // ---- types, grouped by package into nested modules
    let mut tree: BTreeMap<Vec<String>, Vec<String>> = BTreeMap::new();
    for c in &schema.classes {
        if is_wire_struct(c) || (c.enum_ && is_mage(&c.name)) {
            let (pkg, _) = split_class(&c.name);
            tree.entry(pkg).or_default().push(c.name.clone());
        }
    }
    // Build nested module text.
    let mut bodies: BTreeMap<Vec<String>, String> = BTreeMap::new();
    for (pkg, names) in &tree {
        let mut body = String::new();
        for n in names {
            let c = gen.classes[n];
            if c.enum_ {
                gen_enum(c, &mut body);
            } else {
                gen_struct(&gen, c, &mut body);
            }
        }
        bodies.insert(pkg.clone(), body);
    }
    emit_modules(&bodies, &[], &mut out);

    gen_server_methods(schema, &mut out);
    gen_callbacks(schema, &mut out);
    out
}

fn emit_modules(bodies: &BTreeMap<Vec<String>, String>, prefix: &[String], out: &mut String) {
    if let Some(b) = bodies.get(prefix) {
        out.push_str(b);
    }
    let children: BTreeSet<String> = bodies
        .keys()
        .filter(|k| k.len() > prefix.len() && k.starts_with(prefix))
        .map(|k| k[prefix.len()].clone())
        .collect();
    for ch in children {
        writeln!(out, "pub mod {} {{", mod_ident(&ch)).unwrap();
        writeln!(out, "use javaser::{{FromJava as _, ToJava as _}};").unwrap();
        let mut p = prefix.to_vec();
        p.push(ch);
        emit_modules(bodies, &p, out);
        writeln!(out, "}}").unwrap();
    }
}

fn gen_registry(gen: &Gen, out: &mut String) {
    // Topological order: superclasses first.
    let mut order: Vec<&str> = vec![];
    let mut done: BTreeSet<&str> = BTreeSet::new();
    fn visit<'b>(gen: &'b Gen, n: &'b str, done: &mut BTreeSet<&'b str>, order: &mut Vec<&'b str>) {
        if done.contains(n) {
            return;
        }
        done.insert(n);
        if let Some(c) = gen.classes.get(n) {
            if let Some(s) = &c.super_ {
                if gen.classes.contains_key(s.as_str()) {
                    visit(gen, s, done, order);
                }
            }
            order.push(&c.name);
        }
    }
    for n in gen.classes.keys() {
        visit(gen, n, &mut done, &mut order);
    }
    let var: HashMap<&str, String> = order.iter().enumerate().map(|(i, n)| (*n, format!("c{i}"))).collect();

    writeln!(out, "/// Class descriptors for every class in the schema (exact stream view).").unwrap();
    writeln!(out, "pub fn registry() -> &'static javaser::Registry {{").unwrap();
    writeln!(out, "    static REG: std::sync::OnceLock<javaser::Registry> = std::sync::OnceLock::new();").unwrap();
    writeln!(out, "    REG.get_or_init(build_registry)").unwrap();
    writeln!(out, "}}\n").unwrap();
    writeln!(out, "fn build_registry() -> javaser::Registry {{").unwrap();
    writeln!(out, "    use javaser::{{ClassDesc, FieldDesc}};").unwrap();
    writeln!(out, "    let mut reg = javaser::Registry::new();").unwrap();
    for n in &order {
        let c = gen.classes[*n];
        let mut fields = String::new();
        for f in &c.fields {
            if f.code == "L" || f.code == "[" {
                write!(fields, "FieldDesc::obj({}, {}), ", lit(&f.name), lit(f.sig.as_deref().unwrap_or("Ljava/lang/Object;"))).unwrap();
            } else {
                write!(fields, "FieldDesc::prim({}, b'{}'), ", lit(&f.name), f.code).unwrap();
            }
        }
        let sup = match c.super_.as_deref().and_then(|s| var.get(s)) {
            Some(v) => format!("Some({v}.clone())"),
            None => "None".into(),
        };
        writeln!(
            out,
            "    let {} = ClassDesc::new({}, {}i64, 0x{:02x}, vec![{}], {});",
            var[n],
            lit(&c.name),
            c.suid,
            c.flags,
            fields,
            sup
        )
        .unwrap();
        writeln!(out, "    reg.insert({}.clone());", var[n]).unwrap();
    }
    writeln!(out, "    reg").unwrap();
    writeln!(out, "}}\n").unwrap();
}

fn coll_super(gen: &Gen, c: &Class) -> CollSuper {
    let mut cur = Some(c);
    while let Some(k) = cur {
        match k.super_.as_deref() {
            Some("java.util.LinkedHashMap") | Some("java.util.HashMap") => {
                let base = k.super_.clone().unwrap();
                if let Some(JType::Class(_, args)) = k.generic_super.as_deref().map(parse_type) {
                    if args.len() == 2 {
                        return CollSuper::Map(args[0].clone(), args[1].clone(), base);
                    }
                }
                return CollSuper::Map(JType::Unknown, JType::Unknown, base);
            }
            Some("java.util.ArrayList") => {
                if let Some(JType::Class(_, args)) = k.generic_super.as_deref().map(parse_type) {
                    if let Some(a) = args.first() {
                        return CollSuper::List(a.clone());
                    }
                }
                return CollSuper::List(JType::Unknown);
            }
            Some(s) => cur = gen.classes.get(s).copied(),
            None => cur = None,
        }
    }
    CollSuper::None
}

fn gen_struct(gen: &Gen, c: &Class, out: &mut String) {
    let (_, simple) = split_class(&c.name);
    // hierarchy top-down, only classes whose fields we model (skip java.util collection internals)
    let mut chain = vec![];
    let mut cur = Some(c);
    while let Some(k) = cur {
        chain.push(k);
        cur = k.super_.as_deref().and_then(|s| gen.classes.get(s).copied());
    }
    chain.reverse();
    let cs = coll_super(gen, c);

    struct F {
        java: String,
        decl: String,
        rust: String,
        ty: String,
        enc: Encode,
        qualified: bool,
    }
    let mut fields: Vec<F> = vec![];
    let mut name_count: HashMap<String, usize> = HashMap::new();
    for k in &chain {
        if k.name.starts_with("java.util.") {
            continue;
        }
        for f in &k.fields {
            *name_count.entry(f.name.clone()).or_default() += 1;
        }
    }
    let mut used: BTreeSet<String> = BTreeSet::new();
    match &cs {
        CollSuper::Map(..) => {
            used.insert("entries".into());
        }
        CollSuper::List(_) => {
            used.insert("items".into());
        }
        CollSuper::None => {}
    }
    for k in &chain {
        if k.name.starts_with("java.util.") {
            continue;
        }
        for f in &k.fields {
            let qualified = name_count[&f.name] > 1;
            let mut rust = snake(&f.name);
            if qualified {
                rust = format!("{}_{}", rust.trim_end_matches('_'), snake(&split_class(&k.name).1));
            }
            while used.contains(&rust) {
                rust.push('_');
            }
            used.insert(rust.clone());
            let (ty, enc) = gen.field_plan(f);
            fields.push(F { java: f.name.clone(), decl: k.name.clone(), rust, ty, enc, qualified });
        }
    }

    writeln!(out, "/// Java `{}` (serialVersionUID {}).", c.name, c.suid).unwrap();
    if c.has_write_object {
        writeln!(out, "///\n/// Note: the Java class has a custom `writeObject`; only default fields are modelled.").unwrap();
    }
    writeln!(out, "#[derive(Clone, Debug, Default, PartialEq)]").unwrap();
    writeln!(out, "pub struct {simple} {{").unwrap();
    match &cs {
        CollSuper::Map(k, v, base) => {
            writeln!(
                out,
                "    /// Entries of the `{}` superclass.\n    pub entries: javaser::JMap<{}, {}>,",
                base,
                gen.rust_type(k, false),
                gen.rust_type(v, false)
            )
            .unwrap();
        }
        CollSuper::List(e) => {
            writeln!(out, "    /// Elements of the `java.util.ArrayList` superclass.\n    pub items: Vec<{}>,", gen.rust_type(e, false))
                .unwrap();
        }
        CollSuper::None => {}
    }
    for f in &fields {
        writeln!(out, "    /// `{}.{}`", f.decl, f.java).unwrap();
        writeln!(out, "    pub {}: {},", f.rust, f.ty).unwrap();
    }
    writeln!(out, "}}\n").unwrap();

    writeln!(out, "impl {simple} {{").unwrap();
    writeln!(out, "    pub const CLASS: &'static str = {};", lit(&c.name)).unwrap();
    writeln!(out, "    pub const SUID: i64 = {}i64;", c.suid).unwrap();
    writeln!(out, "}}\n").unwrap();

    // FromJava
    writeln!(out, "impl javaser::FromJava for {simple} {{").unwrap();
    writeln!(out, "    fn from_java(v: &javaser::Value) -> Result<Self, javaser::Error> {{").unwrap();
    writeln!(out, "        if v.is_null() {{ return Ok(Self::default()); }}").unwrap();
    writeln!(out, "        let o = javaser::conv::expect_object(v, Self::CLASS)?;").unwrap();
    writeln!(out, "        Ok(Self {{").unwrap();
    match &cs {
        CollSuper::Map(..) => writeln!(out, "            entries: crate::support::map_super_entries(o)?,").unwrap(),
        CollSuper::List(_) => writeln!(out, "            items: crate::support::list_super_items(o)?,").unwrap(),
        CollSuper::None => {}
    }
    for f in &fields {
        if f.qualified {
            writeln!(out, "            {}: crate::support::field_in(o, {}, {})?,", f.rust, lit(&f.decl), lit(&f.java)).unwrap();
        } else {
            writeln!(out, "            {}: javaser::conv::field(o, {})?,", f.rust, lit(&f.java)).unwrap();
        }
    }
    writeln!(out, "        }})").unwrap();
    writeln!(out, "    }}").unwrap();
    writeln!(out, "}}\n").unwrap();

    // ToJava
    writeln!(out, "impl javaser::ToJava for {simple} {{").unwrap();
    writeln!(out, "    fn to_java(&self, reg: &javaser::Registry) -> javaser::Value {{").unwrap();
    let any_qualified = fields.iter().any(|f| f.qualified);
    let enc_expr = |f: &F| -> String {
        match &f.enc {
            Encode::Plain => format!("self.{}.to_java(reg)", f.rust),
            Encode::Boxed => format!("crate::support::boxed(&self.{}.to_java(reg))", f.rust),
            Encode::Set => format!("crate::support::set_to_java(reg, &self.{})", f.rust),
            Encode::Array(d) => format!("crate::support::array_to_java(reg, {}, &self.{})", lit(d), f.rust),
        }
    };
    if any_qualified {
        writeln!(out, "        let v = crate::support::build_exact(reg, Self::CLASS, vec![").unwrap();
        for f in &fields {
            writeln!(out, "            ({}, {}, {}),", lit(&f.decl), lit(&f.java), enc_expr(f)).unwrap();
        }
        writeln!(out, "        ]);").unwrap();
    } else {
        writeln!(out, "        let v = javaser::conv::build(reg, Self::CLASS, vec![").unwrap();
        for f in &fields {
            writeln!(out, "            ({}, {}),", lit(&f.java), enc_expr(f)).unwrap();
        }
        writeln!(out, "        ]);").unwrap();
    }
    match &cs {
        CollSuper::Map(..) => writeln!(out, "        crate::support::with_map_super(reg, v, &self.entries)").unwrap(),
        CollSuper::List(_) => writeln!(out, "        crate::support::with_list_super(reg, v, &self.items)").unwrap(),
        CollSuper::None => writeln!(out, "        v").unwrap(),
    }
    writeln!(out, "    }}").unwrap();
    writeln!(out, "}}\n").unwrap();
}

fn gen_enum(c: &Class, out: &mut String) {
    let (_, simple) = split_class(&c.name);
    let consts = c.enum_constants.clone().unwrap_or_default();
    let fallback = if consts.iter().any(|k| k == "Unknown") { "UnknownConstant" } else { "Unknown" };
    let variant = |k: &str| -> String {
        if KEYWORDS.contains(&k) {
            format!("r#{k}")
        } else if matches!(k, "CLASS" | "SUID" | "ALL") {
            // would collide with the associated consts
            format!("{k}_")
        } else {
            k.to_string()
        }
    };
    writeln!(out, "/// Java enum `{}`.", c.name).unwrap();
    writeln!(out, "#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]").unwrap();
    writeln!(out, "pub enum {simple} {{").unwrap();
    for k in &consts {
        writeln!(out, "    {},", variant(k)).unwrap();
    }
    writeln!(out, "    /// A constant not known when this code was generated.").unwrap();
    writeln!(out, "    {fallback}(String),").unwrap();
    writeln!(out, "}}\n").unwrap();

    writeln!(out, "impl Default for {simple} {{").unwrap();
    match consts.first() {
        Some(k) => writeln!(out, "    fn default() -> Self {{ Self::{} }}", variant(k)).unwrap(),
        None => writeln!(out, "    fn default() -> Self {{ Self::{fallback}(String::new()) }}").unwrap(),
    }
    writeln!(out, "}}\n").unwrap();

    writeln!(out, "impl {simple} {{").unwrap();
    writeln!(out, "    pub const CLASS: &'static str = {};", lit(&c.name)).unwrap();
    writeln!(out, "    pub const SUID: i64 = {}i64;", c.suid).unwrap();
    let all: Vec<String> = consts.iter().map(|k| format!("Self::{}", variant(k))).collect();
    writeln!(out, "    /// All known constants in ordinal order.").unwrap();
    writeln!(out, "    pub const ALL: &'static [Self] = &[{}];", all.join(", ")).unwrap();
    writeln!(out, "    pub fn java_name(&self) -> &str {{").unwrap();
    writeln!(out, "        match self {{").unwrap();
    for k in &consts {
        writeln!(out, "            Self::{} => {},", variant(k), lit(k)).unwrap();
    }
    writeln!(out, "            Self::{fallback}(s) => s,").unwrap();
    writeln!(out, "        }}").unwrap();
    writeln!(out, "    }}").unwrap();
    writeln!(out, "    pub fn from_java_name(name: &str) -> Self {{").unwrap();
    writeln!(out, "        match name {{").unwrap();
    for k in &consts {
        writeln!(out, "            {} => Self::{},", lit(k), variant(k)).unwrap();
    }
    writeln!(out, "            other => Self::{fallback}(other.to_string()),").unwrap();
    writeln!(out, "        }}").unwrap();
    writeln!(out, "    }}").unwrap();
    writeln!(out, "}}\n").unwrap();

    writeln!(out, "impl javaser::FromJava for {simple} {{").unwrap();
    writeln!(out, "    fn from_java(v: &javaser::Value) -> Result<Self, javaser::Error> {{").unwrap();
    writeln!(out, "        match v.as_enum() {{").unwrap();
    writeln!(out, "            Some(n) => Ok(Self::from_java_name(n)),").unwrap();
    writeln!(
        out,
        "            None => Err(javaser::Error::Convert(format!(\"expected enum {{}}, got {{:?}}\", Self::CLASS, v))),"
    )
    .unwrap();
    writeln!(out, "        }}").unwrap();
    writeln!(out, "    }}").unwrap();
    writeln!(out, "}}\n").unwrap();

    writeln!(out, "impl javaser::ToJava for {simple} {{").unwrap();
    writeln!(out, "    fn to_java(&self, reg: &javaser::Registry) -> javaser::Value {{").unwrap();
    writeln!(out, "        javaser::conv::enum_constant(reg, Self::CLASS, self.java_name())").unwrap();
    writeln!(out, "    }}").unwrap();
    writeln!(out, "}}\n").unwrap();
}

fn gen_server_methods(schema: &Schema, out: &mut String) {
    writeln!(out, "/// `mage.interfaces.MageServer` methods: names and JBoss `signature` arrays (parameter class names).").unwrap();
    writeln!(out, "pub mod server_methods {{").unwrap();
    writeln!(out, "    /// One remote method.").unwrap();
    writeln!(out, "    #[derive(Clone, Copy, Debug, PartialEq, Eq)]").unwrap();
    writeln!(out, "    pub struct Method {{").unwrap();
    writeln!(out, "        pub name: &'static str,").unwrap();
    writeln!(out, "        /// Parameter classes (`Class.getName()` form), as sent in the invocation's `sig` array.").unwrap();
    writeln!(out, "        pub signature: &'static [&'static str],").unwrap();
    writeln!(out, "        /// Generic parameter types, for documentation.").unwrap();
    writeln!(out, "        pub generic_params: &'static [&'static str],").unwrap();
    writeln!(out, "        pub returns: &'static str,").unwrap();
    writeln!(out, "        pub returns_generic: &'static str,").unwrap();
    writeln!(out, "        pub throws: &'static [&'static str],").unwrap();
    writeln!(out, "    }}\n").unwrap();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for m in &schema.mage_server {
        *counts.entry(&m.name).or_default() += 1;
    }
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut all = vec![];
    for m in &schema.mage_server {
        let mut modname = snake(&m.name).trim_end_matches('_').to_string();
        if counts[m.name.as_str()] > 1 {
            let i = seen.entry(&m.name).or_default();
            *i += 1;
            modname = format!("{modname}_{i}");
        }
        if KEYWORDS.contains(&modname.as_str()) {
            modname.push('_');
        }
        let sig: Vec<String> = m.params.iter().map(|p| lit(&p.type_)).collect();
        let gp: Vec<String> = m.params.iter().map(|p| lit(&p.generic)).collect();
        let th: Vec<String> = m.throws.iter().map(|t| lit(t)).collect();
        writeln!(out, "    /// `{} {}({})`", m.returns_generic, m.name, m.params.iter().map(|p| p.generic.as_str()).collect::<Vec<_>>().join(", ")).unwrap();
        writeln!(out, "    pub mod {modname} {{").unwrap();
        writeln!(out, "        pub const NAME: &str = {};", lit(&m.name)).unwrap();
        writeln!(out, "        pub const SIGNATURE: &[&str] = &[{}];", sig.join(", ")).unwrap();
        writeln!(out, "        pub const GENERIC_PARAMS: &[&str] = &[{}];", gp.join(", ")).unwrap();
        writeln!(out, "        pub const RETURNS: &str = {};", lit(&m.returns)).unwrap();
        writeln!(out, "        pub const RETURNS_GENERIC: &str = {};", lit(&m.returns_generic)).unwrap();
        writeln!(out, "        pub const THROWS: &[&str] = &[{}];", th.join(", ")).unwrap();
        writeln!(out, "        pub const METHOD: super::Method = super::Method {{ name: NAME, signature: SIGNATURE, generic_params: GENERIC_PARAMS, returns: RETURNS, returns_generic: RETURNS_GENERIC, throws: THROWS }};").unwrap();
        writeln!(out, "    }}").unwrap();
        all.push(format!("{modname}::METHOD"));
    }
    writeln!(out, "\n    /// Every method, sorted by name.").unwrap();
    writeln!(out, "    pub const ALL: &[Method] = &[{}];", all.join(", ")).unwrap();
    writeln!(out, "\n    /// Look up by Java method name (first overload).").unwrap();
    writeln!(out, "    pub fn by_name(name: &str) -> Option<&'static Method> {{ ALL.iter().find(|m| m.name == name) }}").unwrap();
    writeln!(out, "}}\n").unwrap();
}

fn gen_callbacks(schema: &Schema, out: &mut String) {
    writeln!(out, "/// `mage.interfaces.callback.ClientCallbackMethod` constants.").unwrap();
    writeln!(out, "pub mod callback_methods {{").unwrap();
    writeln!(out, "    #[derive(Clone, Copy, Debug, PartialEq, Eq)]").unwrap();
    writeln!(out, "    pub struct CallbackMethod {{").unwrap();
    writeln!(out, "        /// Enum constant name.").unwrap();
    writeln!(out, "        pub name: &'static str,").unwrap();
    writeln!(out, "        /// `ClientCallbackType` constant name.").unwrap();
    writeln!(out, "        pub callback_type: &'static str,").unwrap();
    writeln!(out, "        /// The constant's `code` string.").unwrap();
    writeln!(out, "        pub code: &'static str,").unwrap();
    writeln!(out, "        /// Payload class of `ClientCallback.data` (curated from the Java client), if known.").unwrap();
    writeln!(out, "        pub data_class: Option<&'static str>,").unwrap();
    writeln!(out, "    }}\n").unwrap();
    let mut all = vec![];
    for c in &schema.callback_methods {
        let dc = match &c.data_class {
            Some(d) => format!("Some({})", lit(d)),
            None => "None".into(),
        };
        writeln!(
            out,
            "    pub const {}: CallbackMethod = CallbackMethod {{ name: {}, callback_type: {}, code: {}, data_class: {} }};",
            c.name,
            lit(&c.name),
            lit(c.type_.as_deref().unwrap_or("")),
            lit(c.code.as_deref().unwrap_or("")),
            dc
        )
        .unwrap();
        all.push(c.name.clone());
    }
    writeln!(out, "\n    /// All constants in ordinal order.").unwrap();
    writeln!(out, "    pub const ALL: &[CallbackMethod] = &[{}];", all.join(", ")).unwrap();
    writeln!(out, "\n    pub fn by_name(name: &str) -> Option<&'static CallbackMethod> {{ ALL.iter().find(|m| m.name == name) }}").unwrap();
    writeln!(out, "}}").unwrap();
}
