//! The game screen: opponent on top, stack in the middle, you and your hand at
//! the bottom, the prompt bar under that, game log and chat on the right.
//! Cards are text faces (name, cost, type, P/T) until card images land.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use gpui::{div, img, prelude::*, px, AnyElement, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent, ObjectFit, Rgba, ScrollHandle, SharedString, Window};
use uuid::Uuid;
use xmage_client_core::game::{self as g, CardView, ManaType, PermanentView, PlayerView};
use xmage_client_core::{Event, PromptKind};

use super::art::{self, ArtKey};

#[path = "layout.rs"]
mod layout;
#[path = "hand.rs"]
mod hand;
use super::model::{self as gm, Answer, GameModel, Hotkey};
use crate::chat::{ChatPanel, SendChat};
use crate::input::{Submitted, TextInput};
use crate::model::{strip_html, ChatLine, LineKind, Session};
use crate::theme;
use crate::widgets::{self, Btn};

pub enum GameScreenEvent {
    /// Leave the game screen.
    BackToLobby,
    OpenSettings,
}

/// `XMAGE_GPUI_DEBUG_LOG=path`: append a line per game event (for hidden-desktop runs).
fn debug_log(line: impl FnOnce() -> String) {
    if let Some(path) = std::env::var_os("XMAGE_GPUI_DEBUG_LOG") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{}", line());
        }
    }
}

fn event_name(ev: &Event) -> String {
    match ev {
        Event::Game(g) => format!("{:?}", g).chars().take(60).collect(),
        Event::Chat { message, .. } => format!("Chat {}", strip_html(&message.message).chars().take(100).collect::<String>()),
        Event::UserRequest(_) => "UserRequest".into(),
        other => format!("{other:?}").chars().take(60).collect(),
    }
}

/// What a card face looks like, from a `CardView` or a `PermanentView`.
#[derive(Clone)]
struct Face {
    id: Uuid,
    name: String,
    set: String,
    number: String,
    /// The image to draw, if any (text face otherwise).
    art: Option<ArtKey>,
    /// Rules text as the server sends it (may hold HTML-ish markup).
    rules: Vec<String>,
    cost: String,
    type_line: String,
    stats: Option<String>,
    tapped: bool,
    sick: bool,
    damage: i32,
    counters: Vec<(String, i32)>,
    /// Auras / equipment on it.
    attached: Vec<String>,
}

impl Face {
    fn card(c: &CardView) -> Self {
        Face {
            id: c.id,
            name: if c.name.is_empty() { "Face-down card".into() } else { c.name.clone() },
            set: c.expansion_set_code.clone(),
            number: c.card_number.clone(),
            art: ArtKey::of(&c.expansion_set_code, &c.card_number, &c.name, c.is_token, &c.image_file_name, c.image_number, c.face_down),
            rules: c.rules.clone(),
            cost: g::mana_cost(c),
            type_line: gm::type_line(c),
            stats: gm::stats(&c.power, &c.toughness, &c.loyalty, &c.defense),
            tapped: false,
            sick: false,
            damage: 0,
            counters: c.counters.iter().map(|k| (k.name.clone(), k.count)).collect(),
            attached: vec![],
        }
    }

    fn perm(p: &PermanentView, attached: Vec<String>) -> Self {
        Face {
            id: p.id,
            name: if p.name.is_empty() { "Face-down".into() } else { p.name.clone() },
            set: p.expansion_set_code.clone(),
            number: p.card_number.clone(),
            art: ArtKey::of(&p.expansion_set_code, &p.card_number, &p.name, p.is_token, &p.image_file_name, p.image_number, p.face_down),
            rules: p.rules.clone(),
            cost: {
                let mut s: String = p.mana_cost_left_str.concat();
                s.push_str(&p.mana_cost_right_str.concat());
                s
            },
            type_line: gm::perm_type_line(p),
            stats: gm::stats(&p.power, &p.toughness, &p.loyalty, &p.defense),
            tapped: p.tapped,
            sick: p.summoning_sickness && g::perm_has_type(p, "CREATURE"),
            damage: p.damage,
            counters: p.counters.iter().map(|k| (k.name.clone(), k.count)).collect(),
            attached,
        }
    }
}

/// What [`GameScreen::prompt_parts`] hands to a layout.
struct PromptParts {
    message: String,
    controls: Vec<AnyElement>,
    extra: Option<AnyElement>,
    error: Option<String>,
    /// No open prompt.
    waiting: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    None,
    /// The open prompt accepts it (target, attacker, blocker…).
    Clickable,
    /// Castable / activatable right now.
    Playable,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Size {
    Permanent,
    Land,
    /// Arena layout's creatures (big, but on the battlefield).
    Creature,
    Hand,
    Small,
    /// Arena fan hand.
    Fan,
    /// Zone piles and the opponent's hand backs.
    Tiny,
    /// Command zone cards (commanders, emblems), next to the piles.
    Command,
}

/// `[table] card_scale` / `hand_scale` as f32 bits, set each render from the settings.
static CARD_SCALE: AtomicU32 = AtomicU32::new(0x3f80_0000);
static HAND_SCALE: AtomicU32 = AtomicU32::new(0x3f80_0000);

fn set_card_scales(t: &crate::settings::TableSettings) {
    let (lo, hi) = crate::settings::CARD_SCALE_RANGE;
    CARD_SCALE.store(t.card_scale.clamp(lo, hi).to_bits(), Ordering::Relaxed);
    HAND_SCALE.store(t.hand_scale.clamp(lo, hi).to_bits(), Ordering::Relaxed);
}

/// How much bigger the game draws on a big window: 1 at 1240×800 and below,
/// up to 2.5. Cards (and what is written on them) grow by this; text and side
/// panels by half as much ([`text_scale`]). Set each render from the window size.
pub(crate) static UI_SCALE: AtomicU32 = AtomicU32::new(0x3f80_0000);

pub(crate) fn window_scale(size: gpui::Size<gpui::Pixels>) -> f32 {
    (f32::from(size.width) / 1240.).min(f32::from(size.height) / 800.).clamp(1., 2.5)
}

/// The rem multiplier on a big window.
pub(crate) fn text_scale(size: gpui::Size<gpui::Pixels>) -> f32 {
    1. + (window_scale(size) - 1.) * 0.5
}

fn ui() -> f32 {
    f32::from_bits(UI_SCALE.load(Ordering::Relaxed))
}

/// Pixels that grow with the cards (labels drawn on a card).
fn sp(v: f32) -> gpui::Pixels {
    px(v * ui())
}

/// Pixels that grow with the text (panel widths, small labels).
pub(crate) fn tp(v: f32) -> gpui::Pixels {
    px(v * (1. + (ui() - 1.) * 0.5))
}

impl Size {
    /// Portrait, card-shaped (63 × 88 mm), times the window and the battlefield or hand scale.
    fn dims(self) -> (f32, f32) {
        let k = ui();
        let ((w, h), scale) = match self {
            Size::Permanent => ((64., 89.), &CARD_SCALE),
            Size::Land => ((54., 75.), &CARD_SCALE),
            Size::Command => ((58., 81.), &CARD_SCALE),
            Size::Creature => ((80., 112.), &CARD_SCALE),
            Size::Hand => ((80., 112.), &HAND_SCALE),
            Size::Fan => ((110., 154.), &HAND_SCALE),
            Size::Small => return (50. * k, 70. * k),
            Size::Tiny => return (44. * k, 62. * k),
        };
        let s = f32::from_bits(scale.load(Ordering::Relaxed)) * k;
        (w * s, h * s)
    }
}

pub struct GameScreen {
    session: Arc<Session>,
    model: GameModel,
    focus: FocusHandle,
    chat: Entity<ChatPanel>,
    /// Amount / multi-amount entry in the prompt bar.
    amount: Entity<TextInput>,
    /// message_id of the prompt the amount field was filled for.
    amount_for: i32,
    log_scroll: ScrollHandle,
    /// Scrollbars: opponents' half, my half, stack column, zone popup, Classic's player column.
    scrolls: [ScrollHandle; 5],
    /// Where cards and players were painted, for the combat arrows.
    spots: super::combat::Spots,
    /// Last send error, shown in the prompt bar.
    error: Option<String>,
    /// Joining the game / its chat failed.
    join_error: Option<String>,
    log_len: usize,
    /// Take keyboard focus on the first render (hotkeys).
    focus_pending: bool,
    /// Demo / screenshot hook: `GPUI_AUTOPLAY_UNTIL_TURN=N` answers every prompt
    /// with [`gm::AutoPolicy`] until turn N, then leaves the game to you.
    autoplay: Option<(gm::AutoPolicy, i32)>,
    /// Card under the mouse: shown large with its rules.
    hovered: Option<Face>,
    /// Card pinned with a right-click (stays until closed).
    pinned: Option<Face>,
    /// Screenshot hook: `GPUI_PREVIEW_HAND=1` pins the first hand card once.
    preview_hand: bool,
    /// Log / chat side panel hidden (remembered in `[table] log_collapsed`).
    log_collapsed: bool,
    /// Player chat lines already seen; the pill shows the rest while collapsed.
    chat_seen: usize,
    /// A zone pile opened to show its cards.
    zone: Option<(Uuid, Zone)>,
    /// Arena layout with several opponents: the one picked to show (else the active one).
    arena_focus: Option<Uuid>,
    /// Arena fan: the card under the pointer (by its visible slice).
    fan_hover: Option<Uuid>,
    /// Arena fan: a card being dragged up to play.
    drag: Option<HandDrag>,
    /// Arena fan: where each card is drawn as it eases into place.
    fan_anim: std::cell::RefCell<hand::FanAnim>,
    /// `message_id` of the last prompt auto-skipped (once per prompt).
    auto_skipped: i32,
    /// Ordering triggers: the open prompt's `message_id` and its triggers' ids, first resolves first.
    trigger_rows: (i32, Vec<Uuid>),
    /// Save the order when confirming.
    remember_triggers: bool,
    /// The order just confirmed (ids, first resolves first): the server asks once per
    /// trigger, and the rest of the batch is answered from it.
    trigger_batch: Vec<Uuid>,
}

/// Which pile of a player's cards.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Zone {
    Library,
    Graveyard,
    Exile,
}

/// A hand card being dragged (window coordinates).
#[derive(Clone, Copy, Debug)]
struct HandDrag {
    id: Uuid,
    start: gpui::Point<gpui::Pixels>,
    cur: gpui::Point<gpui::Pixels>,
    /// Moved far enough up to follow the pointer.
    active: bool,
}

/// Upward movement before a dragged hand card follows the pointer, and before a release plays it.
const DRAG_START: f32 = 60.;
const DRAG_PLAY: f32 = 110.;

impl EventEmitter<GameScreenEvent> for GameScreen {}

impl Focusable for GameScreen {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl GameScreen {
    /// Open the game screen for `START_GAME`: join the game and its chat in the background.
    pub fn new(session: Arc<Session>, table: Uuid, game: Uuid, player: Uuid, cx: &mut Context<Self>) -> Self {
        Self::open(session, GameModel::new(table, game, player), cx)
    }

    /// Open a read-only watcher view for `WATCHGAME`: `gameWatchStart` and the game chat in the background.
    pub fn watch(session: Arc<Session>, table: Uuid, game: Uuid, cx: &mut Context<Self>) -> Self {
        Self::open(session, GameModel::watching(table, game), cx)
    }

    fn open(session: Arc<Session>, model: GameModel, cx: &mut Context<Self>) -> Self {
        let game = model.game_id();
        let watching = model.is_watching();
        let chat = cx.new(|cx| ChatPanel::with_placeholder("Message the table…", cx));
        cx.subscribe(&chat, |this, _, SendChat(text), cx| this.send_chat(text.clone(), cx)).detach();
        let amount = cx.new(|cx| TextInput::new(cx, "0", ""));
        cx.subscribe(&amount, |this, _, _: &Submitted, cx| this.submit_amount(cx)).detach();
        let focus = cx.focus_handle();

        // Card index for the preview's rules text (~1 s in debug; once per run).
        cx.background_executor().spawn(async { art::load_db(); }).detach();

        let s = session.clone();
        let prefs = crate::settings::shared().get().game.clone();
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move { if watching { s.watch_game(game) } else { s.join_game(game, &prefs) } })
                .await;
            debug_log(|| format!("join_game {game}: {r:?}"));
            this.update(cx, |this, cx| {
                match r {
                    Ok(chat) => {
                        this.model.set_chat(chat);
                        this.sync_chat(cx);
                    }
                    Err(e) => this.join_error = Some(format!("{e:#}")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();

        GameScreen {
            session,
            model,
            focus,
            chat,
            amount,
            amount_for: -1,
            log_scroll: ScrollHandle::new(),
            scrolls: Default::default(),
            spots: Default::default(),
            error: None,
            join_error: None,
            log_len: 0,
            focus_pending: true,
            autoplay: std::env::var("GPUI_AUTOPLAY_UNTIL_TURN").ok().and_then(|v| v.parse().ok()).map(|n| (gm::AutoPolicy::default(), n)),
            hovered: None,
            pinned: None,
            preview_hand: std::env::var_os("GPUI_PREVIEW_HAND").is_some(),
            log_collapsed: std::env::var("GPUI_LOG_COLLAPSED").map(|v| v == "1").unwrap_or_else(|_| crate::settings::shared().get().table.log_collapsed()),
            chat_seen: 0,
            zone: None,
            arena_focus: None,
            fan_hover: None,
            drag: None,
            fan_anim: Default::default(),
            auto_skipped: -1,
            trigger_rows: (-1, vec![]),
            remember_triggers: false,
            trigger_batch: vec![],
        }
    }

    /// Player chat lines (talk and whispers from others), not game log or status lines.
    fn talk_count(&self) -> usize {
        let me = self.session.user();
        self.model.chat.iter().filter(|l| matches!(l.kind, LineKind::Talk | LineKind::Whisper) && l.user.as_deref().is_some_and(|u| u != me)).count()
    }

    /// Unread chat for the pill while the log is collapsed.
    fn unread(&self) -> usize {
        self.talk_count().saturating_sub(self.chat_seen)
    }

    fn set_log_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        self.log_collapsed = collapsed;
        self.chat_seen = self.talk_count();
        let (_, saved) = crate::settings::shared().update(|s| s.table.log_collapsed = Some(collapsed));
        if let Err(e) = saved {
            tracing::warn!("saving log state: {e:#}");
        }
        cx.notify();
    }

    fn toggle_auto_skip(&mut self, cx: &mut Context<Self>) {
        let (_, saved) = crate::settings::shared().update(|s| s.table.auto_skip = !s.table.auto_skip);
        if let Err(e) = saved {
            tracing::warn!("saving auto-skip: {e:#}");
        }
        self.maybe_auto_skip(cx);
        cx.notify();
    }

    /// "Auto-skip when I can't act": pass a plain priority stop with nothing playable.
    fn maybe_auto_skip(&mut self, cx: &mut Context<Self>) {
        if !crate::settings::shared().get().table.auto_skip {
            return;
        }
        let Some(id) = self.model.state.prompt.as_ref().map(|p| p.message_id) else { return };
        if id == self.auto_skipped {
            return;
        }
        if let Some(a) = gm::auto_skip(&self.model.state) {
            self.auto_skipped = id;
            debug_log(|| format!("auto-skip prompt {id}"));
            self.answer(a, cx);
        }
    }

    /// A trigger-order prompt: answer it from the batch just ordered or a saved
    /// order, else set up the rows for the order panel.
    fn maybe_order_triggers(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.model.state.prompt.as_ref() else { return };
        if p.kind == PromptKind::Select {
            // Priority again: the batch is on the stack.
            self.trigger_batch.clear();
        }
        if p.triggers.is_empty() || self.model.is_watching() {
            return;
        }
        let (id, triggers) = (p.message_id, p.triggers.clone());
        if let Some(t) = gm::pick_trigger(&self.trigger_batch, &triggers, |t| t.id) {
            debug_log(|| format!("trigger from batch: {t}"));
            return self.answer(Answer::Click(t), cx);
        }
        let saved = crate::settings::shared().get().table.trigger_orders.clone();
        if let Some(t) = saved.iter().find_map(|o| gm::pick_trigger(o, &triggers, gm::trigger_key)) {
            self.model.log.push(ChatLine::local(format!("Ordered {} triggers the way you saved (Settings → Game to forget saved orders).", triggers.len())));
            // The rest of this batch follows the same saved order.
            let order = saved.iter().find(|o| gm::pick_trigger(o, &triggers, gm::trigger_key).is_some()).cloned().unwrap_or_default();
            let mut ids: Vec<Uuid> = triggers.iter().map(|t| t.id).collect();
            ids.sort_by_key(|i| triggers.iter().find(|t| t.id == *i).and_then(|t| order.iter().position(|k| *k == gm::trigger_key(t))));
            self.trigger_batch = ids;
            debug_log(|| format!("trigger from saved order: {t}"));
            return self.answer(Answer::Click(t), cx);
        }
        if self.trigger_rows.0 != id {
            self.trigger_rows = (id, triggers.iter().map(|t| t.id).collect());
        }
    }

    /// Move row `i` of the trigger order up (`-1`) or down (`+1`).
    fn move_trigger(&mut self, i: usize, delta: isize, cx: &mut Context<Self>) {
        let rows = &mut self.trigger_rows.1;
        let j = i as isize + delta;
        if j >= 0 && (j as usize) < rows.len() {
            rows.swap(i, j as usize);
            cx.notify();
        }
    }

    /// Put the triggers on the stack in the panel's order (and save it if asked).
    fn confirm_trigger_order(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.model.state.prompt.as_ref().filter(|p| !p.triggers.is_empty()) else { return };
        let ids = self.trigger_rows.1.clone();
        if self.remember_triggers {
            let keys: Vec<String> = ids.iter().filter_map(|id| p.triggers.iter().find(|t| t.id == *id)).map(gm::trigger_key).collect();
            let (_, saved) = crate::settings::shared().update(|s| gm::remember_trigger_order(&mut s.table.trigger_orders, &keys));
            if let Err(e) = saved {
                tracing::warn!("saving the trigger order: {e:#}");
            }
        }
        self.trigger_batch = ids.clone();
        debug_log(|| format!("trigger order confirmed: {ids:?}"));
        // The one that resolves last goes on the stack first.
        if let Some(last) = ids.last() {
            self.answer(Answer::Click(*last), cx);
        }
    }

    /// The trigger-order panel for an open PICK_ABILITY prompt: every trigger at
    /// once, top resolves first, arrows to reorder.
    fn trigger_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.model.state.prompt.as_ref().filter(|p| !p.triggers.is_empty() && !self.model.is_watching())?;
        let n = self.trigger_rows.1.len();
        let rows: Vec<AnyElement> = self
            .trigger_rows
            .1
            .iter()
            .enumerate()
            .filter_map(|(i, id)| p.triggers.iter().find(|t| t.id == *id).map(|t| (i, t)))
            .map(|(i, t)| {
                let (w, h) = Size::Small.dims();
                let face = t.card.as_ref().map(Face::card);
                let pic: AnyElement = match &face {
                    Some(f) => self.card_visual(f, w, h, Size::Small, Mark::None).into_any_element(),
                    None => div().w(px(w)).h(px(h)).rounded(px(5.)).bg(theme::panel_alt()).into_any_element(),
                };
                let hover = face.clone();
                let arrow = |id: String, glyph: &'static str, on: bool, delta: isize, cx: &mut Context<Self>| {
                    widgets::button(SharedString::from(id), glyph, Btn::Ghost, on).when(on, |b| b.on_click(cx.listener(move |this, _, _, cx| this.move_trigger(i, delta, cx))))
                };
                div()
                    .id(("trigger", i))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .rounded_lg()
                    .bg(theme::panel_alt())
                    .border_1()
                    .border_color(theme::border())
                    .when_some(hover, |d, f| d.on_hover(cx.listener(move |this, on: &bool, _, cx| this.set_hover(&f, *on, cx))))
                    .child(div().w(px(22.)).text_lg().font_weight(FontWeight::EXTRA_BOLD).text_color(theme::accent()).child(format!("{}", i + 1)))
                    .child(pic)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_sm().font_weight(FontWeight::BOLD).text_color(theme::text()).child(t.source.clone()))
                            .child(div().text_sm().text_color(theme::muted()).child(strip_html(&t.rule))),
                    )
                    .child(div().flex().flex_col().gap_1().child(arrow(format!("trig-up-{i}"), "▲", i > 0, -1, cx)).child(arrow(format!("trig-down-{i}"), "▼", i + 1 < n, 1, cx)))
                    .into_any_element()
            })
            .collect();
        Some(
            widgets::modal(
                widgets::card()
                    .w(tp(620.))
                    .max_h_full()
                    .child(widgets::title(
                        format!("Order {n} triggers"),
                        "Top resolves first. Move them with the arrows, then put them on the stack.",
                    ))
                    .child(widgets::scroll_area("trigger-rows", &self.scrolls[3], div().flex().flex_col().gap_2().children(rows)).max_h(tp(460.)))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .child(
                                widgets::checkbox("trig-remember", "Remember this order for these triggers", self.remember_triggers).on_click(cx.listener(|this, _, _, cx| {
                                    this.remember_triggers = !this.remember_triggers;
                                    cx.notify();
                                })),
                            )
                            .child(div().flex_1())
                            .child(widgets::button("trig-ok", "Put on the stack", Btn::Primary, true).on_click(cx.listener(|this, _, _, cx| this.confirm_trigger_order(cx)))),
                    ),
            )
            .into_any_element(),
        )
    }

    fn open_zone(&mut self, player: Uuid, zone: Zone, cx: &mut Context<Self>) {
        self.zone = Some((player, zone));
        cx.notify();
    }

    /// Every image the board shows right now (hand, stack, battlefields).
    fn visible_art(&self) -> Vec<(Uuid, Option<ArtKey>)> {
        let st = &self.model.state;
        let mut out: Vec<(Uuid, Option<ArtKey>)> = Vec::new();
        for c in st.hand().into_iter().chain(st.stack()) {
            out.push((c.id, Face::card(c).art));
        }
        if let Some(v) = st.view.as_ref() {
            for p in &v.players {
                for perm in p.battlefield.values() {
                    out.push((perm.id, Face::perm(perm, vec![]).art));
                }
                // Zone piles: top of graveyard and exile, and the library's card back.
                for c in g::command_zone(p) {
                    out.push((c.id, Face::card(&c).art));
                }
                for z in [&p.graveyard, &p.exile] {
                    if let Some(c) = z.as_ref().and_then(|z| z.entries.values().last()) {
                        out.push((c.id, Face::card(c).art));
                    }
                }
                out.push((Uuid::nil(), Some(ArtKey::Back)));
            }
        }
        out
    }

    /// Read and decode images nobody asked for yet, on the background executor;
    /// redraw as each one lands.
    fn want_art(&mut self, keys: impl IntoIterator<Item = ArtKey>, cx: &mut Context<Self>) {
        for key in keys {
            if !art::claim(&key) {
                continue;
            }
            cx.spawn(async move |this, cx| {
                let k = key.clone();
                let ok = cx.background_executor().spawn(async move { art::load(&k) }).await;
                debug_log(|| format!("art {key:?}: {}", if ok { "ok" } else { "missing" }));
                this.update(cx, |_, cx| cx.notify()).ok();
            })
            .detach();
        }
    }

    /// After a state change: fetch new art, drop a preview of a card that left view.
    fn refresh_art(&mut self, cx: &mut Context<Self>) {
        let visible = self.visible_art();
        if let Some(h) = &self.hovered {
            if !visible.iter().any(|(id, _)| *id == h.id) {
                self.hovered = None;
            }
        }
        if self.preview_hand && self.pinned.is_none() {
            if let Some(c) = self.model.state.hand().into_iter().find(|c| !c.name.is_empty()) {
                self.pinned = Some(Face::card(c));
                self.preview_hand = false;
            }
        }
        let pinned = self.pinned.as_ref().and_then(|f| f.art.clone());
        self.want_art(visible.into_iter().filter_map(|(_, k)| k).chain(pinned), cx);
    }

    fn set_hover(&mut self, f: &Face, on: bool, cx: &mut Context<Self>) {
        if on {
            self.hovered = Some(f.clone());
        } else if self.hovered.as_ref().is_some_and(|h| h.id == f.id) {
            self.hovered = None;
        }
        cx.notify();
    }

    fn toggle_pin(&mut self, f: &Face, cx: &mut Context<Self>) {
        self.pinned = match &self.pinned {
            Some(p) if p.id == f.id => None,
            _ => Some(f.clone()),
        };
        cx.notify();
    }

    pub fn table_id(&self) -> Uuid {
        self.model.table_id
    }

    /// Waiting on our answer (for the game switcher).
    pub fn needs_you(&self) -> bool {
        !self.model.is_watching() && self.model.state.prompt.is_some()
    }

    /// Take keyboard focus on the next render (after switching to this game).
    pub fn refocus(&mut self) {
        self.focus_pending = true;
    }

    /// For the title bar: "Game · A vs B" (or "Watching · A vs B").
    pub fn subtitle(&self) -> String {
        let names: Vec<String> = self.model.players().into_iter().map(|(_, n)| n).collect();
        let head = if self.model.is_watching() { "Watching" } else { "Game" };
        if names.is_empty() { head.to_string() } else { format!("{head} · {}", names.join(" vs ")) }
    }

    /// Fold a lobby event in.
    pub fn apply(&mut self, ev: &Event, cx: &mut Context<Self>) {
        // Only game events move the board; chat lines skip the snapshot.
        let before = matches!(ev, Event::Game(_)).then(|| gm::SoundSnapshot::of(&self.model.state));
        let changed = self.model.apply(ev);
        if let (true, Some(before)) = (changed, before) {
            let won = match ev {
                Event::Game(g::GameEvent::EndInfo { info, .. }) if !self.model.is_watching() => Some(info.won),
                _ => None,
            };
            let sound = match won {
                Some(true) => Some(crate::sound::Sound::Won),
                Some(false) => Some(crate::sound::Sound::Lost),
                None => before.sound_to(&gm::SoundSnapshot::of(&self.model.state)),
            };
            if let Some(s) = sound {
                crate::sound::play(s);
            }
        }
        debug_log(|| format!("apply changed={changed} {} | {}", event_name(ev), gm::summary(&self.model.state)));
        if !changed {
            return;
        }
        if matches!(ev, Event::Chat { .. }) {
            self.sync_chat(cx);
        }
        if let Some(p) = &self.model.state.prompt {
            if p.message_id != self.amount_for {
                self.amount_for = p.message_id;
                let text = match p.kind {
                    PromptKind::Amount => p.min.to_string(),
                    PromptKind::MultiAmount => p.amounts.iter().map(|m| m.default_value.to_string()).collect::<Vec<_>>().join(" "),
                    _ => String::new(),
                };
                self.amount.update(cx, |i, cx| i.set_text(text, cx));
                self.error = None;
            }
        }
        self.refresh_art(cx);
        self.maybe_order_triggers(cx);
        self.maybe_auto_skip(cx);
        if let Some((mut policy, until)) = self.autoplay.take() {
            let st = &self.model.state;
            // Screenshot hook: `GPUI_AUTOPLAY_UNTIL_COMBAT=attack|block` keeps going
            // past the turn until combat has attackers (or blockers), then stops.
            let mode = std::env::var("GPUI_AUTOPLAY_UNTIL_COMBAT").unwrap_or_default();
            let combat_wait = match mode.as_str() {
                "attack" => st.view.as_ref().is_none_or(|v| v.combat.is_empty()),
                "block" => st.view.as_ref().is_none_or(|v| v.combat.iter().all(|g| g.blockers.as_ref().is_none_or(|b| b.entries.0.is_empty()))),
                _ => false,
            };
            // `GPUI_AUTOPLAY_STOP_AT_TRIGGERS=1`: leave a trigger-order prompt open;
            // `=confirm`: confirm the panel's order with "remember" ticked and play on.
            let trigger_hook = std::env::var("GPUI_AUTOPLAY_STOP_AT_TRIGGERS").ok().filter(|_| st.prompt.as_ref().is_some_and(|p| !p.triggers.is_empty()));
            if trigger_hook.as_deref() == Some("confirm") {
                self.remember_triggers = true;
                self.confirm_trigger_order(cx);
                self.autoplay = Some((policy, until));
            } else if trigger_hook.is_some() {
                self.autoplay = None;
            } else if (st.turn() < until || combat_wait) && !self.model.is_over() {
                // In "block" mode, block with the first possible blocker (the policy never blocks).
                let blocker = (mode == "block").then(|| st.prompt.as_ref().and_then(|p| p.option_uuids(g::option::POSSIBLE_BLOCKERS).first().copied())).flatten();
                if let Some(a) = blocker.map(Answer::Click).or_else(|| policy.answer(st)) {
                    debug_log(|| format!("autoplay {}", a.describe(st)));
                    self.answer(a, cx);
                }
                self.autoplay = Some((policy, until));
            }
        }
        cx.notify();
    }

    fn sync_chat(&mut self, cx: &mut Context<Self>) {
        if !self.log_collapsed {
            self.chat_seen = self.talk_count();
        }
        let lines = self.model.chat.clone();
        self.chat.update(cx, |c, cx| c.set_lines(lines, cx));
        if self.model.log.len() != self.log_len {
            self.log_len = self.model.log.len();
            self.log_scroll.scroll_to_bottom();
        }
    }

    fn send_chat(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(chat) = self.model.chat_id else { return };
        let client = self.session.client.clone();
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { client.chat_send(chat, &text) }).await;
            if let Err(e) = r {
                this.update(cx, |this, cx| {
                    this.model.chat.push(ChatLine::local(format!("Send failed: {e:#}")));
                    this.sync_chat(cx);
                })
                .ok();
            }
        })
        .detach();
    }

    /// Send an answer in the background; close the prompt if it answers it.
    fn answer(&mut self, a: Answer, cx: &mut Context<Self>) {
        if a.closes_prompt() {
            self.model.state.answered();
        }
        self.error = None;
        let client = self.session.client.clone();
        let (game, me) = (self.model.game_id(), self.model.player_id());
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { gm::send(&client, game, me, &a) }).await;
            if let Err(e) = r {
                this.update(cx, |this, cx| {
                    this.error = Some(format!("{e:#}"));
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
        cx.notify();
    }

    fn click(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if self.model.state.prompt.is_some() && !self.model.is_watching() {
            self.answer(Answer::Click(id), cx);
        }
    }

    fn ok(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.model.state.prompt else { return };
        match p.kind {
            PromptKind::Amount | PromptKind::MultiAmount => self.submit_amount(cx),
            _ => {
                if let Some(a) = gm::ok_answer(p) {
                    self.answer(a, cx)
                }
            }
        }
    }

    fn submit_amount(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.model.state.prompt else { return };
        let text = self.amount.read(cx).text();
        match p.kind {
            PromptKind::Amount => match text.trim().parse::<i32>() {
                Ok(n) if n >= p.min && n <= p.max => self.answer(Answer::Int(n), cx),
                _ => {
                    self.error = Some(format!("Enter a number from {} to {}", p.min, p.max));
                    cx.notify();
                }
            },
            PromptKind::MultiAmount => {
                let n = text.split_whitespace().count();
                if n != p.amounts.len() || text.split_whitespace().any(|t| t.parse::<i32>().is_err()) {
                    self.error = Some(format!("Enter {} numbers separated by spaces", p.amounts.len()));
                    cx.notify();
                } else {
                    self.answer(Answer::Text(text.split_whitespace().collect::<Vec<_>>().join(" ")), cx)
                }
            }
            _ => {}
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        if self.model.is_watching() {
            return;
        }
        // Enter belongs to text fields when one has focus; the F-keys work everywhere.
        if key == "enter" && !self.focus.is_focused(window) {
            return;
        }
        match gm::hotkey(key) {
            Some(Hotkey::Ok) => self.ok(cx),
            Some(Hotkey::Pass(k)) => {
                crate::sound::play(crate::sound::Sound::Skip);
                self.answer(Answer::Pass(k.action()), cx)
            }
            None => return,
        }
        cx.stop_propagation();
    }

    fn concede(&mut self, cx: &mut Context<Self>) {
        self.model.request = Some(Box::new(gm::concede_request(self.model.game_id())));
        cx.notify();
    }

    fn request_button(&mut self, n: usize, cx: &mut Context<Self>) {
        let Some(r) = self.model.request.take() else { return };
        let action = match n {
            1 => r.button1_action.as_ref(),
            2 => r.button2_action.as_ref(),
            _ => r.button3_action.as_ref(),
        };
        if let Some(a) = gm::request_answer(&r, action) {
            self.answer(a, cx);
        }
        cx.notify();
    }

    /// Back to the lobby. Quits the match first if it isn't over, so the
    /// server doesn't keep waiting for us in the next game.
    fn back(&mut self, cx: &mut Context<Self>) {
        if self.model.is_watching() {
            return self.stop_watching(cx);
        }
        let match_over = self.model.state.end_info.as_ref().is_some_and(|i| i.wins >= i.wins_needed || i.loses >= i.wins_needed);
        let client = self.session.client.clone();
        let (game, chat) = (self.model.game_id(), self.model.chat_id);
        cx.background_executor()
            .spawn(async move {
                if !match_over {
                    let _ = client.quit_match(game);
                }
                if let Some(c) = chat {
                    let _ = client.chat_leave(c);
                }
            })
            .detach();
        cx.emit(GameScreenEvent::BackToLobby);
    }

    /// Watchers: `gameWatchStop`, leave the chat, back to the lobby.
    fn stop_watching(&mut self, cx: &mut Context<Self>) {
        let session = self.session.clone();
        let (game, chat) = (self.model.game_id(), self.model.chat_id);
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = session.stop_watching(game, chat) {
                    tracing::warn!("{e:#}");
                }
            })
            .detach();
        cx.emit(GameScreenEvent::BackToLobby);
    }

    fn set_perspective(&mut self, player: Uuid, cx: &mut Context<Self>) {
        self.model.set_perspective(player);
        self.hovered = None;
        cx.notify();
    }

    /// Watchers: one button per player; the board is drawn from the chosen side.
    fn perspective_switcher(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let me = self.model.player_id();
        div().flex().flex_row().items_center().gap_1().child(div().text_xs().text_color(theme::faint()).child("View from")).children(self.model.players().into_iter().enumerate().map(|(i, (id, name))| {
            let on = id == me;
            widgets::button(("persp", i), name, if on { Btn::Primary } else { Btn::Ghost }, true)
                .on_click(cx.listener(move |this, _, _, cx| this.set_perspective(id, cx)))
        }))
    }

    // -----------------------------------------------------------------------
    // Drawing

    fn mana_colour(sym: &str) -> (Rgba, Rgba) {
        let dark = gpui::rgb(0x111111);
        match sym.chars().next().unwrap_or(' ') {
            'W' => (gpui::rgb(0xf5f0d6), dark),
            'U' => (gpui::rgb(0x7fb8f0), dark),
            'B' => (gpui::rgb(0x8b8794), gpui::rgb(0xffffff)),
            'R' => (gpui::rgb(0xf08a6c), dark),
            'G' => (gpui::rgb(0x7cc896), dark),
            _ => (gpui::rgb(0xcfd3dc), dark),
        }
    }

    fn cost_row(cost: &str) -> impl IntoElement {
        div().flex().flex_row().gap(px(2.)).children(gm::cost_symbols(cost).into_iter().map(|s| {
            let (bg, fg) = Self::mana_colour(&s);
            div()
                .flex()
                .items_center()
                .justify_center()
                .min_w(sp(14.))
                .h(sp(14.))
                .px(sp(2.))
                .rounded_full()
                .bg(bg)
                .text_color(fg)
                .text_size(sp(9.))
                .font_weight(FontWeight::BOLD)
                .child(s)
        }))
    }

    /// Frame tint from the card's colours (cost symbols; basic land names).
    fn frame(f: &Face) -> Rgba {
        let colours: HashSet<char> = gm::cost_symbols(&f.cost).iter().flat_map(|s| s.chars()).filter(|c| "WUBRG".contains(*c)).collect();
        let land = |n: &str| match n {
            "Plains" => Some('W'),
            "Island" => Some('U'),
            "Swamp" => Some('B'),
            "Mountain" => Some('R'),
            "Forest" => Some('G'),
            _ => None,
        };
        let c = if colours.len() == 1 { colours.into_iter().next() } else if colours.len() > 1 { Some('M') } else { land(&f.name) };
        let (dark, light) = match c {
            Some('W') => (0x3a3828, 0xf6f1dc),
            Some('U') => (0x1f3248, 0xdbe9f7),
            Some('B') => (0x2a2630, 0xe2dfe6),
            Some('R') => (0x46261f, 0xf8dfd6),
            Some('G') => (0x1e3a29, 0xd9efdf),
            Some('M') => (0x3f3620, 0xf3e6c2),
            _ => (0x2a2e3a, 0xe6e8ee),
        };
        gpui::rgb(if theme::is_light() { light } else { dark })
    }

    /// The text face: name, cost, type line (used when there is no image).
    fn text_face(f: &Face, size: Size) -> impl IntoElement {
        let big = matches!(size, Size::Hand | Size::Fan | Size::Creature);
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .gap(sp(2.))
            .p(sp(4.))
            .bg(Self::frame(f))
            .child(
                div()
                    .text_size(sp(if big { 11. } else { 9. }))
                    .line_height(sp(if big { 13. } else { 11. }))
                    .max_h(sp(if big { 26. } else { 22. }))
                    .overflow_hidden()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::text())
                    .child(f.name.clone()),
            )
            .child(Self::cost_row(&f.cost))
            .when(size != Size::Small, |d| {
                d.child(div().text_size(sp(8.)).line_height(sp(10.)).max_h(sp(20.)).overflow_hidden().text_color(theme::muted()).child(f.type_line.clone()))
            })
    }

    fn card_face(&self, f: Face, size: Size, mark: Mark, cx: &mut Context<Self>) -> AnyElement {
        let id = f.id;
        let clickable = self.model.state.prompt.is_some() && !self.model.is_watching();
        let hover_face = f.clone();
        let pin_face = f.clone();
        let (w, h) = size.dims();
        self.card_visual(&f, w, h, size, mark)
            .child(super::combat::spot(&self.spots, id))
            .id(SharedString::from(format!("card-{id}")))
            .when(clickable, |d| d.cursor_pointer())
            .on_hover(cx.listener(move |this, on: &bool, _, cx| this.set_hover(&hover_face, *on, cx)))
            .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, _, _, cx| this.toggle_pin(&pin_face, cx)))
            .on_click(cx.listener(move |this, _, _, cx| this.click(id, cx)))
            .into_any_element()
    }

    /// A card drawn at `w`×`h` with its overlays and border, no listeners (the
    /// fan hand puts its own hit strips over these).
    fn card_visual(&self, f: &Face, w: f32, h: f32, size: Size, mark: Mark) -> gpui::Div {
        // Tapped: turned sideways like a real card (landscape box, art rotated 90° CW).
        let (w, h) = if f.tapped { (h, w) } else { (w, h) };
        let border = match mark {
            Mark::Clickable => theme::accent(),
            Mark::Playable => theme::good(),
            Mark::None => theme::border(),
        };
        let art = f.art.as_ref().and_then(art::ready);
        let mut badges: Vec<AnyElement> = Vec::new();
        if f.damage > 0 {
            badges.push(Self::badge(format!("{} dmg", f.damage), theme::error()).into_any_element());
        }
        for (name, n) in &f.counters {
            badges.push(Self::badge(format!("{n} {name}"), theme::accent()).into_any_element());
        }
        if f.sick {
            badges.push(Self::badge("sick".to_string(), theme::faint()).into_any_element());
        }
        match self.model.state.view.as_ref().and_then(|v| super::combat::role(&v.combat, f.id)) {
            Some(super::combat::Link::Attack) => badges.insert(0, Self::chip("ATTACKING".into(), theme::error()).into_any_element()),
            Some(super::combat::Link::Block) => badges.insert(0, Self::chip("BLOCKING".into(), theme::accent()).into_any_element()),
            None => {}
        }
        for a in &f.attached {
            badges.push(Self::badge(format!("+ {a}"), theme::whisper()).into_any_element());
        }
        // P/T on top of the art too: it is the *current* value, not the printed one.
        let stats = f.stats.clone().filter(|_| art.is_none() || !matches!(size, Size::Hand | Size::Fan));
        let glow = matches!(mark, Mark::Playable | Mark::Clickable) && size == Size::Fan;
        div()
            .relative()
            .flex_none()
            .w(px(w))
            .h(px(h))
            .rounded(px(5.))
            .overflow_hidden()
            .bg(theme::panel_alt())
            .when(f.tapped, |d| d.opacity(0.9))
            .when(glow, |d| {
                d.shadow(vec![gpui::BoxShadow { color: border.into(), offset: gpui::point(px(0.), px(0.)), blur_radius: px(12.), spread_radius: px(1.) }])
            })
            .map(|d| match &art {
                Some(a) => {
                    let pic = if f.tapped { a.tapped.clone() } else { a.small.clone() };
                    d.child(img(pic).absolute().inset_0().size_full().rounded(px(5.)).object_fit(ObjectFit::Cover))
                }
                None => d.child(Self::text_face(f, size)),
            })
            // Overlays: badges top-left, P/T bottom-right.
            .child(div().absolute().top(px(3.)).left(px(3.)).right(px(3.)).flex().flex_col().items_start().gap(px(1.)).children(badges))
            .child(
                div()
                    .absolute()
                    .bottom(px(3.))
                    .left(px(3.))
                    .right(px(3.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(div().flex_1())
                    .when_some(stats, |d, s| d.child(Self::chip(s, theme::text()))),
            )
            // Border last so it draws over the art.
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(5.))
                    .border_2()
                    .border_color(border),
            )
    }

    fn badge(text: String, colour: Rgba) -> impl IntoElement {
        div().px(sp(3.)).rounded(px(3.)).border_1().border_color(colour).bg(gpui::rgba(0x000000b0)).text_size(sp(9.)).text_color(colour).child(text)
    }

    /// Solid label that reads on top of card art.
    fn chip(text: String, colour: Rgba) -> impl IntoElement {
        div().px(sp(3.)).rounded(px(3.)).bg(gpui::rgba(0x000000c8)).text_size(sp(9.)).font_weight(FontWeight::BOLD).text_color(colour).child(text)
    }

    /// The hovered (else pinned) card, large, with its rules text.
    fn preview(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (f, pinned) = match (&self.hovered, &self.pinned) {
            (Some(h), _) => (h, false),
            (None, Some(p)) => (p, true),
            (None, None) => return None,
        };
        let art = f.art.as_ref().and_then(art::ready);
        let info = art::info(&f.set, &f.number, &f.name);
        let rules: Vec<String> = if f.rules.is_empty() { info.map(|i| i.rules.clone()).unwrap_or_default() } else { f.rules.iter().map(|r| strip_html(r)).collect() };
        let type_line = if f.type_line.is_empty() { info.map(|i| i.type_line()).unwrap_or_default() } else { f.type_line.clone() };
        let printing = match info {
            Some(i) => format!("{} #{} · {}", f.set, f.number, i.rarity.to_lowercase()),
            None if !f.set.is_empty() => format!("{} #{}", f.set, f.number),
            None => String::new(),
        };
        let (w, h) = (250. * ui(), 349. * ui());
        let picture = match art {
            Some(a) => img(a.large).w(px(w)).h(px(h)).rounded(px(10.)).object_fit(ObjectFit::Contain).into_any_element(),
            None => div().relative().w(px(w)).h(px(h)).rounded(px(10.)).overflow_hidden().child(Self::text_face(f, Size::Hand)).into_any_element(),
        };
        Some(
            div()
                .id("card-preview")
                .absolute()
                .top(px(8.))
                .right(px(8.))
                .w(px(w + 20.))
                .flex()
                .flex_col()
                .gap_1()
                .p(px(10.))
                .rounded_lg()
                .bg(theme::panel())
                .border_1()
                .border_color(if pinned { theme::accent() } else { theme::border() })
                .shadow_lg()
                .child(picture)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().text_sm().font_weight(FontWeight::BOLD).text_color(theme::text()).child(f.name.clone()))
                        .child(Self::cost_row(&f.cost)),
                )
                .child(div().text_xs().text_color(theme::muted()).child(type_line))
                .children(rules.into_iter().take(8).map(|r| div().text_xs().text_color(theme::text()).child(r)))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .text_xs()
                        .text_color(theme::faint())
                        .child(div().flex_1().child(printing))
                        .when_some(f.stats.clone(), |d, s| d.child(div().font_weight(FontWeight::BOLD).text_color(theme::text()).child(s))),
                )
                .when(pinned, |d| {
                    d.child(div().text_xs().text_color(theme::faint()).child("Pinned — click to close"))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pinned = None;
                            cx.notify();
                        }))
                })
                .into_any_element(),
        )
    }

    fn mark_of(&self, id: Uuid, clickable: &HashSet<Uuid>) -> Mark {
        if clickable.contains(&id) {
            Mark::Clickable
        } else if self.model.state.is_playable(id) {
            Mark::Playable
        } else {
            Mark::None
        }
    }

    fn battlefield_rows(&self, p: &PlayerView, mine: bool, clickable: &HashSet<Uuid>, cx: &mut Context<Self>) -> impl IntoElement {
        let st = &self.model.state;
        let b = gm::battlefield(p);
        let faces = |list: &[&PermanentView]| -> Vec<(Face, Mark)> {
            list.iter()
                .map(|perm| {
                    let att = gm::attachments(st, perm).into_iter().map(|a| a.name.clone()).collect();
                    (Face::perm(perm, att), self.mark_of(perm.id, clickable))
                })
                .collect()
        };
        let (creatures, lands, other) = (faces(&b.creatures), faces(&b.lands), faces(&b.other));
        let row = |label: &'static str, items: Vec<(Face, Mark)>, size: Size, cx: &mut Context<Self>| {
            let n = items.len();
            let cards: Vec<AnyElement> = items.into_iter().map(|(f, m)| self.card_face(f, size, m, cx)).collect();
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap_2()
                .min_h(px(size.dims().1 + 6.))
                .child(div().w(tp(56.)).flex_none().pt_1().text_size(tp(9.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::faint()).child(format!("{} {n}", label.to_uppercase())))
                // Centred so sideways (tapped) cards line up with upright ones.
                .child(div().flex_1().min_w_0().flex().flex_row().flex_wrap().items_center().gap_2().children(cards))
        };
        let creature_row = row("Creatures", creatures, Size::Permanent, cx);
        let other_row = (!other.is_empty()).then(|| row("Other", other, Size::Permanent, cx));
        let land_row = row("Lands", lands, Size::Land, cx);
        // Lands sit on the outside edge: top for the opponent, bottom for you.
        let col = div().flex().flex_col().gap_1().px_3().py_1();
        if mine {
            col.child(creature_row).children(other_row).child(land_row)
        } else {
            col.child(land_row).children(other_row).child(creature_row)
        }
    }

    /// The open question and its controls, for whichever layout shows them.
    fn prompt_parts(&self, cx: &mut Context<Self>) -> PromptParts {
        let st = &self.model.state;
        let mut controls: Vec<AnyElement> = Vec::new();
        let mut extra: Option<AnyElement> = None;
        let message: String = match &st.prompt {
            None if self.model.is_over() => "Game over.".into(),
            None if st.view.is_none() => "Joining the game…".into(),
            None => {
                let s = strip_html(&st.status);
                match (s.is_empty(), self.model.is_watching()) {
                    (true, true) => "Watching — read-only.".into(),
                    (true, false) => "Waiting for the other players…".into(),
                    (false, true) => format!("Watching · {s}"),
                    (false, false) => s,
                }
            }
            Some(p) => {
                let (left, right) = p.buttons();
                match p.kind {
                    PromptKind::Amount | PromptKind::MultiAmount => {
                        let hint = if p.kind == PromptKind::Amount { format!("{}–{}", p.min, p.max) } else { format!("{} numbers", p.amounts.len()) };
                        controls.push(div().w(px(120.)).child(self.amount.clone()).into_any_element());
                        controls.push(div().text_xs().text_color(theme::faint()).child(hint).into_any_element());
                        controls.push(widgets::button("amount-ok", "OK", Btn::Primary, true).on_click(cx.listener(|this, _, _, cx| this.submit_amount(cx))).into_any_element());
                    }
                    PromptKind::Choice => {
                        let items = p.choice_items();
                        let list: Vec<AnyElement> = items
                            .into_iter()
                            .enumerate()
                            .map(|(i, (key, label))| {
                                widgets::button(("choice", i), strip_html(&label), Btn::Secondary, true)
                                    .on_click(cx.listener(move |this, _, _, cx| this.answer(Answer::Text(key.clone()), cx)))
                                    .into_any_element()
                            })
                            .collect();
                        extra = Some(div().flex().flex_row().flex_wrap().gap_1().children(list).into_any_element());
                        if !right.is_empty() && !p.required {
                            controls.push(widgets::button("prompt-right", right.clone(), Btn::Secondary, true).on_click(cx.listener(|this, _, _, cx| this.answer(Answer::Bool(false), cx))).into_any_element());
                        }
                    }
                    PromptKind::Ability => {
                        let list: Vec<AnyElement> = p
                            .abilities
                            .iter()
                            .enumerate()
                            .map(|(i, (id, text))| {
                                let id = *id;
                                widgets::button(("ability", i), strip_html(text), Btn::Secondary, true)
                                    .on_click(cx.listener(move |this, _, _, cx| this.answer(Answer::Click(id), cx)))
                                    .into_any_element()
                            })
                            .collect();
                        extra = Some(div().flex().flex_col().gap_1().children(list).into_any_element());
                    }
                    PromptKind::Pile => {
                        let pile = |cards: &[CardView]| cards.iter().map(|c| c.name.clone()).collect::<Vec<_>>().join(", ");
                        extra = Some(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .text_xs()
                                .text_color(theme::muted())
                                .child(format!("Pile 1: {}", pile(&p.cards)))
                                .child(format!("Pile 2: {}", pile(&p.cards2)))
                                .into_any_element(),
                        );
                    }
                    PromptKind::Target if !p.cards.is_empty() && p.triggers.is_empty() => {
                        let clickable: HashSet<Uuid> = st.clickable().into_iter().collect();
                        let faces: Vec<(Face, Mark)> = p.cards.iter().map(|c| (Face::card(c), if clickable.contains(&c.id) { Mark::Clickable } else { Mark::None })).collect();
                        let cards: Vec<AnyElement> = faces.into_iter().map(|(f, m)| self.card_face(f, Size::Small, m, cx)).collect();
                        extra = Some(div().id("pick-cards").flex().flex_row().gap_2().overflow_x_scroll().children(cards).into_any_element());
                    }
                    PromptKind::PlayMana => {
                        if let Some(me) = st.me() {
                            for (i, (m, n)) in gm::pool(me).into_iter().enumerate() {
                                let (bg, fg) = Self::mana_colour(gm::mana_letter(&m));
                                let mm: ManaType = m.clone();
                                controls.push(
                                    div()
                                        .id(("pool", i))
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .bg(bg)
                                        .text_color(fg)
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .cursor_pointer()
                                        .child(format!("Pay {} ({n})", gm::mana_letter(&m)))
                                        .on_click(cx.listener(move |this, _, _, cx| this.answer(Answer::Mana(mm.clone()), cx)))
                                        .into_any_element(),
                                );
                            }
                        }
                    }
                    _ => {}
                }
                if !matches!(p.kind, PromptKind::Amount | PromptKind::MultiAmount | PromptKind::Choice) {
                    if let Some(sp) = p.special_button() {
                        controls.push(widgets::button("prompt-special", sp, Btn::Secondary, true).on_click(cx.listener(|this, _, _, cx| this.answer(Answer::Special, cx))).into_any_element());
                    }
                    if !left.is_empty() {
                        controls.push(widgets::button("prompt-left", left, Btn::Primary, true).on_click(cx.listener(|this, _, _, cx| this.answer(Answer::Bool(true), cx))).into_any_element());
                    }
                    if !right.is_empty() {
                        controls.push(widgets::button("prompt-right", right, Btn::Secondary, true).on_click(cx.listener(|this, _, _, cx| this.answer(Answer::Bool(false), cx))).into_any_element());
                    }
                }
                strip_html(&p.message)
            }
        };
        let waiting = st.prompt.is_none();
        let error = self.error.clone().or_else(|| self.join_error.clone().map(|e| format!("Could not join the game: {e}")));
        PromptParts { message, controls, extra, error, waiting }
    }

    /// The prompt bar along the bottom (Classic layout), with the pass buttons
    /// when they sit there.
    fn prompt_bar(&self, passes: Option<AnyElement>, cx: &mut Context<Self>) -> impl IntoElement {
        let PromptParts { message, controls, extra, error, waiting } = self.prompt_parts(cx);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .px_3()
            .py_2()
            .bg(theme::panel())
            .border_t_1()
            .border_color(if waiting { theme::border() } else { theme::accent() })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(div().size(px(8.)).flex_none().rounded_full().bg(if waiting { theme::faint() } else { theme::accent() }))
                    .child(div().flex_1().min_w_0().text_sm().font_weight(if waiting { FontWeight::NORMAL } else { FontWeight::SEMIBOLD }).text_color(if waiting { theme::muted() } else { theme::text() }).child(message))
                    .children(controls),
            )
            .children(extra)
            .when_some(error, |d, e| d.child(div().text_xs().text_color(theme::error()).child(e)))
            .children(passes)
    }

    fn log_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lines = self.model.log.iter().map(|l| {
            div().px_3().py(px(2.)).text_xs().text_color(if l.kind == LineKind::Local { theme::warn() } else { theme::muted() }).child(format!("{}  {}", l.time, l.text))
        });
        let messages = self.model.state.messages.iter().map(|m| div().px_3().py(px(2.)).text_xs().text_color(theme::warn()).child(strip_html(m)));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .bg(theme::panel())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .px_3()
                    .py_1()
                    .border_b_1()
                    .border_color(theme::border())
                    .child(div().flex_1().text_xs().font_weight(FontWeight::BOLD).text_color(theme::muted()).child(format!("GAME LOG & CHAT · {}", self.model.log.len())))
                    .child(
                        div()
                            .id("log-collapse")
                            .px_2()
                            .rounded_md()
                            .text_sm()
                            .text_color(theme::muted())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::row_hover()).text_color(theme::text()))
                            .child("⟩")
                            .on_click(cx.listener(|this, _, _, cx| this.set_log_collapsed(true, cx))),
                    ),
            )
            .child(widgets::scroll_area("game-log", &self.log_scroll, div().py_1().children(lines).children(messages)).flex_1().min_h_0())
    }

    fn result_banner(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let text = self.model.result()?;
        let won = self.model.state.end_info.as_ref().map(|i| i.won);
        Some(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .px_4()
                .py_3()
                .bg(match won {
                    Some(true) => gpui::rgba(0x4ade8033),
                    Some(false) => gpui::rgba(0xf8717133),
                    None => gpui::rgba(0x7c6cf633),
                })
                .border_b_1()
                .border_color(theme::border())
                .child(div().flex_1().text_base().font_weight(FontWeight::BOLD).text_color(theme::text()).child(text))
                .child(widgets::button("back-lobby", "Back to lobby", Btn::Primary, true).on_click(cx.listener(|this, _, _, cx| this.back(cx)))),
        )
    }

    fn request_modal(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let r = self.model.request.as_ref()?;
        let buttons: Vec<AnyElement> = [(1usize, &r.button1_text), (2, &r.button2_text), (3, &r.button3_text)]
            .into_iter()
            .filter(|(_, t)| !t.is_empty())
            .map(|(n, t)| {
                let kind = if n == 1 { Btn::Secondary } else { Btn::Primary };
                widgets::button(("req", n), t.clone(), kind, true).on_click(cx.listener(move |this, _, _, cx| this.request_button(n, cx))).into_any_element()
            })
            .collect();
        Some(widgets::modal(
            widgets::card()
                .w(px(460.))
                .child(widgets::title(if r.title.is_empty() { "Question".to_string() } else { r.title.clone() }, strip_html(&r.message)))
                .child(div().flex().flex_row().justify_end().gap_2().children(buttons)),
        ))
    }
}

#[cfg(test)]
mod tests {
    use gpui::{px, size};

    #[test]
    fn window_scale_grows_with_the_smaller_side() {
        assert_eq!(super::window_scale(size(px(1000.), px(700.))), 1.);
        assert_eq!(super::window_scale(size(px(2480.), px(1600.))), 2.);
        // Wide but short: height decides.
        assert_eq!(super::window_scale(size(px(3000.), px(1000.))), 1.25);
        assert_eq!(super::window_scale(size(px(8000.), px(8000.))), 2.5);
        assert_eq!(super::text_scale(size(px(2480.), px(1600.))), 1.5);
    }
}
