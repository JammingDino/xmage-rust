// Release builds are GUI-subsystem (no console window); `attach_parent_console`
// brings printing back when started from a terminal.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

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
mod sound;
mod table_dialogs;
mod table_model;
mod theme;
mod titlebar;
mod update;
mod waiting;
mod widgets;

use gpui::{px, size, App, AppContext, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions};

fn main() {
    attach_parent_console();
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
    let mut startup = app::Startup {
        auto_connect: true,
        settings_tab: None,
        lobby_actions: Vec::new(),
        fake_update: std::env::var("XMAGE_FAKE_UPDATE").is_ok_and(|v| v == "1"),
    };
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
            "--fake-update" => startup.fake_update = true,
            other => {
                eprintln!("unknown argument {other:?}\nusage: xmage-gpui [--no-auto-connect] [--settings TAB] [--lobby ACTION]... [--fake-update] | --headless-test HOST PORT USER");
                std::process::exit(2);
            }
        }
    }
    // Load client plugins and settings off the UI thread; first use waits if needed.
    std::thread::spawn(model::plugins);
    std::thread::spawn(settings::shared);
    // Remove the exe a previous self-update left behind.
    xmage_update::cleanup_old();
    run_window(startup);
}

/// A GUI-subsystem exe has no console. When started from a terminal with
/// stdout/stderr not redirected, attach to the parent's console so CLI modes
/// (`--headless-test`, usage errors) still print there. Redirected or piped
/// handles are inherited as-is and left alone.
#[cfg(windows)]
fn attach_parent_console() {
    use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
    use windows_sys::Win32::System::Console::{AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};

    fn missing(h: HANDLE) -> bool {
        h.is_null() || h == INVALID_HANDLE_VALUE
    }
    // SAFETY: plain Win32 calls on handles we own; no Rust state involved yet.
    unsafe {
        let (out, err) = (GetStdHandle(STD_OUTPUT_HANDLE), GetStdHandle(STD_ERROR_HANDLE));
        if !missing(out) && !missing(err) {
            return; // both redirected (pipe/file) or a console exe already
        }
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return; // started from Explorer: nowhere to print, stay silent
        }
        // Re-point only the handles that were missing at the console, keeping
        // a redirected one (e.g. `2> err.txt`) intact.
        let name: Vec<u16> = "CONOUT$\0".encode_utf16().collect();
        let con = CreateFileW(name.as_ptr(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut());
        if missing(con) {
            return;
        }
        if missing(out) {
            SetStdHandle(STD_OUTPUT_HANDLE, con);
        }
        if missing(err) {
            SetStdHandle(STD_ERROR_HANDLE, con);
        }
    }
}

#[cfg(not(windows))]
fn attach_parent_console() {}

fn run_window(startup: app::Startup) {
    Application::new().run(|cx: &mut App| {
        input::bind_keys(cx);
        // Screenshot hook: `GPUI_WINDOW_SIZE=1920x1080`.
        let (w, h) = std::env::var("GPUI_WINDOW_SIZE")
            .ok()
            .and_then(|s| s.split_once('x').and_then(|(w, h)| Some((w.trim().parse().ok()?, h.trim().parse().ok()?))))
            .unwrap_or((1240., 800.));
        let bounds = Bounds::centered(None, size(px(w), px(h)), cx);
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
