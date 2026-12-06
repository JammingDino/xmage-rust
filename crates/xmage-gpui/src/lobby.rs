//! Lobby screen: tables on the left, users on the right, main-room chat below the tables.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::Receiver;
use gpui::{div, img, prelude::*, px, AnyView, Context, Entity, EventEmitter, Focusable, FontWeight, ScrollHandle, SharedString, Subscription, Task, Window};
use uuid::Uuid;
use xmage_client_core::Event;

use crate::chat::{ChatPanel, SendChat};
use crate::game::view::{GameScreen, GameScreenEvent};
use crate::model::{self, Applied, ChatLine, LobbyState, Sent, Session, TableFilter};
use crate::table_dialogs::{DialogEvent, JoinTableDialog, NewTableDialog};
use crate::waiting::{WaitingEvent, WaitingView};
use crate::widgets::{self, Btn, Tone};
use crate::{table_model, theme};

/// Something the lobby does right after it opens (command line, for screenshots).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupAction {
    /// Open the New Table dialog.
    NewTable,
    /// Create a demo table (you + one computer, basic lands) to show the waiting panel.
    DemoTable,
    /// List all tables instead of only waiting ones.
    ShowAll,
    /// Create a table against a computer player with the built-in deck and
    /// start it at once, to show the game screen.
    DemoGame,
    /// Watch the first running game that allows spectators (waits up to 60 s for one).
    WatchFirst,
}

impl StartupAction {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "new-table" => Some(Self::NewTable),
            "demo-table" => Some(Self::DemoTable),
            "all-tables" => Some(Self::ShowAll),
            "demo-game" => Some(Self::DemoGame),
            "watch-first" => Some(Self::WatchFirst),
            _ => None,
        }
    }
}

/// A dialog or panel over the lobby.
enum Overlay {
    NewTable(Entity<NewTableDialog>),
    Join(Entity<JoinTableDialog>),
    Waiting(Entity<WaitingView>),
}

impl Overlay {
    fn view(&self) -> AnyView {
        match self {
            Overlay::NewTable(v) => v.clone().into(),
            Overlay::Join(v) => v.clone().into(),
            Overlay::Waiting(v) => v.clone().into(),
        }
    }
}

pub enum LobbyEvent {
    /// Back to the login screen; `Some` carries an error to show there.
    LoggedOut(Option<String>),
    /// Show the settings dialog.
    OpenSettings,
}

pub struct LobbyView {
    session: Arc<Session>,
    state: LobbyState,
    chat: Entity<ChatPanel>,
    /// Set once we are leaving, so our own disconnect isn't reported as an error.
    closing: Arc<AtomicBool>,
    filter: TableFilter,
    selected: Option<Uuid>,
    overlay: Option<(Overlay, Subscription)>,
    /// Banner over the table list (game started, table closed, …).
    notice: Option<(Tone, SharedString)>,
    /// Every game we are in (played or watched). All stay live, so a game
    /// that isn't shown keeps its state: the Java server sends `GAME_INIT`
    /// once, after `START_GAME`, and not again when the screen is reopened.
    games: Vec<(Uuid, Entity<GameScreen>, Subscription)>,
    /// The game that replaces the lobby; `None` shows the lobby.
    shown: Option<Uuid>,
    /// Scrollbars: tables, users.
    scrolls: [ScrollHandle; 2],
    _tasks: Vec<Task<()>>,
}

impl EventEmitter<LobbyEvent> for LobbyView {}

impl LobbyView {
    pub fn new(session: Arc<Session>, events: Receiver<Event>, cx: &mut Context<Self>) -> Self {
        let chat = cx.new(ChatPanel::new);
        cx.subscribe(&chat, |this, _, SendChat(text), cx| this.send_chat(text.clone(), cx)).detach();

        let mut state = LobbyState { server: session.server.clone(), ..Default::default() };
        state.push(ChatLine::local(format!("Connected to {} as {}", session.server, session.user())));
        state.push(ChatLine::local(model::plugins().describe()));

        let pump = cx.spawn(async move |this, cx| loop {
            let rx = events.clone();
            let batch = cx.background_executor().spawn(async move { model::drain_events(&rx, Duration::from_millis(250)) }).await;
            let keep_going = this
                .update(cx, |this, cx| match batch {
                    Some(evs) => this.apply_events(evs, cx),
                    None => {
                        this.lost("Connection closed".into(), cx);
                        false
                    }
                })
                .unwrap_or(false);
            if !keep_going {
                break;
            }
        });

        let refresh = cx.spawn(async move |this, cx| loop {
            let Ok(session) = this.read_with(cx, |this, _| this.session.clone()) else { break };
            let snapshot = cx.background_executor().spawn(async move { session.load_lobby() }).await;
            if this.update(cx, |this, cx| if this.state.set_snapshot(snapshot) { cx.notify() }).is_err() {
                break;
            }
            cx.background_executor().timer(model::REFRESH_EVERY).await;
        });

        let mut this = LobbyView {
            session,
            state,
            chat,
            closing: Arc::new(AtomicBool::new(false)),
            filter: TableFilter::Waiting,
            selected: None,
            overlay: None,
            notice: None,
            games: Vec::new(),
            shown: None,
            scrolls: Default::default(),
            _tasks: vec![pump, refresh],
        };
        this.sync_chat(cx);
        this
    }

    pub fn session(&self) -> &Arc<Session> {
        &self.session
    }

    /// For the title bar: "Lobby — server", or the game's "Game · A vs B".
    pub fn subtitle(&self, cx: &gpui::App) -> String {
        match self.shown_game() {
            Some(g) => g.read(cx).subtitle(),
            None => format!("Lobby — {}", self.session.server),
        }
    }

    /// A game (played or watched) is on screen.
    pub fn in_game(&self) -> bool {
        self.shown.is_some()
    }

    fn shown_game(&self) -> Option<&Entity<GameScreen>> {
        let id = self.shown?;
        self.games.iter().find(|(g, ..)| *g == id).map(|(_, v, _)| v)
    }

    pub fn chat(&self) -> &Entity<ChatPanel> {
        &self.chat
    }

    /// Returns false when the pump should stop.
    fn apply_events(&mut self, evs: Vec<Event>, cx: &mut Context<Self>) -> bool {
        let mut chat_changed = false;
        for ev in evs {
            // Game screens see everything first (game callbacks, their chats, requests);
            // each keeps only its own game's.
            if !self.games.is_empty() && (crate::game::model::is_game_event(&ev) || matches!(ev, Event::Chat { chat_id, .. } if chat_id != self.session.chat)) {
                // A request naming no game goes to the one on screen (or the newest).
                let only = matches!(&ev, Event::UserRequest(r) if r.game_id.is_nil()).then(|| self.shown.unwrap_or_else(|| self.games.last().unwrap().0));
                for (id, g, _) in &self.games {
                    if only.is_none_or(|o| o == *id) {
                        g.update(cx, |g, cx| g.apply(&ev, cx));
                    }
                }
                continue;
            }
            match self.state.apply_event(ev, self.session.chat) {
                Applied::Nothing => {}
                Applied::ChatAdded => chat_changed = true,
                Applied::JoinedTable(id) => self.open_waiting(id, cx),
                Applied::GameStarted { table, game, player } => {
                    if matches!(&self.overlay, Some((Overlay::Waiting(w), _)) if w.read(cx).table() == table) {
                        self.overlay = None;
                    }
                    self.open_game(table, game, Some(player), cx);
                }
                Applied::WatchGame { table, game } => self.open_game(table, game, None, cx),
                Applied::Disconnected(why) => {
                    self.lost(why, cx);
                    return false;
                }
            }
        }
        if chat_changed {
            self.sync_chat(cx);
        }
        true
    }

    /// Run a startup action from the command line.
    pub fn startup(&mut self, action: StartupAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            StartupAction::NewTable => self.open_new_table(window, cx),
            StartupAction::ShowAll => {
                self.filter = TableFilter::All;
                cx.notify();
            }
            StartupAction::DemoGame => {
                let session = self.session.clone();
                cx.spawn(async move |this, cx| {
                    let r = cx
                        .background_executor()
                        .spawn(async move {
                            let info = session.server_info()?;
                            // Saved computer decks apply; the rest is the demo's own.
                            let mut f = table_model::NewTableForm::from_settings(&crate::settings::shared().get().new_table, &info);
                            f.name = "Demo game".into();
                            f.game_type = "Two Player Duel".into();
                            f.deck_type = "Constructed - Freeform".into();
                            f.wins = 1;
                            f.deck = crate::settings::DeckSource::TestDeck;
                            f.seats = vec![xmage_client_core::tables::PlayerType::HUMAN, xmage_client_core::tables::PlayerType::COMPUTER_MAD];
                            // Screenshot hooks: `GPUI_DEMO_GAME_TYPE`, `GPUI_DEMO_DECK_TYPE`,
                            // `GPUI_DEMO_DECK` (a .dck for everyone), `GPUI_DEMO_COMPUTERS` (count).
                            let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
                            if let Some(g) = env("GPUI_DEMO_GAME_TYPE") {
                                f.game_type = g;
                            }
                            if let Some(d) = env("GPUI_DEMO_DECK_TYPE") {
                                f.deck_type = d;
                            }
                            if let Some(p) = env("GPUI_DEMO_DECK") {
                                f.deck = crate::settings::DeckSource::File(p.into());
                            }
                            if let Some(n) = env("GPUI_DEMO_COMPUTERS").and_then(|n| n.parse::<usize>().ok()) {
                                f.seats.resize(n + 1, xmage_client_core::tables::PlayerType::COMPUTER_MAD);
                            }
                            f.seat_decks.resize(f.seats.len(), None);
                            let id = session.create_table(&f)?;
                            // The table shows READY_TO_START once the computer has its seat.
                            std::thread::sleep(Duration::from_millis(500));
                            session.start_match(id)
                        })
                        .await;
                    if let Err(e) = r {
                        this.update(cx, |this, cx| this.set_notice(Tone::Error, format!("Demo game: {e:#}"), cx)).ok();
                    }
                })
                .detach();
            }
            StartupAction::WatchFirst => {
                let session = self.session.clone();
                cx.spawn(async move |this, cx| {
                    let r = cx
                        .background_executor()
                        .spawn(async move {
                            let deadline = std::time::Instant::now() + Duration::from_secs(60);
                            // Screenshot hook: `GPUI_WATCH_NAME` picks the table by name.
                            let name = std::env::var("GPUI_WATCH_NAME").ok();
                            loop {
                                let snap = session.load_lobby()?;
                                if let Some(t) = snap.tables.iter().find(|t| t.running && t.spectators && name.as_ref().is_none_or(|n| &t.name == n)) {
                                    return session.watch_table(t.id);
                                }
                                anyhow::ensure!(std::time::Instant::now() < deadline, "no running game allows spectators");
                                std::thread::sleep(Duration::from_millis(500));
                            }
                        })
                        .await;
                    if let Err(e) = r {
                        this.update(cx, |this, cx| this.set_notice(Tone::Error, format!("Watch: {e:#}"), cx)).ok();
                    }
                })
                .detach();
            }
            StartupAction::DemoTable => {
                let session = self.session.clone();
                cx.spawn(async move |this, cx| {
                    let r = cx
                        .background_executor()
                        .spawn(async move {
                            let info = session.server_info()?;
                            let mut f = table_model::NewTableForm::from_settings(&Default::default(), &info);
                            f.name = "Demo table".into();
                            f.seats = vec![xmage_client_core::tables::PlayerType::HUMAN, xmage_client_core::tables::PlayerType::COMPUTER_MAD];
                            session.create_table(&f)
                        })
                        .await;
                    if let Err(e) = r {
                        this.update(cx, |this, cx| this.set_notice(Tone::Error, format!("Demo table: {e:#}"), cx)).ok();
                    }
                })
                .detach();
            }
        }
    }

    /// `START_GAME` (or `WATCHGAME` with `player = None`): open a game screen.
    /// The next game of a match replaces the last one of that table. On
    /// reconnect the server re-sends every unfinished game; the first one
    /// shows and the rest wait in the game switcher instead of each taking
    /// over the screen in turn.
    fn open_game(&mut self, table: Uuid, game: Uuid, player: Option<Uuid>, cx: &mut Context<Self>) {
        if self.games.iter().any(|(g, ..)| *g == game) {
            return;
        }
        let mut show = self.shown.is_none() || player.is_none();
        if let Some(i) = self.games.iter().position(|(_, v, _)| v.read(cx).table_id() == table) {
            let (old, ..) = self.games.remove(i);
            show |= self.shown == Some(old);
        }
        let session = self.session.clone();
        let view = cx.new(|cx| match player {
            Some(player) => GameScreen::new(session, table, game, player, cx),
            None => GameScreen::watch(session, table, game, cx),
        });
        let sub = cx.subscribe(&view, move |this, _, ev: &GameScreenEvent, cx| match ev {
            GameScreenEvent::BackToLobby => this.close_game(game, cx),
            GameScreenEvent::OpenSettings => cx.emit(LobbyEvent::OpenSettings),
        });
        self.games.push((game, view, sub));
        if show {
            self.show_game(Some(game), cx);
        }
        self.notice = None;
        cx.notify();
    }

    /// The game has been left (quit or stopped watching).
    fn close_game(&mut self, game: Uuid, cx: &mut Context<Self>) {
        self.games.retain(|(g, ..)| *g != game);
        if self.shown == Some(game) {
            self.shown = None;
        }
        cx.notify();
    }

    /// Put a game (or, with `None`, the lobby) on screen.
    fn show_game(&mut self, game: Option<Uuid>, cx: &mut Context<Self>) {
        self.shown = game;
        if let Some(g) = self.shown_game().cloned() {
            g.update(cx, |g, _| g.refocus());
        }
        cx.notify();
    }

    /// Lobby and every open game, one chip each; a dot marks a game waiting on you.
    /// Shown when there is somewhere else to go: in the lobby with a game open,
    /// or in a game with another one open.
    fn game_switcher(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let wanted = if self.shown.is_some() { self.games.len() > 1 } else { !self.games.is_empty() };
        if !wanted {
            return None;
        }
        let lobby = widgets::segment("switch-lobby", "Lobby", self.shown.is_none()).on_click(cx.listener(|this, _, _, cx| this.show_game(None, cx)));
        let chips = self.games.iter().enumerate().map(|(i, (id, g, _))| {
            let (g, id) = (g.read(cx), *id);
            let on = self.shown == Some(id);
            // Table names tell apart two games against the same opponent.
            let name = self.state.snapshot.table(g.table_id()).map(|t| t.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| g.subtitle());
            let label = if g.needs_you() && !on { format!("● {name}") } else { name };
            widgets::segment(("switch-game", i), label, on).on_click(cx.listener(move |this, _, _, cx| this.show_game(Some(id), cx)))
        });
        Some(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_1()
                .px_3()
                .py_1()
                .bg(theme::panel())
                .border_b_1()
                .border_color(theme::border())
                .child(div().pr_2().text_xs().text_color(theme::faint()).child("YOUR GAMES"))
                .child(lobby)
                .children(chips),
        )
    }

    fn set_notice(&mut self, tone: Tone, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice = Some((tone, text.into()));
        cx.notify();
    }

    fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay = None;
        window.focus(&self.chat.read(cx).input().focus_handle(cx));
        cx.notify();
    }

    fn open_new_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.session.clone();
        let view = cx.new(|cx| NewTableDialog::new(session, window, cx));
        let sub = cx.subscribe_in(&view, window, |this, _, ev: &DialogEvent, window, cx| match ev {
            DialogEvent::Close => this.close_overlay(window, cx),
            // The waiting panel replaces the dialog when JOINED_TABLE arrives.
            DialogEvent::Done => {
                if matches!(this.overlay, Some((Overlay::NewTable(_), _))) {
                    this.close_overlay(window, cx)
                }
            }
        });
        self.overlay = Some((Overlay::NewTable(view), sub));
        cx.notify();
    }

    fn open_join(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.selected.and_then(|id| self.state.snapshot.table(id)).cloned() else { return };
        let session = self.session.clone();
        let view = cx.new(|cx| JoinTableDialog::new(session, row, window, cx));
        let sub = cx.subscribe_in(&view, window, |this, _, ev: &DialogEvent, window, cx| match ev {
            DialogEvent::Close => this.close_overlay(window, cx),
            DialogEvent::Done => {
                if matches!(this.overlay, Some((Overlay::Join(_), _))) {
                    this.close_overlay(window, cx)
                }
            }
        });
        self.overlay = Some((Overlay::Join(view), sub));
        cx.notify();
    }

    fn open_waiting(&mut self, table: Uuid, cx: &mut Context<Self>) {
        if matches!(&self.overlay, Some((Overlay::Waiting(w), _)) if w.read(cx).table() == table) {
            return;
        }
        let session = self.session.clone();
        let view = cx.new(|cx| WaitingView::new(session, table, cx));
        let sub = cx.subscribe(&view, |this, _, ev: &WaitingEvent, cx| match ev {
            WaitingEvent::Closed(notice) => {
                this.overlay = None;
                this.notice = notice.clone().map(|(t, s)| (t, s.into()));
                cx.notify();
            }
        });
        self.notice = None;
        self.overlay = Some((Overlay::Waiting(view), sub));
        cx.notify();
    }

    fn watch(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.selected {
            self.watch_table(id, cx);
        }
    }

    /// `roomWatchTable`; the game screen opens when `WATCHGAME` arrives.
    fn watch_table(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(row) = self.state.snapshot.table(id).cloned() else { return };
        let session = self.session.clone();
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { session.watch_table(row.id) }).await;
            this.update(cx, |this, cx| match r {
                Ok(()) => this.set_notice(Tone::Info, format!("Opening {} as a spectator…", row.name), cx),
                Err(e) => this.set_notice(Tone::Error, format!("Watch {}: {e:#}", row.name), cx),
            })
            .ok();
        })
        .detach();
    }

    fn sync_chat(&mut self, cx: &mut Context<Self>) {
        let lines = self.state.chat.clone();
        self.chat.update(cx, |c, cx| c.set_lines(lines, cx));
    }

    fn send_chat(&mut self, text: String, cx: &mut Context<Self>) {
        let session = self.session.clone();
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { session.send_chat(&text) }).await;
            let lines = match r {
                Ok(Sent::Local(lines)) => lines,
                Ok(_) => return,
                Err(e) => vec![ChatLine::local(format!("Send failed: {e:#}"))],
            };
            this.update(cx, |this, cx| {
                for l in lines {
                    this.state.push(l);
                }
                this.sync_chat(cx);
            })
            .ok();
        })
        .detach();
    }

    /// The server dropped us.
    fn lost(&mut self, why: String, cx: &mut Context<Self>) {
        if self.closing.swap(true, Ordering::SeqCst) {
            return;
        }
        let session = self.session.clone();
        cx.background_executor().spawn(async move { session.close() }).detach();
        cx.emit(LobbyEvent::LoggedOut(Some(format!("Disconnected: {why}"))));
    }

    fn disconnect(&mut self, cx: &mut Context<Self>) {
        if self.closing.swap(true, Ordering::SeqCst) {
            return;
        }
        let session = self.session.clone();
        cx.background_executor().spawn(async move { session.close() }).detach();
        cx.emit(LobbyEvent::LoggedOut(None));
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let healthy = self.state.last_refresh_error.is_none();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .px_4()
            .py_2()
            .bg(theme::panel())
            .border_b_1()
            .border_color(theme::border())
            .child(img(crate::theme::logo()).size(px(24.)))
            .child(div().text_lg().font_weight(FontWeight::BOLD).text_color(theme::text()).child("Lobby"))
            .child(div().flex_1())
            .child(div().size(px(8.)).rounded_full().bg(if healthy { theme::good() } else { theme::warn() }))
            .child(div().text_sm().text_color(theme::muted()).child(format!("{}  ·  {}", self.session.user(), self.session.server)))
            .child(
                div()
                    .id("lobby-settings")
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(theme::border())
                    .text_sm()
                    .text_color(theme::text())
                    .hover(|s| s.bg(theme::row_hover()))
                    .cursor_pointer()
                    .child("Settings")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(LobbyEvent::OpenSettings))),
            )
            .child(
                div()
                    .id("disconnect")
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(theme::border())
                    .text_sm()
                    .text_color(theme::text())
                    .hover(|s| s.bg(theme::row_hover()).border_color(theme::error()))
                    .cursor_pointer()
                    .child("Disconnect")
                    .on_click(cx.listener(|this, _, _, cx| this.disconnect(cx))),
            )
    }

    fn panel_title(title: &str, count: usize) -> impl IntoElement {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme::border())
            .child(div().text_xs().font_weight(FontWeight::BOLD).text_color(theme::muted()).child(title.to_uppercase()))
            .child(div().px_2().rounded_full().bg(theme::panel_alt()).text_xs().text_color(theme::muted()).child(count.to_string()))
    }

    fn table_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sel = self.selected.and_then(|id| self.state.snapshot.table(id));
        let can_join = sel.is_some_and(|t| t.waiting);
        let can_watch = sel.is_some_and(|t| t.running && t.spectators);
        let filter_seg = |id: &'static str, label: &'static str, f: TableFilter| {
            widgets::segment(id, label, self.filter == f).on_click(cx.listener(move |this, _, _, cx| {
                this.filter = f;
                cx.notify();
            }))
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme::border())
            .child(widgets::button("new-table", "New table…", Btn::Primary, true).on_click(cx.listener(|this, _, window, cx| this.open_new_table(window, cx))))
            .child(widgets::button("join-table", "Join…", Btn::Secondary, can_join).when(can_join, |b| b.on_click(cx.listener(|this, _, window, cx| this.open_join(window, cx)))))
            .child(widgets::button("watch-table", "Watch", Btn::Secondary, can_watch).when(can_watch, |b| b.on_click(cx.listener(|this, _, _, cx| this.watch(cx)))))
            .child(div().flex_1())
            .child(widgets::segmented().child(filter_seg("filter-waiting", "Waiting", TableFilter::Waiting)).child(filter_seg("filter-all", "All", TableFilter::All)))
    }

    fn tables(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let cols: [(&str, Option<f32>); 7] =
            [("Name", None), ("Game", Some(190.)), ("Deck", Some(150.)), ("Owner", Some(120.)), ("Seats", Some(60.)), ("State", Some(110.)), ("", Some(64.))];
        let cell = |text: SharedString, w: Option<f32>| {
            let d = div().overflow_hidden().whitespace_nowrap().text_ellipsis().pr_2();
            match w {
                Some(w) => d.flex_none().w(crate::game::view::tp(w)),
                None => d.flex_1().min_w_0(),
            }
            .child(text)
        };
        let header = div()
            .flex()
            .flex_row()
            .px_3()
            .py_1()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::faint())
            .children(cols.iter().map(|(n, w)| cell((*n).into(), *w)));
        let me = self.session.user().to_string();
        let visible = self.state.snapshot.visible_tables(self.filter);
        let shown = visible.len();
        let rows = visible.into_iter().enumerate().map(|(i, t)| {
            let state_colour = if t.waiting { theme::good() } else { theme::muted() };
            let selected = self.selected == Some(t.id);
            let id = t.id;
            let owner: SharedString = if t.owner == me { format!("{} (you)", t.owner).into() } else { t.owner.clone().into() };
            div()
                .id(("table", i))
                .flex()
                .flex_row()
                .items_center()
                .px_3()
                .py(px(6.))
                .text_sm()
                .text_color(theme::text())
                .cursor_pointer()
                .when(i % 2 == 1, |d| d.bg(theme::panel_alt()))
                .when(selected, |d| d.bg(theme::row_hover()).border_l_2().border_color(theme::accent()))
                .hover(|s| s.bg(theme::row_hover()))
                .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                    this.selected = Some(id);
                    // Double-click a waiting table to join it.
                    if ev.click_count() >= 2 && this.state.snapshot.table(id).is_some_and(|t| t.waiting) {
                        this.open_join(window, cx);
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .pr_2()
                        .child(div().w(px(10.)).flex_none().when(t.passworded, |d| d.child(widgets::lock_icon())))
                        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().font_weight(FontWeight::MEDIUM).child(t.name.clone())),
                )
                .child(cell(t.game_type.clone().into(), cols[1].1).text_color(theme::muted()))
                .child(cell(t.deck_type.clone().into(), cols[2].1).text_color(theme::muted()))
                .child(cell(owner, cols[3].1))
                .child(cell(t.seats.clone().into(), cols[4].1))
                .child(cell(t.state.clone().into(), cols[5].1).text_color(state_colour))
                .child(div().flex_none().w(crate::game::view::tp(64.)).when(t.running && t.spectators, |d| {
                    d.child(
                        widgets::button(("row-watch", i), "Watch", Btn::Ghost, true)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.watch_table(id, cx)
                            })),
                    )
                }))
        });
        let rows: Vec<_> = rows.collect();
        let empty = shown == 0;
        let hidden = self.state.snapshot.tables.len() - shown;
        let empty_text = if hidden > 0 { format!("No tables waiting for players ({hidden} in progress — choose All).") } else { "No tables open. Create one with New table…".into() };
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel())
            .child(Self::panel_title("Tables", shown))
            .child(self.table_toolbar(cx))
            .when_some(self.notice.clone(), |d, (tone, text)| {
                d.child(
                    div().px_3().pt_2().child(
                        widgets::notice(tone, text).flex().flex_row().items_center().gap_2().child(div().flex_1()).child(
                            div()
                                .id("notice-close")
                                .px_1()
                                .cursor_pointer()
                                .text_color(theme::muted())
                                .hover(|s| s.text_color(theme::text()))
                                .child("✕")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.notice = None;
                                    cx.notify();
                                })),
                        ),
                    ),
                )
            })
            .child(header)
            .child(
                widgets::scroll_area(
                    "tables",
                    &self.scrolls[0],
                    div().children(rows).when(empty, |d| d.child(div().p_6().text_sm().text_color(theme::faint()).child(empty_text))),
                )
                .flex_1()
                .min_h_0(),
            )
            .when_some(self.state.last_refresh_error.clone(), |d, e| {
                d.child(div().px_3().py_1().text_xs().text_color(theme::warn()).child(format!("Refresh failed: {e}")))
            })
    }

    fn users(&self) -> impl IntoElement {
        let me = self.session.user().to_string();
        let rows = self.state.snapshot.users.iter().enumerate().map(|(i, u)| {
            div()
                .id(("user", i))
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .px_3()
                .py(px(5.))
                .text_sm()
                .hover(|s| s.bg(theme::row_hover()))
                .child(div().size(px(6.)).rounded_full().bg(theme::user_colour(&u.name)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(theme::text())
                        .when(u.name == me, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(u.name.clone()),
                )
                .child(div().flex_none().w(crate::game::view::tp(70.)).overflow_hidden().whitespace_nowrap().text_ellipsis().text_xs().text_color(theme::muted()).child(u.games.clone()))
                .child(div().flex_none().w(crate::game::view::tp(44.)).text_xs().text_color(theme::faint()).child(u.ping.clone()))
                .child(div().flex_none().w(crate::game::view::tp(48.)).overflow_hidden().whitespace_nowrap().text_ellipsis().text_xs().text_color(theme::faint()).child(u.online.clone()))
        });
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel())
            .child(Self::panel_title("Players", self.state.snapshot.users.len()))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::faint())
                    .child(div().w(px(6.)))
                    .child(div().flex_1().child("Name"))
                    .child(div().w(crate::game::view::tp(70.)).child("Games"))
                    .child(div().w(crate::game::view::tp(44.)).child("Ping"))
                    .child(div().w(crate::game::view::tp(48.)).child("Online")),
            )
            .child(widgets::scroll_area("users", &self.scrolls[1], div().children(rows)).flex_1().min_h_0())
    }
}

impl Render for LobbyView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let switcher = self.game_switcher(cx);
        if let Some(game) = self.shown_game() {
            return div().size_full().flex().flex_col().children(switcher).child(div().flex_1().min_h_0().child(game.clone())).into_any_element();
        }
        let gap = px(1.);
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg())
            .text_color(theme::text())
            .child(self.header(cx))
            .children(switcher)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .gap(gap)
                    .bg(theme::border())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(gap)
                            .child(div().flex_1().min_h_0().child(self.tables(cx)))
                            .child(
                                div()
                                    .h(crate::game::view::tp(300.))
                                    .w_full()
                                    .flex_none()
                                    .flex()
                                    .flex_col()
                                    .bg(theme::panel())
                                    .child(Self::panel_title("Lobby chat", self.state.chat.len()))
                                    .child(div().flex_1().min_h_0().flex().flex_col().child(self.chat.clone())),
                            ),
                    )
                    .child(div().w(crate::game::view::tp(280.)).flex_none().child(self.users())),
            )
            .when_some(self.overlay.as_ref().map(|(o, _)| o.view()), |d, v| d.child(widgets::modal(v)))
            .into_any_element()
    }
}
