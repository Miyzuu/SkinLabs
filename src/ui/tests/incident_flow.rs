use super::*;
use crate::apply::state::{history, load_state};
use crate::ui::{client, integrity};
use serde_json::json;

#[test]
fn failed_restore_survives_a_crash_and_records_the_retry_without_lifting_the_lock() {
    let s = Applied::new("incident_backup");
    let (app, _) = app_with("incident_backup", &s);
    let state = load_state(&s.state_dir).unwrap().unwrap();
    let wad = &state.replaced_wads[0];
    let filename = Path::new(&wad.target_rel).file_name().unwrap().to_str().unwrap();
    let backup = fs::read(&wad.backup_path).unwrap();
    fs::write(&wad.backup_path, b"damaged").unwrap();
    integrity::lock(&app);
    restore_mods(app.clone(), vec![], true).unwrap();
    let failed = finished(&app);
    assert!(failed.last_ok.is_none() && !failed.problems.is_empty(), "{failed:?}");
    let pending = load_state(&s.state_dir).unwrap().unwrap();
    assert!(pending.replaced_wads.iter().any(|w| w.backup_path == wad.backup_path));
    assert_eq!(fs::read(&wad.backup_path).unwrap(), b"damaged");
    drop(app); // No graceful shutdown. Only the files on disk survive.

    fs::write(&wad.backup_path, backup).unwrap();
    let (restarted, dir) = app_with("incident_backup", &s);
    assert!(stop_what_was_left(&restarted));
    let job = finished(&restarted);
    assert!(job.last_ok.is_some() && job.problems.is_empty(), "{job:?}");
    s.assert_stock();
    assert!(load_state(&s.state_dir).unwrap().is_none());
    assert!(integrity::locked(&restarted) && start_mods(restarted.clone(), true).is_err());
    let events = json!(history::read(&s.state_dir).unwrap());
    let actions: Vec<_> = events
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["files"].as_array().unwrap().iter().any(|f| f == filename))
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    assert!(actions.starts_with(&["restored", "pending"]), "{events}");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn reconnects_during_recovery_cannot_change_the_files_or_duplicate_history() {
    use std::sync::mpsc;
    use std::time::Duration;

    let s = Applied::new("incident_reconnect");
    let (app, dir) = app_with("incident_reconnect", &s);
    let before = json!(history::read(&s.state_dir).unwrap());
    let (check, checked) = mpsc::channel();
    let (respond, playing) = mpsc::channel();
    assert!(recover_previous_session(&app, move || {
        let _ = check.send(());
        playing.recv_timeout(Duration::from_secs(10)).unwrap_or(false)
    }));
    let mut watcher = Watcher::default();
    let begin = Request { method: "POST".into(), path: "/client/begin".into(), body: vec![] };
    // The client repeats its request during a reconnect while the match is still running.
    for _ in 0..3 {
        checked.recv_timeout(Duration::from_secs(10)).unwrap();
        watcher.look(&app);
        client::answer(&app, &begin);
        assert!(stopped(&app) && !*app.sync_pending.lock().unwrap());
        assert!(s.shown());
        assert_eq!(json!(history::read(&s.state_dir).unwrap()), before);
        respond.send(true).unwrap();
    }
    checked.recv_timeout(Duration::from_secs(10)).unwrap();
    respond.send(false).unwrap();
    assert!(finished(&app).problems.is_empty());
    s.assert_stock();
    let after = json!(history::read(&s.state_dir).unwrap());
    assert_eq!(after[0]["action"], "restored");
    after_match(&app);
    client::answer(&app, &begin);
    assert_eq!(json!(history::read(&s.state_dir).unwrap()), after);
    assert!(stopped(&app) && !app.job.lock().unwrap().running);
    s.assert_stock();
    let _ = fs::remove_dir_all(dir);
}
