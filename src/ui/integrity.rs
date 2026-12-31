//! A user pause can be resumed. An integrity incident cannot be dismissed by resuming mods.

use super::state::SharedApp;
use crate::apply::state::{is_league_running, set_aside_after_repair};
use crate::{files::write_atomic, log};
use anyhow::{ensure, Context};
use std::sync::atomic::Ordering;

pub(super) const MESSAGE: &str =
    "Aplicação bloqueada por erro de integridade. Repare o LoL no Riot Client antes de jogar.";
const MARKER: &str = "integrity.lock";
/// Written when the user says League was repaired: the matches before it no longer count.
const REPAIRED: &str = "repaired.txt";

// A pending restoration can be retried. Never turn this into a permanent corruption alert.
pub(super) fn quarantined(dir: &std::path::Path) -> bool {
    dir.join("quarantine.json").try_exists().unwrap_or(true)
}

pub(super) fn ensure_applicable(app: &SharedApp) -> anyhow::Result<()> {
    anyhow::ensure!(!locked(app), MESSAGE);
    anyhow::ensure!(
        !quarantined(&app.state_dir),
        "Há arquivos em quarentena. Conclua a restauração antes de continuar."
    );
    Ok(())
}

pub(super) fn locked(app: &SharedApp) -> bool {
    // A failure to read the marker must not be interpreted as permission to write.
    app.client.integrity_locked.load(Ordering::Acquire) || app.state_dir.join(MARKER).try_exists().unwrap_or(true)
}

pub(super) fn lock(app: &SharedApp) {
    // Block queued work even if the state folder is unavailable or the disk is full.
    if app.client.integrity_locked.swap(true, Ordering::AcqRel) {
        return;
    }
    log::error(MESSAGE);
    if let Err(e) = write_atomic(&app.state_dir.join(MARKER), MESSAGE.as_bytes()) {
        log::error(format!("Não foi possível salvar o bloqueio de integridade. {e:#}"));
    }
}

/// When the user last said that League was repaired.
pub(super) fn repaired_at(app: &SharedApp) -> Option<std::time::SystemTime> {
    std::fs::metadata(app.state_dir.join(REPAIRED)).and_then(|m| m.modified()).ok()
}

/// The user repaired League in the Riot Client: lift the lock and the quarantine. The mods stay paused.
pub(super) fn repaired(app: &SharedApp) -> anyhow::Result<()> {
    ensure!(!is_league_running(), super::messages::LEAGUE_RUNS);
    let _files = app.files_alone();
    ensure!(!app.job.lock().unwrap().running, "O SkinLabs está ocupado. Tente novamente em instantes.");
    ensure!(
        !super::reference::differs(app),
        "Há arquivos diferentes da referência do reparo. Repare o LoL no Riot Client e tente de novo."
    );
    let game = app.settings.lock().unwrap().game_dir.clone();
    set_aside_after_repair(&app.state_dir, &game)
        .context("O reparo não foi confirmado. Repare o LoL no Riot Client, espere terminar e tente de novo")?;
    // Also replaces the text older versions read as an alert. The lock goes last.
    write_atomic(&app.state_dir.join("stopped.txt"), b"Pausa manual").context("Não foi possível salvar a pausa")?;
    write_atomic(&app.state_dir.join(REPAIRED), b"").context("Não foi possível registrar o reparo")?;
    match std::fs::remove_file(app.state_dir.join(MARKER)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(e).context("O bloqueio não pôde ser removido")
        }
        _ => app.client.integrity_locked.store(false, Ordering::Release),
    }
    *app.patcher_active.lock().unwrap() = false;
    *app.missing.lock().unwrap() = None;
    *app.patch_notice.lock().unwrap() = None;
    app.clear_mod_notes();
    log::info("O usuário informou o reparo do LoL. Bloqueio removido, mods pausados.");
    Ok(())
}

pub(super) fn check(app: &SharedApp) {
    if locked(app) {
        return;
    }
    // Older versions used the manual pause file for both reasons.
    let legacy = std::fs::read_to_string(app.state_dir.join("stopped.txt")).is_ok_and(|text| {
        text.starts_with("A última partida acabou com erro de arquivo corrompido")
            || text.starts_with("A última partida indicou arquivos corrompidos")
    });
    if legacy || super::last_match::last_match_was_corrupt(app) {
        lock(app);
    }
}
