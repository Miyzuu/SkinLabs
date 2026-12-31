//! Background jobs, one at a time: bringing the game to the mods that are turned on, and back to stock.

use super::last_match::note_last_match;
use super::messages::{Problem, LEAGUE_RUNS};
use super::state::SharedApp;
use super::sync::{reconcile_once, Report};
use crate::apply::state::{is_league_running, load_state, read_active_mods, restore_all};
use crate::log;
use anyhow::{bail, Result};
use serde::Serialize;
use std::path::Path;
use std::sync::Arc;
use std::thread;

#[derive(Debug, Clone, Default, Serialize)]
pub(super) struct JobStatus {
    pub(super) running: bool,
    pub(super) step: String,
    /// What went wrong in the last job.
    pub(super) problems: Vec<Problem>,
    /// What the last sync decided by itself (a mod turned off for a newer one).
    pub(super) notices: Vec<String>,
    pub(super) last_ok: Option<String>,
    /// Non-fatal notes from the last sync or restore (collision conditions, skipped restores, ...).
    pub(super) warnings: Vec<String>,
}

impl JobStatus {
    /// A new job starts: what the last one said is over.
    pub(super) fn begin(&mut self, step: &str) {
        *self = JobStatus { running: true, step: step.to_string(), ..JobStatus::default() };
    }

    /// The job is over, with what it has to say.
    pub(super) fn end(&mut self) {
        self.running = false;
        self.step.clear();
        self.last_ok.iter().chain(&self.notices).for_each(log::info);
        log_some(&self.warnings);
        self.problems.iter().for_each(log::error);
    }

    fn finish_restore(&mut self, result: Result<(bool, Vec<String>)>, notices: Vec<String>) {
        match result {
            Ok((_, warnings)) if !warnings.is_empty() => {
                self.warnings.push("Restauração incompleta. Repare o LoL no Riot Client antes de jogar.".into());
                self.warnings.extend(warnings);
            }
            Ok((true, _)) => {
                self.last_ok = Some("Patcher stopped — recorded changes restored.".into());
                self.notices = notices;
            }
            Ok((false, _)) => {
                self.last_ok = Some("Patcher stopped — no pending restoration records.".into());
            }
            Err(e) => self.problems.push(Problem::new(
                "Restauração não confirmada. Feche o jogo e tente novamente. Se o erro persistir, repare o LoL no Riot Client.",
                &e,
            )),
        }
        self.end();
    }
}

/// No pending state alone is not evidence that game files were restored.
fn restore_checked(dir: &Path) -> Result<(bool, Vec<String>)> {
    let recorded = load_state(dir)?.is_some_and(|s| !s.patched_slots.is_empty() || !s.replaced_wads.is_empty());
    let warnings = restore_all(dir)?;
    if warnings.is_empty() && (load_state(dir)?.is_some() || super::integrity::quarantined(dir)) {
        bail!("Ainda há alterações registradas para restaurar.");
    }
    Ok((recorded, warnings))
}

/// Write the first of `warnings` into the log: there can be one for every container.
pub(super) fn log_some(warnings: &[String]) {
    const MOST: usize = 3;
    warnings.iter().take(MOST).for_each(log::warn);
    if warnings.len() > MOST {
        log::warn(format!("… and {} more", warnings.len() - MOST));
    }
}

/// Run `work` in the background as the job the caller marked as running; `work` ends it. A sync asked for
/// while it ran starts afterwards. Should `work` panic, the job ends with an error: nothing could be
/// started or stopped any more otherwise.
pub(super) fn run_job(app: Arc<SharedApp>, work: impl FnOnce(&Arc<SharedApp>) + Send + 'static) {
    thread::spawn(move || {
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&app))).is_err() {
            let mut job = app.job.lock().unwrap_or_else(|p| p.into_inner());
            job.problems =
                vec![Problem::plain("Something went wrong inside Magnolia. Stop the patcher to get stock files back.")];
            job.end();
        }
        if *app.sync_pending.lock().unwrap() && *app.patcher_active.lock().unwrap() {
            trigger_reconcile(app.clone());
        }
    });
}

/// Trigger a fast, serialized reconciliation pass so live League files match enabled mods.
/// If a reconciliation is already running, marks `sync_pending = true` so rapid toggles
/// are coalesced and never dropped or raced!
pub(super) fn trigger_reconcile(app: Arc<SharedApp>) {
    if super::client::stopped(&app) {
        return;
    }
    *app.sync_pending.lock().unwrap() = true;
    {
        let mut job = app.job.lock().unwrap();
        if job.running {
            return;
        }
        job.begin("Syncing…");
    }

    run_job(app, |app| {
        note_last_match(app);
        // What earlier passes of this job had to say: still to be shown when a later one succeeds.
        let mut said = Report::default();
        loop {
            {
                let mut job = app.job.lock().unwrap();
                *app.sync_pending.lock().unwrap() = false;
                if !*app.patcher_active.lock().unwrap() {
                    // Patcher was stopped while queued — stop reconciling
                    job.end();
                    return;
                }
            }

            // Short debounce so rapid multi-toggles coalesce into a single instant pass!
            thread::sleep(std::time::Duration::from_millis(90));
            *app.sync_pending.lock().unwrap() = false;

            said.warnings.clear();
            let res = reconcile_once(app, &mut said);
            let nothing_there = res.is_err() && read_active_mods(&app.state_dir).is_empty();

            // Asked for again while it ran: another pass. Read while holding the job: a request made
            // later finds no job running and starts its own.
            let mut job = app.job.lock().unwrap();
            let again = *app.sync_pending.lock().unwrap();
            match res {
                Ok(_) if again => continue,
                Ok(msg) => job.last_ok = Some(msg),
                Err(e) => {
                    let p = Problem::stopped(&e);
                    if !said.problems.contains(&p) {
                        said.problems.push(p);
                    }
                }
            }
            if again {
                continue;
            }
            // Nothing could be started: the patcher is not on.
            if nothing_there {
                *app.patcher_active.lock().unwrap() = false;
            }
            job.problems = said.problems;
            job.notices = said.notices;
            job.warnings = said.warnings;
            job.end();
            return;
        }
    });
}

pub(super) fn spawn_apply_job(app: Arc<SharedApp>) -> Result<()> {
    start_mods(app, false)
}

pub(super) fn start_mods(app: Arc<SharedApp>, manual: bool) -> Result<()> {
    super::integrity::check(&app);
    super::integrity::ensure_applicable(&app)?;
    anyhow::ensure!(app.allow_game_writes, "Aplicação desativada por segurança.");
    if is_league_running() {
        bail!(LEAGUE_RUNS);
    }
    {
        let job = app.job.lock().unwrap();
        if manual {
            anyhow::ensure!(!job.running, "Magnolia is still busy. Try again in a moment.");
            return super::client::resume(&app);
        }
        anyhow::ensure!(!super::client::stopped(&app), "Mods pausados.");
        *app.patcher_active.lock().unwrap() = true;
    }
    trigger_reconcile(app);
    Ok(())
}

pub(super) fn spawn_restore_job(app: Arc<SharedApp>) -> Result<()> {
    spawn_restore_job_saying(app, Vec::new())
}

pub(super) fn pause_after_failed_restore(app: &SharedApp) {
    if let Err(err) = super::client::pause(app) {
        log::error(format!("Não foi possível salvar a pausa: {err:#}"));
        super::integrity::lock(app);
    }
}

/// [`spawn_restore_job`], with something to tell the user once the files are back.
pub(super) fn spawn_restore_job_saying(app: Arc<SharedApp>, notices: Vec<String>) -> Result<()> {
    restore_mods(app, notices, false)
}

pub(super) fn restore_mods(app: Arc<SharedApp>, notices: Vec<String>, manual: bool) -> Result<()> {
    if is_league_running() {
        bail!(LEAGUE_RUNS);
    }
    restore_when_idle(app, notices, manual, is_league_running)
}

pub(super) fn restore_when_idle(
    app: Arc<SharedApp>,
    notices: Vec<String>,
    manual: bool,
    playing: impl Fn() -> bool + Send + 'static,
) -> Result<()> {
    {
        let mut job = app.job.lock().unwrap();
        // Refused: the patcher stays on, as its mods stay in the game.
        if job.running {
            bail!("Magnolia is still busy. Try again in a moment.");
        }
        if manual {
            super::client::pause(&app)?;
        }
        *app.patcher_active.lock().unwrap() = false;
        *app.sync_pending.lock().unwrap() = false;
        job.begin("Restoring stock files…");
    }

    run_job(app, move |app| {
        // Recovery can begin before the match watcher is started, even without consent.
        if playing() {
            super::last_match::confirm_match(app, std::time::SystemTime::now());
            app.job.lock().unwrap().step = "Aguardando o fim da partida para restaurar os arquivos…".into();
            while playing() {
                super::reports::hold_game();
                thread::sleep(std::time::Duration::from_millis(500));
            }
            super::last_match::game_ended(app);
            app.job.lock().unwrap().step = "Restoring stock files…".into();
        }
        note_last_match(app);
        let files = app.files_alone();
        // Automated recovery runs once. Manual and match-end callers manage their own retries.
        let mut restored = restore_checked(&app.state_dir);
        if !notices.is_empty() {
            for _ in 1..super::close::TRIES {
                if restored.is_ok() {
                    break;
                }
                thread::sleep(std::time::Duration::from_secs(1));
                if is_league_running() {
                    break;
                }
                restored = restore_checked(&app.state_dir);
            }
        }
        if matches!(&restored, Ok((_, warnings)) if warnings.is_empty()) {
            *app.missing.lock().unwrap() = None;
            *app.patch_notice.lock().unwrap() = None;
            app.clear_mod_notes();
        } else {
            pause_after_failed_restore(app);
        }
        drop(files);
        app.job.lock().unwrap().finish_restore(restored, notices);
    });
    Ok(())
}

#[cfg(test)]
mod confirmation_tests;
