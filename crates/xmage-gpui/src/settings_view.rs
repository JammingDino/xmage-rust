//! Settings dialog: Profile, Network (proxy), Appearance and Chat tabs. Opens
//! over the connect screen or the lobby. Appearance changes apply live and are
//! reverted on Cancel; Save writes `client.toml` and, when connected, sends the
//! new profile to the server.

use std::sync::Arc;

use gpui::{div, img, prelude::*, px, Context, Entity, EventEmitter, Focusable, FontWeight, ObjectFit, ScrollHandle, SharedString, Window};

use crate::flags;
use crate::input::{Changed, Submitted, TextInput};
use crate::model::Session;
use crate::settings::{self, secrets, ClientSettings, GameSettings, ProxyKind, StopSteps, Theme, AUTO_TARGET_LEVELS, FONT_SCALE_RANGE};
use crate::theme;
use crate::widgets::{self, Btn, Tone};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Profile,
    Network,
    Appearance,
    Chat,
    Game,
}

impl Tab {
    pub const ALL: [Tab; 5] = [Tab::Profile, Tab::Network, Tab::Appearance, Tab::Chat, Tab::Game];

    pub fn label(self) -> &'static str {
        match self {
            Tab::Profile => "Profile",
            Tab::Network => "Network",
            Tab::Appearance => "Appearance",
            Tab::Chat => "Chat",
            Tab::Game => "Game",
        }
    }

    pub fn parse(s: &str) -> Option<Tab> {
        Tab::ALL.into_iter().find(|t| t.label().eq_ignore_ascii_case(s))
    }
}

pub enum SettingsEvent {
    Close,
}

pub struct SettingsView {
    tab: Tab,
    /// Settings when the dialog opened, for Cancel.
    original: ClientSettings,
    draft: ClientSettings,
    session: Option<Arc<Session>>,
    flag_search: Entity<TextInput>,
    avatar: Entity<TextInput>,
    proxy_host: Entity<TextInput>,
    proxy_port: Entity<TextInput>,
    proxy_user: Entity<TextInput>,
    proxy_password: Entity<TextInput>,
    ignore_name: Entity<TextInput>,
    /// `host:port` whose ignore list is shown.
    ignore_server: String,
    status: Option<(Tone, SharedString)>,
    busy: bool,
    /// Content pane of the tabs that scroll as a whole (all but Profile and Chat).
    scroll: ScrollHandle,
    /// Flag list, ignore list.
    list_scrolls: [ScrollHandle; 2],
}

impl EventEmitter<SettingsEvent> for SettingsView {}

const FONT_PRESETS: [f32; 5] = [0.9, 1.0, 1.1, 1.25, 1.4];
const CARD_SCALE_PRESETS: [f32; 5] = [0.8, 1.0, 1.2, 1.4, 1.6];

impl SettingsView {
    /// `server`: `host:port` the Chat tab's ignore list starts on (the connected
    /// server, or the one selected on the connect screen).
    pub fn new(tab: Tab, session: Option<Arc<Session>>, server: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let original = settings::shared().snapshot();
        let draft = original.clone();
        let p = &draft.proxy;
        let text = |cx: &mut Context<Self>, ph: &str, v: String| cx.new(|cx| TextInput::new(cx, ph.to_string(), v));
        let flag_search = text(cx, "Search flags (name or code)…", String::new());
        let avatar = text(cx, &settings::DEFAULT_AVATAR_ID.to_string(), draft.profile.avatar_id.to_string());
        let proxy_host = text(cx, "proxy.example.com", p.host.clone());
        let proxy_port = text(cx, "1080", p.port.to_string());
        let proxy_user = text(cx, "(none)", p.user.clone());
        let proxy_password = cx.new(|cx| TextInput::new(cx, "(none)", p.password()).masked());
        let ignore_name = text(cx, "Username to ignore", String::new());
        cx.subscribe(&flag_search, |_, _, _: &Changed, cx| cx.notify()).detach();
        if let Some(u) = crate::update::get(cx) {
            cx.observe(&u, |_, _, cx| cx.notify()).detach();
        }
        cx.subscribe(&ignore_name, |this, _, _: &Submitted, cx| this.add_ignore(cx)).detach();
        for i in [&avatar, &proxy_host, &proxy_port, &proxy_user, &proxy_password] {
            cx.subscribe(i, |this, _, _: &Submitted, cx| this.save(cx)).detach();
        }
        let ignore_server = server
            .or_else(|| draft.last().map(|i| draft.servers[i].address()))
            .or_else(|| draft.chat.ignore.keys().next().cloned())
            .unwrap_or_else(|| "localhost:17171".into());
        let this = SettingsView {
            tab,
            original,
            draft,
            session,
            flag_search,
            avatar,
            proxy_host,
            proxy_port,
            proxy_user,
            proxy_password,
            ignore_name,
            ignore_server,
            status: None,
            busy: false,
            scroll: ScrollHandle::new(),
            list_scrolls: Default::default(),
        };
        this.focus_tab(window, cx);
        this
    }

    fn focus_tab(&self, window: &mut Window, cx: &mut Context<Self>) {
        let target = match self.tab {
            Tab::Profile => &self.flag_search,
            Tab::Network => &self.proxy_host,
            Tab::Appearance | Tab::Game => return,
            Tab::Chat => &self.ignore_name,
        };
        window.focus(&target.read(cx).focus_handle(cx));
    }

    fn set_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        self.scroll.set_offset(Default::default());
        self.focus_tab(window, cx);
        cx.notify();
    }

    /// Apply the draft's appearance to every window now.
    fn preview_appearance(&mut self, cx: &mut Context<Self>) {
        theme::apply(&self.draft.appearance);
        cx.refresh_windows();
    }

    fn set_font_scale(&mut self, scale: f32, cx: &mut Context<Self>) {
        let (lo, hi) = FONT_SCALE_RANGE;
        self.draft.appearance.font_scale = ((scale * 100.0).round() / 100.0).clamp(lo, hi);
        self.preview_appearance(cx);
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        theme::apply(&self.original.appearance);
        cx.refresh_windows();
        cx.emit(SettingsEvent::Close);
    }

    fn add_ignore(&mut self, cx: &mut Context<Self>) {
        let name = self.ignore_name.read(cx).text();
        if name.trim().is_empty() {
            return;
        }
        if self.draft.chat.add_ignore(&self.ignore_server, &name) {
            self.ignore_name.update(cx, |i, cx| i.clear(cx));
            self.status = None;
        } else {
            self.status = Some((Tone::Info, format!("{} is already ignored on {}.", name.trim(), self.ignore_server).into()));
        }
        cx.notify();
    }

    /// Read the text fields into the draft.
    fn collect(&mut self, cx: &mut Context<Self>) -> anyhow::Result<String> {
        let avatar = self.avatar.read(cx).text();
        let (lo, hi) = (settings::MIN_AVATAR_ID, settings::MAX_AVATAR_ID);
        self.draft.profile.avatar_id = avatar
            .trim()
            .parse::<i32>()
            .ok()
            .filter(|a| settings::valid_avatar(*a))
            .ok_or_else(|| anyhow::anyhow!("Avatar id must be a whole number from {lo} to {hi}"))?;
        let p = &mut self.draft.proxy;
        p.host = self.proxy_host.read(cx).text().trim().to_string();
        p.user = self.proxy_user.read(cx).text().trim().to_string();
        let port = self.proxy_port.read(cx).text();
        p.port = port.trim().parse::<u16>().ok().filter(|p| *p != 0).ok_or_else(|| anyhow::anyhow!("Proxy port must be a number from 1 to 65535"))?;
        if p.kind != ProxyKind::None && p.host.is_empty() {
            anyhow::bail!("Enter the proxy host, or set the proxy type to None");
        }
        Ok(self.proxy_password.read(cx).text())
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let proxy_password = match self.collect(cx) {
            Ok(p) => p,
            Err(e) => {
                self.status = Some((Tone::Error, format!("{e:#}").into()));
                cx.notify();
                return;
            }
        };
        // Proxy password: credential store if remembered, otherwise memory for this run.
        let proxy = self.draft.proxy.clone();
        if self.original.proxy.key() != proxy.key() {
            let _ = secrets::delete(&self.original.proxy.key());
        }
        let stored = if proxy.remember_password && proxy.kind != ProxyKind::None {
            secrets::set(&proxy.key(), &proxy_password)
        } else {
            secrets::delete(&proxy.key())
        };
        if let Ok(mut p) = settings::SESSION_PROXY_PASSWORD.lock() {
            *p = proxy_password;
        }
        let draft = self.draft.clone();
        let (_, saved) = settings::shared().update(|s| {
            s.profile = draft.profile.clone();
            s.proxy = draft.proxy.clone();
            s.appearance = draft.appearance.clone();
            s.chat = draft.chat.clone();
            s.game = draft.game.clone();
            // The game screen keeps the log's collapsed state itself.
            let log = s.table.log_collapsed;
            s.table = draft.table.clone();
            s.table.log_collapsed = log;
        });
        if let Err(e) = saved.and(stored.map_err(|e| anyhow::anyhow!("Saved, but the proxy password could not be stored: {e:#}"))) {
            self.status = Some((Tone::Error, format!("{e:#}").into()));
            cx.notify();
            return;
        }
        theme::apply(&draft.appearance);
        cx.refresh_windows();
        let profile_changed = draft.profile != self.original.profile || draft.game != self.original.game;
        match (&self.session, profile_changed) {
            (Some(session), true) => {
                let client = session.client.clone();
                let profile = draft.profile.to_core(&draft.game);
                self.busy = true;
                self.status = Some((Tone::Info, "Saved. Updating your profile on the server…".into()));
                cx.notify();
                cx.spawn(async move |this, cx| {
                    let r = cx.background_executor().spawn(async move { client.set_profile(&profile) }).await;
                    this.update(cx, |this, cx| {
                        this.busy = false;
                        match r {
                            Ok(()) => cx.emit(SettingsEvent::Close),
                            Err(e) => {
                                this.original.profile = this.draft.profile.clone();
                                this.original.game = this.draft.game.clone();
                                this.status = Some((Tone::Error, format!("Saved locally, but the server refused the profile: {e:#}").into()));
                                cx.notify();
                            }
                        }
                    })
                    .ok();
                })
                .detach();
            }
            _ => cx.emit(SettingsEvent::Close),
        }
    }

    /// Spinner: step the avatar id, clamped to the servers' range.
    fn step_avatar(&mut self, delta: i32, cx: &mut Context<Self>) {
        let cur = self.avatar.read(cx).text().trim().parse::<i32>().unwrap_or(settings::DEFAULT_AVATAR_ID);
        let next = (cur + delta).clamp(settings::MIN_AVATAR_ID, settings::MAX_AVATAR_ID);
        self.avatar.update(cx, |i, cx| i.set_text(next.to_string(), cx));
        cx.notify();
    }

    fn flag_badge(code: &str, size: f32) -> impl IntoElement {
        match flags::image(code) {
            Some(path) => div().flex_none().w(px(size * 1.5)).h(px(size)).child(img(path).size_full().object_fit(ObjectFit::Contain)),
            None => div()
                .flex_none()
                .px_1()
                .rounded_sm()
                .bg(theme::panel_alt())
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(theme::text())
                .child(code.to_uppercase()),
        }
    }

    fn profile_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.draft.profile.flag.clone();
        let query = self.flag_search.read(cx).text();
        let found = flags::search(&query);
        let count = found.len();
        let rows = found.into_iter().map(|(code, name)| {
            let selected = code == current;
            div()
                .id(SharedString::from(format!("flag-{code}")))
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .px_3()
                .py(px(5.))
                .rounded_md()
                .cursor_pointer()
                .text_sm()
                .when(selected, |d| d.bg(theme::row_hover()).font_weight(FontWeight::SEMIBOLD))
                .when(!selected, |d| d.hover(|s| s.bg(theme::panel_alt())))
                .child(Self::flag_badge(code, 14.))
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(theme::text()).child(name))
                .child(div().text_xs().text_color(theme::faint()).child(code))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.draft.profile.flag = code.to_string();
                    cx.notify();
                }))
        });
        div()
            .flex()
            .flex_col()
            .gap_4()
            .size_full()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .p_3()
                    .rounded_lg()
                    .bg(theme::panel_alt())
                    .child(Self::flag_badge(&current, 24.))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(flags::name(&current).to_string()))
                            .child(div().text_xs().text_color(theme::muted()).child(format!(
                                "Flag shown next to your name · code \"{current}\" · avatar ids {}–{} (default {})",
                                settings::MIN_AVATAR_ID,
                                settings::MAX_AVATAR_ID,
                                settings::DEFAULT_AVATAR_ID
                            ))),
                    )
                    .child(widgets::field(
                        "AVATAR ID",
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(widgets::button("avatar-down", "−", Btn::Secondary, true).on_click(cx.listener(|this, _, _, cx| this.step_avatar(-1, cx))))
                            .child(div().w(crate::game::view::tp(56.)).child(self.avatar.clone()))
                            .child(widgets::button("avatar-up", "+", Btn::Secondary, true).on_click(cx.listener(|this, _, _, cx| this.step_avatar(1, cx)))),
                    )),
            )
            .child(widgets::field(format!("FLAG ({count} shown)"), self.flag_search.clone()))
            .child(
                widgets::scroll_area(
                    "flag-list",
                    &self.list_scrolls[0],
                    div().p_1().children(rows).when(count == 0, |d| d.child(div().p_4().text_sm().text_color(theme::faint()).child("No flag matches."))),
                )
                .flex_1()
                .min_h_0()
                .rounded_md()
                .border_1()
                .border_color(theme::border())
                .bg(theme::field()),
            )
    }

    fn network_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let kind = self.draft.proxy.kind;
        let seg = |id: &'static str, label: &'static str, k: ProxyKind| {
            widgets::segment(id, label, kind == k).on_click(cx.listener(move |this, _, _, cx| {
                this.draft.proxy.kind = k;
                cx.notify();
            }))
        };
        let off = kind == ProxyKind::None;
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(widgets::field(
                "PROXY",
                widgets::segmented().w_auto().child(seg("proxy-none", "None", ProxyKind::None)).child(seg("proxy-http", "HTTP", ProxyKind::Http)).child(seg("proxy-socks", "SOCKS5", ProxyKind::Socks)),
            ))
            .child(div().text_sm().text_color(theme::muted()).child(match kind {
                ProxyKind::None => "Connect to servers directly.",
                ProxyKind::Http => "Tunnel through an HTTP proxy with CONNECT.",
                ProxyKind::Socks => "Connect through a SOCKS5 proxy.",
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .when(off, |d| d.opacity(0.45))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_3()
                            .child(div().flex_1().child(widgets::field("PROXY HOST", self.proxy_host.clone())))
                            .child(div().w(crate::game::view::tp(110.)).child(widgets::field("PORT", self.proxy_port.clone()))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_3()
                            .child(div().flex_1().child(widgets::field("PROXY USER", self.proxy_user.clone())))
                            .child(div().flex_1().child(widgets::field("PROXY PASSWORD", self.proxy_password.clone()))),
                    )
                    .child(widgets::checkbox("proxy-remember", "Remember proxy password (Windows Credential Manager)", self.draft.proxy.remember_password).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.draft.proxy.remember_password = !this.draft.proxy.remember_password;
                            cx.notify();
                        }),
                    )),
            )
            .child(div().text_xs().text_color(theme::faint()).child("Used for every server, from the next connect."))
    }

    fn appearance_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let a = self.draft.appearance.clone();
        // One tile per theme: its own colours (bg, panel, text, accent), whatever theme is active.
        let tiles: Vec<_> = Theme::ALL
            .into_iter()
            .enumerate()
            .map(|(i, t)| {
                let p = t.palette();
                let on = a.theme == t;
                let sw = |c: u32| div().size(px(14.)).rounded_full().bg(gpui::rgb(c)).border_1().border_color(gpui::rgb(p.line));
                div()
                    .id(("theme", i))
                    .w(crate::game::view::tp(118.))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .rounded_lg()
                    .bg(gpui::rgb(p.bg))
                    .border_2()
                    .border_color(if on { theme::accent() } else { theme::border() })
                    .cursor_pointer()
                    .child(
                        div()
                            .h(px(26.))
                            .rounded_md()
                            .bg(gpui::rgb(p.panel))
                            .border_1()
                            .border_color(gpui::rgb(p.line))
                            .flex()
                            .flex_row()
                            .items_center()
                            .px_1()
                            .gap_1()
                            .child(div().h(px(14.)).px_1().rounded_sm().bg(gpui::rgb(p.accent)).text_size(px(9.)).text_color(gpui::rgb(p.on_accent)).child("OK"))
                            .child(div().text_size(px(10.)).text_color(gpui::rgb(p.text)).child("Aa")),
                    )
                    .child(div().flex().flex_row().gap_1().child(sw(p.panel2)).child(sw(p.text)).child(sw(p.muted)).child(sw(p.accent)))
                    .child(div().text_xs().font_weight(if on { FontWeight::BOLD } else { FontWeight::NORMAL }).text_color(gpui::rgb(p.text)).child(t.label()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.draft.appearance.theme = t;
                        this.preview_appearance(cx);
                    }))
            })
            .collect();
        let presets = FONT_PRESETS.iter().enumerate().map(|(i, &s)| {
            widgets::segment(("font", i), format!("{}%", (s * 100.0).round()), (a.font_scale - s).abs() < 0.001)
                .on_click(cx.listener(move |this, _, _, cx| this.set_font_scale(s, cx)))
        });
        let swatches = [("bg", theme::bg()), ("panel", theme::panel()), ("text", theme::text()), ("accent", theme::accent()), ("good", theme::good()), ("error", theme::error())];
        div()
            .flex()
            .flex_col()
            .gap_5()
            .child(widgets::field("THEME", div().flex().flex_row().flex_wrap().gap_2().children(tiles)))
            .child(widgets::field(
                "FONT SIZE",
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(widgets::segmented().children(presets))
                    .child(widgets::button("font-down", "A−", Btn::Secondary, true).on_click(cx.listener(|this, _, _, cx| {
                        let s = this.draft.appearance.font_scale - 0.05;
                        this.set_font_scale(s, cx)
                    })))
                    .child(div().w(crate::game::view::tp(48.)).text_sm().text_color(theme::text()).child(format!("{:.0}%", a.font_scale * 100.0)))
                    .child(widgets::button("font-up", "A+", Btn::Secondary, true).on_click(cx.listener(|this, _, _, cx| {
                        let s = this.draft.appearance.font_scale + 0.05;
                        this.set_font_scale(s, cx)
                    }))),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_4()
                    .rounded_lg()
                    .bg(theme::bg())
                    .border_1()
                    .border_color(theme::border())
                    .child(widgets::label("PREVIEW"))
                    .child(div().text_lg().font_weight(FontWeight::BOLD).child("The quick brown fox jumps over the lazy dog"))
                    .child(div().text_sm().text_color(theme::muted()).child("Changes apply immediately; Cancel puts them back."))
                    .child(div().flex().flex_row().gap_2().children(swatches.into_iter().map(|(n, c)| {
                        div().flex().flex_col().items_center().gap_1().child(div().size(px(28.)).rounded_md().bg(c).border_1().border_color(theme::border())).child(div().text_xs().text_color(theme::faint()).child(n))
                    }))),
            )
            .child(widgets::field("ABOUT", crate::update::about(cx)))
    }

    /// Layout, hand style, pass buttons and auto-skip (`[table]`).
    fn table_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use settings::{HandStyle, PassButtons, TableLayout};
        let t = self.draft.table.clone();
        let layouts = TableLayout::ALL.into_iter().enumerate().map(|(i, v)| {
            widgets::segment(("t-layout", i), v.label(), t.layout == v).on_click(cx.listener(move |this, _, _, cx| {
                this.draft.table.layout = v;
                cx.notify();
            }))
        }).collect::<Vec<_>>();
        let hands = HandStyle::ALL.into_iter().enumerate().map(|(i, v)| {
            widgets::segment(("t-hand", i), v.label(), t.hand == v).on_click(cx.listener(move |this, _, _, cx| {
                this.draft.table.hand = v;
                cx.notify();
            }))
        }).collect::<Vec<_>>();
        let passes = PassButtons::ALL.into_iter().enumerate().map(|(i, v)| {
            widgets::segment(("t-pass", i), v.label(), t.pass_buttons == v).on_click(cx.listener(move |this, _, _, cx| {
                this.draft.table.pass_buttons = v;
                cx.notify();
            }))
        }).collect::<Vec<_>>();
        let scales = |id: &'static str, cur: f32, set: fn(&mut settings::TableSettings, f32), cx: &mut Context<Self>| {
            let segs = CARD_SCALE_PRESETS.iter().enumerate().map(|(i, &s)| {
                widgets::segment((id, i), format!("{}%", (s * 100.0).round()), (cur - s).abs() < 0.001).on_click(cx.listener(move |this, _, _, cx| {
                    set(&mut this.draft.table, s);
                    cx.notify();
                }))
            }).collect::<Vec<_>>();
            widgets::segmented().children(segs)
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(widgets::field("TABLE LAYOUT", widgets::segmented().children(layouts)))
            .child(widgets::field("BATTLEFIELD CARD SIZE", scales("t-card-scale", t.card_scale, |t, s| t.card_scale = s, cx)))
            .child(widgets::field("HAND CARD SIZE", scales("t-hand-scale", t.hand_scale, |t, s| t.hand_scale = s, cx)))
            .child(widgets::field("HAND STYLE", widgets::segmented().children(hands)))
            .child(widgets::field("PASS BUTTONS POSITION", widgets::segmented().children(passes)))
            .child(widgets::checkbox("t-sounds", "Play sounds (from the Java client's sounds folder, next to its card images)", t.sounds).on_click(cx.listener(|this, _, _, cx| {
                this.draft.table.sounds = !this.draft.table.sounds;
                cx.notify();
            })))
            .child(widgets::checkbox("t-auto-skip", "Auto-skip when I can't act (pass plain priority stops when nothing is playable)", t.auto_skip).on_click(cx.listener(|this, _, _, cx| {
                this.draft.table.auto_skip = !this.draft.table.auto_skip;
                cx.notify();
            })))
    }

    fn game_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        type Get = fn(&mut GameSettings) -> &mut bool;
        let g = self.draft.game.clone();
        let toggle = |id: &'static str, label: &'static str, get: Get, cx: &mut Context<Self>| {
            let mut probe = g.clone();
            let on = *get(&mut probe);
            widgets::checkbox(id, label, on).on_click(cx.listener(move |this, _, _, cx| {
                let v = get(&mut this.draft.game);
                *v = !*v;
                cx.notify();
            }))
        };
        let section = |title: &'static str| div().pt_2().child(widgets::label(title));
        let levels = AUTO_TARGET_LEVELS.iter().map(|&(n, label)| {
            widgets::segment(("auto-target", n as usize), label, g.auto_target_level == n).on_click(cx.listener(move |this, _, _, cx| {
                this.draft.game.auto_target_level = n;
                cx.notify();
            }))
        }).collect::<Vec<_>>();
        // Stop-at grid: one row per step, a column for your turn and one for opponents'.
        type Step = fn(&mut StopSteps) -> &mut bool;
        let steps: [(&str, Step); 7] = [
            ("Upkeep", |s| &mut s.upkeep),
            ("Draw", |s| &mut s.draw),
            ("Main 1", |s| &mut s.main1),
            ("Before combat", |s| &mut s.before_combat),
            ("End of combat", |s| &mut s.end_of_combat),
            ("Main 2", |s| &mut s.main2),
            ("End of turn", |s| &mut s.end_of_turn),
        ];
        let grid = steps.into_iter().enumerate().map(|(i, (label, get))| {
            let mut yours = g.your_turn.clone();
            let mut theirs = g.opponent_turn.clone();
            let (y, t) = (*get(&mut yours), *get(&mut theirs));
            div()
                .flex()
                .flex_row()
                .items_center()
                .py(px(3.))
                .child(div().w(crate::game::view::tp(150.)).text_sm().text_color(theme::text()).child(label))
                .child(div().w(crate::game::view::tp(110.)).child(widgets::checkbox(("stop-you", i), "", y).on_click(cx.listener(move |this, _, _, cx| {
                    let v = get(&mut this.draft.game.your_turn);
                    *v = !*v;
                    cx.notify();
                }))))
                .child(div().w(crate::game::view::tp(110.)).child(widgets::checkbox(("stop-opp", i), "", t).on_click(cx.listener(move |this, _, _, cx| {
                    let v = get(&mut this.draft.game.opponent_turn);
                    *v = !*v;
                    cx.notify();
                }))))
        }).collect::<Vec<_>>();
        let keys = crate::game::model::PassKind::ALL.into_iter().map(|k| {
            div()
                .flex()
                .flex_row()
                .gap_3()
                .text_sm()
                .child(div().w(crate::game::view::tp(44.)).font_weight(FontWeight::BOLD).text_color(theme::accent()).child(k.key()))
                .child(div().flex_1().text_color(theme::muted()).child(k.help()))
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(section("TABLE"))
            .child(self.table_controls(cx))
            .child(section("MANA"))
            .child(toggle("g-autopay", "Pay mana costs automatically", |g| &mut g.mana_autopay, cx))
            .child(toggle("g-autopay-one", "…only when there is exactly one way to pay", |g| &mut g.mana_autopay_only_one, cx))
            .child(toggle("g-first-mana", "Use a source's first mana ability without asking", |g| &mut g.use_first_mana_ability, cx))
            .child(toggle("g-confirm-pool", "Confirm passing a step with mana still in your pool", |g| &mut g.confirm_empty_mana_pool, cx))
            .child(section("PRIORITY"))
            .child(toggle("g-pass-cast", "Pass priority automatically after you cast a spell", |g| &mut g.pass_priority_cast, cx))
            .child(toggle("g-pass-activate", "Pass priority automatically after you activate an ability", |g| &mut g.pass_priority_activation, cx))
            .child(toggle("g-stop-attack", "Stop skipping on declare attackers when attackers are available", |g| &mut g.stop_on_declare_attackers, cx))
            .child(toggle("g-stop-block-any", "Stop skipping when attacked and blockers are available", |g| &mut g.stop_on_declare_blockers_with_any_permanents, cx))
            .child(toggle("g-stop-block-zero", "Stop skipping when attacked even with zero blockers", |g| &mut g.stop_on_declare_blockers_with_zero_permanents, cx))
            .child(toggle("g-stop-main", "Next main (F7) stops on any main phase, not only yours", |g| &mut g.stop_on_all_main_phases, cx))
            .child(toggle("g-stop-end", "End step (F5) stops on any end step, not only opponents'", |g| &mut g.stop_on_all_end_phases, cx))
            .child(toggle("g-stop-stack", "Skip-stack passing stops when new objects go on the stack", |g| &mut g.stop_on_stack_new_objects, cx))
            .child(section("STOP AT THESE STEPS"))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::faint())
                    .child(div().w(crate::game::view::tp(150.)).child("Step"))
                    .child(div().w(crate::game::view::tp(110.)).child("Your turn"))
                    .child(div().w(crate::game::view::tp(110.)).child("Opponents' turns")),
            )
            .children(grid)
            .child(section("TARGETS AND TRIGGERS"))
            .child(widgets::field("AUTO-CHOOSE TARGETS", widgets::segmented().children(levels)))
            .child(toggle("g-auto-order", "Order identical triggers automatically", |g| &mut g.auto_order_trigger, cx))
            .child({
                let n = self.draft.table.trigger_orders.len();
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().text_sm().text_color(theme::muted()).child(match n {
                        0 => "No saved trigger orders. Tick \"Remember this order\" when ordering triggers to save one.".to_string(),
                        1 => "1 saved trigger order is used without asking.".to_string(),
                        n => format!("{n} saved trigger orders are used without asking."),
                    }))
                    .child(widgets::button("g-forget-orders", "Forget saved orders", Btn::Secondary, n > 0).when(n > 0, |b| {
                        b.on_click(cx.listener(|this, _, _, cx| {
                            this.draft.table.trigger_orders.clear();
                            cx.notify();
                        }))
                    }))
            })
            .child(toggle("g-same-replacement", "Reuse replacement-effect choices for identical cards", |g| &mut g.use_same_settings_for_replacement_effects, cx))
            .child(toggle("g-grave-order", "Ask for the order cards go to the graveyard", |g| &mut g.ask_move_to_grave_order, cx))
            .child(toggle("g-show-hand", "Allow players and spectators to ask to see your hand", |g| &mut g.allow_request_show_hand_cards, cx))
            .child(section("HOTKEYS"))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_3()
                    .text_sm()
                    .child(div().w(crate::game::view::tp(44.)).font_weight(FontWeight::BOLD).text_color(theme::accent()).child("F2"))
                    .child(div().flex_1().text_color(theme::muted()).child("OK / confirm (also Enter): the left button when shown, else the right one")),
            )
            .children(keys)
            .child(div().pt_2().text_xs().text_color(theme::faint()).child(
                "Saved to client.toml and sent to the server with your profile (UserData). Autopay, first-mana-ability and show-hand requests are also re-sent when each game starts.",
            ))
    }

    fn chat_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut servers: Vec<String> = Vec::new();
        for s in std::iter::once(self.ignore_server.clone())
            .chain(self.draft.sorted().into_iter().map(|i| self.draft.servers[i].address()))
            .chain(self.draft.chat.ignore.keys().cloned())
        {
            if !servers.contains(&s) {
                servers.push(s);
            }
        }
        let chips = servers.into_iter().enumerate().map(|(i, s)| {
            let n = self.draft.chat.ignored(&s).len();
            let label = if n > 0 { format!("{s} ({n})") } else { s.clone() };
            widgets::segment(("ignore-srv", i), label, s == self.ignore_server).on_click(cx.listener(move |this, _, _, cx| {
                this.ignore_server = s.clone();
                cx.notify();
            }))
        });
        let names: Vec<String> = self.draft.chat.ignored(&self.ignore_server).to_vec();
        let empty = names.is_empty();
        let rows = names.into_iter().enumerate().map(|(i, name)| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .px_3()
                .py(px(5.))
                .text_sm()
                .child(div().flex_1().text_color(theme::text()).child(name.clone()))
                .child(widgets::button(("unignore", i), "Remove", Btn::Ghost, true).on_click(cx.listener(move |this, _, _, cx| {
                    let server = this.ignore_server.clone();
                    this.draft.chat.remove_ignore(&server, &name);
                    cx.notify();
                })))
        });
        div()
            .flex()
            .flex_col()
            .gap_4()
            .size_full()
            .child(widgets::checkbox("timestamps", "Show timestamps in chat", self.draft.chat.timestamps).on_click(cx.listener(|this, _, _, cx| {
                this.draft.chat.timestamps = !this.draft.chat.timestamps;
                cx.notify();
            })))
            .child(widgets::field("IGNORE LIST — SERVER", div().flex().flex_row().flex_wrap().gap_1().children(chips)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(div().flex_1().child(self.ignore_name.clone()))
                    .child(widgets::button("ignore-add", "Ignore", Btn::Secondary, true).on_click(cx.listener(|this, _, _, cx| this.add_ignore(cx)))),
            )
            .child(
                widgets::scroll_area(
                    "ignore-list",
                    &self.list_scrolls[1],
                    div().children(rows).when(empty, |d| d.child(div().p_4().text_sm().text_color(theme::faint()).child("Nobody is ignored on this server."))),
                )
                .flex_1()
                .min_h_0()
                .rounded_md()
                .border_1()
                .border_color(theme::border())
                .bg(theme::field()),
            )
            .child(div().text_xs().text_color(theme::faint()).child("In chat: /ignore <name>, /unignore <name>, /ignorelist. Ignored players' lines are hidden."))
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = Tab::ALL.into_iter().map(|t| {
            let selected = t == self.tab;
            div()
                .id(SharedString::from(format!("tab-{}", t.label())))
                .px_3()
                .py_2()
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .when(selected, |d| d.bg(theme::row_hover()).text_color(theme::text()).font_weight(FontWeight::SEMIBOLD))
                .when(!selected, |d| d.text_color(theme::muted()).hover(|s| s.bg(theme::panel_alt()).text_color(theme::text())))
                .child(t.label())
                .on_click(cx.listener(move |this, _, window, cx| this.set_tab(t, window, cx)))
        }).collect::<Vec<_>>();
        let content = match self.tab {
            Tab::Profile => self.profile_tab(cx).into_any_element(),
            Tab::Network => self.network_tab(cx).into_any_element(),
            Tab::Appearance => self.appearance_tab(cx).into_any_element(),
            Tab::Chat => self.chat_tab(cx).into_any_element(),
            Tab::Game => self.game_tab(cx).into_any_element(),
        };
        let busy = self.busy;
        let where_ = match &self.session {
            Some(s) => format!("Connected to {} — profile changes are sent on Save", s.server),
            None => "Saved to client.toml; passwords go to Windows Credential Manager".into(),
        };
        widgets::card()
            .w(crate::game::view::tp(820.))
            .h(crate::game::view::tp(600.))
            .max_h_full()
            .gap_0()
            .p_0()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .px_6()
                    .py_4()
                    .border_b_1()
                    .border_color(theme::border())
                    .child(widgets::title("Settings", where_)),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .child(div().w(crate::game::view::tp(170.)).flex_none().flex().flex_col().gap_1().p_3().border_r_1().border_color(theme::border()).children(tabs))
                    // Profile and Chat fill the pane and scroll their own lists; the rest scroll whole.
                    .child(match self.tab {
                        Tab::Profile | Tab::Chat => div().p_6().child(content),
                        _ => widgets::scroll_area("settings-scroll", &self.scroll, div().p_6().child(content)),
                    }.flex_1().min_w_0().min_h_0()),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_6()
                    .py_3()
                    .border_t_1()
                    .border_color(theme::border())
                    .child(div().flex_1().min_w_0().when_some(self.status.clone(), |d, (tone, text)| d.child(widgets::notice(tone, text))))
                    .child(widgets::button("settings-cancel", "Cancel", Btn::Secondary, true).on_click(cx.listener(|this, _, _, cx| this.cancel(cx))))
                    .child(
                        widgets::button("settings-save", if busy { "Saving…" } else { "Save" }, Btn::Primary, !busy)
                            .min_w(px(96.))
                            .when(!busy, |b| b.on_click(cx.listener(|this, _, _, cx| this.save(cx)))),
                    ),
            )
    }
}
