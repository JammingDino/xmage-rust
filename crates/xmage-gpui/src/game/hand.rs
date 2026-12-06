//! Your hand: the flat row (default) or the opt-in Arena fan
//! (`rust/design/arena-hand.md`).

use std::collections::HashSet;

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

    /// The Arena fan: overlapping cards on an arc, ~60% showing at rest. The
    /// hovered card lifts, grows ×1.35 and is drawn over the rest; its
    /// neighbours step aside. Hover belongs to each card's visible slice, so
    /// the lifted card never steals it. Click plays; so does dragging a card up.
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
        let hover_i = hover.and_then(|h| faces.iter().position(|f| f.id == h));

        // Where each card sits (relative to the fan's left edge), neighbours
        // of the hovered card pushed aside by 12 px.
        let x_of = |i: usize| {
            let base = i as f32 * step;
            match hover_i {
                Some(h) if i < h => base - 12.,
                Some(h) if i > h => base + 12.,
                _ => base,
            }
        };
        let top_of = |i: usize| 8. + fan_drop(i as f32 - mid);

        let mut layer: Vec<AnyElement> = Vec::new();
        for (i, f) in faces.iter().enumerate() {
            if Some(i) == hover_i || Some(f.id) == dragging {
                continue;
            }
            let mark = if watching { Mark::None } else { self.mark_of(f.id, clickable) };
            layer.push(div().absolute().left(px(x_of(i))).top(px(top_of(i))).child(self.card_visual(f, cw, ch, Size::Fan, mark)).into_any_element());
        }
        for b in 0..backs {
            let i = faces.len() + b;
            layer.push(div().absolute().left(px(x_of(i))).top(px(top_of(i))).child(Self::back_card(cw, ch)).into_any_element());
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
        // The lifted card, drawn last and without listeners.
        if let Some(i) = hover_i {
            let f = &faces[i];
            let (lw, lh) = (cw * 1.35, ch * 1.35);
            let left = x_of(i) - (lw - cw) / 2.;
            let top = 8. - ch * 0.4 - (lh - ch);
            let mark = self.mark_of(f.id, clickable);
            layer.push(div().absolute().left(px(left)).top(px(top)).child(self.card_visual(f, lw, lh, Size::Fan, mark)).into_any_element());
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
}

#[cfg(test)]
mod tests {
    use super::fan_step;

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
