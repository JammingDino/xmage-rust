//! Small building blocks shared by the connect, account and settings screens.

use gpui::{anchored, canvas, deferred, div, fill, point, prelude::*, px, size, AnyElement, Bounds, Div, ElementId, FontWeight, ScrollHandle, SharedString, Stateful};

use crate::theme;

/// `inner` as a vertical scroll area with a thin scrollbar thumb, so it looks
/// scrollable before anyone tries. Keep `handle` in the view. Size the result
/// (e.g. `.flex_1().min_h_0()`); `inner` fills it.
pub fn scroll_area(id: impl Into<ElementId>, handle: &ScrollHandle, inner: Div) -> Div {
    let h = handle.clone();
    // Painted after the content, so it reads this frame's offset; no hitbox, so clicks pass through.
    // ponytail: indicator only, no thumb dragging; add it if people reach for it.
    let bar = canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let max = h.max_offset().height;
            if max <= px(0.) {
                return;
            }
            let view = b.size.height;
            let thumb = (view * (view / (view + max))).max(px(24.));
            let t = (-h.offset().y / max).clamp(0., 1.);
            let top = b.top() + (view - thumb) * t;
            window.paint_quad(fill(Bounds::new(point(b.right() - px(6.), top), size(px(4.), thumb)), theme::faint()).corner_radii(px(2.)));
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    div().relative().child(inner.id(id).size_full().overflow_y_scroll().track_scroll(handle)).child(bar)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Btn {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

/// A clickable button; attach `.on_click(...)`. Disabled buttons look muted and
/// the caller should not attach a handler.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, kind: Btn, enabled: bool) -> Stateful<Div> {
    let d = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .px_3()
        .py(px(6.))
        .rounded_md()
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .child(label.into());
    if !enabled {
        return d.bg(theme::panel_alt()).text_color(theme::faint()).border_1().border_color(theme::border());
    }
    let d = d.cursor_pointer();
    match kind {
        Btn::Primary => d.bg(theme::accent()).text_color(theme::on_accent()).hover(|s| s.bg(theme::accent_hover())),
        Btn::Secondary => d.bg(theme::panel_alt()).text_color(theme::text()).border_1().border_color(theme::border()).hover(|s| s.bg(theme::row_hover())),
        Btn::Ghost => d.text_color(theme::muted()).hover(|s| s.bg(theme::row_hover()).text_color(theme::text())),
        Btn::Danger => d.text_color(theme::error()).border_1().border_color(theme::border()).hover(|s| s.bg(theme::row_hover()).border_color(theme::error())),
    }
}

/// A checkbox row; attach `.on_click(...)` to toggle.
pub fn checkbox(id: impl Into<ElementId>, label: impl Into<SharedString>, checked: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .text_sm()
        .text_color(theme::text())
        .child(
            div()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .border_1()
                .border_color(if checked { theme::accent() } else { theme::border() })
                .bg(if checked { theme::accent() } else { theme::field() })
                .text_xs()
                .text_color(theme::on_accent())
                .when(checked, |d| d.child("✓")),
        )
        .child(label.into())
}

/// One option of a segmented control; attach `.on_click(...)`.
pub fn segment(id: impl Into<ElementId>, label: impl Into<SharedString>, selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py(px(5.))
        .rounded_md()
        .text_sm()
        .cursor_pointer()
        .when(selected, |d| d.bg(theme::accent()).text_color(theme::on_accent()).font_weight(FontWeight::SEMIBOLD))
        .when(!selected, |d| d.text_color(theme::muted()).hover(|s| s.bg(theme::row_hover()).text_color(theme::text())))
        .child(label.into())
}

/// A row of [`segment`]s.
pub fn segmented() -> Div {
    div().flex().flex_row().gap_1().p_1().rounded_lg().bg(theme::field()).border_1().border_color(theme::border())
}

/// The closed face of a select box; attach `.on_click(...)` to open it and put
/// [`select_menu`] right after it in a column while open.
pub fn select_button(id: impl Into<ElementId>, text: impl Into<SharedString>, open: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .px_3()
        .py(px(6.))
        .rounded_md()
        .bg(theme::field())
        .border_1()
        .border_color(if open { theme::accent() } else { theme::border() })
        .text_sm()
        .text_color(theme::text())
        .cursor_pointer()
        .hover(|s| s.border_color(theme::accent()))
        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(text.into()))
        .child(div().flex_none().text_xs().text_color(theme::muted()).child(if open { "▲" } else { "▼" }))
}

/// The open list of a select box, floating over everything below its anchor.
/// `menu` is the list container (give it `.on_mouse_down_out(...)` to close).
pub fn select_menu(menu: Stateful<Div>, width: f32, items: Vec<AnyElement>) -> impl IntoElement {
    deferred(
        anchored().snap_to_window_with_margin(px(8.)).child(
            menu.occlude()
                .mt_1()
                .w(px(width))
                .max_h(crate::game::view::tp(320.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .p_1()
                .rounded_md()
                .bg(theme::panel())
                .border_1()
                .border_color(theme::border())
                .shadow_lg()
                .children(items),
        ),
    )
    .with_priority(1)
}

/// One option in a [`select_menu`]; attach `.on_click(...)`.
pub fn select_item(id: impl Into<ElementId>, label: impl Into<SharedString>, selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py(px(5.))
        .rounded_md()
        .text_sm()
        .cursor_pointer()
        .text_color(theme::text())
        .when(selected, |d| d.bg(theme::row_hover()).font_weight(FontWeight::SEMIBOLD))
        .when(!selected, |d| d.hover(|s| s.bg(theme::panel_alt())))
        .child(label.into())
}

/// `−  value  +`; the buttons are returned unwired as (minus, plus) ids so the
/// caller attaches handlers: `stepper("wins", 2, |m| m.on_click(..), |p| p.on_click(..))`.
pub fn stepper(
    id: &'static str,
    value: impl Into<SharedString>,
    can_down: bool,
    can_up: bool,
    down: impl FnOnce(Stateful<Div>) -> Stateful<Div>,
    up: impl FnOnce(Stateful<Div>) -> Stateful<Div>,
) -> Div {
    let minus = button((id, 0usize), "−", Btn::Secondary, can_down);
    let plus = button((id, 1usize), "+", Btn::Secondary, can_up);
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap_1()
        .child(if can_down { down(minus) } else { minus })
        .child(div().min_w(px(36.)).flex().justify_center().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(value.into()))
        .child(if can_up { up(plus) } else { plus })
}

/// A small padlock drawn from boxes (no icon font needed).
pub fn lock_icon() -> Div {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .items_center()
        .w(px(10.))
        .child(div().w(px(6.)).h(px(5.)).border_1().border_b_0().rounded_t(px(3.)).border_color(theme::warn()))
        .child(div().w(px(10.)).h(px(7.)).rounded(px(1.5)).bg(theme::warn()))
}

/// Caption above a control.
pub fn label(text: impl Into<SharedString>) -> Div {
    div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme::muted()).child(text.into())
}

/// Caption + control.
pub fn field(caption: impl Into<SharedString>, control: impl IntoElement) -> Div {
    div().flex().flex_col().gap_1().child(label(caption)).child(control)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Info,
    Good,
    Error,
}

/// Inline status / error box.
pub fn notice(tone: Tone, text: impl Into<SharedString>) -> Div {
    let (bg, border, fg) = match tone {
        Tone::Error => (gpui::rgba(0xf8717122), gpui::rgba(0xf8717166), theme::error()),
        Tone::Good => (gpui::rgba(0x4ade8022), gpui::rgba(0x4ade8066), theme::good()),
        Tone::Info => (gpui::rgba(0x7c6cf622), gpui::rgba(0x7c6cf666), theme::text()),
    };
    div().px_3().py_2().rounded_md().bg(bg).border_1().border_color(border).text_sm().text_color(fg).child(text.into())
}

/// Full-window dimmed layer that swallows clicks, with `card` centred on it.
pub fn modal(card: impl IntoElement) -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(gpui::rgba(0x0000_0099))
        .occlude()
        .child(card)
}

/// The panel a dialog sits in.
pub fn card() -> Div {
    div().flex().flex_col().gap_4().p_6().rounded_xl().bg(theme::panel()).border_1().border_color(theme::border()).shadow_lg()
}

/// Dialog title + subtitle.
pub fn title(text: impl Into<SharedString>, sub: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_xl().font_weight(FontWeight::BOLD).text_color(theme::text()).child(text.into()))
        .child(div().text_sm().text_color(theme::muted()).child(sub.into()))
}
