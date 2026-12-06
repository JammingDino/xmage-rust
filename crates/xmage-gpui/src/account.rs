//! "Register new user…" and "Forgot password…" dialogs, like the Java client's
//! RegisterUserDialog / ResetPasswordDialog. The server address, profile and
//! proxy come from the connect screen.

use gpui::{div, prelude::*, Context, Entity, EventEmitter, Focusable, SharedString, Window};
use xmage_client_core::{account, ConnectOptions};

use crate::input::{Submitted, TextInput};
use crate::theme;
use crate::widgets::{self, Btn, Tone};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AccountMode {
    Register,
    Forgot,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Register,
    /// Forgot: ask for the e-mail and send a token.
    ForgotEmail,
    /// Forgot: token + new password.
    ForgotReset,
}

pub enum AccountEvent {
    Close,
    /// An account was created, or a password reset: fill these into the connect form.
    Credentials { user: Option<String>, password: String },
}

pub struct AccountDialog {
    base: ConnectOptions,
    step: Step,
    user: Entity<TextInput>,
    email: Entity<TextInput>,
    password: Entity<TextInput>,
    confirm: Entity<TextInput>,
    token: Entity<TextInput>,
    status: Option<(Tone, SharedString)>,
    busy: bool,
}

impl EventEmitter<AccountEvent> for AccountDialog {}

/// Very loose e-mail check; the server does the real one.
pub fn plausible_email(s: &str) -> bool {
    let s = s.trim();
    match s.split_once('@') {
        Some((a, b)) => !a.is_empty() && b.contains('.') && !b.starts_with('.') && !b.ends_with('.') && !s.contains(char::is_whitespace),
        None => false,
    }
}

impl AccountDialog {
    pub fn new(mode: AccountMode, base: ConnectOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let user = cx.new(|cx| TextInput::new(cx, "username", base.user.clone()));
        let email = cx.new(|cx| TextInput::new(cx, "you@example.com", ""));
        let password = cx.new(|cx| TextInput::new(cx, "password", "").masked());
        let confirm = cx.new(|cx| TextInput::new(cx, "repeat password", "").masked());
        let token = cx.new(|cx| TextInput::new(cx, "token from the e-mail", ""));
        for i in [&user, &email, &password, &confirm, &token] {
            cx.subscribe(i, |this, _, _: &Submitted, cx| this.submit(cx)).detach();
        }
        let step = match mode {
            AccountMode::Register => Step::Register,
            AccountMode::Forgot => Step::ForgotEmail,
        };
        let first = if step == Step::Register && !base.user.is_empty() { &email } else if step == Step::Register { &user } else { &email };
        window.focus(&first.focus_handle(cx));
        AccountDialog { base, step, user, email, password, confirm, token, status: None, busy: false }
    }

    fn server(&self) -> String {
        format!("{}:{}", self.base.host, self.base.port)
    }

    fn fail(&mut self, msg: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status = Some((Tone::Error, msg.into()));
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let email = self.email.read(cx).text().trim().to_string();
        let password = self.password.read(cx).text();
        let confirm = self.confirm.read(cx).text();
        let user = self.user.read(cx).text().trim().to_string();
        let token = self.token.read(cx).text().trim().to_string();
        let mut opts = self.base.clone();
        let step = self.step;
        match step {
            Step::Register => {
                if user.is_empty() {
                    return self.fail("Enter a username", cx);
                }
                if !plausible_email(&email) {
                    return self.fail("Enter a valid e-mail address", cx);
                }
                if password.is_empty() {
                    return self.fail("Choose a password", cx);
                }
                if password != confirm {
                    return self.fail("The passwords don't match", cx);
                }
                opts.user = user.clone();
                opts.password = password.clone();
            }
            Step::ForgotEmail => {
                if !plausible_email(&email) {
                    return self.fail("Enter the e-mail address of your account", cx);
                }
            }
            Step::ForgotReset => {
                if token.is_empty() {
                    return self.fail("Paste the token from the e-mail", cx);
                }
                if password.is_empty() {
                    return self.fail("Choose a new password", cx);
                }
                if password != confirm {
                    return self.fail("The passwords don't match", cx);
                }
            }
        }
        self.busy = true;
        self.status = Some((Tone::Info, format!("Contacting {}…", self.server()).into()));
        cx.notify();
        let (em, tok, pw) = (email.clone(), token.clone(), password.clone());
        cx.spawn(async move |this, cx| {
            // Blocking network calls run on the background pool.
            let r = cx
                .background_executor()
                .spawn(async move {
                    match step {
                        Step::Register => account::register(&opts, &em),
                        Step::ForgotEmail => account::send_reset_token(&opts, &em),
                        Step::ForgotReset => account::reset_password(&opts, &em, &tok, &pw),
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match (r, step) {
                    (Err(e), _) => this.status = Some((Tone::Error, format!("{e:#}").into())),
                    (Ok(()), Step::Register) => {
                        this.status = Some((Tone::Good, format!("Account {user} created. Its details have been filled in.").into()));
                        cx.emit(AccountEvent::Credentials { user: Some(user), password });
                    }
                    (Ok(()), Step::ForgotEmail) => {
                        this.step = Step::ForgotReset;
                        this.status = Some((Tone::Good, format!("A token was sent to {email}. Enter it with your new password.").into()));
                    }
                    (Ok(()), Step::ForgotReset) => {
                        this.status = Some((Tone::Good, "Password changed. It has been filled into the connect form.".into()));
                        cx.emit(AccountEvent::Credentials { user: None, password });
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Render for AccountDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, sub, action) = match self.step {
            Step::Register => ("Register new user", format!("Create an account on {}", self.server()), "Register"),
            Step::ForgotEmail => ("Forgot password", format!("Step 1 of 2 — {} e-mails you a reset token", self.server()), "Send token"),
            Step::ForgotReset => ("Forgot password", format!("Step 2 of 2 — set a new password on {}", self.server()), "Change password"),
        };
        let busy = self.busy;
        let mut body = widgets::card().w(crate::game::view::tp(440.)).child(widgets::title(title, sub));
        body = match self.step {
            Step::Register => body
                .child(widgets::field("USERNAME", self.user.clone()))
                .child(widgets::field("E-MAIL", self.email.clone()))
                .child(widgets::field("PASSWORD", self.password.clone()))
                .child(widgets::field("REPEAT PASSWORD", self.confirm.clone())),
            Step::ForgotEmail => body
                .child(widgets::field("E-MAIL", self.email.clone()))
                .child(div().text_xs().text_color(theme::muted()).child("Already have a token? ").child(
                    div()
                        .id("have-token")
                        .text_color(theme::accent())
                        .cursor_pointer()
                        .child("Enter it")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.step = Step::ForgotReset;
                            this.status = None;
                            cx.notify();
                        })),
                )),
            Step::ForgotReset => body
                .child(widgets::field("E-MAIL", self.email.clone()))
                .child(widgets::field("TOKEN", self.token.clone()))
                .child(widgets::field("NEW PASSWORD", self.password.clone()))
                .child(widgets::field("REPEAT PASSWORD", self.confirm.clone())),
        };
        body.when_some(self.status.clone(), |d, (tone, text)| d.child(widgets::notice(tone, text))).child(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .gap_2()
                .child(widgets::button("account-close", "Close", Btn::Secondary, true).on_click(cx.listener(|_, _, _, cx| cx.emit(AccountEvent::Close))))
                .child(
                    widgets::button("account-go", if busy { "Working…" } else { action }, Btn::Primary, !busy)
                        .when(!busy, |b| b.on_click(cx.listener(|this, _, _, cx| this.submit(cx)))),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn email_check() {
        assert!(super::plausible_email("a@b.co"));
        assert!(!super::plausible_email("a@b"));
        assert!(!super::plausible_email("@b.co"));
        assert!(!super::plausible_email("a b@c.de"));
    }
}
