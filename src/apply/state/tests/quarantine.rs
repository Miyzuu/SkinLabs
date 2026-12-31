use super::support::{write_at, Fake};
use super::{load_state, remove_mod, restore_all};
use std::fs;

fn repaired(fk: &Fake) -> anyhow::Result<()> {
    super::set_aside_after_repair(&fk.state, &fk.game.to_string_lossy())
}

#[test]
fn quarantine_survives_retries_and_partial_removal_until_verified() {
    let fk = Fake::new("quarantine_retry");
    let path = fk.state.join("quarantine.json");
    let (wad, target) = fk.replaced("Audio.wad.client", "C:/mods/a.fantome");
    let (slot, file, original, _) = fk.patched("UI.wad.client", "C:/mods/b.fantome", true);
    let mut state = fk.state_of(&["a", "b"]);
    state.replaced_wads.push(wad.clone());
    state.patched_slots.push(slot.clone());
    fk.write_state(&state);
    fs::write(&target, b"external update").unwrap();
    write_at(&file, slot.slot_offset, &vec![0; slot.slot_csz]);
    assert!(restore_all(&fk.state).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"external update");
    let manifest = fs::read(&path).unwrap();
    let pending: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
    assert_eq!(pending["replaced_wads"][0]["orig_sha256"], wad.orig_sha256);
    assert_eq!(pending["patched_slots"][0]["orig_chunk_sha256"], slot.orig_chunk_sha256);

    fs::remove_file(&target).unwrap();
    assert!(restore_all(&fk.state).is_err());
    assert!(!target.exists());
    assert_eq!(fs::read(&path).unwrap(), manifest);
    write_at(&file, slot.slot_offset, &original);
    assert!(remove_mod(&fk.state, "C:/mods/b.fantome", "b").unwrap().0);
    let remaining: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(remaining["replaced_wads"], pending["replaced_wads"]);
    assert_eq!(remaining["patched_slots"], serde_json::json!([]));
    assert!(restore_all(&fk.state).is_err());
    assert!(!target.exists());
    fs::copy(&wad.backup_path, &target).unwrap();
    restore_all(&fk.state).unwrap();
    assert!(!path.exists());
    assert!(load_state(&fk.state).unwrap().is_none());
}

#[test]
fn quarantine_write_error_keeps_original_state_and_backups() {
    let fk = Fake::new("quarantine_write_error");
    let (wad, target) = fk.replaced("Audio.wad.client", "C:/mods/a.fantome");
    let mut state = fk.state_of(&["a"]);
    state.replaced_wads.push(wad.clone());
    fk.write_state(&state);
    fs::write(&target, b"external update").unwrap();
    fs::create_dir(fk.state.join("quarantine.json.magnolia-tmp")).unwrap();
    let error = restore_all(&fk.state).unwrap_err().to_string();
    assert!(error.contains("quarantine.json"), "{error}");
    assert_eq!(fs::read(&target).unwrap(), b"external update");
    assert!(fs::read(&wad.backup_path).is_ok());
    assert_eq!(load_state(&fk.state).unwrap().unwrap().replaced_wads.len(), 1);
}

#[test]
fn a_repaired_game_releases_the_quarantine_but_mod_bytes_and_damage_do_not() {
    use super::support::{fake_wad, WRITTEN};
    let fk = Fake::new("quarantine_repaired");
    let (wad, target) = fk.replaced("Audio.wad.client", "C:/mods/a.fantome");
    let (slot, file, _, _) = fk.patched("UI.wad.client", "C:/mods/b.fantome", true);
    let mut state = fk.state_of(&["a", "b"]);
    state.replaced_wads.push(wad.clone());
    state.patched_slots.push(slot.clone());
    fk.write_state(&state);
    let backup = fs::read(&wad.backup_path).unwrap();
    let kept = || load_state(&fk.state).unwrap().is_some() && fk.backups.exists();

    // Cut short: still not repaired.
    fs::write(&target, b"half written").unwrap();
    assert!(repaired(&fk).is_err() && kept());

    // A new patch, with the bytes of the mod still in one of its files.
    let (patched, _) = fake_wad(&[(10, b"content of the next patch".to_vec())]);
    fs::write(&target, &patched).unwrap();
    let (next, at) = fake_wad(&[(1, b"aaaa".to_vec()), (2, WRITTEN.to_vec()), (3, b"c".to_vec()), (4, b"d".to_vec())]);
    fs::write(&file, &next).unwrap();
    let mut state = load_state(&fk.state).unwrap().unwrap_or(state);
    state.patched_slots = vec![super::PatchedSlotBackup { slot_offset: at[1].0, ..slot }];
    fk.write_state(&state);
    assert!(repaired(&fk).is_err() && kept());

    write_at(&file, at[1].0, &vec![7; WRITTEN.len()]);
    repaired(&fk).unwrap();
    assert!(load_state(&fk.state).unwrap().is_none());
    assert!(!fk.state.join("quarantine.json").exists() && !fk.backups.exists());
    assert_eq!(fs::read(&target).unwrap(), patched);
    let aside = fs::read_dir(&fk.state).unwrap().flatten().map(|f| f.path());
    let aside = aside.filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("reparado-")).last().unwrap();
    assert_eq!(fs::read(aside.join("backups/Audio.wad.client.bak")).unwrap(), backup);
    assert!(aside.join("active_state.json").exists() && aside.join("quarantine.json").exists());
    repaired(&fk).unwrap();
}

/// A write cut short matches no checksum, and older records have none: neither says that League was repaired.
#[test]
fn torn_writes_and_records_without_checksums_are_not_taken_for_a_repair() {
    use super::support::fake_wad;
    let fk = Fake::new("quarantine_torn");
    let (wad, target) = fk.replaced("Audio.wad.client", "C:/mods/a.fantome");
    let (slot, file, original, written) = fk.patched("UI.wad.client", "C:/mods/a.fantome", true);
    let stock = fs::read(&wad.backup_path).unwrap();
    let container = fs::read(&target).unwrap();
    let set = |wads: &[_], slots: &[_]| {
        let _ = fs::remove_file(fk.state.join("quarantine.json"));
        let mut state = fk.state_of(&["a"]);
        (state.replaced_wads, state.patched_slots) = (wads.to_vec(), slots.to_vec());
        fk.write_state(&state);
    };

    set(&[wad.clone()], &[]);
    write_at(&target, container.len() as u64 - 4, b"TORN");
    assert!(repaired(&fk).is_err());
    // Only the quarantine is left: the files are still looked at.
    fs::remove_file(fk.state.join("active_state.json")).unwrap();
    assert!(fk.state.join("quarantine.json").exists() && repaired(&fk).is_err());

    set(&[], &[slot.clone()]);
    write_at(&file, slot.slot_offset, &written[..8]);
    write_at(&file, slot.slot_offset + 8, &original[8..]);
    assert!(repaired(&fk).is_err());

    let mut old = wad.clone();
    (old.built_sha256, old.built_layout) = Default::default();
    set(&[old], &[]);
    fs::write(&target, &container).unwrap();
    assert!(repaired(&fk).is_err());
    let mut old = slot.clone();
    (old.written_sha256, old.wad_layout) = Default::default();
    set(&[], &[old]);
    write_at(&file, slot.slot_offset, &written);
    assert!(repaired(&fk).is_err());

    // A slot written twice, whose newer backup is gone, over the repaired file.
    let newer = super::PatchedSlotBackup {
        seq: 2,
        orig_chunk_sha256: slot.written_sha256.clone(),
        written_sha256: "f".repeat(64),
        ..slot.clone()
    };
    set(&[], &[super::PatchedSlotBackup { seq: 1, ..slot.clone() }, newer]);
    write_at(&file, slot.slot_offset, &original);
    repaired(&fk).unwrap();

    // The quarantine alone, with the file of the next patch.
    let (next, _) = fake_wad(&[(10, b"content of the next patch".to_vec())]);
    fs::create_dir_all(&fk.backups).unwrap();
    fs::write(&wad.backup_path, stock).unwrap();
    set(&[wad], &[]);
    fs::write(&target, &next).unwrap();
    assert!(restore_all(&fk.state).is_err());
    fs::remove_file(fk.state.join("active_state.json")).unwrap();
    repaired(&fk).unwrap();
    assert!(!fk.state.join("quarantine.json").exists());
    assert_eq!(fs::read(&target).unwrap(), next);
}

#[test]
fn a_repair_counts_where_league_is_now_and_without_the_files_it_dropped() {
    let fk = Fake::new("quarantine_moved");
    let (wad, target) = fk.replaced("UI.pt_BR.wad.client", "C:/mods/a.fantome");
    let mut state = fk.state_of(&["a"]);
    state.replaced_wads.push(wad);
    fk.write_state(&state);
    let mounted = fs::read(&target).unwrap();
    let moved = fk.root.join("Moved");
    fs::rename(&fk.game, &moved).unwrap();
    let check = |dir: &std::path::Path| super::set_aside_after_repair(&fk.state, &dir.to_string_lossy());
    assert!(check(&fk.game).is_err(), "no League to look at");
    let now = moved.join("DATA/FINAL/UI.pt_BR.wad.client");
    assert_eq!(fs::read(&now).unwrap(), mounted);
    assert!(check(&moved).is_err(), "the mod moved along");
    fs::remove_file(&now).unwrap();
    check(&moved).unwrap();
    assert!(load_state(&fk.state).unwrap().is_none());
}
