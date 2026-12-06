//! Self-update UI over `xmage_update`: one check at startup (silent on error),
//! a slim banner under the title bar when a newer release exists (install with
//! progress, retry on error, "Later" for this session, release notes popover),
//! and the Settings "About" row's manual check.
//!
//! All `xmage_update` calls block, so they run on the background executor.
//! `--fake-update` / `XMAGE_FAKE_UPDATE=1` offers a made-up release without
//! any network, for screenshots; installing it only simulates the download.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use gpui::{div, prelude::*, px, AnyElement, App, Context, Entity, FontWeight, Global, ScrollHandle, SharedString};

use crate::theme;
use crate::widgets::{self, Btn, Tone};

/// A release on offer. `release` is `None` for the fake one.
#[derive(Clone, Debug)]
pub struct Offer {
    pub version: String,
    pub notes: String,
    pub size: u64,
    release: Option<xmage_update::Release>,
}

impl Offer {
    fn real(r: xmage_update::Release) -> Self {
        Offer { version: r.version.to_string(), notes: r.notes.clone(), size: r.size, release: Some(r) }
    }

    fn fake() -> Self {
        let cur = xmage_update::current_version();
        Offer {
            version: format!("{}.{}.0", cur.major, cur.minor + 1),
            notes: "## What's new\n\n- Arena layout: smoother hand fan and zone piles\n- Tapped permanents now lie sideways\n- Update banner (this one)\n\n## Fixes\n\n- No console window next to the client\n- Reconnecting no longer loses the game log"
                .into(),
            size: 23_400_000,
            release: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    /// Nothing in progress (an offer may be showing).
    Idle,
    Checking,
    /// Asking "Leave the game and restart?".
    ConfirmLeave,
    Installing { done: u64, total: u64 },
    Restarting,
    Failed(String),
}

pub struct Updater {
    pub offer: Option<Offer>,
    pub phase: Phase,
    /// "Later": hide the banner for this session.
    pub dismissed: bool,
    pub show_notes: bool,
    /// Result of the last manual check (Settings).
    pub manual_status: Option<(Tone, String)>,
    fake: bool,
    notes_scroll: ScrollHandle,
}

struct UpdaterGlobal(Entity<Updater>);
impl Global for UpdaterGlobal {}

/// Create the updater and, if updates are on (or faked), check once in the background.
pub fn init(fake: bool, cx: &mut App) -> Entity<Updater> {
    let u = cx.new(|_| Updater { offer: None, phase: Phase::Idle, dismissed: false, show_notes: false, manual_status: None, fake, notes_scroll: ScrollHandle::new() });
    cx.set_global(UpdaterGlobal(u.clone()));
    u.update(cx, |u, cx| {
        if fake {
            u.offer = Some(Offer::fake());
        } else if xmage_update::enabled() {
            u.check(false, cx);
        }
    });
    u
}

pub fn get(cx: &App) -> Option<Entity<Updater>> {
    cx.try_global::<UpdaterGlobal>().map(|g| g.0.clone())
}

pub fn current_version() -> String {
    xmage_update::current_version().to_string()
}

fn mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

impl Updater {
    /// Look for a newer release. `manual` (Settings button) reports the result
    /// in `manual_status`; the startup check only logs failures.
    pub fn check(&mut self, manual: bool, cx: &mut Context<Self>) {
        if matches!(self.phase, Phase::Checking | Phase::Installing { .. } | Phase::Restarting) {
            return;
        }
        if self.fake {
            self.offer = Some(Offer::fake());
            self.dismissed = false;
            self.manual_status = Some((Tone::Info, format!("Version {} is available (simulated).", self.offer.as_ref().unwrap().version)));
            cx.notify();
            return;
        }
        if !xmage_update::enabled() {
            if manual {
                self.manual_status = Some((Tone::Info, "Update checks are off in this build (debug build).".into()));
                cx.notify();
            }
            return;
        }
        self.phase = Phase::Checking;
        if manual {
            self.manual_status = Some((Tone::Info, "Checking for updates…".into()));
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async { xmage_update::check() }).await;
            let _ = this.update(cx, |u, cx| {
                u.phase = Phase::Idle;
                match r {
                    Ok(Some(rel)) => {
                        tracing::info!("update available: {}", rel.tag);
                        u.manual_status = manual.then(|| (Tone::Good, format!("Version {} is available — see the banner at the top.", rel.version)));
                        u.offer = Some(Offer::real(rel));
                        u.dismissed = false;
                    }
                    Ok(None) => {
                        tracing::info!("no update (running {})", xmage_update::current_version());
                        if manual {
                            u.offer = None;
                            u.manual_status = Some((Tone::Good, format!("Up to date (version {}).", current_version())));
                        }
                    }
                    Err(e) => {
                        tracing::warn!("update check failed: {e:#}");
                        if manual {
                            u.manual_status = Some((Tone::Error, format!("Update check failed: {e:#}")));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// "Install & restart": confirm first when a game is open.
    pub fn request_install(&mut self, in_game: bool, cx: &mut Context<Self>) {
        if in_game && self.phase != Phase::ConfirmLeave {
            self.phase = Phase::ConfirmLeave;
            cx.notify();
        } else {
            self.install(cx);
        }
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if matches!(self.phase, Phase::ConfirmLeave | Phase::Failed(_)) {
            self.phase = Phase::Idle;
            cx.notify();
        }
    }

    pub fn later(&mut self, cx: &mut Context<Self>) {
        if matches!(self.phase, Phase::Installing { .. } | Phase::Restarting) {
            return;
        }
        self.dismissed = true;
        self.show_notes = false;
        self.phase = Phase::Idle;
        cx.notify();
    }

    pub fn toggle_notes(&mut self, cx: &mut Context<Self>) {
        self.show_notes = !self.show_notes;
        cx.notify();
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        let Some(offer) = self.offer.clone() else { return };
        if matches!(self.phase, Phase::Installing { .. } | Phase::Restarting) {
            return;
        }
        self.phase = Phase::Installing { done: 0, total: offer.size };
        self.show_notes = false;
        cx.notify();
        let done = Arc::new(AtomicU64::new(0));
        let total = Arc::new(AtomicU64::new(offer.size));
        let finished = Arc::new(AtomicBool::new(false));
        let (d, t, f) = (done.clone(), total.clone(), finished.clone());
        let task = cx.background_executor().spawn(async move {
            let progress = |a: u64, b: u64| {
                d.store(a, Ordering::Relaxed);
                t.store(b, Ordering::Relaxed);
            };
            let r = match &offer.release {
                Some(rel) => xmage_update::install(rel, &progress).and_then(|exe| xmage_update::restart(&exe).map(|()| exe)),
                None => {
                    // Simulated download for --fake-update.
                    for i in 0..=40u64 {
                        progress(offer.size * i / 40, offer.size);
                        std::thread::sleep(Duration::from_millis(60));
                    }
                    Err(anyhow::anyhow!("this was a simulated update (--fake-update); nothing was installed"))
                }
            };
            f.store(true, Ordering::Relaxed);
            r
        });
        // Mirror the progress into the banner while the download runs.
        cx.spawn(async move |this, cx| {
            while !finished.load(Ordering::Relaxed) {
                cx.background_executor().timer(Duration::from_millis(120)).await;
                let (a, b) = (done.load(Ordering::Relaxed), total.load(Ordering::Relaxed));
                let alive = this.update(cx, |u, cx| {
                    if matches!(u.phase, Phase::Installing { .. }) {
                        u.phase = Phase::Installing { done: a, total: b };
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |u, cx| match r {
                Ok(exe) => {
                    tracing::info!("updated; restarting {}", exe.display());
                    u.phase = Phase::Restarting;
                    cx.notify();
                    cx.quit();
                }
                Err(e) => {
                    tracing::warn!("update failed: {e:#}");
                    u.phase = Phase::Failed(format!("{e:#}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn banner_visible(&self) -> bool {
        self.offer.is_some() && (!self.dismissed || matches!(self.phase, Phase::Installing { .. } | Phase::Restarting))
    }
}

/// Compact button for the slim banner.
fn small(id: &'static str, label: &'static str, kind: Btn) -> gpui::Stateful<gpui::Div> {
    widgets::button(id, label, kind, true).py(px(2.)).px_2().text_xs()
}

/// The strip under the title bar, when there is something to show.
pub fn banner(u: &Entity<Updater>, in_game: bool, cx: &App) -> Option<AnyElement> {
    let s = u.read(cx);
    if !s.banner_visible() {
        return None;
    }
    let offer = s.offer.as_ref()?;
    let v = offer.version.clone();
    let row = div()
        .id("update-banner")
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap_2()
        .h(px(30.))
        .px_3()
        .w_full()
        .bg(theme::update_strip())
        .border_b_1()
        .border_color(theme::border())
        .text_sm()
        .text_color(theme::text());
    let icon = div().text_color(theme::accent()).font_weight(FontWeight::BOLD).child("⬆");
    let spacer = || div().flex_1();
    let row = match &s.phase {
        Phase::Idle | Phase::Checking => {
            let (a, b, c) = (u.clone(), u.clone(), u.clone());
            row.child(icon)
                .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("Update v{v} available")))
                .child(div().text_xs().text_color(theme::muted()).child(format!("running v{} · {}", current_version(), mb(offer.size))))
                .child(spacer())
                .child(small("update-notes", if s.show_notes { "Hide notes" } else { "Release notes" }, Btn::Ghost).on_click(move |_, _, cx| a.update(cx, |u, cx| u.toggle_notes(cx))))
                .child(small("update-later", "Later", Btn::Ghost).on_click(move |_, _, cx| b.update(cx, |u, cx| u.later(cx))))
                .child(small("update-install", "Install & restart", Btn::Primary).on_click(move |_, _, cx| c.update(cx, |u, cx| u.request_install(in_game, cx))))
        }
        Phase::ConfirmLeave => {
            let (a, b) = (u.clone(), u.clone());
            row.child(icon)
                .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("Leave the game and restart to install v{v}?")))
                .child(div().text_xs().text_color(theme::muted()).child("The game will be left as if you disconnected."))
                .child(spacer())
                .child(small("update-cancel", "Cancel", Btn::Ghost).on_click(move |_, _, cx| a.update(cx, |u, cx| u.cancel(cx))))
                .child(small("update-leave", "Leave & restart", Btn::Danger).on_click(move |_, _, cx| b.update(cx, |u, cx| u.request_install(true, cx))))
        }
        Phase::Installing { done, total } => {
            let pct = if *total > 0 { (*done as f64 / *total as f64 * 100.0).clamp(0.0, 100.0) } else { 0.0 };
            row.child(icon)
                .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("Downloading v{v}…")))
                .child(
                    div()
                        .w(crate::game::view::tp(180.))
                        .h(px(6.))
                        .rounded_full()
                        .bg(theme::panel_alt())
                        .border_1()
                        .border_color(theme::border())
                        .child(div().h_full().rounded_full().bg(theme::accent()).w(px((178.0 * pct / 100.0) as f32))),
                )
                .child(div().text_xs().text_color(theme::muted()).child(format!("{pct:.0}% · {} of {}", mb(*done), mb(*total))))
                .child(spacer())
        }
        Phase::Restarting => row.child(icon).child(div().font_weight(FontWeight::SEMIBOLD).child(format!("Installed v{v} — restarting…"))).child(spacer()),
        Phase::Failed(msg) => {
            let (a, b) = (u.clone(), u.clone());
            row.child(div().text_color(theme::error()).font_weight(FontWeight::BOLD).child("!"))
                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::error()).flex_none().child(format!("Update to v{v} failed:")))
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_xs().text_color(theme::text()).child(SharedString::from(msg.clone())))
                .child(small("update-later", "Later", Btn::Ghost).on_click(move |_, _, cx| a.update(cx, |u, cx| u.later(cx))))
                .child(small("update-retry", "Retry", Btn::Primary).on_click(move |_, _, cx| b.update(cx, |u, cx| u.request_install(in_game, cx))))
        }
    };
    Some(row.into_any_element())
}

/// Release notes popover (top-right of the window body), as plain text.
pub fn notes_panel(u: &Entity<Updater>, cx: &App) -> Option<AnyElement> {
    let s = u.read(cx);
    if !s.show_notes || !s.banner_visible() {
        return None;
    }
    let offer = s.offer.as_ref()?;
    let close = u.clone();
    let notes = if offer.notes.trim().is_empty() { "(no release notes)".to_string() } else { offer.notes.clone() };
    let lines = notes.lines().map(|l| {
        let l = l.trim_end();
        if l.is_empty() {
            div().h(px(6.))
        } else {
            div().text_sm().text_color(theme::text()).child(SharedString::from(l.to_string()))
        }
    });
    Some(
        div()
            .absolute()
            .top(px(6.))
            .right(px(12.))
            .w(crate::game::view::tp(420.))
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .rounded_lg()
            .bg(theme::panel())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .occlude()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(div().flex_1().font_weight(FontWeight::BOLD).child(format!("Release notes — v{}", offer.version)))
                    .child(small("update-notes-close", "Close", Btn::Ghost).on_click(move |_, _, cx| close.update(cx, |u, cx| u.toggle_notes(cx)))),
            )
            .child(crate::widgets::scroll_area("update-notes-body", &s.notes_scroll, div().flex().flex_col().max_h(crate::game::view::tp(360.)).children(lines)))
            .into_any_element(),
    )
}

/// Settings "ABOUT" block: version, Check for updates, last result.
pub fn about(cx: &App) -> AnyElement {
    let u = get(cx);
    let checking = u.as_ref().is_some_and(|u| u.read(cx).phase == Phase::Checking);
    let status = u.as_ref().and_then(|u| u.read(cx).manual_status.clone());
    let btn = widgets::button("check-updates", if checking { "Checking…" } else { "Check for updates" }, Btn::Secondary, !checking && u.is_some());
    let btn = match (&u, checking) {
        (Some(u), false) => {
            let u = u.clone();
            btn.on_click(move |_, _, cx| u.update(cx, |u, cx| u.check(true, cx)))
        }
        _ => btn,
    };
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .child(div().text_sm().text_color(theme::text()).child(format!("Version {}", current_version())))
                .child(btn),
        )
        .when_some(status, |d, (tone, text)| d.child(widgets::notice(tone, text)))
        .into_any_element()
}
