//! Human-readable diff between two `xmage-wire.json` schema files.

use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::Write;

fn by_name(v: &Value, key: &str) -> BTreeMap<String, Value> {
    v[key]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|c| Some((c["name"].as_str()?.to_string(), c.clone())))
                .collect()
        })
        .unwrap_or_default()
}

fn field_sig(f: &Value) -> String {
    let t = f["generic"].as_str().or(f["sig"].as_str()).unwrap_or("");
    let t = if t.is_empty() { f["code"].as_str().unwrap_or("?") } else { t };
    t.to_string()
}

fn method_sig(m: &Value) -> String {
    let params: Vec<String> = m["params"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|p| p["generic"].as_str().or(p["type"].as_str()).unwrap_or("?").to_string())
                .collect()
        })
        .unwrap_or_default();
    let ret = m["returnsGeneric"].as_str().or(m["returns"].as_str()).unwrap_or("void");
    format!("({}) -> {}", params.join(", "), ret)
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// Returns (summary text, whether anything changed).
pub fn diff(old: &Value, new: &Value) -> (String, bool) {
    let mut out = String::new();
    let mut changed = false;
    let _ = writeln!(
        out,
        "schema: mageVersion {} -> {}, classes {} -> {}",
        old["mageVersion"], new["mageVersion"], old["classCount"], new["classCount"]
    );

    let (oc, nc) = (by_name(old, "classes"), by_name(new, "classes"));
    let added: Vec<_> = nc.keys().filter(|k| !oc.contains_key(*k)).collect();
    let removed: Vec<_> = oc.keys().filter(|k| !nc.contains_key(*k)).collect();
    for k in &added {
        let _ = writeln!(out, "  + class {k} (suid {})", nc[*k]["suid"]);
    }
    for k in &removed {
        let _ = writeln!(out, "  - class {k}");
    }
    changed |= !added.is_empty() || !removed.is_empty();

    let mut suid_changes = 0;
    let mut field_changes = 0;
    for (name, o) in &oc {
        let Some(n) = nc.get(name) else { continue };
        let mut lines = vec![];
        if o["suid"] != n["suid"] {
            suid_changes += 1;
            lines.push(format!("serialVersionUID {} -> {}", o["suid"], n["suid"]));
        }
        if o["super"] != n["super"] {
            lines.push(format!("super {} -> {}", o["super"], n["super"]));
        }
        if o["flags"] != n["flags"] {
            lines.push(format!("flags {} -> {}", o["flags"], n["flags"]));
        }
        let fo: BTreeMap<String, String> =
            o["fields"].as_array().into_iter().flatten().map(|f| (f["name"].as_str().unwrap_or("").into(), field_sig(f))).collect();
        let fnn: BTreeMap<String, String> =
            n["fields"].as_array().into_iter().flatten().map(|f| (f["name"].as_str().unwrap_or("").into(), field_sig(f))).collect();
        for (f, t) in &fnn {
            match fo.get(f) {
                None => lines.push(format!("+ field {f}: {t}")),
                Some(ot) if ot != t => lines.push(format!("~ field {f}: {ot} -> {t}")),
                _ => {}
            }
        }
        for (f, t) in &fo {
            if !fnn.contains_key(f) {
                lines.push(format!("- field {f}: {t}"));
            }
        }
        let (eo, en) = (strs(&o["enumConstants"]), strs(&n["enumConstants"]));
        let ea: Vec<_> = en.iter().filter(|c| !eo.contains(c)).cloned().collect();
        let er: Vec<_> = eo.iter().filter(|c| !en.contains(c)).cloned().collect();
        if !ea.is_empty() {
            lines.push(format!("+ enum constants: {}", ea.join(", ")));
        }
        if !er.is_empty() {
            lines.push(format!("- enum constants: {}", er.join(", ")));
        }
        if ea.is_empty() && er.is_empty() && eo != en {
            lines.push("~ enum constant order changed (ordinals shift!)".into());
        }
        if !lines.is_empty() {
            changed = true;
            field_changes += 1;
            let _ = writeln!(out, "  ~ class {name}");
            for l in lines {
                let _ = writeln!(out, "      {l}");
            }
        }
    }

    // MageServer methods: name may be overloaded, so key on name + signature.
    let methods = |v: &Value| -> BTreeMap<String, Vec<String>> {
        let mut m: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for x in v["mageServer"].as_array().into_iter().flatten() {
            m.entry(x["name"].as_str().unwrap_or("").into()).or_default().push(method_sig(x));
        }
        m
    };
    let (om, nm) = (methods(old), methods(new));
    let mut mchanges = 0;
    for (k, sigs) in &nm {
        match om.get(k) {
            None => {
                for s in sigs {
                    let _ = writeln!(out, "  + method {k}{s}");
                }
                mchanges += 1;
            }
            Some(os) if os != sigs => {
                let _ = writeln!(out, "  ~ method {k}: {} -> {}", os.join(" | "), sigs.join(" | "));
                mchanges += 1;
            }
            _ => {}
        }
    }
    for k in om.keys().filter(|k| !nm.contains_key(*k)) {
        let _ = writeln!(out, "  - method {k}");
        mchanges += 1;
    }

    let cb = |v: &Value| -> BTreeMap<String, String> {
        v["callbackMethods"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| (c["name"].as_str().unwrap_or("").into(), format!("{} {}", c["type"], c["dataClass"])))
            .collect()
    };
    let (ocb, ncb) = (cb(old), cb(new));
    let mut cchanges = 0;
    for (k, v) in &ncb {
        match ocb.get(k) {
            None => {
                let _ = writeln!(out, "  + callback {k} {v}");
                cchanges += 1;
            }
            Some(o) if o != v => {
                let _ = writeln!(out, "  ~ callback {k}: {o} -> {v}");
                cchanges += 1;
            }
            _ => {}
        }
    }
    for k in ocb.keys().filter(|k| !ncb.contains_key(*k)) {
        let _ = writeln!(out, "  - callback {k}");
        cchanges += 1;
    }
    changed |= mchanges + cchanges > 0;

    let _ = writeln!(
        out,
        "summary: {} classes added, {} removed, {} changed ({} serialVersionUID changes), {} MageServer method changes, {} callback changes",
        added.len(),
        removed.len(),
        field_changes,
        suid_changes,
        mchanges,
        cchanges
    );
    (out, changed)
}
