use super::*;
use std::sync::mpsc;
use std::time::Duration;

#[test]
fn startup_waits_for_the_match_without_consent_and_keeps_mods_paused() {
    let s = Applied::new("recovery_running");
    let (app, dir) = app_with("recovery_running", &s);
    *app.patcher_active.lock().unwrap() = false;
    let (entered, watching) = mpsc::channel();
    let (exit, game) = mpsc::channel();
    assert!(recover_previous_session(&app, move || {
        let _ = entered.send(());
        game.try_recv() == Err(mpsc::TryRecvError::Empty)
    }));
    watching.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(has_to_stop(&app) && stopped(&app));
    assert!(app.job.lock().unwrap().running);
    assert!(start_mods(app.clone(), true).is_err());
    assert!(s.shown());
    exit.send(()).unwrap();
    let job = finished(&app);
    assert!(job.problems.is_empty() && job.notices.len() == 1, "{job:?}");
    assert!(app.client.match_observation.lock().unwrap().is_some());
    assert!(stopped(&app) && app.mods.lock().unwrap()[0].enabled);
    assert!(spawn_apply_job(app.clone()).is_err());
    s.assert_stock();
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn unreadable_previous_session_stays_paused_and_preserves_the_record() {
    let (app, dir) = test_app("recovery_broken");
    let app = Arc::new(app);
    let record = app.state_dir.join("active_state.json");
    fs::write(&record, b"{").unwrap();
    assert!(stop_what_was_left(&app));
    let job = finished(&app);
    assert!(!job.problems.is_empty() && job.last_ok.is_none() && job.notices.is_empty());
    assert!(stopped(&app) && spawn_apply_job(app.clone()).is_err());
    assert_eq!(fs::read(&record).unwrap(), b"{");
    let _ = fs::remove_dir_all(dir);
}
