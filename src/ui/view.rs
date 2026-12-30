//! The state of the app as the page gets it.

use super::library::LibraryMod;
use super::repair::Missing;
use super::state::SharedApp;
use crate::apply::state::{read_mods_in_game, read_skipped_files, state_problem, AppliedModEntry};
use crate::files::norm_path;
use crate::game::livecheck;
use crate::planning::classify::CATEGORIES;
use crate::progress;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::Path;

pub(super) fn diagnostics(game: &Path, state: &Path) -> Vec<String> {
    let mut warnings = Vec::new();
    let dir = game.join("DATA/FINAL");
    if !dir.is_dir() {
        warnings.push("Pasta do jogo indisponível. Confira a pasta Game em Configurações.".into());
        return warnings;
    }
    let changed = crate::apply::state::changed_files(state);
    for name in ["Global.wad.client", "UI.wad.client", "Audio.wad.client"] {
        let file = dir.join(name);
        let issue = match file.metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => "arquivo ausente",
            Err(_) => "sem acesso",
            Ok(meta) => match crate::formats::wad::read_toc(&file) {
                Err(_) => "índice ilegível",
                Ok(toc) if toc.iter().any(|e| u64::from(e.off) + u64::from(e.csz) > meta.len()) => "dados truncados",
                _ if changed.iter().any(|p| norm_path(&p.to_string_lossy()) == norm_path(&file.to_string_lossy())) => {
                    "alteração registrada pelo SkinLabs"
                }
                _ => continue,
            },
        };
        warnings.push(format!("{name} — {issue}"));
    }
    warnings
}

#[test]
fn diagnostics_distinguish_missing_and_damaged_files() {
    let root = std::env::temp_dir().join(format!("skinlabs_diag_{}", std::process::id()));
    let dir = root.join("DATA/FINAL");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("UI.wad.client"), b"broken").unwrap();
    std::fs::write(dir.join("Audio.wad.client"), [82, 87, 3, 1].into_iter().chain([0; 268]).collect::<Vec<u8>>())
        .unwrap();
    let warnings = diagnostics(&root, &root);
    std::fs::remove_dir_all(root).unwrap();
    assert_eq!(warnings, ["Global.wad.client — arquivo ausente", "UI.wad.client — índice ilegível"]);
}

/// Same identity rule as `apply::state::remove_mod`: by path, by name only for legacy entries
/// recorded without a path.
pub(super) fn active_entry_matches(a: &AppliedModEntry, m: &LibraryMod) -> bool {
    if a.mod_path.is_empty() {
        a.mod_name.eq_ignore_ascii_case(&m.name)
    } else {
        norm_path(&a.mod_path) == norm_path(&m.mod_path)
    }
}

pub(super) fn page_state(app: &SharedApp) -> Value {
    let mods = app.mods.lock().unwrap().clone();
    let settings = app.settings.lock().unwrap().clone();
    let mut job = app.job.lock().unwrap().clone();
    if let Some(far) = progress::text().filter(|_| job.running) {
        job.step = far;
    }
    let missing = *app.missing.lock().unwrap();
    let playing = app.league_running_cached();
    let active = match missing {
        Some(Missing::TakenOut) => Vec::new(), // whatever the record says
        _ => read_mods_in_game(&app.state_dir),
    };
    let is_applied = |m: &LibraryMod| active.iter().any(|a| active_entry_matches(a, m));
    // Files each applied mod was applied without (deliberately skipped, see `ApplyOutcome::skipped`).
    let skipped = read_skipped_files(&app.state_dir);
    // Condensed apply notes of each applied mod (shown on its card, not in the global banner).
    let mod_notes = app.mod_notes.lock().unwrap().clone();
    let refused = app.refused.lock().unwrap().clone();
    let outdated = app.outdated.lock().unwrap().clone();

    let mods_json: Vec<Value> = mods
        .iter()
        .map(|m| {
            let notes = mod_notes.get(&norm_path(&m.mod_path)).filter(|_| is_applied(m)).cloned().unwrap_or_default();
            json!({
                "id": m.id,
                "name": m.name,
                "author": m.author,
                "version": m.version,
                "category": m.category,
                "champion": m.champion,
                "file_size": m.file_size,
                "has_thumb": m.thumb_file.is_some() || m.champion.is_some(),
                "enabled": m.enabled,
                "available": m.available,
                "is_skin": super::client::is_champion_skin(m),
                "applied": is_applied(m),
                "skipped": if is_applied(m) {
                    skipped.get(&norm_path(&m.mod_path)).cloned().unwrap_or_default()
                } else {
                    Vec::new()
                },
                "warnings": notes.important,
                "notes": notes.minor,
                // Why it can't be installed, when that is known.
                "refused": refused.get(&m.id).filter(|_| !is_applied(m)),
                "outdated": outdated.get(&m.id),
            })
        })
        .collect();

    let disabled = settings.disabled();
    let modes_json: Vec<Value> = app
        .modes
        .lock()
        .unwrap()
        .iter()
        .map(|m| {
            json!({
                "key": livecheck::mode_key(*m),
                "label": m.label(),
                "played": !disabled.contains(m),
            })
        })
        .collect();
    // What the applied mods break in modes the user does not play (only while files are modified).
    let mode_warnings: Vec<String> = if active.is_empty() {
        Vec::new()
    } else {
        let active_paths: HashSet<String> = active.iter().map(|a| norm_path(&a.mod_path)).collect();
        app.mode_warnings
            .lock()
            .unwrap()
            .iter()
            .filter(|(k, _)| active_paths.contains(*k))
            .flat_map(|(_, v)| v.iter().cloned())
            .collect()
    };
    let unsafe_modes: Vec<String> = disabled
        .iter()
        .map(|m| m.label())
        .filter(|l| {
            mode_warnings.iter().any(|w| w.contains(&format!("playing {l}")) || w.contains(&format!(" or {l}")))
        })
        .collect();

    let note = app.catalog_note.lock().unwrap().clone();
    json!({
        "mods": mods_json,
        "categories": CATEGORIES.map(|(key, label)| json!({ "key": key, "label": label })),
        "settings": {
            "game_dir": settings.game_dir,
            "locale": settings.locale,
            "allow_reduced_textures": settings.allow_reduced_textures,
            "stop_on_close": settings.stop_on_close,
            "tutorial_seen": settings.tutorial_seen,
            "look": settings.look,
            "modes": modes_json,
        },
        "mode_warnings": mode_warnings,
        "unsafe_modes": unsafe_modes,
        "active_count": active.len(),
        "patcher_active": *app.patcher_active.lock().unwrap(),
        "league_running": playing,
        "report_pending": app.state_dir.join("crashes/pending.json").exists(),
        "suspects": super::reports::suspects(app),
        "patch_notice": missing.map(|m| m.said(playing).to_string()).or_else(|| app.patch_notice.lock().unwrap().clone()),
        // A damaged record of the applied mods: shown instead of reading "nothing applied".
        "state_error": state_problem(&app.state_dir),
        "job": job,
        "client": super::client::view(app),
        "update": *app.update.lock().unwrap(),
        "catalog": {
            "note": note.text,
            "details": note.details,
        },
    })
}
