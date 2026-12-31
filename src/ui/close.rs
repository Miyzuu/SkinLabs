//! Always recover outstanding changes at startup, match end and shutdown.

use super::jobs::{restore_when_idle, spawn_restore_job};
use super::state::SharedApp;
use crate::apply::state::{is_league_running, load_state};
use crate::log;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

/// How often the files are tried to be put back: League lets go of them a moment after a match.
pub(super) const TRIES: usize = 3;

/// What became of the patcher that was to stop before the app closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    /// League has its own files.
    Yes,
    /// Mods are still in the game: the page says why.
    Failed,
    /// Nobody waited for it any more. Nothing was changed.
    Cancelled,
}

/// Whether the patcher has to stop before the app closes.
pub(super) fn has_to_stop(app: &SharedApp) -> bool {
    if app.job.lock().unwrap().running {
        return true;
    }
    *app.patcher_active.lock().unwrap() || !matches!(load_state(&app.state_dir), Ok(None))
}

/// Stop the patcher, after the job under way and the match being played, for as long as `wait` says to go
/// on waiting for them.
pub(super) fn stop(app: &Arc<SharedApp>, wait: impl Fn() -> bool) -> Stopped {
    restore_while(app, wait, has_to_stop)
}

/// Match end and app exit share retries.
pub(super) fn restore_while(app: &Arc<SharedApp>, wait: impl Fn() -> bool, needed: fn(&SharedApp) -> bool) -> Stopped {
    let mut tries = 0;
    loop {
        if !wait() {
            return Stopped::Cancelled;
        }
        if app.job.lock().unwrap().running {
            thread::sleep(Duration::from_millis(20));
        } else if !needed(app) {
            return Stopped::Yes;
        } else if tries == TRIES {
            return Stopped::Failed;
        } else if is_league_running() {
            super::reports::hold_game();
            thread::sleep(Duration::from_millis(500));
        } else {
            if tries > 0 {
                thread::sleep(Duration::from_secs(1));
            }
            super::last_match::game_ended(app);
            // Refused when a job or a match started just now: once more, then.
            if spawn_restore_job(app.clone()).is_ok() {
                tries += 1;
            }
        }
    }
}

/// A previous session may have been interrupted before it could stop the patcher.
/// Reserve the restoration job before consent, startup sync or the match watcher can run.
pub(super) fn stop_what_was_left(app: &Arc<SharedApp>) -> bool {
    recover_previous_session(app, is_league_running)
}

pub(super) fn recover_previous_session(app: &Arc<SharedApp>, playing: impl Fn() -> bool + Send + 'static) -> bool {
    // An unreadable record needs an explicit error, not an automatic application.
    if matches!(load_state(&app.state_dir), Ok(None)) {
        return false;
    }
    if let Err(e) = super::client::pause(app) {
        log::error(format!("Não foi possível manter a pausa durante a recuperação: {e:#}"));
        super::integrity::lock(app);
    }
    log::info("Recovering game files left by the previous session");
    let said = "Alterações registradas na sessão anterior restauradas. Os mods continuam pausados.";
    if let Err(e) = restore_when_idle(app.clone(), vec![said.to_string()], false, playing) {
        log::error(format!("Não foi possível iniciar a recuperação: {e:#}"));
    }
    true
}
