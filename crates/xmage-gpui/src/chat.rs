//! Chat panel for the main room, plus the outgoing-message plugin seam.

use std::sync::Arc;

use gpui::{div, prelude::*, px, Context, Entity, EventEmitter, FontWeight, ScrollHandle, Window};

use crate::input::{Submitted, TextInput};
use crate::model::{ChatLine, ClientPlugins, LineKind};
use crate::settings::{self, ChatSettings};
use crate::theme;

/// What to do with a line the user typed.
#[derive(Debug, PartialEq)]
pub enum Outgoing {
    /// Send this text to the server.
    Send(String),
    /// A client plugin handled a `/command`: show these replies locally, send nothing.
    Local(Vec<String>),
}

/// Plugin hook point for outgoing chat. A line starting with '/' is offered to
/// the client plugins first; if any of them reply, it stays local.
pub fn outgoing_chat(plugins: &ClientPlugins, chat_id: &str, user: &str, text: &str) -> Outgoing {
    if text.starts_with('/') {
        if let Some(host) = &plugins.host {
            let ev = xmage_plugin_api::ChatEvent { chat_id: chat_id.to_string(), user: user.to_string(), text: text.to_string() };
            let replies = host.on_chat(&ev);
            if !replies.is_empty() {
                return Outgoing::Local(replies);
            }
        }
    }
    Outgoing::Send(text.to_string())
}

/// `/ignore name`, `/unignore name`, `/ignorelist` (and bare `/ignore`), handled
/// on the client against the per-server ignore list. `None` if `text` is not one
/// of them; otherwise the lines to show and whether the list changed.
pub fn ignore_command(text: &str, server: &str, chat: &mut ChatSettings) -> Option<(Vec<String>, bool)> {
    let mut parts = text.trim().splitn(2, char::is_whitespace);
    let cmd = parts.next()?.to_ascii_lowercase();
    let arg = parts.next().map(str::trim).unwrap_or("");
    let list = |chat: &ChatSettings| {
        let l = chat.ignored(server);
        if l.is_empty() {
            format!("Your ignore list for {server} is empty.")
        } else {
            format!("Ignoring on {server} ({}): {}", l.len(), l.join(", "))
        }
    };
    match (cmd.as_str(), arg) {
        ("/ignorelist", _) | ("/ignore", "") => Some((vec![list(chat)], false)),
        ("/ignore", name) => {
            if chat.add_ignore(server, name) {
                Some((vec![format!("Ignoring {name}. Their chat is hidden; /unignore {name} to undo.")], true))
            } else {
                Some((vec![format!("{name} is already ignored.")], false))
            }
        }
        ("/unignore", "") => Some((vec!["Usage: /unignore <name>".into()], false)),
        ("/unignore", name) => {
            if chat.remove_ignore(server, name) {
                Some((vec![format!("No longer ignoring {name}.")], true))
            } else {
                Some((vec![format!("{name} is not on your ignore list.")], false))
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::ignore_command;
    use crate::settings::ChatSettings;

    #[test]
    fn ignore_commands() {
        let mut c = ChatSettings::default();
        let s = "h:1";
        assert_eq!(ignore_command("hello", s, &mut c), None);
        assert_eq!(ignore_command("/hello", s, &mut c), None);
        assert!(ignore_command("/ignore Bob", s, &mut c).unwrap().1);
        assert!(!ignore_command("/ignore bob", s, &mut c).unwrap().1);
        assert!(ignore_command("/ignorelist", s, &mut c).unwrap().0[0].contains("Bob"));
        assert!(ignore_command("/IGNORE", s, &mut c).unwrap().0[0].contains("Bob"));
        assert!(ignore_command("/unignore  bob ", s, &mut c).unwrap().1);
        assert!(!ignore_command("/unignore bob", s, &mut c).unwrap().1);
        assert!(ignore_command("/ignorelist", s, &mut c).unwrap().0[0].contains("empty"));
    }
}

/// The user asked to send a line.
pub struct SendChat(pub String);

pub struct ChatPanel {
    lines: Arc<Vec<ChatLine>>,
    input: Entity<TextInput>,
    scroll: ScrollHandle,
    stick_to_bottom: bool,
}

impl EventEmitter<SendChat> for ChatPanel {}

impl ChatPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self::with_placeholder("Message the lobby…", cx)
    }

    pub fn with_placeholder(placeholder: &str, cx: &mut Context<Self>) -> Self {
        let placeholder = placeholder.to_string();
        let input = cx.new(|cx| TextInput::new(cx, placeholder, ""));
        cx.subscribe(&input, |this, _, _: &Submitted, cx| this.send(cx)).detach();
        ChatPanel { lines: Arc::new(Vec::new()), input, scroll: ScrollHandle::new(), stick_to_bottom: true }
    }

    pub fn input(&self) -> &Entity<TextInput> {
        &self.input
    }

    pub fn set_lines(&mut self, lines: Vec<ChatLine>, cx: &mut Context<Self>) {
        self.lines = Arc::new(lines);
        if self.stick_to_bottom {
            self.scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text();
        if text.trim().is_empty() {
            return;
        }
        self.input.update(cx, |i, cx| i.clear(cx));
        self.stick_to_bottom = true;
        cx.emit(SendChat(text));
    }

    fn line(line: &ChatLine, timestamps: bool) -> impl IntoElement {
        let row = div().flex().flex_row().gap_2().px_3().py(px(3.)).text_sm().when(timestamps, |d| {
            d.child(div().flex_none().w(px(40.)).text_color(theme::faint()).text_xs().pt(px(2.)).child(line.time.clone()))
        });
        match (&line.user, line.kind) {
            (Some(user), kind) => {
                let text_colour = if kind == LineKind::Whisper { theme::whisper() } else { theme::text() };
                row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .gap_x_2()
                                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::user_colour(user)).child(user.clone()))
                                .child(div().text_color(text_colour).child(line.text.clone())),
                        ),
                )
            }
            (None, kind) => {
                let colour = match kind {
                    LineKind::Local => theme::warn(),
                    LineKind::Plugin => theme::whisper(),
                    _ => theme::muted(),
                };
                row.child(div().flex_1().min_w_0().italic().text_color(colour).child(line.text.clone()))
            }
        }
    }
}

impl Render for ChatPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Keep following new lines only while the view is at (or near) the bottom.
        let offset = self.scroll.offset().y;
        let max = self.scroll.max_offset().height;
        self.stick_to_bottom = max <= px(0.) || -offset >= max - px(24.);
        let timestamps = settings::shared().get().chat.timestamps;

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel())
            .child(
                div()
                    .id("chat-log")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .py_1()
                    .children(self.lines.iter().map(|l| Self::line(l, timestamps))),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .p_2()
                    .border_t_1()
                    .border_color(theme::border())
                    .child(div().flex_1().child(self.input.clone()))
                    .child(
                        div()
                            .id("chat-send")
                            .px_4()
                            .py_2()
                            .rounded_md()
                            .bg(theme::accent())
                            .hover(|s| s.bg(theme::accent_hover()))
                            .text_color(theme::on_accent())
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .child("Send")
                            .on_click(cx.listener(|this, _, _, cx| this.send(cx))),
                    ),
            )
    }
}
