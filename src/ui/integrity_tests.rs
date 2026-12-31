use super::*;
use crate::ui::{client, integrity};

#[test]
fn quarantine_blocks_resume_even_without_active_state_but_never_makes_a_permanent_lock() {
    let (app, dir) = test_app("orphan_quarantine");
    let app = Arc::new(app);
    let manifest = dir.join("quarantine.json");
    fs::write(&manifest, b"{").unwrap();
    assert!(stopped(&app) && refuse_when_stopped(&app).is_err());
    assert!(resume(&app).is_err() && start_mods(app.clone(), true).is_err());
    assert!(spawn_apply_job(app.clone()).is_err());
    trigger_reconcile(app.clone());
    assert!(!app.job.lock().unwrap().running);
    spawn_restore_job(app.clone()).unwrap();
    let job = finished(&app);
    assert!(job.last_ok.is_none() && !job.problems.is_empty());
    assert_eq!(fs::read(&manifest).unwrap(), b"{");
    assert!(!integrity::locked(&app));
    fs::remove_file(manifest).unwrap();
    start_mods(app.clone(), true).unwrap();
    assert!(!stopped(&app));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn queued_sync_rechecks_pause_before_touching_files() {
    let s = Applied::new("queued_pause");
    let (app, dir) = app_with("queued_pause", &s);
    app.mods.lock().unwrap()[0].enabled = false;
    let files = app.files_alone();
    trigger_reconcile(app.clone());
    assert!(app.job.lock().unwrap().running);
    pause(&app).unwrap();
    drop(files);
    assert!(!finished(&app).problems.is_empty());
    assert!(s.shown());
    spawn_restore_job(app.clone()).unwrap();
    assert!(finished(&app).problems.is_empty());
    s.assert_stock();
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_removal_during_sync_requires_recovery() {
    let s = Applied::new("sync_failed_removal");
    let (app, dir) = app_with("sync_failed_removal", &s);
    let state = crate::apply::state::load_state(&app.state_dir).unwrap().unwrap();
    let backup = &state.replaced_wads[0].backup_path;
    let good = fs::read(backup).unwrap();
    fs::write(backup, b"damaged").unwrap();
    app.mods.lock().unwrap()[0].enabled = false;
    trigger_reconcile(app.clone());
    assert!(!finished(&app).problems.is_empty());
    assert!(stopped(&app) && !integrity::locked(&app));
    assert!(resume(&app).is_err() && spawn_apply_job(app.clone()).is_err());
    fs::write(backup, good).unwrap();
    spawn_restore_job(app.clone()).unwrap();
    assert!(finished(&app).problems.is_empty());
    s.assert_stock();
    start_mods(app.clone(), true).unwrap();
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn alert_survives_clean_log_restart_and_manual_resume() {
    let (mut app, dir) = test_app("integrity_persistent");
    app.settings.get_mut().unwrap().game_dir = dir.join("Game").to_string_lossy().into_owned();
    let folder = dir.join("Logs/GameLogs/2026-12-30");
    fs::create_dir_all(&folder).unwrap();
    let log = folder.join("match_r3dlog.txt");
    fs::write(&log, "Integrity violation").unwrap();
    pause(&app).unwrap();
    integrity::check(&app);
    fs::remove_file(log).unwrap();
    app.client = Default::default();
    let app = Arc::new(app);
    assert!(integrity::locked(&app));
    assert_eq!(client::view(&app)["integrity_locked"], true);
    assert!(resume(&app).is_err());
    assert!(start_mods(app.clone(), true).is_err());
    assert!(spawn_apply_job(app.clone()).is_err());
    assert!(refuse_when_stopped(&app).is_err());
    trigger_reconcile(app.clone());
    assert!(!app.job.lock().unwrap().running);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn legacy_corruption_pause_becomes_independent_lock() {
    let (app, dir) = test_app("legacy_integrity");
    let marker = dir.join("stopped.txt");
    fs::write(&marker, "A última partida acabou com erro de arquivo corrompido.").unwrap();
    integrity::check(&app);
    fs::remove_file(marker).unwrap();
    assert!(dir.join("integrity.lock").is_file());
    assert!(stopped(&app));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_match_closed_by_the_alert_locks_until_league_is_repaired() {
    use crate::ui::last_match::{closed_by_vanguard, lock_after_exit};
    assert!(closed_by_vanguard(Some(0x1B6E), ""));
    assert!(!closed_by_vanguard(Some(1), "210.0| ALWAYS| X3D: Focus Lost"));
    assert!(!closed_by_vanguard(None, "210.0| ALWAYS| X3D: Focus Lost\n211.0| ALWAYS| other"));

    let s = Applied::new("vanguard_exit");
    let (app, dir) = app_with("vanguard_exit", &s);
    lock_after_exit(&app, Some(1));
    lock_after_exit(&app, None);
    assert!(!integrity::locked(&app));
    let folder = s.game.parent().unwrap().join("Logs/GameLogs/synthetic");
    fs::create_dir_all(&folder).unwrap();
    let log = folder.join("synthetic_r3dlog.txt");
    fs::write(&log, "210.0| ALWAYS| X3D: Focus Lost\n").unwrap();
    client::after_confirmed_match(&app, std::time::UNIX_EPOCH);
    assert!(integrity::locked(&app) && resume(&app).is_err());
    s.assert_stock();

    // An alert in the log of a match before the repair does not count again.
    fs::write(&log, "Integrity violation").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(post(&app, "/api/repaired", b"{}").unwrap().is_ok());
    integrity::check(&app);
    assert!(!integrity::locked(&app) && stopped(&app));
    resume(&app).unwrap();
    assert!(!stopped(&app));
    lock_after_exit(&app, Some(0x1B6E));
    assert!(!integrity::locked(&app), "no mods in the game");

    std::thread::sleep(std::time::Duration::from_millis(50));
    fs::write(&log, "Integrity violation").unwrap();
    integrity::check(&app);
    assert!(integrity::locked(&app), "a later alert counts");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_exit_code_locks_at_once_with_mods_in_the_game() {
    let s = Applied::new("vanguard_code");
    let (app, dir) = app_with("vanguard_code", &s);
    crate::ui::last_match::lock_after_exit(&app, Some(0x1B6E));
    assert!(integrity::locked(&app));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_new_match_forgets_how_the_last_one_ended() {
    use crate::ui::last_match::{confirm_match, match_started, note_last_match};
    let s = Applied::new("second_match");
    let (app, dir) = app_with("second_match", &s);
    confirm_match(&app, std::time::UNIX_EPOCH);
    note_last_match(&app);
    let folder = s.game.parent().unwrap().join("Logs/GameLogs/synthetic");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("synthetic_r3dlog.txt"), "210.0| ALWAYS| X3D: Focus Lost\n").unwrap();
    note_last_match(&app);
    assert!(!integrity::locked(&app), "already looked at");
    match_started(&app);
    note_last_match(&app);
    assert!(integrity::locked(&app));
    fs::remove_dir_all(dir).unwrap();
}
