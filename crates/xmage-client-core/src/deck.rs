//! XMage `.dck` deck files -> `DeckCardLists` (what `roomJoinTable` takes).
//!
//! Format, as read by Java's `DckDeckImporter`:
//! ```text
//! NAME:Basic lands
//! 4 [M10:146] Lightning Bolt
//! SB: 2 [M10:146] Lightning Bolt
//! LAYOUT MAIN:(...)        <- client-side layout, ignored here
//! ```
//! The server looks cards up by set code + collector number, so both must be
//! right; the name is informational.

use anyhow::{bail, Context, Result};
use std::path::Path;

pub use xmage_proto::mage::cards::decks::{DeckCardInfo, DeckCardLists};

/// Parse `.dck` text. Unparseable card lines are an error (with line numbers),
/// since the server would silently drop them.
pub fn parse_dck(text: &str) -> Result<DeckCardLists> {
    let mut deck = DeckCardLists::default();
    let mut bad = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") || line.starts_with("LAYOUT") {
            continue;
        }
        if let Some(name) = line.strip_prefix("NAME:") {
            deck.name = name.trim().to_string();
            continue;
        }
        if let Some(author) = line.strip_prefix("AUTHOR:") {
            deck.author = author.trim().to_string();
            continue;
        }
        match parse_card_line(line) {
            Some((side, info)) => {
                let list = if side { &mut deck.sideboard } else { &mut deck.cards };
                list.push(info);
            }
            None => bad.push(format!("line {}: {}", i + 1, line)),
        }
    }
    if !bad.is_empty() {
        bail!("not a .dck card line (expected `N [SET:NUMBER] Name`):\n{}", bad.join("\n"));
    }
    if deck.cards.is_empty() && deck.sideboard.is_empty() {
        bail!("deck has no cards");
    }
    Ok(deck)
}

/// `(SB:)? N [SET:NUM] Name` -> (is_sideboard, card).
fn parse_card_line(line: &str) -> Option<(bool, DeckCardInfo)> {
    let (side, rest) = match line.strip_prefix("SB:") {
        Some(r) => (true, r.trim_start()),
        None => (false, line),
    };
    let open = rest.find('[')?;
    let close = open + rest[open..].find(']')?;
    let count = rest[..open].trim();
    let amount: i32 = if count.is_empty() { 1 } else { count.parse().ok()? };
    let (set, num) = rest[open + 1..close].split_once(':')?;
    let (set, num) = (set.trim(), num.trim());
    if set.is_empty() || num.is_empty() || amount <= 0 {
        return None;
    }
    let name = rest[close + 1..].trim().to_string();
    Some((side, DeckCardInfo { amount, card_name: name, card_number: num.to_string(), set_code: set.to_string() }))
}

pub fn load_dck(path: &Path) -> Result<DeckCardLists> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let mut deck = parse_dck(&text).with_context(|| format!("parsing {}", path.display()))?;
    if deck.name.is_empty() {
        deck.name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    }
    Ok(deck)
}

/// Total cards in the main deck.
pub fn main_count(d: &DeckCardLists) -> i32 {
    d.cards.iter().map(|c| c.amount).sum()
}

/// A 60-card basic-land deck (M10 basics), handy for tests and quick tables.
pub fn basic_lands_dck() -> &'static str {
    "NAME:Basic lands\n12 [M10:230] Plains\n12 [M10:234] Island\n12 [M10:238] Swamp\n12 [M10:242] Mountain\n12 [M10:246] Forest\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_main_sideboard_name_and_skips_layout() {
        let d = parse_dck("NAME:Test\n4 [M10:146] Lightning Bolt\nSB: 2 [M10:146] Lightning Bolt\nLAYOUT MAIN:(1,1)(NONE,false,50)|([M10:146])\n").unwrap();
        assert_eq!(d.name, "Test");
        assert_eq!(d.cards, vec![DeckCardInfo { amount: 4, card_name: "Lightning Bolt".into(), card_number: "146".into(), set_code: "M10".into() }]);
        assert_eq!(d.sideboard.len(), 1);
        assert_eq!(d.sideboard[0].amount, 2);
    }

    #[test]
    fn rejects_garbage_with_line_numbers() {
        let e = parse_dck("4 Lightning Bolt\n").unwrap_err().to_string();
        assert!(e.contains("not a .dck card line"), "{e}");
    }

    #[test]
    fn basic_lands_is_sixty() {
        assert_eq!(main_count(&parse_dck(basic_lands_dck()).unwrap()), 60);
    }
}
