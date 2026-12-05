//! XMage desktop client on GPUI.
//!
//! `xmage-gpui [--no-auto-connect] [--settings TAB] [--lobby ACTION]...` opens the window
//! (`ACTION`: new-table, demo-table, demo-game, watch-first, all-tables — run once the lobby opens);
//! `xmage-gpui --headless-test HOST PORT USER` runs the settings and lobby model
//! against a server without any window and exits.

mod account;
mod app;
mod chat;
mod flags;
mod game;
mod headless;
mod input;
mod lobby;
mod login;
mod model;
mod settings;
mod settings_view;
mod table_dialogs;
mod table_model;
mod theme;
mod titlebar;
mod waiting;
mod widgets;

use gpui::{px, size, App, AppContext, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--headless-test") {
        let [host, port, user] = [1, 2, 3].map(|i| args.get(i).cloned().unwrap_or_default());
        if host.is_empty() || port.is_empty() || user.is_empty() {
            eprintln!("usage: xmage-gpui --headless-test HOST PORT USER [--watch]");
            std::process::exit(2);
        }
        let watch_only = args.iter().skip(4).any(|a| a == "--watch");
        match headless::run(&host, &port, &user, watch_only) {
            Ok(()) => std::process::exit(0),
            Err(e) => {
                println!("GPUI-TEST fail: {e:#}");
                std::process::exit(1);
            }
        }
    }
    let mut startup = app::Startup { auto_connect: true, settings_tab: None, lobby_actions: Vec::new() };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--no-auto-connect" => startup.auto_connect = false,
            "--settings" => match it.next().and_then(|t| settings_view::Tab::parse(t)) {
                Some(t) => startup.settings_tab = Some(t),
                None => {
                    eprintln!("--settings needs one of: profile, network, appearance, chat, game");
                    std::process::exit(2);
                }
            },
            "--lobby" => match it.next().and_then(|a| lobby::StartupAction::parse(a)) {
                Some(a) => startup.lobby_actions.push(a),
                None => {
                    eprintln!("--lobby needs one of: new-table, demo-table, demo-game, watch-first, all-tables");
                    std::process::exit(2);
                }
            },
            other => {
                eprintln!("unknown argument {other:?}\nusage: xmage-gpui [--no-auto-connect] [--settings TAB] [--lobby ACTION]... | --headless-test HOST PORT USER");
                std::process::exit(2);
            }
        }
    }
    // Load client plugins and settings off the UI thread; first use waits if needed.
    std::thread::spawn(model::plugins);
    std::thread::spawn(settings::shared);
    run_window(startup);
}

fn run_window(startup: app::Startup) {
    Application::new().run(|cx: &mut App| {
        input::bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(1240.), px(800.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // We draw our own themed title bar (titlebar.rs).
                titlebar: Some(TitlebarOptions { title: Some("XMage".into()), appears_transparent: true, ..Default::default() }),
                window_min_size: Some(size(px(900.), px(560.))),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| app::XMageApp::new(startup, window, cx)),
        )
        .expect("open window");
        cx.on_window_closed(|cx| cx.quit()).detach();
        cx.activate(true);
    });
}
