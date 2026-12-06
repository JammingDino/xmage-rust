//! Combat arrows: each attacker to what it attacks, each blocker to the
//! attacker it blocks. Cards and players record where they were painted
//! ([`spot`]); the [`overlay`], painted after them, draws from those positions.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{canvas, point, px, Bounds, IntoElement, PathBuilder, Pixels, Point, Rgba, Styled, Window};
use uuid::Uuid;
use xmage_client_core::game::CombatGroupView;

/// Where each card or player was painted this frame (window coordinates).
pub type Spots = Rc<RefCell<HashMap<Uuid, Bounds<Pixels>>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    /// Attacker → the player, planeswalker or battle it attacks.
    Attack,
    /// Blocker → the attacker it blocks.
    Block,
}

/// `(from, to, kind)` for every attacker and blocker.
pub fn links(combat: &[CombatGroupView]) -> Vec<(Uuid, Uuid, Link)> {
    let mut out = Vec::new();
    for g in combat {
        let attackers: Vec<Uuid> = g.attackers.as_ref().map(|c| c.entries.keys().copied().collect()).unwrap_or_default();
        out.extend(attackers.iter().map(|&a| (a, g.defender_id, Link::Attack)));
        for &b in g.blockers.as_ref().into_iter().flat_map(|c| c.entries.keys()) {
            out.extend(attackers.iter().map(|&a| (b, a, Link::Block)));
        }
    }
    out
}

/// Whether `id` is attacking or blocking.
pub fn role(combat: &[CombatGroupView], id: Uuid) -> Option<Link> {
    let has = |c: &Option<Box<xmage_client_core::game::CardsView>>| c.as_ref().is_some_and(|c| c.entries.keys().any(|k| *k == id));
    combat.iter().find_map(|g| if has(&g.attackers) { Some(Link::Attack) } else if has(&g.blockers) { Some(Link::Block) } else { None })
}

/// Put inside a `relative()` element: records its bounds under `id` when painted.
pub fn spot(spots: &Spots, id: Uuid) -> impl IntoElement {
    let spots = spots.clone();
    canvas(
        move |b, _, _| {
            spots.borrow_mut().insert(id, b);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The arrows, over everything painted before it.
pub fn overlay(spots: Spots, links: Vec<(Uuid, Uuid, Link)>, attack: Rgba, block: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            let spots = spots.borrow();
            for (from, to, kind) in &links {
                let (Some(a), Some(b)) = (spots.get(from), spots.get(to)) else { continue };
                let colour = if *kind == Link::Attack { attack } else { block };
                arrow(window, edge_point(*a, b.center()), edge_point(*b, a.center()), colour);
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Where the line from `r`'s centre toward `toward` leaves `r`.
fn edge_point(r: Bounds<Pixels>, toward: Point<Pixels>) -> Point<Pixels> {
    let c = r.center();
    let (dx, dy) = (f32::from(toward.x - c.x), f32::from(toward.y - c.y));
    if dx == 0. && dy == 0. {
        return c;
    }
    let (hw, hh) = (f32::from(r.size.width) / 2., f32::from(r.size.height) / 2.);
    let t = (hw / dx.abs()).min(hh / dy.abs()).min(1.);
    point(c.x + px(dx * t), c.y + px(dy * t))
}

fn arrow(window: &mut Window, from: Point<Pixels>, to: Point<Pixels>, colour: Rgba) {
    let (dx, dy) = (f32::from(to.x - from.x), f32::from(to.y - from.y));
    let len = (dx * dx + dy * dy).sqrt();
    let head = 16.;
    if len < head {
        return;
    }
    let (ux, uy) = (dx / len, dy / len);
    let base = point(to.x - px(ux * head), to.y - px(uy * head));
    let mut line = PathBuilder::stroke(px(4.));
    line.move_to(from);
    line.line_to(base);
    if let Ok(p) = line.build() {
        window.paint_path(p, colour);
    }
    let (nx, ny) = (-uy * head * 0.6, ux * head * 0.6);
    let mut tip = PathBuilder::fill();
    tip.move_to(to);
    tip.line_to(point(base.x + px(nx), base.y + px(ny)));
    tip.line_to(point(base.x - px(nx), base.y - px(ny)));
    tip.close();
    if let Ok(p) = tip.build() {
        window.paint_path(p, colour);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;
    use xmage_client_core::game::{CardView, CardsView};

    fn cards(ids: &[Uuid]) -> Option<Box<CardsView>> {
        let mut c = CardsView::default();
        c.entries.0 = ids.iter().map(|&i| (i, CardView::default())).collect();
        Some(Box::new(c))
    }

    #[test]
    fn links_and_roles() {
        let (a, b, d, x) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3), Uuid::from_u128(4));
        let g = CombatGroupView { attackers: cards(&[a]), blockers: cards(&[b]), defender_id: d, ..Default::default() };
        let combat = vec![g];
        assert_eq!(links(&combat), vec![(a, d, Link::Attack), (b, a, Link::Block)]);
        assert_eq!(role(&combat, a), Some(Link::Attack));
        assert_eq!(role(&combat, b), Some(Link::Block));
        assert_eq!(role(&combat, x), None);
    }

    #[test]
    fn edge_points() {
        let r = Bounds::new(point(px(0.), px(0.)), size(px(100.), px(50.)));
        // Straight right: leaves through the right edge, halfway down.
        assert_eq!(edge_point(r, point(px(300.), px(25.))), point(px(100.), px(25.)));
        // Straight up: leaves through the top edge.
        assert_eq!(edge_point(r, point(px(50.), px(-100.))), point(px(50.), px(0.)));
        // A point inside stays put.
        assert_eq!(edge_point(r, point(px(60.), px(30.))), point(px(60.), px(30.)));
    }
}
