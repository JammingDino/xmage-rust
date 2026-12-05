//! The card index: a gzip'd TSV written by `tools/cards-export`.
//!
//! Format (`#xmage-cards v1`):
//! * line 1: `#xmage-cards v1`
//! * line 2: tab-separated column names (columns are looked up by name, so new
//!   columns can be appended without breaking readers)
//! * one line per printing; fields escape `\\`, `\t`, `\n`, `\r` with a backslash.
//!   Booleans are `1` or empty. List fields (types, subtypes, supertypes, manaCost,
//!   rules) are newline-separated inside the field.
//!
//! A plain (non-gzip) file is accepted too.

use flate2::read::GzDecoder;
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;

/// One printing of a card (one row of XMage's CARD table).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CardInfo {
    pub name: String,
    pub set_code: String,
    pub card_number: String,
    /// Java class implementing the card, e.g. `mage.cards.l.LightningBolt`.
    pub class_name: String,
    /// `COMMON`, `UNCOMMON`, `RARE`, `MYTHIC`, `SPECIAL`, `LAND`, `BONUS`.
    pub rarity: String,
    /// Card types, XMage enum names: `CREATURE`, `INSTANT`, `LAND`, ...
    pub types: Vec<String>,
    /// Subtypes as printed: `Human`, `Wizard`, `Forest`, ...
    pub subtypes: Vec<String>,
    /// `BASIC`, `LEGENDARY`, `SNOW`, ...
    pub supertypes: Vec<String>,
    /// Mana symbols in order, e.g. `["{1}", "{R}"]`. Split cards separate halves with `{*}`.
    pub mana_cost: Vec<String>,
    pub mana_value: i32,
    /// `None` for cards without printed power/toughness.
    pub power: Option<String>,
    pub toughness: Option<String>,
    pub starting_loyalty: Option<String>,
    pub starting_defense: Option<String>,
    /// Color letters in WUBRG order, empty for colorless.
    pub colors: String,
    pub frame_color: String,
    pub frame_style: String,
    /// Several arts in the set: the image file name includes the card number.
    pub various_art: bool,
    /// Transforming double-faced card (front side).
    pub double_faced: bool,
    pub second_side_name: Option<String>,
    pub night_card: bool,
    pub meld_card: bool,
    pub melds_to_card_name: Option<String>,
    pub flip_card: bool,
    pub flip_card_name: Option<String>,
    pub split_card: bool,
    pub split_card_fuse: bool,
    pub split_card_aftermath: bool,
    pub split_card_half: bool,
    /// Adventure / omen style card with a spell option.
    pub spell_option_card: bool,
    pub spell_option_card_name: Option<String>,
    /// Modal double-faced card.
    pub modal_double_faced: bool,
    pub modal_second_side_name: Option<String>,
    pub extra_deck_card: bool,
    /// Rules text lines. XMage uses `{this}` for the card's own name and `<br>`/HTML in places.
    pub rules: Vec<String>,
}

impl CardInfo {
    pub fn has_type(&self, t: &str) -> bool {
        self.types.iter().any(|x| x.eq_ignore_ascii_case(t))
    }
    pub fn has_subtype(&self, t: &str) -> bool {
        self.subtypes.iter().any(|x| x.eq_ignore_ascii_case(t))
    }
    pub fn has_supertype(&self, t: &str) -> bool {
        self.supertypes.iter().any(|x| x.eq_ignore_ascii_case(t))
    }
    pub fn is_creature(&self) -> bool {
        self.has_type("CREATURE")
    }
    pub fn is_land(&self) -> bool {
        self.has_type("LAND")
    }
    pub fn is_basic_land(&self) -> bool {
        self.is_land() && self.has_supertype("BASIC")
    }
    /// Mana cost as one string, e.g. `{1}{R}`; split halves joined with ` // `.
    pub fn mana_cost_string(&self) -> String {
        let mut s = String::new();
        for m in &self.mana_cost {
            if m == "{*}" {
                s.push_str(" // ");
            } else {
                s.push_str(m);
            }
        }
        s
    }
    /// Type line, e.g. `Basic Land — Forest`, `Creature — Human Wizard`.
    pub fn type_line(&self) -> String {
        fn title(s: &str) -> String {
            let lower = s.to_lowercase().replace('_', " ");
            let mut c = lower.chars();
            match c.next() {
                Some(f) => f.to_uppercase().chain(c).collect(),
                None => String::new(),
            }
        }
        let mut parts: Vec<String> = self.supertypes.iter().map(|s| title(s)).collect();
        parts.extend(self.types.iter().map(|s| title(s)));
        parts.dedup();
        let mut line = parts.join(" ");
        if !self.subtypes.is_empty() {
            line.push_str(" \u{2014} ");
            line.push_str(&self.subtypes.join(" "));
        }
        line
    }
    /// Names of the other faces/halves (back face, flip side, adventure, split halves).
    pub fn face_names(&self) -> Vec<&str> {
        let mut v: Vec<&str> = Vec::new();
        for o in [
            &self.second_side_name,
            &self.flip_card_name,
            &self.spell_option_card_name,
            &self.modal_second_side_name,
        ] {
            if let Some(n) = o {
                v.push(n);
            }
        }
        if self.name.contains(" // ") {
            v.extend(self.name.split(" // "));
        }
        v
    }
}

/// All card printings, indexed by name and by (set, number).
#[derive(Debug, Default)]
pub struct CardDb {
    cards: Vec<CardInfo>,
    by_name: HashMap<String, Vec<usize>>,
    by_face: HashMap<String, Vec<usize>>,
    by_set_number: HashMap<(String, String), usize>,
}

fn unescape(s: &str) -> String {
    if !s.contains('\\') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some(o) => out.push(o),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn list(s: String) -> Vec<String> {
    if s.is_empty() {
        Vec::new()
    } else {
        s.split('\n').map(str::to_string).collect()
    }
}

fn opt(s: String) -> Option<String> {
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn bad(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

impl CardDb {
    /// Load an index written by `xmage-sync cards` (gzip'd or plain).
    pub fn load(path: impl AsRef<Path>) -> io::Result<CardDb> {
        let path = path.as_ref();
        let mut f = BufReader::new(std::fs::File::open(path)?);
        let gz = f.fill_buf()?.starts_with(&[0x1f, 0x8b]);
        let r: Box<dyn Read> = if gz { Box::new(GzDecoder::new(f)) } else { Box::new(f) };
        Self::from_reader(r).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))
    }

    /// Parse an (uncompressed) index.
    pub fn from_reader(r: impl Read) -> io::Result<CardDb> {
        let mut lines = BufReader::with_capacity(1 << 16, r).lines();
        let magic = lines.next().transpose()?.unwrap_or_default();
        if !magic.starts_with("#xmage-cards v1") {
            return Err(bad(format!("not a card index (header {magic:?})")));
        }
        let header = lines.next().transpose()?.ok_or_else(|| bad("missing column header".into()))?;
        let cols: HashMap<&str, usize> = header.split('\t').enumerate().map(|(i, c)| (c, i)).collect();
        let col = |n: &str| cols.get(n).copied();
        let need = |n: &str| col(n).ok_or_else(|| bad(format!("index has no `{n}` column")));
        let (c_name, c_set, c_num) = (need("name")?, need("setCode")?, need("cardNumber")?);
        let idx: Vec<Option<usize>> = [
            "className", "rarity", "types", "subtypes", "supertypes", "manaCost", "manaValue", "power",
            "toughness", "startingLoyalty", "startingDefense", "colors", "frameColor", "frameStyle",
            "variousArt", "doubleFaced", "secondSideName", "nightCard", "meldCard", "meldsToCardName",
            "flipCard", "flipCardName", "splitCard", "splitCardFuse", "splitCardAftermath", "splitCardHalf",
            "spellOptionCard", "spellOptionCardName", "modalDoubleFaced", "modalSecondSideName",
            "extraDeckCard", "rules",
        ]
        .iter()
        .map(|n| col(n))
        .collect();

        let mut db = CardDb::default();
        for (lineno, line) in lines.enumerate() {
            let line = line?;
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let fields: Vec<&str> = line.split('\t').collect();
            let get = |i: usize| fields.get(i).map(|s| unescape(s)).unwrap_or_default();
            let g = |k: usize| idx[k].map(get).unwrap_or_default();
            let b = |k: usize| !g(k).is_empty();
            if fields.len() <= c_num.max(c_set).max(c_name) {
                return Err(bad(format!("line {}: too few fields", lineno + 3)));
            }
            let mut c = CardInfo {
                name: get(c_name),
                set_code: get(c_set),
                card_number: get(c_num),
                class_name: g(0),
                rarity: g(1),
                types: list(g(2)),
                subtypes: list(g(3)),
                supertypes: list(g(4)),
                mana_cost: list(g(5)),
                mana_value: g(6).parse().unwrap_or(0),
                power: opt(g(7)),
                toughness: opt(g(8)),
                starting_loyalty: opt(g(9)),
                starting_defense: opt(g(10)),
                colors: g(11),
                frame_color: g(12),
                frame_style: g(13),
                various_art: b(14),
                double_faced: b(15),
                second_side_name: opt(g(16)),
                night_card: b(17),
                meld_card: b(18),
                melds_to_card_name: opt(g(19)),
                flip_card: b(20),
                flip_card_name: opt(g(21)),
                split_card: b(22),
                split_card_fuse: b(23),
                split_card_aftermath: b(24),
                split_card_half: b(25),
                spell_option_card: b(26),
                spell_option_card_name: opt(g(27)),
                modal_double_faced: b(28),
                modal_second_side_name: opt(g(29)),
                extra_deck_card: b(30),
                rules: list(g(31)),
            };
            // XMage stores "0" P/T for every non-creature; only keep it where it is printed.
            let has_pt = c.is_creature() || c.has_subtype("Vehicle") || c.has_subtype("Spacecraft");
            if !has_pt {
                if c.power.as_deref() == Some("0") {
                    c.power = None;
                }
                if c.toughness.as_deref() == Some("0") {
                    c.toughness = None;
                }
            }
            db.push(c);
        }
        Ok(db)
    }

    fn push(&mut self, c: CardInfo) {
        let i = self.cards.len();
        self.by_name.entry(c.name.to_lowercase()).or_default().push(i);
        for f in c.face_names() {
            self.by_face.entry(f.to_lowercase()).or_default().push(i);
        }
        self.by_set_number
            .entry((c.set_code.to_uppercase(), c.card_number.to_lowercase()))
            .or_insert(i);
        self.cards.push(c);
    }

    /// Number of printings.
    pub fn len(&self) -> usize {
        self.cards.len()
    }
    pub fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }
    /// All printings, ordered by set code, name, card number.
    pub fn cards(&self) -> &[CardInfo] {
        &self.cards
    }

    /// Every printing with this exact card name (case-insensitive), e.g. `"fire // ice"`.
    pub fn by_name(&self, name: &str) -> Vec<&CardInfo> {
        self.by_name
            .get(&name.to_lowercase())
            .map(|v| v.iter().map(|&i| &self.cards[i]).collect())
            .unwrap_or_default()
    }

    /// One printing for a name (case-insensitive). Falls back to face names, so
    /// `"Insectile Aberration"` finds Delver of Secrets and `"Fire"` finds Fire // Ice.
    pub fn find(&self, name: &str) -> Option<&CardInfo> {
        let key = name.to_lowercase();
        self.by_name.get(&key).or_else(|| self.by_face.get(&key)).and_then(|v| v.first()).map(|&i| &self.cards[i])
    }

    /// The printing with this set code and collector number (both case-insensitive).
    pub fn by_set_number(&self, set: &str, number: &str) -> Option<&CardInfo> {
        self.by_set_number.get(&(set.to_uppercase(), number.to_lowercase())).map(|&i| &self.cards[i])
    }

    /// Every distinct card name (one per card, not per printing).
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.by_name.values().map(|v| self.cards[v[0]].name.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "#xmage-cards v1\n\
name\tsetCode\tcardNumber\tclassName\ttypes\tsubtypes\tmanaCost\tpower\ttoughness\tvariousArt\tsecondSideName\trules\n\
Lightning Bolt\tM10\t146\tmage.cards.l.LightningBolt\tINSTANT\t\t{R}\t0\t0\t\t\t{this} deals 3 damage to any target.\n\
Delver of Secrets\tISD\t51\tmage.cards.d.DelverOfSecrets\tCREATURE\tHuman\\nWizard\t{U}\t1\t1\t\tInsectile Aberration\tline one\\nline\\ttwo\n";

    #[test]
    fn parses_sample() {
        let db = CardDb::from_reader(SAMPLE.as_bytes()).unwrap();
        assert_eq!(db.len(), 2);
        let bolt = db.find("lightning BOLT").unwrap();
        assert_eq!(bolt.mana_cost_string(), "{R}");
        assert_eq!(bolt.power, None);
        let d = db.by_set_number("isd", "51").unwrap();
        assert_eq!(d.subtypes, ["Human", "Wizard"]);
        assert_eq!(d.rules, ["line one", "line\ttwo"]);
        assert_eq!(d.power.as_deref(), Some("1"));
        assert_eq!(db.find("insectile aberration").unwrap().name, "Delver of Secrets");
        assert_eq!(d.type_line(), "Creature \u{2014} Human Wizard");
    }
}
