//! Root view: switches between the connection manager and the lobby, and
//! hosts the settings dialog over either.

use gpui::{div, prelude::*, Context, Entity, Focusable, Subscription, Window};

use crate::lobby::{LobbyEvent, LobbyView, StartupAction};
use crate::login::{LoginEvent, LoginView};
use crate::settings_view::{SettingsEvent, SettingsView, Tab};
use crate::update::{self, Updater};
use crate::{settings, theme, titlebar, widgets};

/// How the window starts (from the command line).
#[derive(Clone, Debug, Default)]
pub struct Startup {
    /// Honour the saved "auto-connect" setting.
    pub auto_connect: bool,
    /// Open the settings dialog on this tab right away.
    pub settings_tab: Option<Tab>,
    /// Run in the lobby once connected (`--lobby ACTION`).
    pub lobby_actions: Vec<StartupAction>,
    /// Offer a made-up update (`--fake-update` / `XMAGE_FAKE_UPDATE=1`).
    pub fake_update: bool,
}

enum Screen {
    Login(Entity<LoginView>),
    Lobby(Entity<LobbyView>),
}

pub struct XMageApp {
    screen: Screen,
    settings: Option<(Entity<SettingsView>, Subscription)>,
    /// Startup lobby actions not yet run (only for the first lobby).
    lobby_actions: Vec<StartupAction>,
    updater: Entity<Updater>,
    _sub: Subscription,
    _update_sub: Subscription,
}

impl XMageApp {
    pub fn new(startup: Startup, window: &mut Window, cx: &mut Context<Self>) -> Self {
        theme::apply(&settings::shared().get().appearance);
        let updater = update::init(startup.fake_update, cx);
        let update_sub = cx.observe(&updater, |_, _, cx| cx.notify());
        let (screen, sub) = Self::login_screen(None, startup.auto_connect, window, cx);
        let mut this =
            XMageApp { screen, settings: None, lobby_actions: startup.lobby_actions, updater, _sub: sub, _update_sub: update_sub };
        if let Some(tab) = startup.settings_tab {
            this.open_settings(tab, window, cx);
        }
        this
    }

    fn login_screen(error: Option<String>, auto_connect: bool, window: &mut Window, cx: &mut Context<Self>) -> (Screen, Subscription) {
        let login = cx.new(|cx| LoginView::new(error, auto_connect, window, cx));
        let sub = cx.subscribe_in(&login, window, |this, _, ev: &LoginEvent, window, cx| match ev {
            LoginEvent::Connected { session, events } => {
                let lobby = cx.new(|cx| LobbyView::new(session.clone(), events.clone(), cx));
                this._sub = cx.subscribe_in(&lobby, window, |this, _, ev: &LobbyEvent, window, cx| match ev {
                    LobbyEvent::LoggedOut(error) => this.show_login(error.clone(), window, cx),
                    LobbyEvent::OpenSettings => this.open_settings(Tab::Profile, window, cx),
                });
                window.focus(&lobby.read(cx).chat().read(cx).input().focus_handle(cx));
                for action in std::mem::take(&mut this.lobby_actions) {
                    lobby.update(cx, |l, cx| l.startup(action, window, cx));
                }
                this.screen = Screen::Lobby(lobby);
                cx.notify();
            }
            LoginEvent::OpenSettings => this.open_settings(Tab::Profile, window, cx),
        });
        (Screen::Login(login), sub)
    }

    fn show_login(&mut self, error: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        // Never auto-connect again after a disconnect.
        let (screen, sub) = Self::login_screen(error, false, window, cx);
        // Dropping the lobby entity cancels its event pump and refresh timer.
        self.screen = screen;
        self._sub = sub;
        cx.notify();
    }

    fn open_settings(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        let (session, server) = match &self.screen {
            Screen::Lobby(l) => {
                let s = l.read(cx).session().clone();
                let server = s.server.clone();
                (Some(s), Some(server))
            }
            Screen::Login(_) => (None, None),
        };
        let view = cx.new(|cx| SettingsView::new(tab, session, server, window, cx));
        let sub = cx.subscribe_in(&view, window, |this, _, ev: &SettingsEvent, window, cx| match ev {
            SettingsEvent::Close => {
                this.settings = None;
                // The connect screen shows profile/proxy: refresh them, keep the form.
                if let Screen::Login(l) = &this.screen {
                    l.update(cx, |l, cx| l.reload_settings(cx));
                }
                match &this.screen {
                    Screen::Login(l) => window.focus(&l.focus_handle(cx)),
                    Screen::Lobby(l) => window.focus(&l.read(cx).chat().read(cx).input().focus_handle(cx)),
                }
                cx.notify();
            }
        });
        self.settings = Some((view, sub));
        cx.notify();
    }
}

impl Render for XMageApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Font scale: every rem-based size follows the root rem, and a big window grows it
        // (menu boxes follow through `tp`).
        let size = window.viewport_size();
        crate::game::view::UI_SCALE.store(crate::game::view::window_scale(size).to_bits(), std::sync::atomic::Ordering::Relaxed);
        window.set_rem_size(theme::rem_size() * crate::game::view::text_scale(size));
        let subtitle = match &self.screen {
            Screen::Login(_) => "Connect".to_string(),
            Screen::Lobby(l) => l.read(cx).subtitle(cx),
        };
        let body = div().flex_1().min_h_0().w_full().relative();
        let body = match &self.screen {
            Screen::Login(v) => body.child(v.clone()),
            Screen::Lobby(v) => body.child(v.clone()),
        };
        let body = body.when_some(self.settings.as_ref().map(|(v, _)| v.clone()), |d, v| d.child(widgets::modal(v)));
        let body = body.when_some(update::notes_panel(&self.updater, cx), |d, p| d.child(p));
        let banner = update::banner(&self.updater, matches!(&self.screen, Screen::Lobby(l) if l.read(cx).in_game()), cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg())
            .text_color(theme::text())
            .font_family(".SystemUIFont")
            .child(titlebar::title_bar(subtitle, window))
            .children(banner)
            .child(body)
    }
}
