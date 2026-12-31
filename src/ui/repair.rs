//! Read-only watcher. A Riot repair never triggers another application.
use super::state::SharedApp;
use crate::apply::state::{changed_files, lost_files};
use crate::log;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime};

const LOOK_EVERY: Duration = Duration::from_secs(2);

/// Why mods that are turned on are not in the game, although the patcher is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Missing {
    /// The Riot client put stock files back.
    TakenOut,
    /// A match started before they were written.
    MatchStarted,
}

impl Missing {
    /// What the page says about it, during a match (`playing`) or not.
    pub(super) fn said(self, playing: bool) -> &'static str {
        match self {
            _ if playing => "Alguns mods não foram aplicados nesta partida.",
            Missing::TakenOut => "Os arquivos mudaram. O SkinLabs não reaplica mods após um reparo.",
            Missing::MatchStarted => "A partida começou antes da aplicação. Aguarde a próxima seleção de campeões.",
        }
    }
}

/// Size and time of the last change of a file, if it is there.
type Stamp = Option<(u64, SystemTime)>;

#[derive(Default)]
pub(super) struct Watcher {
    /// The files the mods changed, as they were when they were last read.
    seen: Vec<(PathBuf, Stamp)>,
}

/// Look after the mods for as long as the app runs.
pub(super) fn watch(app: &Arc<SharedApp>) {
    let mut watcher = Watcher::default();
    loop {
        thread::sleep(LOOK_EVERY);
        watcher.look(app);
    }
}

impl Watcher {
    pub(super) fn look(&mut self, app: &Arc<SharedApp>) {
        // One after the other: a job takes them in the other order.
        let busy = || {
            let on = *app.patcher_active.lock().unwrap();
            !on || app.job.lock().unwrap().running
        };
        if busy() {
            return;
        }
        // Read only when something wrote to them.
        let files: Vec<(PathBuf, Stamp)> = changed_files(&app.state_dir).into_iter().map(with_stamp).collect();
        if files != self.seen {
            let lost = lost_files(&app.state_dir);
            // A job that started meanwhile writes the files that were just read.
            if busy() {
                return;
            }
            self.seen = files;
            let mut missing = app.missing.lock().unwrap();
            if lost > 0 {
                if *missing != Some(Missing::TakenOut) {
                    log::warn(format!("the Riot client put original files back: {lost} without what the mods wrote"));
                }
                *missing = Some(Missing::TakenOut);
            } else if *missing == Some(Missing::TakenOut) {
                *missing = None;
            }
        }
    }
}

fn with_stamp(file: PathBuf) -> (PathBuf, Stamp) {
    let stamp = fs::metadata(&file).and_then(|m| Ok((m.len(), m.modified()?))).ok();
    (file, stamp)
}
