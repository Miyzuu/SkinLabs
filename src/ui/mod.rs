//! What the window shows and what a click in it does: a small HTTP server on 127.0.0.1 that serves the page
//! (`page/`) and answers its requests.
//!
//! - [`http`] reads requests and writes answers, [`routes`] says what each of them does;
//! - [`state`] is what the app knows while it runs, [`startup`] loads it, [`view`] is what the page gets of it;
//! - [`library`], [`preview`] and [`settings`]: the user's mods, their pictures, the user's choices;
//! - [`jobs`] run in the background: [`sync`] brings the game to the mods that are turned on, [`containers`]
//!   checks the container catalog; [`checks`] looks which mods can be installed; [`last_match`] tells the log
//!   how League fared with them; [`repair`] reports changes made by the Riot client;
//!   [`close`] stops the patcher before the app closes;
//! - [`update`] finds and installs new versions of Magnolia, after a look at their [`signature`];
//! - [`messages`] and [`notes`] put technical errors and warnings into plain words.

mod checks;
mod client;
mod close;
mod cloud;
mod containers;
mod dialogs;
mod http;
pub mod installation;
mod integrity;
mod jobs;
mod last_match;
mod library;
mod messages;
mod notes;
mod pengu;
mod preview;
mod reference;
mod repair;
mod reports;
mod routes;
mod settings;
mod sources;
mod startup;
mod state;
mod sync;
mod update;
mod view;

#[cfg(test)]
mod tests;

pub use client::adopt_magnolia;
pub use client::VERSION;
pub use close::Stopped;
pub use dialogs::pick_folder;
pub use pengu::leave_client;
pub use sources::{downloads_dir, is_mod_page};

use anyhow::{Context, Result};
use state::SharedApp;
use std::net::TcpListener;
use std::path::Path;
use std::sync::Arc;
use std::thread;

/// The running app, for the window around its page.
#[derive(Clone)]
pub struct App {
    shared: Arc<SharedApp>,
    consent: Arc<routes::Consent>,
    /// The address of its page.
    pub url: String,
}

impl App {
    pub fn accepted(&self) -> bool {
        self.consent.accepted()
    }

    /// Whether the patcher has to stop before the app closes.
    pub fn has_to_stop(&self) -> bool {
        close::has_to_stop(&self.shared)
    }

    /// Stop the patcher, after the job under way and the match being played, for as long as `wait` says to
    /// go on waiting for them.
    pub fn stop(&self, wait: impl Fn() -> bool) -> Stopped {
        close::stop(&self.shared, wait)
    }

    /// The version that is out and newer than this one. Not during a match: the user is not to be disturbed then.
    pub fn new_version(&self) -> Option<String> {
        let version = self.shared.update.lock().unwrap().as_ref()?.version.clone();
        (!crate::apply::state::is_league_running()).then_some(version)
    }

    /// The very last thing before the process ends: run the setup of a new version, if the user asked for it.
    pub fn run_setup(&self) {
        update::run_setup(&self.shared);
    }
}

/// Start the server in the background.
pub fn start(state_dir: &Path) -> Result<App> {
    let app = Arc::new(startup::open(state_dir)?);
    startup::adopt_applied_mods(&app);
    integrity::check(&app);
    let stopping = close::stop_what_was_left(&app);
    // In the background: check the container catalog again if the game changed, then look at the mods of
    // the library so that turning one on is quick.
    let checked = app.clone();
    thread::spawn(move || {
        if !stopping {
            last_match::note_last_match(&checked);
        }
        containers::check_catalog(checked)
    });
    let updated = app.clone();
    thread::spawn(move || update::watch(&updated));

    let listener = TcpListener::bind(("127.0.0.1", 0)).context("failed to open a local port")?;
    let url = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
    let shared = app.clone();
    let consent = Arc::new(routes::Consent::new(&app, &url));
    let gate = consent.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let app = app.clone();
            let consent = gate.clone();
            thread::spawn(move || http::serve(&stream, &app.token, |request| routes::answer(&app, request, &consent)));
        }
    });
    Ok(App { shared, consent, url })
}
