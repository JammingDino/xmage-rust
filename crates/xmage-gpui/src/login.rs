//! Connection manager: saved servers on the left, the selected server's form on
//! the right, quick presets, account dialogs and auto-connect at startup.

use std::sync::Arc;

use crossbeam_channel::Receiver;
use gpui::{div, prelude::*, px, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, ScrollHandle, SharedString, Subscription, Window};
use xmage_client_core::Event;

use crate::account::{AccountDialog, AccountEvent, AccountMode};
use crate::flags;
use crate::input::{Submitted, TextInput};
use crate::model::{LoginDefaults, Session};
use crate::settings::{self, secrets, ClientSettings, SavedServer, PRESETS, STATUS_URL};
use crate::theme;
use crate::widgets::{self, Btn, Tone};

pub enum LoginEvent {
    Connected { session: Arc<Session>, events: Receiver<Event> },
    OpenSettings,
}

pub struct LoginView {
    servers_scroll: ScrollHandle,
    /// Copy of the saved settings, refreshed after every change.
    settings: ClientSettings,
    /// Index into `settings.servers` being edited; `None` = a new, unsaved entry.
    selected: Option<usize>,
    name: Entity<TextInput>,
    host: Entity<TextInput>,
    port: Entity<TextInput>,
    user: Entity<TextInput>,
    password: Entity<TextInput>,
    remember: bool,
    auto: bool,
    status: Option<(Tone, SharedString)>,
    busy: bool,
    /// Startup auto-connect in progress: show a small splash instead of the manager.
    auto_pending: bool,
    /// Bumped to abandon an in-flight connect (Cancel on the splash).
    attempt: u64,
    dialog: Option<(Entity<AccountDialog>, Subscription)>,
    defaults: LoginDefaults,
}

impl EventEmitter<LoginEvent> for LoginView {}

fn when_used(millis: i64) -> String {
    use chrono::{Local, TimeZone};
    if millis <= 0 {
        return "never used".into();
    }
    match Local.timestamp_millis_opt(millis).single() {
        Some(t) => format!("last used {}", t.format("%d %b %H:%M")),
        None => String::new(),
    }
}

impl LoginView {
    /// `auto_connect`: honour the "auto-connect" setting (only at startup).
    pub fn new(error: Option<String>, auto_connect: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let shared = settings::shared();
        let settings = shared.snapshot();
        let input = |cx: &mut Context<Self>, ph: &str| cx.new(|cx| TextInput::new(cx, ph.to_string(), ""));
        let name = input(cx, "My server");
        let host = input(cx, "localhost");
        let port = input(cx, "17171");
        let user = input(cx, "username");
        let password = cx.new(|cx| TextInput::new(cx, "password (blank if the server has none)", "").masked());
        for i in [&name, &host, &port, &user, &password] {
            cx.subscribe(i, |this, _, _: &Submitted, cx| this.connect(cx)).detach();
        }
        let status = error.or_else(|| shared.load_error.clone()).map(|e| (Tone::Error, e.into()));
        let mut this = LoginView {
            servers_scroll: ScrollHandle::new(),
            selected: None,
            settings,
            name,
            host,
            port,
            user,
            password,
            remember: false,
            auto: false,
            status,
            busy: false,
            auto_pending: false,
            attempt: 0,
            dialog: None,
            defaults: LoginDefaults::from_config(),
        };
        match this.settings.last() {
            Some(i) => this.select(i, cx),
            None => this.new_entry(cx),
        }
        window.focus(&this.focus_handle(cx));
        if auto_connect && this.settings.auto_connect && this.selected.is_some() {
            this.auto_pending = true;
            this.connect(cx);
        }
        this
    }

    fn reload(&mut self) {
        self.settings = settings::shared().snapshot();
    }

    /// Settings changed elsewhere (the settings dialog): refresh what is shown.
    pub fn reload_settings(&mut self, cx: &mut Context<Self>) {
        self.reload();
        cx.notify();
    }

    fn set(input: &Entity<TextInput>, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        input.update(cx, |i, cx| i.set_text(text, cx));
    }

    fn select(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(s) = self.settings.servers.get(i).cloned() else { return };
        self.selected = Some(i);
        Self::set(&self.name, s.name.clone(), cx);
        Self::set(&self.host, s.host.clone(), cx);
        Self::set(&self.port, s.port.to_string(), cx);
        Self::set(&self.user, s.user.clone(), cx);
        Self::set(&self.password, s.stored_password(&self.defaults).unwrap_or_default(), cx);
        self.remember = s.remember_password;
        self.auto = self.settings.auto_connect && self.settings.last_server.as_deref() == Some(&s.key());
        cx.notify();
    }

    fn new_entry(&mut self, cx: &mut Context<Self>) {
        self.selected = None;
        let user = self.user.read(cx).text();
        let user = if user.is_empty() { self.defaults.user.clone() } else { user };
        Self::set(&self.name, "", cx);
        Self::set(&self.host, "localhost", cx);
        Self::set(&self.port, "17171", cx);
        Self::set(&self.user, user, cx);
        Self::set(&self.password, "", cx);
        self.remember = false;
        self.auto = false;
        self.status = Some((Tone::Info, "New server — fill it in, then Save or Connect.".into()));
        cx.notify();
    }

    fn preset(&mut self, label: &str, host: &str, port: u16, cx: &mut Context<Self>) {
        let user = self.user.read(cx).text();
        if let Some(i) = self.settings.servers.iter().position(|s| s.host.eq_ignore_ascii_case(host) && s.port == port && s.user == user) {
            self.select(i, cx);
            self.status = Some((Tone::Info, format!("{label} is already saved — selected it.").into()));
            return;
        }
        self.selected = None;
        Self::set(&self.name, label.to_string(), cx);
        Self::set(&self.host, host.to_string(), cx);
        Self::set(&self.port, port.to_string(), cx);
        Self::set(&self.password, "", cx);
        self.remember = false;
        self.auto = false;
        self.status = Some((Tone::Info, format!("{label} filled in — Connect or Save adds it to your servers.").into()));
        cx.notify();
    }

    /// Write the form into the saved servers (and the password into the credential store).
    fn save_form(&mut self, cx: &mut Context<Self>) -> anyhow::Result<usize> {
        let mut server = SavedServer::from_form(
            &self.name.read(cx).text(),
            &self.host.read(cx).text(),
            &self.port.read(cx).text(),
            &self.user.read(cx).text(),
            self.remember,
        )?;
        let password = self.password.read(cx).text();
        let previous = self.selected.and_then(|i| self.settings.servers.get(i).cloned());
        if let Some(p) = &previous {
            server.last_used = p.last_used;
        }
        let key = server.key();
        let auto = self.auto;
        let selected = self.selected;
        let (idx, saved) = settings::shared().update(|s| {
            let idx = s.upsert(selected, server);
            if auto {
                s.auto_connect = true;
                s.last_server = Some(key.clone());
            } else if s.last_server.as_deref() == Some(&key) {
                s.auto_connect = false;
            }
            idx
        });
        saved?;
        if let Some(p) = previous.filter(|p| p.key() != key) {
            let _ = secrets::delete(&p.key());
        }
        if self.remember {
            secrets::set(&key, &password).map_err(|e| anyhow::anyhow!("Saved, but the password could not be stored: {e:#}"))?;
        } else {
            let _ = secrets::delete(&key);
        }
        self.reload();
        self.selected = Some(idx);
        Ok(idx)
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        self.status = Some(match self.save_form(cx) {
            Ok(_) => (Tone::Good, "Saved.".into()),
            Err(e) => (Tone::Error, format!("{e:#}").into()),
        });
        cx.notify();
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else {
            self.new_entry(cx);
            return;
        };
        let (removed, saved) = settings::shared().update(|s| s.remove(i));
        if let Some(r) = &removed {
            let _ = secrets::delete(&r.key());
        }
        self.reload();
        match self.settings.sorted().first().copied() {
            Some(n) => self.select(n, cx),
            None => self.new_entry(cx),
        }
        self.status = Some(match saved {
            Ok(()) => (Tone::Info, format!("Deleted {}.", removed.map(|r| r.display_name()).unwrap_or_default()).into()),
            Err(e) => (Tone::Error, format!("{e:#}").into()),
        });
        cx.notify();
    }

    fn duplicate(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let (copy, saved) = settings::shared().update(|s| s.duplicate(i));
        self.reload();
        if let Some(c) = copy {
            self.select(c, cx);
        }
        self.status = Some(match saved {
            Ok(()) => (Tone::Info, "Duplicated — the password is not copied.".into()),
            Err(e) => (Tone::Error, format!("{e:#}").into()),
        });
        cx.notify();
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let idx = match self.save_form(cx) {
            Ok(i) => i,
            Err(e) => {
                self.auto_pending = false;
                self.status = Some((Tone::Error, format!("{e:#}").into()));
                cx.notify();
                return;
            }
        };
        let server = self.settings.servers[idx].clone();
        let opts = self.settings.connect_options(&server, &self.password.read(cx).text());
        self.busy = true;
        self.attempt += 1;
        let attempt = self.attempt;
        let via = opts.proxy.as_ref().map(|p| format!(" via {:?} proxy {}:{}", p.kind, p.host, p.port)).unwrap_or_default();
        self.status = Some((Tone::Info, format!("Connecting to {}:{} as {}{via}…", server.host, server.port, server.user).into()));
        cx.notify();
        cx.spawn(async move |this, cx| {
            // MageClient is blocking: connect on the background pool.
            let result = cx.background_executor().spawn(async move { Session::open(&opts) }).await;
            this.update(cx, |this, cx| {
                if this.attempt != attempt {
                    // Cancelled while connecting: drop the session we no longer want.
                    if let Ok((session, _)) = result {
                        cx.background_executor().spawn(async move { session.close() }).detach();
                    }
                    return;
                }
                this.busy = false;
                match result {
                    Ok((session, events)) => {
                        let (_, saved) = settings::shared().update(|s| s.touch(idx));
                        if let Err(e) = saved {
                            eprintln!("xmage-gpui: could not save settings: {e:#}");
                        }
                        cx.emit(LoginEvent::Connected { session, events });
                    }
                    Err(e) => {
                        let prefix = if this.auto_pending { "Auto-connect failed: " } else { "" };
                        this.auto_pending = false;
                        this.status = Some((Tone::Error, format!("{prefix}{e:#}").into()));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn cancel_auto(&mut self, cx: &mut Context<Self>) {
        self.attempt += 1;
        self.busy = false;
        self.auto_pending = false;
        self.status = Some((Tone::Info, "Auto-connect cancelled.".into()));
        cx.notify();
    }

    fn open_account(&mut self, mode: AccountMode, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.host.read(cx).text();
        let port: u16 = self.port.read(cx).text().trim().parse().unwrap_or(17171);
        if host.trim().is_empty() {
            self.status = Some((Tone::Error, "Enter the server host first.".into()));
            cx.notify();
            return;
        }
        let tmp = SavedServer { host: host.trim().to_string(), port, user: self.user.read(cx).text().trim().to_string(), ..Default::default() };
        let base = self.settings.connect_options(&tmp, "");
        let dialog = cx.new(|cx| AccountDialog::new(mode, base, window, cx));
        let sub = cx.subscribe_in(&dialog, window, |this, _, ev: &AccountEvent, window, cx| match ev {
            AccountEvent::Close => {
                this.dialog = None;
                window.focus(&this.focus_handle(cx));
                cx.notify();
            }
            AccountEvent::Credentials { user, password } => {
                if let Some(u) = user {
                    if this.user.read(cx).text() != *u {
                        // A different account on this server: make it a new entry.
                        this.selected = None;
                        Self::set(&this.user, u.clone(), cx);
                    }
                }
                Self::set(&this.password, password.clone(), cx);
                cx.notify();
            }
        });
        self.dialog = Some((dialog, sub));
        cx.notify();
    }

    fn server_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.settings.sorted().into_iter().map(|i| {
            let s = &self.settings.servers[i];
            let selected = self.selected == Some(i);
            let auto = self.settings.auto_connect && self.settings.last_server.as_deref() == Some(&s.key());
            div()
                .id(("server", i))
                .flex()
                .flex_col()
                .gap(px(2.))
                .px_3()
                .py_2()
                .rounded_md()
                .cursor_pointer()
                .when(selected, |d| d.bg(theme::row_hover()).border_l_2().border_color(theme::accent()))
                .when(!selected, |d| d.hover(|s| s.bg(theme::panel_alt())))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .items_center()
                        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_sm().font_weight(FontWeight::SEMIBOLD).child(s.display_name()))
                        .when(auto, |d| d.child(div().px_1().rounded_sm().bg(theme::accent()).text_color(theme::on_accent()).text_xs().child("AUTO")))
                        .when(s.remember_password, |d| d.child(div().text_xs().text_color(theme::faint()).child("🔒"))),
                )
                .child(div().text_xs().text_color(theme::muted()).overflow_hidden().whitespace_nowrap().text_ellipsis().child(s.key()))
                .child(div().text_xs().text_color(theme::faint()).child(when_used(s.last_used)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.status = None;
                    this.select(i, cx)
                }))
        });
        let has_sel = self.selected.is_some();
        div()
            .w(crate::game::view::tp(290.))
            .flex_none()
            .flex()
            .flex_col()
            .bg(theme::panel())
            .border_r_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .px_4()
                    .py_3()
                    .border_b_1()
                    .border_color(theme::border())
                    .child(div().flex_1().text_xs().font_weight(FontWeight::BOLD).text_color(theme::muted()).child(format!("SAVED SERVERS ({})", self.settings.servers.len())))
                    .child(widgets::button("server-new", "+ New", Btn::Secondary, true).on_click(cx.listener(|this, _, _, cx| this.new_entry(cx)))),
            )
            .child(
                widgets::scroll_area(
                    "server-list",
                    &self.servers_scroll,
                    div().p_2().flex().flex_col().gap_1().children(rows).when(!has_sel, |d| {
                        d.child(
                            div().px_3().py_2().rounded_md().bg(theme::row_hover()).border_l_2().border_color(theme::accent()).text_sm().italic().text_color(theme::muted()).child("New server (unsaved)"),
                        )
                    }),
                )
                .flex_1()
                .min_h_0(),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .p_3()
                    .border_t_1()
                    .border_color(theme::border())
                    .child(widgets::button("server-dup", "Duplicate", Btn::Secondary, has_sel).when(has_sel, |b| b.on_click(cx.listener(|this, _, _, cx| this.duplicate(cx)))))
                    .child(div().flex_1())
                    .child(widgets::button("server-del", "Delete", Btn::Danger, has_sel).when(has_sel, |b| b.on_click(cx.listener(|this, _, _, cx| this.delete(cx))))),
            )
    }

    fn form(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.busy;
        let presets = PRESETS.iter().enumerate().map(|(i, (label, host, port))| {
            widgets::button(("preset", i), *label, Btn::Secondary, true).on_click(cx.listener(move |this, _, _, cx| this.preset(label, host, *port, cx)))
        });
        let profile = &self.settings.profile;
        let link = |id: &'static str, text: &'static str| {
            div().id(id).text_sm().text_color(theme::accent()).cursor_pointer().hover(|s| s.text_color(theme::accent_hover()).underline()).child(text)
        };
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_4()
            .p_6()
            .child(widgets::title(
                if self.selected.is_some() { "Connect" } else { "Connect — new server" },
                "Pick a saved server or a preset, then connect.",
            ))
            .child(widgets::field("QUICK PRESETS", div().flex().flex_row().flex_wrap().gap_2().children(presets)))
            .child(widgets::field("NAME", self.name.clone()))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_3()
                    .child(div().flex_1().child(widgets::field("HOST", self.host.clone())))
                    .child(div().w(crate::game::view::tp(110.)).child(widgets::field("PORT", self.port.clone()))),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_3()
                    .child(div().flex_1().child(widgets::field("USERNAME", self.user.clone())))
                    .child(div().flex_1().child(widgets::field("PASSWORD", self.password.clone()))),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_6()
                    .child(widgets::checkbox("remember", "Remember password", self.remember).on_click(cx.listener(|this, _, _, cx| {
                        this.remember = !this.remember;
                        cx.notify();
                    })))
                    .child(widgets::checkbox("auto", "Auto-connect to this server next time", self.auto).on_click(cx.listener(|this, _, _, cx| {
                        this.auto = !this.auto;
                        cx.notify();
                    }))),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .text_color(theme::muted())
                    .child(div().px_2().rounded_sm().bg(theme::panel_alt()).text_xs().font_weight(FontWeight::BOLD).text_color(theme::text()).child(profile.flag.to_uppercase()))
                    .child(format!("{} · avatar #{}", flags::name(&profile.flag), profile.avatar_id))
                    .when(self.settings.proxy.kind != settings::ProxyKind::None, |d| {
                        d.child(format!("· proxy {}:{}", self.settings.proxy.host, self.settings.proxy.port))
                    })
                    .child(link("change-profile", "change in Settings").on_click(cx.listener(|_, _, _, cx| cx.emit(LoginEvent::OpenSettings)))),
            )
            .when_some(self.status.clone(), |d, (tone, text)| d.child(widgets::notice(tone, text)))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_4()
                    .child(link("register", "Register new user…").on_click(cx.listener(|this, _, window, cx| this.open_account(AccountMode::Register, window, cx))))
                    .child(link("forgot", "Forgot password…").on_click(cx.listener(|this, _, window, cx| this.open_account(AccountMode::Forgot, window, cx))))
                    .child(link("status", "Check online status ↗").on_click(cx.listener(|_, _, _, cx| cx.open_url(STATUS_URL)))),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(widgets::button("open-settings", "Settings", Btn::Secondary, true).on_click(cx.listener(|_, _, _, cx| cx.emit(LoginEvent::OpenSettings))))
                    .child(div().flex_1())
                    .child(widgets::button("save", "Save", Btn::Secondary, !busy).when(!busy, |b| b.on_click(cx.listener(|this, _, _, cx| this.save(cx)))))
                    .child(
                        widgets::button("connect", if busy { "Connecting…" } else { "Connect" }, Btn::Primary, !busy)
                            .min_w(crate::game::view::tp(120.))
                            .when(!busy, |b| b.on_click(cx.listener(|this, _, _, cx| this.connect(cx)))),
                    ),
            )
    }

    fn splash(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let target = self.selected.and_then(|i| self.settings.servers.get(i)).map(|s| format!("{} ({})", s.display_name(), s.key())).unwrap_or_default();
        div().size_full().flex().items_center().justify_center().child(
            widgets::card()
                .w(crate::game::view::tp(420.))
                .child(widgets::title("XMage", format!("Auto-connecting to {target}…")))
                .child(div().text_sm().text_color(theme::muted()).child("Turn this off on the connect screen or in your saved server."))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .child(widgets::button("auto-cancel", "Cancel", Btn::Secondary, true).on_click(cx.listener(|this, _, _, cx| this.cancel_auto(cx)))),
                ),
        )
    }
}

impl Focusable for LoginView {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        let empty = |e: &Entity<TextInput>| e.read(cx).text().is_empty();
        let target = if empty(&self.user) {
            &self.user
        } else if empty(&self.password) && !self.remember {
            &self.password
        } else {
            &self.user
        };
        target.read(cx).focus_handle(cx)
    }
}

impl Render for LoginView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.auto_pending {
            return div().size_full().bg(theme::bg()).child(self.splash(cx));
        }
        div()
            .size_full()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::bg())
            .child(
                div()
                    .w(crate::game::view::tp(980.))
                    .max_w_full()
                    .h(crate::game::view::tp(640.))
                    .max_h_full()
                    .flex()
                    .flex_row()
                    .rounded_xl()
                    .overflow_hidden()
                    .bg(theme::panel())
                    .border_1()
                    .border_color(theme::border())
                    .shadow_lg()
                    .child(self.server_list(cx))
                    .child(self.form(cx)),
            )
            .when_some(self.dialog.as_ref().map(|(d, _)| d.clone()), |d, dialog| d.child(widgets::modal(dialog)))
    }
}
