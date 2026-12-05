//! Our own title bar (the window is opened with a transparent system title bar):
//! logo, "XMage", a context subtitle and minimise / maximise / close, coloured
//! by the theme. On Windows the drag strip and the buttons are reported to the
//! OS as caption / min / max / close areas (`WindowControlArea`), so dragging,
//! Aero snap, double-click-to-maximise and the snap layouts flyout all work
//! natively. Elsewhere the buttons call the window directly.
//!
//! The drag strip and the buttons are siblings, never nested: GPUI hit-tests
//! control areas in insertion order, so a button inside the drag strip would
//! be reported as caption.

use gpui::{div, img, prelude::*, px, AnyElement, FontWeight, SharedString, Window, WindowControlArea};

use crate::theme;

pub const HEIGHT: f32 = 32.;

pub fn title_bar(subtitle: impl Into<SharedString>, window: &Window) -> AnyElement {
    let subtitle: SharedString = subtitle.into();
    let maximized = window.is_maximized();
    div()
        .id("titlebar")
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .h(px(HEIGHT))
        .w_full()
        .bg(theme::panel())
        .border_b_1()
        .border_color(theme::border())
        .child(
            div()
                .id("titlebar-drag")
                .flex_1()
                .h_full()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .pl_3()
                .window_control_area(WindowControlArea::Drag)
                .on_mouse_down(gpui::MouseButton::Left, |ev, window, _| {
                    // Non-Windows platforms have no caption hit-testing: move by hand.
                    if !cfg!(target_os = "windows") {
                        if ev.click_count >= 2 {
                            window.zoom_window();
                        } else {
                            window.start_window_move();
                        }
                    }
                })
                .child(img(theme::logo()).size(px(16.)).flex_none())
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child("XMage"))
                .when(!subtitle.is_empty(), |d| {
                    d.child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_xs().text_color(theme::muted()).child(subtitle))
                }),
        )
        .child(control("wc-min", Glyph::Min, WindowControlArea::Min))
        .child(control("wc-max", if maximized { Glyph::Restore } else { Glyph::Max }, WindowControlArea::Max))
        .child(control("wc-close", Glyph::Close, WindowControlArea::Close))
        .into_any_element()
}

#[derive(Clone, Copy, PartialEq)]
enum Glyph {
    Min,
    Max,
    Restore,
    Close,
}

impl Glyph {
    /// Segoe MDL2 Assets (Windows 10+) code points, as Windows' own caption buttons.
    fn mdl2(self) -> &'static str {
        match self {
            Glyph::Min => "\u{e921}",
            Glyph::Max => "\u{e922}",
            Glyph::Restore => "\u{e923}",
            Glyph::Close => "\u{e8bb}",
        }
    }

    fn plain(self) -> &'static str {
        match self {
            Glyph::Min => "—",
            Glyph::Max => "☐",
            Glyph::Restore => "❐",
            Glyph::Close => "✕",
        }
    }
}

fn control(id: &'static str, glyph: Glyph, area: WindowControlArea) -> impl IntoElement {
    let close = glyph == Glyph::Close;
    let d = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(46.))
        .h_full()
        .text_color(theme::muted())
        .window_control_area(area)
        .hover(move |s| if close { s.bg(theme::close_hover()).text_color(gpui::rgb(0xffffff)) } else { s.bg(theme::panel_alt()).text_color(theme::text()) });
    let d = if cfg!(target_os = "windows") {
        d.font_family("Segoe MDL2 Assets").text_size(px(10.)).child(glyph.mdl2())
    } else {
        d.text_size(px(12.)).child(glyph.plain())
    };
    // Windows handles clicks on control areas itself (WM_NCLBUTTONUP).
    d.when(!cfg!(target_os = "windows"), |d| {
        d.on_click(move |_, window, _| match glyph {
            Glyph::Min => window.minimize_window(),
            Glyph::Max | Glyph::Restore => window.zoom_window(),
            Glyph::Close => window.remove_window(),
        })
    })
}
