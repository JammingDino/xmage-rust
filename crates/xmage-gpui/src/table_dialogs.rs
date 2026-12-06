//! New Table and Join Table dialogs (Java `NewTableDialog` / `JoinTableDialog`),
//! and the deck picker both use.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{div, prelude::*, px, AnyElement, Context, Entity, EventEmitter, Focusable, PathPromptOptions, ScrollHandle, SharedString, Window};
use xmage_client_core::tables::{player_type_label, PlayerType};

use crate::input::{Submitted, TextInput};
use crate::model::{Session, TableRow};
use crate::settings::{self, DeckSource};
use crate::table_model::{self, computer_name, NewTableForm, ServerInfo, SKILL_RANGE, WINS_RANGE};
use crate::theme;
use crate::widgets::{self, Btn, Tone};

/// What a table dialog tells the lobby.
pub enum DialogEvent {
    Close,
    /// Seated (or about to be); the waiting panel follows on `JOINED_TABLE`.
    Done,
}

// ---------------------------------------------------------------------------
// Deck picker

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DeckMode {
    /// Computer seats: play the creator's deck.
    Same,
    Basic,
    Test,
    File,
}

pub struct DeckPicker {
    id: &'static str,
    allow_same: bool,
    mode: DeckMode,
    file: Option<PathBuf>,
    /// Deck name and size, or why it can't be read.
    summary: Result<String, String>,
}

impl DeckPicker {
    /// `initial = None` means "same as mine" (only with `allow_same`).
    pub fn new(id: &'static str, initial: Option<DeckSource>, allow_same: bool) -> Self {
        let (mode, file) = match initial {
            None if allow_same => (DeckMode::Same, None),
            None | Some(DeckSource::BasicLands) => (DeckMode::Basic, None),
            Some(DeckSource::TestDeck) => (DeckMode::Test, None),
            Some(DeckSource::File(p)) => (DeckMode::File, Some(p)),
        };
        let mut p = DeckPicker { id, allow_same, mode, file, summary: Ok(String::new()) };
        p.refresh_summary();
        p
    }

    /// `Ok(None)` = same as mine.
    pub fn value(&self) -> anyhow::Result<Option<DeckSource>> {
        match self.mode {
            DeckMode::Same => Ok(None),
            DeckMode::Basic => Ok(Some(DeckSource::BasicLands)),
            DeckMode::Test => Ok(Some(DeckSource::TestDeck)),
            DeckMode::File => match &self.file {
                Some(p) => Ok(Some(DeckSource::File(p.clone()))),
                None => anyhow::bail!("Choose a deck file (.dck)"),
            },
        }
    }

    fn refresh_summary(&mut self) {
        self.summary = match self.value() {
            Ok(None) => Ok("Computer players use your deck".into()),
            Ok(Some(src)) => table_model::deck_summary(&src).map_err(|e| format!("{e:#}")),
            Err(e) => Err(format!("{e:#}")),
        };
    }

    fn set_mode(&mut self, mode: DeckMode, cx: &mut Context<Self>) {
        self.mode = mode;
        if mode == DeckMode::File && self.file.is_none() {
            self.browse(cx);
        }
        self.refresh_summary();
        cx.notify();
    }

    fn browse(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Choose deck".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(p) = paths.into_iter().next() {
                    this.update(cx, |this, cx| {
                        this.file = Some(p);
                        this.mode = DeckMode::File;
                        this.refresh_summary();
                        cx.notify();
                    })
                    .ok();
                }
            }
        })
        .detach();
    }
}

impl Render for DeckPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = self.id;
        let seg = |n: usize, label: &'static str, m: DeckMode, cx: &mut Context<Self>| {
            widgets::segment((id, n), label, self.mode == m).on_click(cx.listener(move |this, _, _, cx| this.set_mode(m, cx)))
        };
        let mut segs = widgets::segmented();
        if self.allow_same {
            segs = segs.child(seg(0, "Same as mine", DeckMode::Same, cx));
        }
        segs = segs
            .child(seg(1, "Basic lands", DeckMode::Basic, cx))
            .child(seg(3, "Red-green (built-in)", DeckMode::Test, cx))
            .child(seg(2, "Deck file…", DeckMode::File, cx));
        let file_row = (self.mode == DeckMode::File).then(|| {
            let path = self.file.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "No file chosen".into());
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px_3()
                        .py(px(6.))
                        .rounded_md()
                        .bg(theme::field())
                        .border_1()
                        .border_color(theme::border())
                        .text_sm()
                        .text_color(if self.file.is_some() { theme::text() } else { theme::faint() })
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(path),
                )
                .child(widgets::button((id, 9usize), "Browse…", Btn::Secondary, true).on_click(cx.listener(|this, _, _, cx| this.browse(cx))))
        });
        let (colour, text) = match &self.summary {
            Ok(s) => (theme::muted(), s.clone()),
            Err(e) => (theme::error(), e.clone()),
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().flex().child(segs))
            .children(file_row)
            .when(!text.is_empty(), |d| d.child(div().text_xs().text_color(colour).child(text)))
    }
}

// ---------------------------------------------------------------------------
// New table

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Menu {
    GameType,
    DeckType,
}

pub struct NewTableDialog {
    session: Arc<Session>,
    info: Option<ServerInfo>,
    form: NewTableForm,
    name: Entity<TextInput>,
    password: Entity<TextInput>,
    my_deck: Entity<DeckPicker>,
    ai_deck: Entity<DeckPicker>,
    open: Option<Menu>,
    seats_scroll: ScrollHandle,
    /// The menu just closed by a click outside it, so the same click on its
    /// button does not reopen it.
    just_closed: Option<(Menu, Instant)>,
    status: Option<(Tone, SharedString)>,
    busy: bool,
}

impl EventEmitter<DialogEvent> for NewTableDialog {}

impl NewTableDialog {
    pub fn new(session: Arc<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let saved = settings::shared().get().new_table.clone();
        let form = NewTableForm::from_settings(&saved, &ServerInfo::default());
        let me = session.user().to_string();
        let name = cx.new(|cx| TextInput::new(cx, format!("{me}'s table"), saved.name.clone()));
        let password = cx.new(|cx| TextInput::new(cx, "(none — anyone may join)", ""));
        for i in [&name, &password] {
            cx.subscribe(i, |this, _, _: &Submitted, cx| this.create(cx)).detach();
        }
        let my_deck = cx.new(|_| DeckPicker::new("my-deck", Some(saved.deck.clone()), false));
        let ai_deck = cx.new(|_| DeckPicker::new("ai-deck", saved.ai_deck.clone(), true));
        window.focus(&name.focus_handle(cx));

        let s = session.clone();
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { s.server_info() }).await;
            this.update(cx, |this, cx| {
                match r {
                    Ok(info) => {
                        this.form = NewTableForm::from_settings(&settings::shared().get().new_table, &info);
                        this.info = Some(info);
                    }
                    Err(e) => this.status = Some((Tone::Error, format!("Could not read the server's game types: {e:#}").into())),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();

        NewTableDialog { session, info: None, form, name, password, my_deck, ai_deck, open: None, seats_scroll: ScrollHandle::new(), just_closed: None, status: None, busy: false }
    }

    fn toggle_menu(&mut self, m: Menu, cx: &mut Context<Self>) {
        let reopen_guard = matches!(self.just_closed, Some((j, t)) if j == m && t.elapsed() < Duration::from_millis(300));
        self.open = if self.open == Some(m) || reopen_guard { None } else { Some(m) };
        self.just_closed = None;
        cx.notify();
    }

    fn close_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(m) = self.open.take() {
            self.just_closed = Some((m, Instant::now()));
            cx.notify();
        }
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(info) = self.info.clone() else {
            self.status = Some((Tone::Info, "Still loading the server's game types…".into()));
            cx.notify();
            return;
        };
        let mine = match self.my_deck.read(cx).value() {
            Ok(Some(d)) => d,
            Ok(None) => DeckSource::BasicLands,
            Err(e) => return self.fail(format!("Your deck: {e:#}"), cx),
        };
        let mut form = self.form.clone();
        let all_own = form.seats.iter().enumerate().skip(1).filter(|(_, p)| table_model::is_computer(p)).all(|(i, _)| form.seat_decks.get(i).is_some_and(Option::is_some));
        let ai = match self.ai_deck.read(cx).value() {
            Ok(v) => v,
            Err(e) if form.has_computers() && !all_own => return self.fail(format!("Computer deck: {e:#}"), cx),
            Err(_) => None,
        };
        form.name = self.name.read(cx).text();
        form.password = self.password.read(cx).text();
        form.deck = mine;
        form.ai_deck = ai;
        form.fit(&info);
        // Remember everything but the password, like the Java client's newTable* prefs.
        let (_, saved) = settings::shared().update(|s| s.new_table = form.to_settings(&s.new_table));
        if let Err(e) = saved {
            tracing::warn!("saving new-table settings: {e:#}");
        }
        self.busy = true;
        self.status = Some((Tone::Info, format!("Creating {}…", form.display_name(self.session.user())).into()));
        cx.notify();
        let session = self.session.clone();
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { session.create_table(&form) }).await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match r {
                    Ok(_) => cx.emit(DialogEvent::Done),
                    Err(e) => this.fail(format!("{e:#}"), cx),
                }
            })
            .ok();
        })
        .detach();
    }

    fn fail(&mut self, msg: String, cx: &mut Context<Self>) {
        self.status = Some((Tone::Error, msg.into()));
        cx.notify();
    }

    fn select(&self, which: Menu, id: &'static str, current: &str, options: Vec<String>, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.open == Some(which);
        let items: Vec<AnyElement> = options
            .into_iter()
            .enumerate()
            .map(|(i, o)| {
                let sel = o == current;
                widgets::select_item((id, i), o.clone(), sel)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let info = this.info.clone().unwrap_or_default();
                        match which {
                            Menu::GameType => this.form.set_game_type(&o, &info),
                            Menu::DeckType => this.form.deck_type = o.clone(),
                        }
                        this.open = None;
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        let shown = if current.is_empty() { "Loading…".to_string() } else { current.to_string() };
        div()
            .flex()
            .flex_col()
            .child(widgets::select_button(id, shown, open).when(self.info.is_some(), |b| b.on_click(cx.listener(move |this, _, _, cx| this.toggle_menu(which, cx)))))
            .when(open, |d| {
                d.child(widgets::select_menu(
                    div().id((id, 1000usize)).on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_menu(cx))),
                    360.,
                    items,
                ))
            })
    }

    /// Pick a .dck for computer seat `i`.
    fn browse_seat_deck(&mut self, i: usize, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(format!("Deck for {}", computer_name(i)).into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(p) = paths.into_iter().next() {
                    this.update(cx, |this, cx| {
                        let src = DeckSource::File(p);
                        match table_model::deck_summary(&src) {
                            Ok(_) => {
                                if let Some(d) = this.form.seat_decks.get_mut(i) {
                                    *d = Some(src);
                                }
                                this.status = None;
                            }
                            Err(e) => this.status = Some((Tone::Error, format!("{}'s deck: {e:#}", computer_name(i)).into())),
                        }
                        cx.notify();
                    })
                    .ok();
                }
            }
        })
        .detach();
    }

    fn seats(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let info = self.info.clone().unwrap_or_default();
        let choices = info.seat_choices();
        let (lo, hi) = self.form.seat_range(&info);
        let n = self.form.seats.len();
        let me = self.session.user().to_string();
        let rows = self.form.seats.iter().enumerate().map(|(i, p)| {
            let who: SharedString = if i == 0 {
                format!("{me} (you)").into()
            } else if *p == PlayerType::HUMAN {
                "Open seat".into()
            } else {
                computer_name(i).into()
            };
            // A computer's own deck, under its row: click to pick a file, × to go back to the computer deck.
            let deck_row = (i > 0 && table_model::is_computer(p)).then(|| {
                let own = self.form.seat_decks.get(i).cloned().flatten();
                let label = match &own {
                    Some(d) => table_model::deck_label(d),
                    None => "Computer deck (below)".into(),
                };
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .pl(px(30.))
                    .child(div().text_xs().text_color(theme::faint()).child("Deck"))
                    .child(
                        div()
                            .id(SharedString::from(format!("seat-deck-{i}")))
                            .flex_1()
                            .min_w_0()
                            .px_2()
                            .py(px(2.))
                            .rounded_md()
                            .border_1()
                            .border_color(theme::border())
                            .bg(theme::panel())
                            .text_xs()
                            .text_color(if own.is_some() { theme::text() } else { theme::muted() })
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .cursor_pointer()
                            .hover(|s| s.border_color(theme::accent()))
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| this.browse_seat_deck(i, cx))),
                    )
                    .when(own.is_some(), |d| {
                        d.child(widgets::button(SharedString::from(format!("seat-deck-x-{i}")), "×", Btn::Ghost, true).on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(d) = this.form.seat_decks.get_mut(i) {
                                *d = None;
                            }
                            cx.notify();
                        })))
                    })
            });
            let kind: AnyElement = if i == 0 {
                div().text_xs().text_color(theme::muted()).child("Human").into_any_element()
            } else {
                widgets::segmented()
                    .children(choices.iter().enumerate().map(|(k, c)| {
                        let c2 = c.clone();
                        widgets::segment(SharedString::from(format!("seat-{i}-{k}")), short_type(c), c == p).on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(s) = this.form.seats.get_mut(i) {
                                *s = c2.clone();
                            }
                            cx.notify();
                        }))
                    }))
                    .into_any_element()
            };
            div()
                .flex()
                .flex_col()
                .gap_1()
                .px_3()
                .py(px(6.))
                .when(i % 2 == 1, |d| d.bg(theme::panel_alt()))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .child(div().w(px(18.)).text_xs().text_color(theme::faint()).child(format!("{}", i + 1)))
                        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_sm().text_color(if i > 0 && *p == PlayerType::HUMAN { theme::muted() } else { theme::text() }).child(who))
                        .child(kind),
                )
                .children(deck_row)
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(widgets::label(format!("PLAYERS ({lo}–{hi} for this game type)")).flex_1())
                    .child(widgets::stepper(
                        "seat-count",
                        n.to_string(),
                        n > lo,
                        n < hi,
                        |b| b.on_click(cx.listener(move |this, _, _, cx| {
                            let info = this.info.clone().unwrap_or_default();
                            this.form.set_seat_count(n - 1, &info);
                            cx.notify();
                        })),
                        |b| b.on_click(cx.listener(move |this, _, _, cx| {
                            let info = this.info.clone().unwrap_or_default();
                            this.form.set_seat_count(n + 1, &info);
                            cx.notify();
                        })),
                    )),
            )
            .child(
                widgets::scroll_area("seat-list", &self.seats_scroll, div().max_h(crate::game::view::tp(240.)).children(rows))
                    .rounded_md()
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::field()),
            )
    }
}

/// Seat type labels short enough for a segmented control.
fn short_type(p: &PlayerType) -> String {
    match p {
        PlayerType::HUMAN => "Human".into(),
        PlayerType::COMPUTER_MAD => "Computer (Mad)".into(),
        PlayerType::COMPUTER_MONTE_CARLO => "Computer (MC)".into(),
        other => player_type_label(other),
    }
}

impl Render for NewTableDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let info = self.info.clone().unwrap_or_default();
        let game_types: Vec<String> = info.game_types.iter().map(|g| g.name.clone()).collect();
        let deck_types = info.deck_types.clone();
        let (gt, dt) = (if self.info.is_some() { self.form.game_type.clone() } else { String::new() }, if self.info.is_some() { self.form.deck_type.clone() } else { String::new() });
        let f = &self.form;
        let (wins, skill) = (f.wins, f.ai_skill);
        let computers = f.has_computers();
        let busy = self.busy;
        let ready = self.info.is_some() && !busy;

        let left = div()
            .flex()
            .flex_col()
            .gap_4()
            .w(crate::game::view::tp(360.))
            .flex_none()
            .child(widgets::field("TABLE NAME", self.name.clone()))
            .child(widgets::field("GAME TYPE", self.select(Menu::GameType, "game-type", &gt, game_types, cx)))
            .child(widgets::field("DECK TYPE", self.select(Menu::DeckType, "deck-type", &dt, deck_types, cx)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_4()
                    .child(widgets::field(
                        "WINS NEEDED",
                        widgets::stepper(
                            "wins",
                            wins.to_string(),
                            wins > WINS_RANGE.0,
                            wins < WINS_RANGE.1,
                            |b| b.on_click(cx.listener(|this, _, _, cx| {
                                this.form.wins -= 1;
                                cx.notify();
                            })),
                            |b| b.on_click(cx.listener(|this, _, _, cx| {
                                this.form.wins += 1;
                                cx.notify();
                            })),
                        ),
                    ))
                    .child(div().flex_1().child(widgets::field("PASSWORD", self.password.clone()))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(widgets::checkbox("spectators", "Spectators allowed", f.spectators).on_click(cx.listener(|this, _, _, cx| {
                        this.form.spectators = !this.form.spectators;
                        cx.notify();
                    })))
                    .child(widgets::checkbox("rollback", "Allow rollback requests", f.rollback).on_click(cx.listener(|this, _, _, cx| {
                        this.form.rollback = !this.form.rollback;
                        cx.notify();
                    }))),
            );

        let right = div()
            .flex()
            .flex_col()
            .gap_4()
            .flex_1()
            .min_w_0()
            .child(self.seats(cx))
            .child(widgets::field("YOUR DECK", self.my_deck.clone()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .when(!computers, |d| d.opacity(0.45))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .child(widgets::label("COMPUTER PLAYERS").flex_1())
                            .child(div().text_xs().text_color(theme::muted()).mr_2().child("Skill"))
                            .child(widgets::stepper(
                                "skill",
                                skill.to_string(),
                                skill > SKILL_RANGE.0,
                                skill < SKILL_RANGE.1,
                                |b| b.on_click(cx.listener(|this, _, _, cx| {
                                    this.form.ai_skill -= 1;
                                    cx.notify();
                                })),
                                |b| b.on_click(cx.listener(|this, _, _, cx| {
                                    this.form.ai_skill += 1;
                                    cx.notify();
                                })),
                            )),
                    )
                    .child(self.ai_deck.clone()),
            );

        widgets::card()
            .w(crate::game::view::tp(900.))
            .max_h_full()
            .child(widgets::title("New table", format!("Create a table in the main room of {}", self.session.server)))
            .child(div().flex().flex_row().gap_6().child(left).child(right))
            .when_some(self.status.clone(), |d, (tone, text)| d.child(widgets::notice(tone, text)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().text_xs().text_color(theme::faint()).child(if self.info.is_some() {
                        "Last used values are remembered (except the password)."
                    } else {
                        "Loading game types from the server…"
                    }))
                    .child(widgets::button("new-table-cancel", "Cancel", Btn::Secondary, true).on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEvent::Close))))
                    .child(
                        widgets::button("new-table-create", if busy { "Creating…" } else { "Create" }, Btn::Primary, ready)
                            .min_w(px(96.))
                            .when(ready, |b| b.on_click(cx.listener(|this, _, _, cx| this.create(cx)))),
                    ),
            )
    }
}

// ---------------------------------------------------------------------------
// Join table

pub struct JoinTableDialog {
    session: Arc<Session>,
    table: TableRow,
    deck: Entity<DeckPicker>,
    password: Entity<TextInput>,
    status: Option<(Tone, SharedString)>,
    busy: bool,
}

impl EventEmitter<DialogEvent> for JoinTableDialog {}

impl JoinTableDialog {
    pub fn new(session: Arc<Session>, table: TableRow, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let last = settings::shared().get().new_table.join_deck.clone();
        let deck = cx.new(|_| DeckPicker::new("join-deck", Some(last), false));
        let password = cx.new(|cx| TextInput::new(cx, "table password", "").masked());
        cx.subscribe(&password, |this, _, _: &Submitted, cx| this.join(cx)).detach();
        if table.passworded {
            window.focus(&password.focus_handle(cx));
        }
        JoinTableDialog { session, table, deck, password, status: None, busy: false }
    }

    fn join(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let src = match self.deck.read(cx).value() {
            Ok(Some(d)) => d,
            Ok(None) => DeckSource::BasicLands,
            Err(e) => {
                self.status = Some((Tone::Error, format!("{e:#}").into()));
                cx.notify();
                return;
            }
        };
        let password = if self.table.passworded { self.password.read(cx).text() } else { String::new() };
        if self.table.passworded && password.is_empty() {
            self.status = Some((Tone::Error, "This table needs a password".into()));
            cx.notify();
            return;
        }
        let (_, saved) = settings::shared().update(|s| s.new_table.join_deck = src.clone());
        if let Err(e) = saved {
            tracing::warn!("saving join deck: {e:#}");
        }
        self.busy = true;
        self.status = Some((Tone::Info, format!("Joining {}…", self.table.name).into()));
        cx.notify();
        let session = self.session.clone();
        let id = self.table.id;
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { session.join_table(id, &src, &password) }).await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match r {
                    Ok(()) => cx.emit(DialogEvent::Done),
                    Err(e) => {
                        this.status = Some((Tone::Error, format!("{e:#}").into()));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }
}

impl Render for JoinTableDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.table;
        let busy = self.busy;
        widgets::card()
            .w(crate::game::view::tp(520.))
            .child(widgets::title(format!("Join {}", t.name), format!("{} · {} · owner {} · seats {}", t.game_type, t.deck_type, t.owner, t.seats)))
            .child(widgets::field("DECK", self.deck.clone()))
            .when(t.passworded, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().flex().flex_row().items_center().gap_2().child(widgets::lock_icon()).child(widgets::label("PASSWORD — THIS TABLE IS LOCKED")))
                        .child(self.password.clone()),
                )
            })
            .when_some(self.status.clone(), |d, (tone, text)| d.child(widgets::notice(tone, text)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .child(widgets::button("join-cancel", "Cancel", Btn::Secondary, true).on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEvent::Close))))
                    .child(
                        widgets::button("join-go", if busy { "Joining…" } else { "Join" }, Btn::Primary, !busy)
                            .min_w(px(96.))
                            .when(!busy, |b| b.on_click(cx.listener(|this, _, _, cx| this.join(cx)))),
                    ),
            )
    }
}
