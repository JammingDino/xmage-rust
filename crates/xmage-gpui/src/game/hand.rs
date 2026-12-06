//! Your hand: the flat row (default) or the opt-in Arena fan
//! (`rust/design/arena-hand.md`).

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use gpui::{div, prelude::*, px, AnyElement, Context, FontWeight, MouseButton, MouseDownEvent, SharedString, Window};
use uuid::Uuid;

use super::{Face, GameScreen, HandDrag, Mark, Size};
use crate::theme;

/// Fan geometry for `n` cards `cw` wide in `avail` pixels: the step between
/// card left edges (never under 28 px of visible card).
pub(super) fn fan_step(n: usize, cw: f32, avail: f32) -> f32 {
    if n <= 1 {
        return cw;
    }
    (cw * 0.85).min((avail - cw) / (n - 1) as f32).max(28.)
}

/// How far below the arc's top a card at offset `k` from the centre sits.
fn fan_drop(k: f32) -> f32 {
    k.abs() * 5.
}

impl GameScreen {
    /// Cards to show and whether they are backs (watchers without the hand).
    fn hand_faces(&self) -> (Vec<Face>, usize) {
        let st = &self.model.state;
        let cards: Vec<Face> = st.hand().into_iter().map(Face::card).collect();
        let backs = if cards.is_empty() && self.model.is_watching() { st.me().map(|p| p.hand_count.max(0) as usize).unwrap_or(0) } else { 0 };
        (cards, backs)
    }

    pub(super) fn hand_flat(&self, clickable: &HashSet<Uuid>, cx: &mut Context<Self>) -> AnyElement {
        let (faces, backs) = self.hand_faces();
        let n = faces.len() + backs;
        let (w, h) = Size::Hand.dims();
        let watching = self.model.is_watching();
        let cards: Vec<AnyElement> = faces
            .into_iter()
            .map(|f| {
                let mark = if watching { Mark::None } else { self.mark_of(f.id, clickable) };
                self.card_face(f, Size::Hand, mark, cx)
            })
            .chain((0..backs).map(|_| Self::back_card(w, h).into_any_element()))
            .collect();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .bg(theme::panel())
            .border_t_1()
            .border_color(theme::border())
            .child(div().w(super::tp(56.)).flex_none().text_size(super::tp(9.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::faint()).child(format!("HAND {n}")))
            .child(
                div()
                    .id("hand-row")
                    .flex_1()
                    .min_w_0()
                    .h(px(h + 6.))
                    .overflow_x_scroll()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .when(n == 0, |d| d.child(div().text_xs().text_color(theme::faint()).child("No cards in hand.")))
                    .children(cards),
            )
            .into_any_element()
    }

    /// The Arena fan: overlapping cards on an arc, ~60% showing at rest, edge
    /// cards a little smaller and shaded as if the hand curved away. The hovered
    /// card lifts, grows ×1.35 and is drawn over the rest; its neighbours step
    /// aside. Every move eases (see [`FanAnim`]): new cards slide in from the
    /// right, played ones float up and fade. Hover belongs to each card's visible
    /// slice, so the lifted card never steals it. Click plays; so does dragging a card up.
    pub(super) fn hand_fan(&self, clickable: &HashSet<Uuid>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (faces, backs) = self.hand_faces();
        let n = faces.len() + backs;
        let watching = self.model.is_watching();
        let (cw, ch) = Size::Fan.dims();
        let vw = f32::from(window.viewport_size().width);
        let side = if self.log_collapsed { 0. } else { f32::from(super::tp(300.)) };
        let avail = (vw - side - 340.).max(cw * 2.);
        let step = fan_step(n, cw, avail);
        let total = if n == 0 { 0. } else { cw + step * (n - 1) as f32 };
        let rest = ch * 0.62;
        let height = rest + 16.;
        let mid = (n as f32 - 1.) / 2.;
        let dragging = self.drag.filter(|d| d.active).map(|d| d.id);
        let hover = if watching { None } else { self.fan_hover.filter(|_| dragging.is_none()) };
        // Screenshot hook: `GPUI_FAN_HOVER=N` lifts the Nth card.
        let forced = std::env::var("GPUI_FAN_HOVER").ok().and_then(|n| n.parse::<usize>().ok()).filter(|n| *n < faces.len());
        let hover_i = hover.and_then(|h| faces.iter().position(|f| f.id == h)).or(forced);

        // Where each card wants to be: on the arc, smaller toward the ends, the
        // hovered one lifted and big, its neighbours pushed aside.
        let target = |i: usize| -> Pose {
            let k = i as f32 - mid;
            let base = i as f32 * step
                + match hover_i {
                    Some(h) if i < h => -18.,
                    Some(h) if i > h => 18.,
                    _ => 0.,
                };
            if Some(i) == hover_i {
                let s = 1.35;
                return Pose { x: base - cw * (s - 1.) / 2., y: 8. - ch * 0.4 - ch * (s - 1.), s, a: 1., shade: 0. };
            }
            let s = 1. - (k.abs() * 0.025).min(0.12);
            // The dragged card follows the pointer instead (and fades back in if dropped on the hand).
            let a = if dragging.is_some() && faces.get(i).map(|f| f.id) == dragging { 0. } else { 1. };
            Pose { x: base + cw * (1. - s) / 2., y: 8. + fan_drop(k) + ch * (1. - s), s, a, shade: (k.abs() * 0.05).min(0.25) }
        };
        let targets: Vec<(Face, Pose)> = faces.iter().enumerate().map(|(i, f)| (f.clone(), target(i))).collect();
        let spawn = Pose { x: total + cw * 0.5, y: 8. + ch * 0.5, s: 0.9, a: 0., shade: 0. };
        let (poses, ghosts, moving) = self.fan_anim.borrow_mut().step(&targets, spawn, dragging);
        if moving {
            window.request_animation_frame();
        }

        let mut layer: Vec<AnyElement> = Vec::new();
        // Lifted card last, so it draws over its neighbours.
        let order: Vec<usize> = (0..faces.len()).filter(|i| Some(*i) != hover_i).chain(hover_i).collect();
        for i in order {
            let f = &faces[i];
            let mark = if watching { Mark::None } else { self.mark_of(f.id, clickable) };
            layer.push(self.fan_card(f, poses[i], cw, ch, mark, Some(i) == hover_i));
        }
        for (f, p) in &ghosts {
            layer.push(self.fan_card(f, *p, cw, ch, Mark::None, false));
        }
        for b in 0..backs {
            let i = faces.len() + b;
            let p = target(i);
            layer.push(div().absolute().left(px(p.x)).top(px(p.y)).child(Self::back_card(cw * p.s, ch * p.s)).into_any_element());
        }
        // Hit strips: each card owns the slice up to the next card's left edge.
        if !watching {
            for (i, f) in faces.iter().enumerate() {
                let id = f.id;
                let w = if i + 1 == faces.len() { cw } else { step };
                let pin = f.clone();
                layer.push(
                    div()
                        .id(SharedString::from(format!("fan-{id}")))
                        .absolute()
                        .left(px(i as f32 * step))
                        .top_0()
                        .w(px(w))
                        .h(px(height))
                        .cursor_pointer()
                        .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                            if *on {
                                this.fan_hover = Some(id);
                            } else if this.fan_hover == Some(id) {
                                this.fan_hover = None;
                            }
                            cx.notify();
                        }))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, _| {
                            this.drag = Some(HandDrag { id, start: ev.position, cur: ev.position, active: false });
                        }))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, _, cx| this.toggle_pin(&pin, cx)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            // A drag released back over the hand cancels; anything else is a click.
                            if this.drag.is_some_and(|d| d.active) {
                                return;
                            }
                            this.drag = None;
                            this.click(id, cx);
                        }))
                        .into_any_element(),
                );
            }
        }

        div()
            .relative()
            .w_full()
            .h(px(height))
            .flex()
            .flex_row()
            .justify_center()
            .items_end()
            .child(div().relative().w(px(total)).h(px(height)).children(layer))
            .child(
                div()
                    .mb(px(10.))
                    .ml(px(16.))
                    .px_2()
                    .py(px(2.))
                    .rounded_full()
                    .bg(theme::panel())
                    .border_1()
                    .border_color(theme::border())
                    .text_xs()
                    .text_color(theme::muted())
                    .child(if n == 1 { "1 card".to_string() } else { format!("{n} cards") }),
            )
            .into_any_element()
    }

    /// One fan card at `p`: a dark edge for thickness, a shadow that deepens as it
    /// lifts, a gloss across the top and shading toward the ends of the arc.
    fn fan_card(&self, f: &Face, p: Pose, cw: f32, ch: f32, mark: Mark, lifted: bool) -> AnyElement {
        let (w, h) = (cw * p.s, ch * p.s);
        let lift = ((p.s - 1.) / 0.35).clamp(0., 1.);
        let shadow = gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., 0.45 + 0.2 * lift),
            offset: gpui::point(px(0.), px(4. + 14. * lift)),
            blur_radius: px(8. + 22. * lift),
            spread_radius: px(0.),
        };
        let gloss = gpui::linear_gradient(
            160.,
            gpui::linear_color_stop(gpui::hsla(0., 0., 1., if lifted { 0.22 } else { 0.14 }), 0.),
            gpui::linear_color_stop(gpui::hsla(0., 0., 1., 0.), 0.42),
        );
        div()
            .absolute()
            .left(px(p.x))
            .top(px(p.y))
            .w(px(w))
            .h(px(h))
            .opacity(p.a)
            // Card edge: a sliver of dark card stock below and to the right.
            .child(div().absolute().left(px(1.5)).top(px(2.5)).w(px(w)).h(px(h)).rounded(px(5.)).bg(gpui::rgb(0x07080b)).shadow(vec![shadow]))
            .child(
                self.card_visual(f, w, h, Size::Fan, mark)
                    .child(div().absolute().inset_0().rounded(px(5.)).bg(gloss))
                    .when(p.shade > 0.01, |d| d.child(div().absolute().inset_0().rounded(px(5.)).bg(gpui::hsla(0.62, 0.3, 0.05, p.shade)))),
            )
            .into_any_element()
    }
}

/// Where a fan card is drawn: left edge and top (inside the fan box), size
/// factor, opacity and shading.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pose {
    x: f32,
    y: f32,
    s: f32,
    a: f32,
    shade: f32,
}

impl Pose {
    /// Move `t` (0..1) of the way to `to`; true while still visibly apart.
    fn ease(&mut self, to: Pose, t: f32) -> bool {
        for (a, b) in [(&mut self.x, to.x), (&mut self.y, to.y), (&mut self.s, to.s), (&mut self.a, to.a), (&mut self.shade, to.shade)] {
            *a += (b - *a) * t;
        }
        let apart = (self.x - to.x).abs() > 0.5 || (self.y - to.y).abs() > 0.5 || (self.s - to.s).abs() > 0.003 || (self.a - to.a).abs() > 0.01 || (self.shade - to.shade).abs() > 0.01;
        if !apart {
            *self = to;
        }
        apart
    }
}

/// The fan's motion: each card eases toward where the layout wants it (about
/// 0.2 s to settle). Kept in a `RefCell` because rendering only has `&self`.
#[derive(Default)]
pub(super) struct FanAnim {
    cards: HashMap<Uuid, (Face, Pose)>,
    /// Cards that just left the hand: they float up and fade.
    ghosts: Vec<(Face, Pose)>,
    last: Option<Instant>,
}

impl FanAnim {
    /// Advance to now. Returns each card's pose (same order as `targets`), the
    /// fading ghosts, and whether anything still moves (ask for another frame).
    fn step(&mut self, targets: &[(Face, Pose)], spawn: Pose, dragging: Option<Uuid>) -> (Vec<Pose>, Vec<(Face, Pose)>, bool) {
        let now = Instant::now();
        let dt = self.last.map_or(0., |l| now.duration_since(l).as_secs_f32()).min(0.05);
        self.last = Some(now);
        let t = 1. - (-dt * 16.).exp();
        // Gone from the hand: float up from where it was (not when it was dragged out to play).
        let gone: Vec<Uuid> = self.cards.keys().filter(|id| !targets.iter().any(|(f, _)| f.id == **id)).copied().collect();
        for id in gone {
            if let Some((f, p)) = self.cards.remove(&id) {
                if Some(id) != dragging && p.a > 0.5 {
                    self.ghosts.push((f, p));
                }
            }
        }
        let mut moving = false;
        let poses = targets
            .iter()
            .map(|(f, to)| {
                let (_, p) = self.cards.entry(f.id).or_insert_with(|| (f.clone(), Pose { y: to.y + spawn.y, ..spawn }));
                moving |= p.ease(*to, t);
                *p
            })
            .collect();
        for (_, p) in &mut self.ghosts {
            let to = Pose { y: p.y - 140., a: 0., s: p.s * 1.08, ..*p };
            p.ease(to, t * 0.6);
        }
        self.ghosts.retain(|(_, p)| p.a > 0.03);
        moving |= !self.ghosts.is_empty();
        (poses, self.ghosts.clone(), moving)
    }
}

#[cfg(test)]
mod tests {
    use super::fan_step;

    #[test]
    fn poses_ease_and_settle() {
        let mut p = super::Pose { x: 0., y: 0., s: 1., a: 0., shade: 0. };
        let to = super::Pose { x: 100., y: -20., s: 1.35, a: 1., shade: 0. };
        assert!(p.ease(to, 0.5));
        assert_eq!(p.x, 50.);
        let mut frames = 0;
        while p.ease(to, 0.5) {
            frames += 1;
        }
        assert!(frames < 12, "settles: {frames}");
        assert_eq!(p, to, "snaps exactly once close");
    }

    #[test]
    fn fan_step_overlaps_big_hands_but_keeps_a_name_strip() {
        // Small hand: 85% of a card apart.
        assert_eq!(fan_step(3, 110., 1000.), 110. * 0.85);
        // Big hand compresses to fit.
        assert!((fan_step(10, 110., 600.) - (490. / 9.)).abs() < 1e-3);
        // Never under 28 px.
        assert_eq!(fan_step(30, 110., 300.), 28.);
        assert_eq!(fan_step(1, 110., 300.), 110.);
    }
}
