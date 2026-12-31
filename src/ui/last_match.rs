//! What League's own log says about the last match with mods: how it ended, and its errors.

use super::state::SharedApp;
use crate::apply::state::{is_league_running, load_state, read_mods_in_game};
use crate::log;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Last line of the log of a match that was closed as usual.
const LAST_LINE: &str = "r3dRenderLayer::Close() exit";
/// An error that every match has, with mods or not.
const ALWAYS_THERE: &str = "BuffHashMap::HashToName";
/// How League ended in every match Vanguard closed with its integrity alert, which the log does not mention.
const VANGUARD_EXIT: u32 = 0x1B6E;
/// Most errors written about a match.
const MAX_ERRORS: usize = 5;

pub(super) struct MatchObservation {
    since: SystemTime,
    diagnosed: bool,
}

pub(super) fn confirm_match(app: &SharedApp, since: SystemTime) {
    *app.client.match_observation.lock().unwrap() = Some(MatchObservation { since, diagnosed: false });
}

fn pause_after_interruption(app: &SharedApp) {
    if let Err(e) = super::client::pause(app) {
        log::error(format!("Could not pause after match interruption: {e}"));
        super::integrity::lock(app);
    }
}

/// Whether a match that did not end normally looks like one closed by the integrity alert: by its exit code or,
/// when Windows did not tell it, by the last line of its log.
pub(super) fn closed_by_vanguard(exit: Option<u32>, log: &str) -> bool {
    let focus_lost = || log.lines().last().is_some_and(|l| l.contains("X3D: Focus Lost"));
    exit.map_or_else(focus_lost, |code| code == VANGUARD_EXIT)
}

/// A match ended: lock when it was the alert. Whoever waits for the end of a match to restore the files does it
/// first, while the mods are still on record.
pub(super) fn game_ended(app: &SharedApp) {
    lock_after_exit(app, super::reports::last_exit());
}

/// A match starts: what is known of the one before says nothing about it.
pub(super) fn match_started(app: &SharedApp) {
    super::reports::forget_exit();
    super::reports::hold_game();
    *app.client.match_observation.lock().unwrap() = None;
}

/// The alert closed a match with mods. Known at once, as the client may reconnect before the files are back.
pub(super) fn lock_after_exit(app: &SharedApp, exit: Option<u32>) {
    if closed_by_vanguard(exit, "") && !read_mods_in_game(&app.state_dir).is_empty() {
        super::integrity::lock(app);
    }
}

fn game_log_since(league: &Path, since: SystemTime) -> Option<PathBuf> {
    newest_game_log(league).filter(|file| fs::metadata(file).and_then(|m| m.modified()).is_ok_and(|m| m >= since))
}

fn read_log(file: &Path) -> Option<String> {
    let text = fs::read_to_string(file).ok()?;
    text.lines().any(|line| game_log_message(line).is_some()).then_some(text)
}

/// Write how the last match with the mods that are in the game went into the log, once.
pub(super) fn note_last_match(app: &std::sync::Arc<SharedApp>) {
    super::integrity::check(app);
    let mut observation = app.client.match_observation.lock().unwrap();
    if is_league_running() || observation.as_ref().is_some_and(|m| m.diagnosed) {
        return;
    }
    let confirmed = observation.as_mut().map(|m| {
        m.diagnosed = true;
        m.since
    });
    let state = match load_state(&app.state_dir) {
        Ok(Some(state)) => state,
        Err(e) if confirmed.is_some() => {
            log::error(format!("Diagnóstico da partida inconclusivo. O estado das alterações está ilegível. {e:#}"));
            pause_after_interruption(app);
            return;
        }
        _ => return,
    };
    if state.replaced_wads.is_empty() && state.patched_slots.is_empty() {
        return;
    }
    let mods = read_mods_in_game(&app.state_dir).len();
    let game_dir = if confirmed.is_some() { state.game_dir } else { app.settings.lock().unwrap().game_dir.clone() };
    let since = confirmed.unwrap_or(UNIX_EPOCH).max(UNIX_EPOCH + Duration::from_secs(state.applied_at_unix));
    let game_log = Path::new(&game_dir).parent().and_then(|dir| game_log_since(dir, since)).and_then(|file| {
        let text = read_log(&file)?;
        Some((file, text))
    });
    let Some((file, text)) = game_log else {
        if confirmed.is_some() {
            log::error("Diagnóstico da partida inconclusivo. O log do jogo está ausente ou ilegível.");
            pause_after_interruption(app);
        }
        return;
    };
    // Its folder is named after the time it started.
    let when = file.parent().and_then(Path::file_name).unwrap_or_default().to_string_lossy();
    let start = format!("match of {when}");
    if fs::read_to_string(log::path(&app.state_dir)).is_ok_and(|said| said.contains(&start)) {
        return;
    }
    let (ended, errors) = read_game_log(&text);
    let end = if ended { "ended normally" } else { "did not end normally: a crash, or League was closed by force" };
    let line = format!("{start}, {mods} mod(s) in the game: {end}");
    if ended && !says_corrupt(&text) {
        log::info(line);
    } else {
        log::error(line);
        pause_after_interruption(app);
        if !ended && closed_by_vanguard(super::reports::last_exit(), &text) {
            super::integrity::lock(app);
        }
        super::reports::capture(app, file);
    }
    errors.iter().for_each(|e| log::warn(format!("League said: {e}")));
}

/// Whether the last match stopped because a file of the game is not what it should be.
pub(super) fn last_match_was_corrupt(app: &SharedApp) -> bool {
    let league = PathBuf::from(&app.settings.lock().unwrap().game_dir);
    let since = super::integrity::repaired_at(app).unwrap_or(UNIX_EPOCH);
    let log = league.parent().and_then(|dir| game_log_since(dir, since)).and_then(|file| fs::read(file).ok());
    log.is_some_and(|text| says_corrupt(&String::from_utf8_lossy(&text)))
}

pub(super) fn says_corrupt(log: &str) -> bool {
    let lower = log.to_ascii_lowercase();
    ["installation is corrupt", "your game files are corrupted", "integrity violation"]
        .iter()
        .any(|s| lower.contains(s))
}

/// `Logs\GameLogs\<time>\<time>_r3dlog.txt` of the last match, in the folder of League.
pub(super) fn newest_game_log(league: &Path) -> Option<PathBuf> {
    let folders = fs::read_dir(league.join("Logs").join("GameLogs")).ok()?.flatten();
    let newest = folders.filter(|f| f.path().is_dir()).max_by_key(|f| f.file_name())?;
    let mut files = fs::read_dir(newest.path()).ok()?.flatten().map(|f| f.path());
    files.find(|f| f.to_string_lossy().ends_with("_r3dlog.txt"))
}

fn game_log_message(line: &str) -> Option<(&str, &str)> {
    let mut parts = line.splitn(3, '|');
    parts.next()?.trim().parse::<f64>().ok()?;
    Some((parts.next()?.trim(), parts.next()?.trim()))
}

/// Whether the match of the League log `text` was closed as usual, and its errors, each once.
///
/// A line is `<seconds>|<level>| <text>`; a long message goes on in lines without that start. The checks of
/// the game's files say *FATAL ERROR - Installation is corrupt*, with the file and its checksums.
pub(super) fn read_game_log(text: &str) -> (bool, Vec<String>) {
    let mut messages: Vec<(bool, String)> = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        match game_log_message(line) {
            Some((level, said)) => {
                let bad = level == "ERROR" || said.contains("FATAL ERROR") || said.contains("is corrupt");
                messages.push((bad, said.to_string()));
            }
            _ => {
                if let Some((bad, said)) = messages.last_mut() {
                    *bad |= line.contains("FATAL ERROR") || line.contains("is corrupt");
                    said.push('\n');
                    said.push_str(line);
                }
            }
        }
    }
    let ended = messages.last().is_some_and(|(_, said)| said.contains(LAST_LINE));
    let mut errors: Vec<String> = Vec::new();
    for (_, said) in messages.into_iter().filter(|(bad, said)| *bad && !said.contains(ALWAYS_THERE)) {
        if errors.len() < MAX_ERRORS && !errors.contains(&said) {
            errors.push(said);
        }
    }
    (ended, errors)
}
