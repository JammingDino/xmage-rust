//! Game screen layouts (`[table] layout`): **Classic** (rows, the default) and
//! **Arena** (centred), as approved in `rust/design/table-layouts/a-classic.html`
//! and `b-arena.html`. Both show each player's library, graveyard and exile as
//! card piles with counts (click to open the zone), the stack, the pass buttons
//! where `[table] pass_buttons` puts them, and the collapsible log with its
//! unread-chat pill.

use std::collections::HashSet;

use gpui::{div, img, prelude::*, px, AnyElement, Context, FontWeight, MouseButton, MouseMoveEvent, MouseUpEvent, ObjectFit, SharedString, Window};
use uuid::Uuid;
use xmage_client_core::game::{CardView, PermanentView, PlayerView};

use super::super::art::{self, ArtKey};
use super::super::model::{self as gm, Answer, PassKind};
use super::{tp, Face, GameScreen, GameScreenEvent, Mark, PromptParts, Size, Zone, DRAG_PLAY, DRAG_START};
use crate::model::strip_html;
use crate::settings::{HandStyle, PassButtons, TableLayout, TableSettings};
use crate::theme;
use crate::widgets::{self, Btn};

/// The board's edge colour (the mockups' `--felt` radial gradient ends at the
/// window background).
fn felt() -> gpui::Rgba {
    let p = theme::current().palette();
    gpui::rgb(if p.light { theme::mix(p.bg, p.line, 0.3) } else { p.bg })
}

/// The felt's lit centre: GPUI has no radial gradient, so a soft, heavily
/// blurred ellipse behind the board stands in for one. Put it first.
fn felt_glow() -> gpui::Div {
    let p = theme::current().palette();
    let centre = if theme::is_high_contrast() {
        p.bg
    } else if p.light {
        theme::mix(p.panel, 0xffffff, 0.5)
    } else {
        theme::mix(theme::mix(p.bg, p.panel2, 0.75), p.accent, 0.05)
    };
    let c = gpui::rgb(centre);
    div().absolute().inset_0().overflow_hidden().child(
        div()
            .absolute()
            .left(gpui::relative(0.2))
            .top(gpui::relative(0.2))
            .w(gpui::relative(0.6))
            .h(gpui::relative(0.6))
            .rounded_full()
            .bg(c)
            .shadow(vec![gpui::BoxShadow { color: c.into(), offset: gpui::point(px(0.), px(0.)), blur_radius: px(180.), spread_radius: px(60.) }]),
    )
}

impl Render for GameScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.focus_pending) {
            window.focus(&self.focus);
        }
        let t = crate::settings::shared().get().table.clone();
        super::set_card_scales(&t);
        super::UI_SCALE.store(super::window_scale(window.viewport_size()).to_bits(), std::sync::atomic::Ordering::Relaxed);
        // Refilled while this frame paints; the arrows read it afterwards.
        self.spots.borrow_mut().clear();
        let arrows = self.model.state.view.as_ref().map(|v| super::super::combat::links(&v.combat)).unwrap_or_default();
        let clickable: HashSet<Uuid> = self.model.state.clickable().into_iter().collect();
        let body = match t.layout {
            TableLayout::Classic => self.classic(&t, &clickable, window, cx),
            TableLayout::Arena => self.arena(&t, &clickable, window, cx),
        };
        div()
            .id("game-screen")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_move(cx.listener(Self::on_drag_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_drag_up))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg())
            .text_color(theme::text())
            .child(self.top_bar(cx))
            .children(self.result_banner(cx))
            .child(body)
            .when(!arrows.is_empty(), |d| d.child(super::super::combat::overlay(self.spots.clone(), arrows, theme::error(), theme::accent())))
            .children(self.dragged_card())
            .children(self.zone_modal(&clickable, cx))
            .children(self.trigger_modal(cx))
            .children(self.request_modal(cx))
    }
}

impl GameScreen {
    // -----------------------------------------------------------------------
    // Shared pieces

    fn turn_text(&self) -> String {
        if self.model.state.view.is_some() {
            self.model.state.turn_label()
        } else {
            "Waiting for the game…".into()
        }
    }

    pub(super) fn top_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let watching = self.model.is_watching();
        let priority = self.model.state.view.as_ref().map(|v| v.priority_player_name.clone()).unwrap_or_default();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .px_3()
            .py(px(6.))
            .bg(theme::panel())
            .border_b_1()
            .border_color(theme::border())
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(self.turn_text()))
            .when(!priority.is_empty(), |d| d.child(div().text_xs().text_color(theme::muted()).child(format!("Priority: {priority}"))))
            .child(div().flex_1())
            .when(watching, |d| d.child(Self::badge("WATCHING".into(), theme::warn())).child(self.perspective_switcher(cx)))
            .child(widgets::button("game-settings", "Settings", Btn::Ghost, true).on_click(cx.listener(|_, _, _, cx| cx.emit(GameScreenEvent::OpenSettings))))
            .when(watching, |d| d.child(widgets::button("stop-watching", "Stop watching", Btn::Danger, true).on_click(cx.listener(|this, _, _, cx| this.stop_watching(cx)))))
            .when(!watching && !self.model.is_over(), |d| d.child(widgets::button("concede", "Concede…", Btn::Danger, true).on_click(cx.listener(|this, _, _, cx| this.concede(cx)))))
            .when(!watching && self.model.is_over(), |d| d.child(widgets::button("back-top", "Back to lobby", Btn::Primary, true).on_click(cx.listener(|this, _, _, cx| this.back(cx)))))
    }

    /// The steps of a turn, the current one highlighted (accent on your turn).
    fn phase_steps(&self, vertical: bool) -> impl IntoElement {
        let current = self.model.state.view.as_ref().and_then(|v| v.step.clone());
        let at = current.as_ref().and_then(|c| gm::STEPS.iter().position(|(s, _)| s == c));
        let mine = self.model.state.is_my_turn() && !self.model.is_watching();
        let items = gm::STEPS.iter().enumerate().map(|(i, (_, label))| {
            let on = Some(i) == at;
            let past = at.is_some_and(|a| i < a);
            if vertical {
                div()
                    .text_xs()
                    .when(on, |d| d.text_color(theme::accent()).font_weight(FontWeight::BOLD))
                    .when(!on, |d| d.text_color(theme::muted()))
                    .when(past, |d| d.opacity(0.55))
                    .child(format!("{} {label}", if on { "●" } else { "○" }))
            } else {
                div()
                    .px(px(7.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .text_xs()
                    .bg(theme::panel_alt())
                    .when(on, |d| d.bg(if mine { theme::accent() } else { theme::warn() }).text_color(theme::on_accent()).font_weight(FontWeight::BOLD))
                    .when(!on, |d| d.text_color(theme::muted()))
                    .when(past, |d| d.opacity(0.55))
                    .child(*label)
            }
        });
        div().flex().gap(px(2.)).map(|d| if vertical { d.flex_col() } else { d.flex_row().flex_wrap().justify_center() }).children(items)
    }

    fn avatar(p: &PlayerView, size: f32) -> gpui::Div {
        let initial = p.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
        div()
            .size(px(size))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(theme::user_colour(&p.name))
            .text_color(gpui::rgb(0x111111))
            .font_weight(FontWeight::BOLD)
            .child(initial)
    }

    fn pool_row(p: &PlayerView) -> impl IntoElement {
        div().flex().flex_row().flex_wrap().gap_1().children(gm::pool(p).into_iter().map(|(m, n)| {
            let (bg, fg) = Self::mana_colour(gm::mana_letter(&m));
            div().px(px(5.)).rounded_full().bg(bg).text_color(fg).text_xs().font_weight(FontWeight::BOLD).child(format!("{}×{n}", gm::mana_letter(&m)))
        }))
    }

    /// Classic: a player's card (avatar, name, big life, counts). Clicking it targets the player.
    fn player_chip(&self, p: &PlayerView, me: bool, clickable: &HashSet<Uuid>, cx: &mut Context<Self>) -> impl IntoElement {
        let id = p.player_id;
        let active = self.model.state.is_active(id);
        let target = clickable.contains(&id);
        let name = if me && !self.model.is_watching() { format!("{} (you)", p.name) } else { p.name.clone() };
        div()
            .id(SharedString::from(format!("chip-{id}")))
            .relative()
            .child(super::super::combat::spot(&self.spots, id))
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded_lg()
            .bg(theme::panel_alt())
            .border_1()
            .border_color(if target || active { theme::accent() } else { theme::border() })
            .when(target, |d| d.border_2().cursor_pointer())
            .on_click(cx.listener(move |this, _, _, cx| this.click(id, cx)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(Self::avatar(p, f32::from(tp(34.))))
                    .child(div().flex_1().min_w_0().flex().flex_col().child(div().text_sm().font_weight(FontWeight::BOLD).overflow_hidden().whitespace_nowrap().text_ellipsis().child(name)).child(
                        div().text_size(tp(10.)).text_color(theme::muted()).child(format!("Hand {} · Library {}", p.hand_count.max(0), p.library_count.max(0))),
                    ))
                    .child(div().text_2xl().font_weight(FontWeight::EXTRA_BOLD).text_color(if p.life <= 5 { theme::error() } else { theme::accent() }).child(p.life.to_string())),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_1()
                    .when(active, |d| d.child(Self::badge("ACTIVE".into(), theme::good())))
                    .when(p.has_priority, |d| d.child(Self::badge("PRIORITY".into(), theme::accent())))
                    .when(p.has_left, |d| d.child(Self::badge("LEFT".into(), theme::error())))
                    .when(p.wins_needed > 1, |d| d.child(Self::badge(format!("Wins {}/{}", p.wins, p.wins_needed), theme::muted())))
                    .child(Self::pool_row(p)),
            )
    }

    /// Arena: avatar ring with the life total on a badge below it.
    fn big_life(&self, p: &PlayerView, clickable: &HashSet<Uuid>, cx: &mut Context<Self>) -> impl IntoElement {
        let id = p.player_id;
        let active = self.model.state.is_active(id);
        let target = clickable.contains(&id);
        div()
            .id(SharedString::from(format!("life-{id}")))
            .flex()
            .flex_col()
            .items_center()
            .flex_none()
            .when(target, |d| d.cursor_pointer())
            .on_click(cx.listener(move |this, _, _, cx| this.click(id, cx)))
            .child(
                div()
                    .size(tp(58.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(theme::panel())
                    .border_3()
                    .border_color(if target || active { theme::accent() } else { theme::border() })
                    .when(active, |d| {
                        d.shadow(vec![gpui::BoxShadow { color: theme::accent().into(), offset: gpui::point(px(0.), px(0.)), blur_radius: px(16.), spread_radius: px(0.) }])
                    })
                    .relative()
                    .child(Self::avatar(p, f32::from(tp(44.))))
                    .child(super::super::combat::spot(&self.spots, id)),
            )
            .child(
                div()
                    .mt(px(-10.))
                    .px(px(10.))
                    .rounded_full()
                    .bg(if p.life <= 5 { theme::error() } else { theme::accent() })
                    .text_color(theme::on_accent())
                    .text_base()
                    .font_weight(FontWeight::EXTRA_BOLD)
                    .child(p.life.to_string()),
            )
            .child(div().pt(px(2.)).flex().flex_row().gap_1().items_center().child(div().text_xs().text_color(theme::muted()).child(p.name.clone())).when(p.has_priority, |d| d.child(Self::badge("PRIORITY".into(), theme::accent()))))
            .child(Self::pool_row(p))
    }

    /// A card back: the image store's, else a plain brown back.
    pub(super) fn back_card(w: f32, h: f32) -> gpui::Div {
        let d = div().flex_none().w(px(w)).h(px(h)).rounded(px(4.)).overflow_hidden().border_1().border_color(gpui::rgb(0x3a2612));
        match art::ready(&ArtKey::Back) {
            Some(a) => d.child(img(a.small).size_full().object_fit(ObjectFit::Cover)),
            None => d.bg(gpui::rgb(0x5a3b1e)).child(div().m(px(4.)).size_full().rounded(px(3.)).border_1().border_color(gpui::rgb(0x8a6236))),
        }
    }

    fn zone_cards<'a>(p: &'a PlayerView, zone: Zone) -> Vec<&'a CardView> {
        let z = match zone {
            Zone::Library => return p.top_card.as_deref().into_iter().collect(),
            Zone::Graveyard => &p.graveyard,
            Zone::Exile => &p.exile,
        };
        z.as_ref().map(|z| z.entries.values().collect()).unwrap_or_default()
    }

    /// Library (backs), graveyard (top card face up) and exile (top card, tinted), with
    /// counts, then the command zone's cards (a castable commander glows like a hand card).
    fn piles(&self, p: &PlayerView, clickable: &HashSet<Uuid>, cx: &mut Context<Self>) -> impl IntoElement {
        let pile = |zone: Zone, label: &'static str, n: usize, top: Option<Face>, cx: &mut Context<Self>| {
            let (w, h) = Size::Tiny.dims();
            let player = p.player_id;
            let depth = n.div_ceil(8).min(4);
            let face: AnyElement = match (zone, &top) {
                (Zone::Library, _) if n > 0 => Self::back_card(w, h).into_any_element(),
                (_, Some(f)) => self.card_visual(f, w, h, Size::Tiny, Mark::None).into_any_element(),
                _ => div().w(px(w)).h(px(h)).rounded(px(4.)).border_1().border_color(theme::border()).into_any_element(),
            };
            div()
                .id(SharedString::from(format!("pile-{player}-{label}")))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.open_zone(player, zone, cx)))
                .child(
                    div()
                        .relative()
                        .w(px(w + depth as f32 * 1.5))
                        .h(px(h + depth as f32 * 1.5))
                        // Thickness: one dark edge per ~8 cards.
                        .children((1..=depth).rev().map(|i| {
                            let o = i as f32 * 1.5;
                            div().absolute().left(px(o)).top(px(o)).w(px(w)).h(px(h)).rounded(px(4.)).bg(gpui::rgba(0x00000088)).border_1().border_color(theme::border())
                        }))
                        .child(div().absolute().left_0().top_0().child(face))
                        .when(zone == Zone::Exile && top.is_some(), |d| d.child(div().absolute().left_0().top_0().w(px(w)).h(px(h)).rounded(px(4.)).bg(gpui::rgba(0x3050ff45))))
                        .child(
                            div().absolute().left_0().top_0().w(px(w)).h(px(h)).flex().items_center().justify_center().child(
                                div().px(px(6.)).rounded_full().bg(gpui::rgba(0x000000c8)).text_color(gpui::rgb(0xffffff)).text_sm().font_weight(FontWeight::EXTRA_BOLD).child(n.to_string()),
                            ),
                        ),
                )
                .child(div().text_size(tp(9.)).text_color(theme::muted()).child(label))
        };
        let grave = Self::zone_cards(p, Zone::Graveyard);
        let exile = Self::zone_cards(p, Zone::Exile);
        let command: Vec<AnyElement> = xmage_client_core::game::command_zone(p)
            .iter()
            .map(|c| {
                let card = self.card_face(Face::card(c), Size::Command, self.mark_of(c.id, clickable), cx);
                div().flex().flex_col().items_center().gap(px(2.)).child(card).child(div().text_size(tp(9.)).text_color(theme::muted()).child("COMMAND")).into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_end()
            .gap_2()
            .child(pile(Zone::Library, "LIBRARY", p.library_count.max(0) as usize, None, cx))
            .child(pile(Zone::Graveyard, "GRAVEYARD", grave.len(), grave.last().map(|c| Face::card(c)), cx))
            .child(pile(Zone::Exile, "EXILE", exile.len(), exile.last().map(|c| Face::card(c)), cx))
            .children(command)
    }

    /// The cards of an opened pile, live (they update with the game).
    fn zone_modal(&self, clickable: &HashSet<Uuid>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (pid, zone) = self.zone?;
        let p = self.model.state.view.as_ref()?.players.iter().find(|p| p.player_id == pid)?;
        let cards = Self::zone_cards(p, zone);
        let (title, note) = match zone {
            Zone::Library => (
                format!("{}'s library — {} cards", p.name, p.library_count.max(0)),
                if cards.is_empty() { "Hidden. A revealed top card would show here." } else { "Top card (revealed)." },
            ),
            Zone::Graveyard => (format!("{}'s graveyard — {} cards", p.name, cards.len()), "Oldest first; the last card is on top."),
            Zone::Exile => (format!("{}'s exile — {} cards", p.name, cards.len()), "Cards exiled by or from this player."),
        };
        let faces: Vec<AnyElement> = cards.iter().map(|c| self.card_face(Face::card(c), Size::Hand, self.mark_of(c.id, clickable), cx)).collect();
        Some(
            widgets::modal(
                widgets::card()
                    .w(px(680.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .child(div().flex_1().child(widgets::title(title, note)))
                            .child(widgets::button("zone-close", "Close", Btn::Secondary, true).on_click(cx.listener(|this, _, _, cx| {
                                this.zone = None;
                                cx.notify();
                            }))),
                    )
                    .child(widgets::scroll_area(
                        "zone-cards",
                        &self.scrolls[3],
                        div()
                            .max_h(px(420.))
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap_2()
                            .when(faces.is_empty(), |d| d.child(div().text_sm().text_color(theme::faint()).child("Empty.")))
                            .children(faces),
                    )),
            )
            .into_any_element(),
        )
    }

    /// The stack, top first (the server sends it in that order).
    fn stack_items(&self, clickable: &HashSet<Uuid>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.model
            .state
            .stack()
            .into_iter()
            .enumerate()
            .map(|(i, c)| {
                let rule = c.rules.first().map(|r| strip_html(r)).unwrap_or_default();
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .p(px(6.))
                    .rounded_lg()
                    .bg(theme::panel_alt())
                    .border_l_2()
                    .border_color(if i == 0 { theme::accent() } else { theme::border() })
                    .child(self.card_face(Face::card(c), Size::Small, self.mark_of(c.id, clickable), cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().text_xs().font_weight(FontWeight::BOLD).child(c.name.clone()))
                            .when(i == 0, |d| d.child(div().text_size(tp(9.)).text_color(theme::accent()).child("TOP — resolves next")))
                            .child(div().text_size(tp(10.)).text_color(theme::muted()).max_h(px(52.)).overflow_hidden().child(rule)),
                    )
                    .into_any_element()
            })
            .collect()
    }

    fn pass_button(&self, k: PassKind, i: usize, pill: bool, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id(("pass", i))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_2()
            .px_2()
            .py(px(4.))
            .when(pill, |d| d.rounded_full().px_3().shadow_md())
            .when(!pill, |d| d.rounded_md())
            .bg(theme::panel_alt())
            .border_1()
            .border_color(theme::border())
            .cursor_pointer()
            .hover(|s| s.bg(theme::row_hover()).border_color(theme::accent()))
            .child(div().text_xs().text_color(theme::text()).child(k.label()))
            .child(div().text_size(tp(9.)).font_weight(FontWeight::BOLD).text_color(theme::accent()).child(k.key()))
            .on_click(cx.listener(move |this, _, _, cx| {
                crate::sound::play(crate::sound::Sound::Skip);
                this.answer(Answer::Pass(k.action()), cx)
            }))
    }

    fn auto_skip_box(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let on = crate::settings::shared().get().table.auto_skip;
        widgets::checkbox("auto-skip", "Auto-skip when I can't act", on).on_click(cx.listener(|this, _, _, cx| this.toggle_auto_skip(cx)))
    }

    /// The big OK / Pass button: the prompt's main button (F2).
    fn ok_button(&self, big: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let label = self.model.state.prompt.as_ref().and_then(|p| {
            let (l, r) = p.buttons();
            gm::ok_answer(p).map(|a| if a == Answer::Bool(true) { l } else { r })
        });
        let enabled = label.is_some();
        div()
            .id("ok-big")
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .when(big, |d| d.min_w(px(150.)).px_6().py_3().text_base())
            .when(!big, |d| d.px_3().py_2().text_sm())
            .font_weight(FontWeight::EXTRA_BOLD)
            .when(enabled, |d| d.bg(theme::accent()).text_color(theme::on_accent()).cursor_pointer().hover(|s| s.bg(theme::accent_hover())).shadow_lg())
            .when(!enabled, |d| d.bg(theme::panel_alt()).text_color(theme::faint()).border_1().border_color(theme::border()))
            .child(label.map(|l| format!("{l}  F2")).unwrap_or_else(|| "Waiting…".into()))
            .when(enabled, |d| d.on_click(cx.listener(|this, _, _, cx| this.ok(cx))))
    }

    /// The pass buttons where `style` puts them; `None` for watchers.
    fn pass_panel(&self, style: PassButtons, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.model.is_watching() {
            return None;
        }
        Some(match style {
            PassButtons::Bottom => {
                let buttons: Vec<AnyElement> = PassKind::ALL.into_iter().enumerate().map(|(i, k)| self.pass_button(k, i, false, cx).into_any_element()).collect();
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_1()
                    .items_center()
                    .children(buttons)
                    .child(div().flex_1())
                    .child(self.auto_skip_box(cx))
                    .child(div().text_xs().text_color(theme::faint()).child("F2 / Enter = OK"))
                    .into_any_element()
            }
            PassButtons::Right => {
                let buttons: Vec<AnyElement> = PassKind::PRIMARY.into_iter().enumerate().map(|(i, k)| self.pass_button(k, i, false, cx).into_any_element()).collect();
                div()
                    .id("pass-strip")
                    .w(tp(150.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_2()
                    .bg(theme::panel())
                    .border_l_1()
                    .border_color(theme::border())
                    .child(widgets::label("PASS"))
                    .children(buttons)
                    .child(self.auto_skip_box(cx))
                    .child(div().flex_1())
                    .child(self.ok_button(false, cx))
                    .into_any_element()
            }
            PassButtons::Floating => {
                let buttons: Vec<AnyElement> = PassKind::PRIMARY.into_iter().enumerate().map(|(i, k)| self.pass_button(k, i, true, cx).into_any_element()).collect();
                div()
                    .absolute()
                    .right(px(16.))
                    .bottom(px(12.))
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap_2()
                    .children(buttons)
                    .child(div().px_2().py_1().rounded_full().bg(theme::panel()).border_1().border_color(theme::border()).child(self.auto_skip_box(cx)))
                    .child(self.ok_button(true, cx))
                    .into_any_element()
            }
        })
    }

    /// Log and table chat, on the right (unless collapsed).
    fn log_side(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(tp(300.))
            .flex_none()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(theme::border())
            .child(self.log_panel(cx))
            .child(
                div()
                    .h(px(220.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .border_t_1()
                    .border_color(theme::border())
                    .child(div().px_3().py_2().text_xs().font_weight(FontWeight::BOLD).text_color(theme::muted()).child("TABLE CHAT"))
                    .child(div().flex_1().min_h_0().child(self.chat.clone())),
            )
    }

    /// Collapsed log: a pill with the unread player-chat count; click to expand.
    fn log_pill(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let n = self.unread();
        div()
            .id("log-pill")
            .absolute()
            .top(px(8.))
            .right(px(12.))
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px_3()
            .py_1()
            .rounded_full()
            .bg(theme::panel())
            .border_1()
            .border_color(if n > 0 { theme::accent() } else { theme::border() })
            .shadow_md()
            .cursor_pointer()
            .text_xs()
            .hover(|s| s.bg(theme::row_hover()))
            .child("💬")
            .child(div().text_color(theme::text()).child("Log & chat"))
            .when(n > 0, |d| d.child(div().px(px(6.)).rounded_full().bg(gpui::rgb(0xef4444)).text_color(gpui::rgb(0xffffff)).font_weight(FontWeight::BOLD).child(n.to_string())))
            .on_click(cx.listener(|this, _, _, cx| this.set_log_collapsed(false, cx)))
    }

    fn players(&self) -> (Option<&PlayerView>, Vec<&PlayerView>) {
        let me = self.model.player_id();
        match self.model.state.view.as_deref() {
            Some(v) => (v.players.iter().find(|p| p.player_id == me), v.players.iter().filter(|p| p.player_id != me).collect()),
            None => (None, vec![]),
        }
    }

    fn perm_cards(&self, list: &[&PermanentView], size: Size, clickable: &HashSet<Uuid>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let st = &self.model.state;
        list.iter()
            .map(|perm| {
                let att = gm::attachments(st, perm).into_iter().map(|a| a.name.clone()).collect();
                self.card_face(Face::perm(perm, att), size, self.mark_of(perm.id, clickable), cx)
            })
            .collect()
    }

    // -----------------------------------------------------------------------
    // Classic: players and piles on the left, rows of permanents, the stack in
    // its own column, log on the right, prompt bar and hand along the bottom.

    fn classic(&self, t: &TableSettings, clickable: &HashSet<Uuid>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (mine, opps) = self.players();
        let opp_side: Vec<AnyElement> =
            opps.iter().map(|p| div().flex().flex_col().gap_2().child(self.player_chip(p, false, clickable, cx)).child(self.piles(p, clickable, cx)).into_any_element()).collect();
        let my_side = mine.map(|p| div().flex().flex_col().gap_2().child(self.piles(p, clickable, cx)).child(self.player_chip(p, true, clickable, cx)));
        let left = div()
            .w(tp(200.))
            .flex_none()
            .flex()
            .flex_col()
            .justify_between()
            .gap_2()
            .p_2()
            .bg(theme::panel())
            .border_r_1()
            .border_color(theme::border())
            .child(widgets::scroll_area("opp-side", &self.scrolls[4], div().flex().flex_col().gap_3().children(opp_side)).flex_shrink().min_h_0())
            .child(div().text_xs().text_color(theme::muted()).text_center().child(self.turn_text()))
            .children(my_side);
        let multi = opps.len() > 1;
        let opp_rows: Vec<AnyElement> = opps
            .iter()
            .map(|p| {
                let rows = self.battlefield_rows(p, false, clickable, cx);
                if !multi {
                    return rows.into_any_element();
                }
                // Several opponents: name each board.
                let active = self.model.state.is_active(p.player_id);
                div()
                    .flex()
                    .flex_col()
                    .border_b_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .pt_1()
                            .text_xs()
                            .child(div().font_weight(FontWeight::BOLD).text_color(if active { theme::accent() } else { theme::text() }).child(p.name.clone()))
                            .child(div().text_color(theme::muted()).child(format!("{} life", p.life)))
                            .when(active, |d| d.child(Self::badge("ACTIVE".into(), theme::good())))
                            .when(p.has_left, |d| d.child(Self::badge("LEFT".into(), theme::error()))),
                    )
                    .child(rows)
                    .into_any_element()
            })
            .collect();
        let my_rows = mine.map(|p| self.battlefield_rows(p, true, clickable, cx));
        let board = div()
            .relative()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .bg(felt())
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, _| window.focus(&this.focus)))
            .child(felt_glow())
            // A spacer, not justify_end: bottom-aligned when it fits, and still scrollable to the top when it doesn't.
            .child(widgets::scroll_area("opp-half", &self.scrolls[0], div().flex().flex_col().child(div().flex_1()).children(opp_rows)).flex_1().min_h_0())
            .child(div().flex().justify_center().px_2().py(px(5.)).bg(theme::panel()).border_y_1().border_color(theme::border()).child(self.phase_steps(false)))
            .child(widgets::scroll_area("my-half", &self.scrolls[1], div().children(my_rows)).flex_1().min_h_0())
            .children(self.preview(cx))
            .when(self.log_collapsed, |d| d.child(self.log_pill(cx)))
            .when(t.pass_buttons == PassButtons::Floating, |d| d.children(self.pass_panel(PassButtons::Floating, cx)));
        let stack = self.stack_items(clickable, cx);
        let stack_n = stack.len();
        let stack_col = widgets::scroll_area(
            "stack-col",
            &self.scrolls[2],
            div()
                .flex()
                .flex_col()
                .gap_2()
                .p_2()
                .child(widgets::label(format!("STACK (TOP FIRST) · {stack_n}")))
                .when(stack_n == 0, |d| d.child(div().text_xs().text_color(theme::faint()).child("Empty")))
                .children(stack),
        )
        .w(tp(220.))
        .flex_none()
        .bg(theme::panel())
        .border_l_1()
        .border_color(theme::border());
        let passes_bottom = (t.pass_buttons == PassButtons::Bottom).then(|| self.pass_panel(PassButtons::Bottom, cx)).flatten();
        let hand = match t.hand {
            HandStyle::Flat => self.hand_flat(clickable, cx),
            HandStyle::Arena => div().bg(theme::panel()).border_t_1().border_color(theme::border()).child(self.hand_fan(clickable, window, cx)).into_any_element(),
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .child(left)
                    .child(board)
                    .when(t.pass_buttons == PassButtons::Right, |d| d.children(self.pass_panel(PassButtons::Right, cx)))
                    .child(stack_col)
                    .when(!self.log_collapsed, |d| d.child(self.log_side(cx))),
            )
            .child(self.prompt_bar(passes_bottom, cx))
            .child(hand)
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Arena: avatars and life in the centre, creatures toward the centre line,
    // lands behind them, other permanents at the side, opponent's hand as card
    // backs, floating stack on the right, phase list on the left, big Pass
    // button bottom-right, log collapsed by default.

    fn arena(&self, t: &TableSettings, clickable: &HashSet<Uuid>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (mine, opps) = self.players();
        let opp = self.arena_opponent(&opps);
        let switcher = (opps.len() > 1).then(|| self.opponent_strip(&opps, opp.map(|p| p.player_id), cx));
        let empty = gm::Battlefield::default();
        let ob = opp.map(gm::battlefield).unwrap_or_default();
        let mb = mine.map(gm::battlefield).unwrap_or(empty);
        let row = |cards: Vec<AnyElement>| div().flex().flex_row().flex_wrap().items_center().justify_center().gap_2().px(tp(150.)).children(cards);

        // Top strip: opponent's hand (backs), avatar + life, piles.
        let backs = opp.map(|p| p.hand_count.max(0) as usize).unwrap_or(0);
        let (bw, bh) = Size::Tiny.dims();
        // Three columns so the avatar stays centred: [backs | life | piles] on
        // top, [prompt | life | piles] at the bottom.
        let side = |right: bool| div().flex_1().min_w_0().flex().flex_row().items_center().px_4().map(|d| if right { d.justify_start() } else { d.justify_end() });
        let top = div()
            .flex()
            .flex_row()
            .items_center()
            .pt_1()
            .child(side(false).child({
                // Overlapping backs in a box of their exact width (negative margins left the row
                // sized wrong, so the backs slid under the avatar).
                let (w, h, step, n) = (bw * 0.8, bh * 0.8, bw * 0.8 - 14., backs.min(12));
                div()
                    .flex_none()
                    .relative()
                    .w(px(if n == 0 { 0. } else { w + step * (n - 1) as f32 }))
                    .h(px(h))
                    .children((0..n).map(|i| div().absolute().top_0().left(px(step * i as f32)).child(Self::back_card(w, h))))
            }))
            .children(opp.map(|p| self.big_life(p, clickable, cx)))
            .child(side(true).children(opp.map(|p| self.piles(p, clickable, cx))));
        let bottom = div()
            .flex()
            .flex_row()
            .items_center()
            .child(side(false).child(self.prompt_line(cx)))
            .children(mine.map(|p| self.big_life(p, clickable, cx)))
            .child(side(true).children(mine.map(|p| self.piles(p, clickable, cx))));

        let opp_lands = row(self.perm_cards(&ob.lands, Size::Land, clickable, cx));
        let opp_crea = row(self.perm_cards(&ob.creatures, Size::Creature, clickable, cx));
        let my_crea = row(self.perm_cards(&mb.creatures, Size::Creature, clickable, cx));
        let my_lands = row(self.perm_cards(&mb.lands, Size::Land, clickable, cx));
        let opp_other = self.perm_cards(&ob.other, Size::Small, clickable, cx);
        let my_other = self.perm_cards(&mb.other, Size::Small, clickable, cx);

        let hand_h = match t.hand {
            HandStyle::Arena => Size::Fan.dims().1 * 0.62 + 16.,
            HandStyle::Flat => Size::Hand.dims().1 + 24.,
        };
        let field = div()
            .id("arena-field")
            .relative()
            .flex_1()
            .min_w_0()
            .bg(felt())
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, _| window.focus(&this.focus)))
            .child(felt_glow())
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .children(switcher)
                    .child(top)
                    .child(div().pt_1().child(opp_lands))
                    .child(div().flex_1().min_h_0().flex().flex_col().justify_end().pb_2().child(opp_crea))
                    .child(div().flex().justify_center().child(div().w(gpui::relative(0.7)).h(px(1.)).bg(theme::border())))
                    .child(div().flex_1().min_h_0().pt_2().child(my_crea))
                    .child(div().pb_1().child(my_lands))
                    .child(bottom)
                    .child(div().h(px(hand_h + 8.)).flex_none()),
            )
            // Other permanents at the side.
            .child(div().absolute().left(px(12.)).top(px(96.)).flex().flex_col().gap_1().when(!opp_other.is_empty(), |d| d.child(widgets::label("OTHER"))).children(opp_other))
            .child(div().absolute().left(px(12.)).bottom(px(hand_h + 110.)).flex().flex_col().gap_1().when(!my_other.is_empty(), |d| d.child(widgets::label("OTHER"))).children(my_other))
            // Phase list on the left, vertically centred.
            .child(div().absolute().left(px(12.)).top_0().bottom_0().flex().flex_col().justify_center().child(self.phase_steps(true)))
            // Floating stack on the right.
            .child({
                let stack = self.stack_items(clickable, cx);
                div()
                    .absolute()
                    .right(px(16.))
                    .top_0()
                    .bottom(px(hand_h))
                    .w(tp(240.))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap_2()
                    .when(!stack.is_empty(), |d| d.child(div().text_xs().font_weight(FontWeight::BOLD).text_color(theme::muted()).child(format!("STACK · {}", stack.len()))))
                    .children(stack)
            })
            .child(div().absolute().left_0().right_0().bottom_0().child(match t.hand {
                HandStyle::Arena => self.hand_fan(clickable, window, cx),
                HandStyle::Flat => self.hand_flat(clickable, cx),
            }))
            .when(t.pass_buttons != PassButtons::Right, |d| d.children(self.pass_panel(PassButtons::Floating, cx)))
            .children(self.preview(cx))
            .when(self.log_collapsed, |d| d.child(self.log_pill(cx)));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_row()
            .child(field)
            .when(t.pass_buttons == PassButtons::Right, |d| d.children(self.pass_panel(PassButtons::Right, cx)))
            .when(!self.log_collapsed, |d| d.child(self.log_side(cx)))
            .into_any_element()
    }

    /// Arena: the opponent whose board is shown. The one picked in the strip,
    /// else whoever's turn it is, else the first.
    fn arena_opponent<'a>(&self, opps: &[&'a PlayerView]) -> Option<&'a PlayerView> {
        let pick = |id: Option<Uuid>| id.and_then(|id| opps.iter().find(|p| p.player_id == id).copied());
        let active = opps.iter().find(|p| self.model.state.is_active(p.player_id)).map(|p| p.player_id);
        pick(self.arena_focus).or_else(|| pick(active)).or_else(|| opps.first().copied())
    }

    /// Arena with several opponents: one chip each (life, turn, priority); click to show that board.
    fn opponent_strip(&self, opps: &[&PlayerView], shown: Option<Uuid>, cx: &mut Context<Self>) -> impl IntoElement {
        let chips: Vec<AnyElement> = opps
            .iter()
            .map(|p| {
                let id = p.player_id;
                let on = shown == Some(id);
                let active = self.model.state.is_active(id);
                div()
                    .id(SharedString::from(format!("opp-chip-{id}")))
                    .relative()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .pl_1()
                    .pr_3()
                    .py(px(3.))
                    .rounded_full()
                    .bg(theme::panel())
                    .border_1()
                    .border_color(if on { theme::accent() } else { theme::border() })
                    .when(on, |d| d.border_2())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::row_hover()))
                    .child(Self::avatar(p, 22.))
                    .child(div().text_xs().font_weight(if on { FontWeight::BOLD } else { FontWeight::NORMAL }).text_color(theme::text()).child(p.name.clone()))
                    .child(div().text_xs().font_weight(FontWeight::BOLD).text_color(if p.life <= 5 { theme::error() } else { theme::accent() }).child(p.life.to_string()))
                    .when(active, |d| d.child(Self::badge("TURN".into(), theme::good())))
                    .when(p.has_priority, |d| d.child(Self::badge("PRIORITY".into(), theme::accent())))
                    .when(p.has_left, |d| d.opacity(0.5))
                    // Unshown opponents still anchor arrows aimed at them.
                    .when(!on, |d| d.child(super::super::combat::spot(&self.spots, id)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.arena_focus = Some(id);
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        div().flex().flex_row().flex_wrap().justify_center().gap_2().pt_2().children(chips)
    }

    /// Arena: the prompt as a floating pill (message, controls, choices).
    fn prompt_line(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let PromptParts { message, controls, extra, error, waiting } = self.prompt_parts(cx);
        div()
            .max_w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .px_4()
            .py_2()
            .rounded_xl()
            .bg(theme::panel())
            .border_1()
            .border_color(if waiting { theme::border() } else { theme::accent() })
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(div().text_sm().font_weight(if waiting { FontWeight::NORMAL } else { FontWeight::SEMIBOLD }).text_color(if waiting { theme::muted() } else { theme::text() }).child(message))
                    .children(controls),
            )
            .children(extra)
            .when_some(error, |d, e| d.child(div().text_xs().text_color(theme::error()).child(e)))
    }

    // -----------------------------------------------------------------------
    // Dragging a card up out of the Arena fan

    fn on_drag_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.drag.as_mut() else { return };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            cx.notify();
            return;
        }
        d.cur = ev.position;
        if !d.active && f32::from(d.start.y - d.cur.y) > DRAG_START {
            d.active = true;
        }
        if d.active {
            cx.notify();
        }
    }

    /// Released high enough above where it was picked up: the same click the flat hand sends.
    fn on_drag_up(&mut self, ev: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.drag.take() else { return };
        if d.active {
            if f32::from(d.start.y - ev.position.y) > DRAG_PLAY {
                self.click(d.id, cx);
            }
            self.fan_hover = None;
            cx.notify();
        }
    }

    /// The card following the pointer while dragged.
    fn dragged_card(&self) -> Option<AnyElement> {
        let d = self.drag.filter(|d| d.active)?;
        let c = self.model.state.hand().into_iter().find(|c| c.id == d.id)?;
        let (w, h) = Size::Fan.dims();
        let (w, h) = (w * 1.2, h * 1.2);
        let pos = gpui::point(d.cur.x - px(w / 2.), d.cur.y - px(h * 0.3));
        Some(gpui::deferred(gpui::anchored().position(pos).child(self.card_visual(&Face::card(c), w, h, Size::Fan, Mark::Playable).opacity(0.92))).with_priority(2).into_any_element())
    }
}
