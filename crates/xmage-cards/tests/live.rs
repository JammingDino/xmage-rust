//! Tests against the real card index / Java client images. They skip (pass with a
//! message) when the files are not present. Overrides: XMAGE_CARDS_IDX, XMAGE_IMAGES_DIR.

use std::path::PathBuf;
use xmage_cards::{CardDb, ImageStore, DEFAULT_IMAGES_DIR, DEFAULT_INDEX};

/// Directory holding config.toml (walk up from this crate).
fn config_root() -> Option<PathBuf> {
    let mut d = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    loop {
        if d.join("config.toml").is_file() {
            return Some(d);
        }
        if !d.pop() {
            return None;
        }
    }
}

fn index_path() -> Option<PathBuf> {
    let p = std::env::var_os("XMAGE_CARDS_IDX").map(PathBuf::from).or_else(|| config_root().map(|r| r.join(DEFAULT_INDEX)))?;
    if p.is_file() {
        Some(p)
    } else {
        eprintln!("SKIP: no card index at {} (run `xmage-sync cards --db ...`)", p.display());
        None
    }
}

fn images_dir() -> Option<PathBuf> {
    let p = std::env::var_os("XMAGE_IMAGES_DIR")
        .map(PathBuf::from)
        .or_else(|| config_root().map(|r| r.join(DEFAULT_IMAGES_DIR)))?;
    if p.is_dir() {
        Some(p)
    } else {
        eprintln!("SKIP: no images dir at {}", p.display());
        None
    }
}

fn is_jpeg(b: &[u8]) -> bool {
    b.len() > 1000 && b.starts_with(&[0xFF, 0xD8])
}

#[test]
fn resolves_lightning_bolt() {
    let Some(p) = index_path() else { return };
    let t = std::time::Instant::now();
    let db = CardDb::load(&p).unwrap();
    eprintln!("loaded {} printings from {} in {:?}", db.len(), p.display(), t.elapsed());
    assert!(db.len() > 10_000);

    let bolt = db.find("lightning bolt").expect("Lightning Bolt");
    assert_eq!(bolt.name, "Lightning Bolt");
    assert_eq!(bolt.class_name, "mage.cards.l.LightningBolt");
    assert_eq!(bolt.mana_cost_string(), "{R}");
    assert_eq!(bolt.mana_value, 1);
    assert_eq!(bolt.colors, "R");
    assert!(bolt.has_type("INSTANT"));
    assert_eq!(bolt.power, None);
    assert!(bolt.rules.iter().any(|r| r.contains("3 damage")));
    assert!(db.by_name("LIGHTNING BOLT").len() > 10);

    let m10 = db.by_set_number("m10", "146").unwrap();
    assert_eq!(m10.name, "Lightning Bolt");

    let forest = db.by_set_number("M10", "246").unwrap();
    assert_eq!(forest.name, "Forest");
    assert!(forest.is_basic_land());
    assert!(forest.various_art);
    assert_eq!(forest.type_line(), "Basic Land \u{2014} Forest");

    let delver = db.by_set_number("ISD", "51").unwrap();
    assert!(delver.double_faced);
    assert_eq!(delver.second_side_name.as_deref(), Some("Insectile Aberration"));
    assert_eq!((delver.power.as_deref(), delver.toughness.as_deref()), (Some("1"), Some("1")));
    assert_eq!(db.find("Insectile Aberration").unwrap().name, "Delver of Secrets");

    let fi = db.find("fire // ice").unwrap();
    assert!(fi.split_card);
    assert_eq!(fi.mana_cost_string(), "{1}{R} // {1}{U}");
}

#[test]
fn finds_basic_land_images() {
    let Some(dir) = images_dir() else { return };
    let store = ImageStore::new(dir);
    if !store.has_set("M10") && !store.has_set("10E") {
        eprintln!("SKIP: neither M10.zip nor 10E.zip present");
        return;
    }
    let mut found = 0;
    if store.has_set("M10") {
        let b = store.image_bytes("M10", "246", "Forest").expect("M10 Forest 246");
        assert!(is_jpeg(&b));
        // non-various-art card: number is ignored, falls back to <Name>.full.jpg
        assert!(is_jpeg(&store.image_bytes("m10", "146", "Lightning Bolt").expect("M10 Lightning Bolt")));
        found += 1;
    }
    if store.has_set("10E") {
        assert!(is_jpeg(&store.image_bytes("10E", "380", "Forest").expect("10E Forest 380")));
        found += 1;
    }
    assert!(store.image_bytes("M10", "999", "No Such Card").is_none());
    eprintln!("found basic land images in {found} set(s)");
}

#[test]
fn finds_variant_and_token_images() {
    let Some(dir) = images_dir() else { return };
    let store = ImageStore::new(dir);
    if store.has_set("SLD") {
        // "1638*" is stored as "Lightning Bolt.1638star.full.jpg"
        assert!(is_jpeg(&store.image_bytes("SLD", "1638*", "Lightning Bolt").expect("SLD bolt 1638*")));
    }
    if store.has_set("APC") {
        assert!(is_jpeg(&store.image_bytes("APC", "128", "Fire // Ice").expect("APC Fire // Ice")));
    }
    if store.has_set("TOK") {
        assert!(is_jpeg(&store.token_image_bytes("M10", "Wolf Token", 0).expect("M10 Wolf token")));
        assert!(is_jpeg(&store.token_image_bytes("INR", "Zombie", 3).expect("INR Zombie 3 token")));
    }
}
