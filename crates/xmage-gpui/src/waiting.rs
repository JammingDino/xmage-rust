//! The waiting-table panel (Java `TableWaitingDialog`): seats and state of the
//! table we sit at, refreshed every 2 s; Leave for everyone, Start and Remove
//! for the owner.

use std::sync::Arc;
use std::time::Duration;

use gpui::{div, prelude::*, px, Context, EventEmitter, FontWeight, SharedString, Task, Window};
use uuid::Uuid;

use crate::model::Session;
use crate::table_model::WaitingSnapshot;
use crate::theme;
use crate::widgets::{self, Btn, Tone};

pub const REFRESH_EVERY: Duration = Duration::from_secs(2);

pub enum WaitingEvent {
    /// Close the panel and show this in the lobby.
    Closed(Option<(Tone, String)>),
}

pub struct WaitingView {
    session: Arc<Session>,
    table: Uuid,
    snap: Option<WaitingSnapshot>,
    /// `None` until asked.
    owner: Option<bool>,
    refresh_error: Option<String>,
    status: Option<(Tone, SharedString)>,
    busy: bool,
    /// Set once we emitted `Closed`.
    done: bool,
    _refresh: Task<()>,
}

impl EventEmitter<WaitingEvent> for WaitingView {}

impl WaitingView {
    pub fn new(session: Arc<Session>, table: Uuid, cx: &mut Context<Self>) -> Self {
        let refresh = cx.spawn(async move |this, cx| loop {
            let Ok((session, ask_owner)) = this.read_with(cx, |this, _| (this.session.clone(), this.owner.is_none())) else { break };
            let r = cx
                .background_executor()
                .spawn(async move {
                    let snap = session.waiting(table);
                    let owner = if ask_owner { session.is_table_owner(table).ok() } else { None };
                    (snap, owner)
                })
                .await;
            let alive = this.update(cx, |this, cx| this.apply(r, cx)).unwrap_or(false);
            if !alive {
                break;
            }
            cx.background_executor().timer(REFRESH_EVERY).await;
        });
        WaitingView { session, table, snap: None, owner: None, refresh_error: None, status: None, busy: false, done: false, _refresh: refresh }
    }

    pub fn table(&self) -> Uuid {
        self.table
    }

    fn close(&mut self, notice: Option<(Tone, String)>, cx: &mut Context<Self>) {
        if !self.done {
            self.done = true;
            cx.emit(WaitingEvent::Closed(notice));
        }
    }

    /// Returns false when refreshing should stop.
    fn apply(&mut self, (snap, owner): (anyhow::Result<Option<WaitingSnapshot>>, Option<bool>), cx: &mut Context<Self>) -> bool {
        if self.done {
            return false;
        }
        if let Some(o) = owner {
            self.owner = Some(o);
        }
        match snap {
            Ok(Some(s)) => {
                if self.owner.is_none() {
                    self.owner = Some(s.owner == self.session.user());
                }
                self.refresh_error = None;
                self.snap = Some(s);
            }
            Ok(None) => {
                let name = self.snap.as_ref().map(|s| s.name.clone()).unwrap_or_else(|| "The table".into());
                self.close(Some((Tone::Info, format!("{name} was closed."))), cx);
                return false;
            }
            Err(e) => self.refresh_error = Some(format!("{e:#}")),
        }
        cx.notify();
        true
    }

    fn name(&self) -> String {
        self.snap.as_ref().map(|s| s.name.clone()).unwrap_or_else(|| "the table".into())
    }

    /// Run a blocking table action; `after` decides what happens on success.
    fn act(&mut self, label: &str, f: impl FnOnce(&Session, Uuid) -> anyhow::Result<()> + Send + 'static, after: fn(&mut Self, &mut Context<Self>), cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status = Some((Tone::Info, format!("{label}…").into()));
        cx.notify();
        let (session, table) = (self.session.clone(), self.table);
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { f(&session, table) }).await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match r {
                    Ok(()) => after(this, cx),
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

    fn leave(&mut self, cx: &mut Context<Self>) {
        self.act("Leaving", |s, t| s.leave_table(t), |this, cx| {
            let msg = format!("You left {}.", this.name());
            this.close(Some((Tone::Info, msg)), cx)
        }, cx);
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        self.act("Starting the match", |s, t| s.start_match(t), |this, cx| {
            this.status = Some((Tone::Good, "Match starting…".into()));
            cx.notify();
        }, cx);
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        self.act("Removing the table", |s, t| s.remove_table(t), |this, cx| {
            let msg = format!("{} was removed.", this.name());
            this.close(Some((Tone::Info, msg)), cx)
        }, cx);
    }
}

impl Render for WaitingView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = self.owner.unwrap_or(false);
        let busy = self.busy;
        let (title, sub, state, ready, seats) = match &self.snap {
            Some(s) => (
                s.name.clone(),
                format!("{} · {} · owner {}", s.game_type, s.deck_type, s.owner),
                s.state_text.clone(),
                s.ready(),
                s.seats.clone(),
            ),
            None => ("Joining table…".into(), "Loading seats".into(), String::new(), false, Vec::new()),
        };
        let taken = seats.iter().filter(|s| s.player.is_some()).count();
        let total = seats.len();
        let me = self.session.user().to_string();
        let rows = seats.into_iter().enumerate().map(|(i, s)| {
            let empty = s.player.is_none();
            let name = s.player.clone().unwrap_or_else(|| "Empty seat — waiting for a player".into());
            let is_me = s.player.as_deref() == Some(me.as_str());
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .px_4()
                .py(px(8.))
                .when(i % 2 == 1, |d| d.bg(theme::panel_alt()))
                .child(div().w(px(18.)).text_xs().text_color(theme::faint()).child(format!("{}", i + 1)))
                .child(div().size(px(8.)).rounded_full().bg(if empty { theme::border() } else { theme::user_colour(&name) }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_sm()
                        .text_color(if empty { theme::faint() } else { theme::text() })
                        .when(is_me, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(if is_me { format!("{name} (you)") } else { name }),
                )
                .child(div().w(crate::game::view::tp(170.)).text_xs().text_color(theme::muted()).child(if empty { String::new() } else { s.kind.clone() }))
        });
        let state_colour = if ready { theme::good() } else { theme::warn() };
        widgets::card()
            .w(crate::game::view::tp(620.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap_3()
                    .child(div().flex_1().min_w_0().child(widgets::title(title, sub)))
                    .when(!state.is_empty(), |d| {
                        d.child(div().flex_none().px_3().py_1().rounded_full().border_1().border_color(state_colour).text_xs().font_weight(FontWeight::SEMIBOLD).text_color(state_colour).child(state))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .rounded_md()
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::field())
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .px_4()
                            .py_1()
                            .border_b_1()
                            .border_color(theme::border())
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::faint())
                            .child(div().flex_1().child(format!("SEATS  {taken}/{total}")))
                            .child(div().w(crate::game::view::tp(170.)).child("TYPE")),
                    )
                    .children(rows),
            )
            .child(div().text_xs().text_color(theme::faint()).child(match (owner, ready) {
                (true, true) => "Every seat is taken — you can start the match.".to_string(),
                (true, false) => "Start becomes available when every seat is taken.".to_string(),
                (false, _) => "Waiting for the owner to start the match.".to_string(),
            }))
            .when_some(self.refresh_error.clone(), |d, e| d.child(widgets::notice(Tone::Error, format!("Refresh failed: {e}"))))
            .when_some(self.status.clone(), |d, (tone, text)| d.child(widgets::notice(tone, text)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .when(owner, |d| {
                        d.child(widgets::button("waiting-remove", "Remove table", Btn::Danger, !busy).when(!busy, |b| b.on_click(cx.listener(|this, _, _, cx| this.remove(cx)))))
                    })
                    .child(div().flex_1())
                    .child(widgets::button("waiting-leave", "Leave", Btn::Secondary, !busy).when(!busy, |b| b.on_click(cx.listener(|this, _, _, cx| this.leave(cx)))))
                    .when(owner, |d| {
                        let can = ready && !busy;
                        d.child(widgets::button("waiting-start", "Start", Btn::Primary, can).min_w(px(96.)).when(can, |b| b.on_click(cx.listener(|this, _, _, cx| this.start(cx)))))
                    }),
            )
    }
}
