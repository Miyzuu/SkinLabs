#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod mod_page;
mod session_end;
mod setup;
mod single_instance;
mod tray;
mod win32;
mod window;

use magnolia::log;
use std::path::PathBuf;

fn main() {
    // Started by the version it replaces: that one is still closing.
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("--after") {
        args.next().and_then(|id| id.parse().ok()).into_iter().for_each(win32::wait_for);
    }
    if setup::run() {
        return;
    }
    if !single_instance::claim_single_instance() {
        return;
    }
    let state_dir = magnolia::state_dir();
    let adopted = magnolia::user_state_dir().map(|theirs| magnolia::ui::adopt_magnolia(&theirs, &state_dir));
    log::open(&state_dir);
    match adopted {
        Some(Ok(true)) => log::info("the library of Magnolia was copied"),
        Some(Err(e)) => log::error(format!("the library of Magnolia could not be copied: {e:#}")),
        _ => {}
    }
    log_crashes(log::path(&state_dir));
    setup::note_version();
    let webview = wry::webview_version().unwrap_or_else(|e| format!("not found ({e})"));
    log::info(format!(
        "SkinLabs {} started, engine Magnolia {}, WebView2 {webview}",
        magnolia::ui::VERSION,
        env!("CARGO_PKG_VERSION")
    ));
    let app = magnolia::ui::start(&state_dir).expect("failed to start the local server");
    window::run(app)
}

/// Write every crash into the log. One that ends the app is said, too: its window would just be gone.
fn log_crashes(log_path: PathBuf) {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |crash| {
        log::error(crash);
        default(crash);
        if std::thread::current().name() == Some("main") {
            let path = log_path.to_string_lossy();
            win32::message_box(&format!("O SkinLabs precisa fechar.\n\n{crash}\n\nO registro está em {path}"));
        }
    }));
}
