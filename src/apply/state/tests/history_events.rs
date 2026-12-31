use super::support::Fake;
use crate::apply::state::{history, restore_all};
use serde_json::json;
use std::fs;

#[test]
fn events_are_bounded_private_and_grouped_by_mod_and_outcome() {
    let fk = Fake::new("history_records");
    let path = fk.state.join("wad_history.json");
    let old = json!({"action":"applied","at_unix":0,"mod_name":"old","files":["Old.wad.client"]});
    fs::write(&path, serde_json::to_vec(&vec![old; 200]).unwrap()).unwrap();
    history::applied(
        &fk.state,
        r"C:\private\a",
        ["DATA/FINAL/UI.wad.client", "UI.wad.client", "C:/private/secret.txt"].into_iter(),
    );
    let (slot, _, _, _) = fk.patched("UI.wad.client", "C:/mods/a.fantome", true);
    let (bad, _, _, _) = fk.patched("Global.wad.client", "C:/mods/b.fantome", true);
    fs::remove_file(&bad.backup_chunk_path).unwrap();
    let (wad, target) = fk.replaced("Audio.wad.client", "C:/mods/a.fantome");
    fs::write(target, b"updated game").unwrap();
    let mut state = fk.state_of(&["a", "b"]);
    state.patched_slots = vec![slot, bad];
    state.replaced_wads = vec![wad];
    fk.write_state(&state);
    assert!(restore_all(&fk.state).is_err());
    let events = json!(history::read(&fk.state).unwrap());
    let list = events.as_array().unwrap();
    assert_eq!(list.len(), 200);
    let report = &list[0]["session"];
    assert!(report["id"].as_str().unwrap().parse::<u128>().is_ok());
    assert_eq!(
        report["changed"],
        json!(["Audio.wad.client", "Champions/Global.wad.client", "Champions/UI.wad.client"])
    );
    assert_eq!(report["restored"], json!(["Champions/UI.wad.client"]));
    assert_eq!(report["stock"], json!([]));
    assert_eq!(report["skipped"], json!(["Audio.wad.client"]));
    assert_eq!(report["pending"], json!(["Audio.wad.client", "Champions/Global.wad.client"]));
    assert!(list[1..].iter().all(|e| e.get("session").is_none()));
    for (name, action, file) in [
        ("a", "applied", "UI.wad.client"),
        ("a", "restored", "Champions/UI.wad.client"),
        ("b", "pending", "Champions/Global.wad.client"),
        ("a", "pending", "Audio.wad.client"),
    ] {
        assert!(
            list[..4].iter().any(|e| { e["mod_name"] == name && e["action"] == action && e["files"] == json!([file]) }),
            "{name}: {action}"
        );
    }
    let raw = fs::read_to_string(path).unwrap();
    assert!(!raw.contains("private") && !raw.contains("secret") && !raw.contains("mods/"));
}

#[test]
fn already_original_is_distinct_from_writing_a_backup() {
    let fk = Fake::new("history_stock");
    let (wad, target) = fk.replaced("Audio.wad.client", "C:/mods/a.fantome");
    fs::copy(&wad.backup_path, target).unwrap();
    let mut state = fk.state_of(&["a"]);
    state.replaced_wads.push(wad);
    fk.write_state(&state);
    restore_all(&fk.state).unwrap();
    let events = json!(history::read(&fk.state).unwrap());
    assert_eq!(events[0]["action"], "stock");
    assert_eq!(events[0]["session"]["stock"], json!(["Audio.wad.client"]));
    assert_eq!(events[0]["session"]["restored"], json!([]));
}

#[test]
fn broken_history_is_preserved_and_cannot_prevent_restoration() {
    let fk = Fake::new("history_corrupt");
    let path = fk.state.join("wad_history.json");
    fs::write(&path, "broken").unwrap();
    let (slot, p, original, _) = fk.patched("UI.wad.client", "C:/mods/a.fantome", true);
    let mut state = fk.state_of(&["a"]);
    state.patched_slots.push(slot.clone());
    fk.write_state(&state);
    assert!(restore_all(&fk.state).unwrap().is_empty());
    assert_eq!(super::support::slot_now(&p, &slot), original);
    assert_eq!(fs::read_to_string(path).unwrap(), "broken");
    assert!(history::read(&fk.state).is_err());
}
