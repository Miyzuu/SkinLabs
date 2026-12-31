use super::*;
use crate::apply::state::sha256_file;

#[test]
fn renamed_archive_reuses_legacy_identity_only_while_bytes_match() {
    let s = Applied::new("identity_renamed");
    let (app, dir) = test_app("identity_renamed");
    let Imported::New(first) = import_mod(&app, &s.archive).unwrap() else { panic!("new") };
    let digest = sha256_file(&s.archive).unwrap();
    assert_eq!(first.archive_sha256.as_ref(), Some(&digest));
    let mut old = serde_json::to_value(&first).unwrap();
    old.as_object_mut().unwrap().remove("archive_sha256");
    app.mods.lock().unwrap()[0] = serde_json::from_value(old).unwrap();
    let renamed = dir.join("renamed.fantome");
    fs::copy(&s.archive, &renamed).unwrap();
    assert!(matches!(import_mod(&app, &renamed).unwrap(), Imported::Already(m) if m.id == first.id));
    let saved: Vec<LibraryMod> = serde_json::from_slice(&fs::read(app.lib_json_path()).unwrap()).unwrap();
    assert_eq!(saved[0].archive_sha256.as_ref(), Some(&digest));
    let mut bytes = fs::read(&first.mod_path).unwrap();
    bytes[0] ^= 1;
    fs::write(&first.mod_path, &bytes).unwrap();
    let altered = dir.join("altered.fantome");
    fs::write(&altered, bytes).unwrap();
    let Err(error) = import_mod(&app, &altered) else { panic!("unreviewed external change") };
    assert!(error.to_string().contains("alterado fora"));
    // The size cached when the mod was imported no longer describes the current file.
    let mut resized = fs::read(&altered).unwrap();
    resized.push(0);
    fs::write(&first.mod_path, &resized).unwrap();
    fs::write(&altered, &resized).unwrap();
    let Err(error) = import_mod(&app, &altered) else { panic!("unreviewed external resize") };
    assert!(error.to_string().contains("alterado fora"));
    assert_eq!(app.mods.lock().unwrap().len(), 1);
    assert!(matches!(import_mod(&app, &renamed).unwrap(), Imported::New(m) if m.id != first.id));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn replacement_rechecks_archive_before_removing_previous_version() {
    let s = Applied::new("identity_replace");
    let (app, dir) = test_app("identity_replace");
    let Imported::New(a) = import_mod(&app, &s.archive).unwrap() else { panic!("new") };
    let file = dir.join("new.fantome");
    fs::copy(s.rival("a", false), &file).unwrap();
    let Imported::New(b) = import_mod(&app, &file).unwrap() else { panic!("new") };
    fs::write(&b.mod_path, b"changed").unwrap();
    assert!(replace_mod(&app, &a.id, &b.id).is_err());
    assert!(Path::new(&a.mod_path).is_file());
    assert_eq!(app.mods.lock().unwrap().len(), 2);
    fs::remove_dir_all(dir).unwrap();
}
