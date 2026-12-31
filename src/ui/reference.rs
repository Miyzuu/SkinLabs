//! Read-only comparison against the local snapshot taken after Riot Client repair on 2026-12-30.
//! These are not publisher checksums. Never enroll the current installation. A mismatch keeps an incident lock; a match never lifts one.

mod identity;

use super::routes::{not_now, Refused};
use super::state::SharedApp;
use crate::apply::state::{history, sha256_file};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::time::SystemTime;

const RELEASE: &str = "https://lol.secure.dyn.riotcdn.net/channels/public/releases/71598DE0893FA296.manifest";
const MANIFEST: &str = "ca4080b2b2a474957c22050fc4df1ece7d64d1fe406db88a411a2142b888805b";
const NAMES: [&str; 3] = ["Global.wad.client", "UI.wad.client", "Audio.wad.client"];
const INCIDENT: [&str; 4] = [
    "Maps/Shipping/Map11.wad.client",
    "Maps/Shipping/Map12.wad.client",
    "Champions/Briar.wad.client",
    "Champions/Briar.pt_BR.wad.client",
];
const HASHES: [&str; 3] = [
    "01ef51df3b84f31770affe7b89372b2709faf5792701867cfed3fd58ee9ae9ad",
    "df54d0298c3ff25ca1e98e468650688665e7314bb2d2bdc4a6fc34b4ffe4c279",
    "a7f1586250d6ff1713d1f6e6f339107480764f670c3a27745f2aca786bf86e39",
];

pub(super) fn check(app: &SharedApp) -> Result<Value, Refused> {
    let _files = app.files.try_lock().map_err(|_| not_now("O SkinLabs está ocupado. Tente novamente em instantes."))?;
    let dir = app.settings.lock().unwrap().game_dir.clone();
    let result = compare(Path::new(&dir), &app.state_dir, MANIFEST, HASHES, sha256_file);
    if dir != app.settings.lock().unwrap().game_dir {
        return Err(not_now("A pasta do jogo mudou. Verifique novamente."));
    }
    Ok(result)
}

/// Whether a file is known to differ from the reference of this very version. The caller holds the files.
pub(super) fn differs(app: &SharedApp) -> bool {
    let dir = app.settings.lock().unwrap().game_dir.clone();
    let result = compare(Path::new(&dir), &app.state_dir, MANIFEST, HASHES, sha256_file);
    result["files"].as_array().is_some_and(|files| files.iter().any(|f| f["status"] == "mismatch"))
}

fn regular(path: &Path) -> std::io::Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            // FILE_ATTRIBUTE_REPARSE_POINT, including junctions
            return Err(std::io::ErrorKind::InvalidData.into());
        }
    }
    if meta.is_symlink() {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(meta)
}

// History is untrusted. Only paths obtained from the directory listing can reach the digest.
fn inventory(dir: &Path, prefix: &str, paths: &mut BTreeMap<String, String>) -> std::io::Result<()> {
    regular(dir)?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().into_string().map_err(|_| std::io::ErrorKind::InvalidData)?;
        let rel = format!("{prefix}{name}");
        let meta = regular(&entry.path())?;
        if meta.is_dir() {
            inventory(&entry.path(), &format!("{rel}/"), paths)?;
        } else if meta.is_file() && rel.to_ascii_lowercase().ends_with(".wad.client") {
            paths.insert(rel.to_ascii_lowercase(), rel);
        }
    }
    Ok(())
}

fn stamp(game: &Path, name: &str) -> Option<(u64, SystemTime)> {
    let mut path = game.to_owned();
    let mut meta = regular(game).ok()?;
    for part in ["DATA", "FINAL"].into_iter().chain(name.split('/')) {
        path.push(part);
        meta = regular(&path).ok()?;
    }
    Some((meta.len(), meta.modified().ok()?))
}

fn compare(
    game: &Path,
    state: &Path,
    manifest: &str,
    hashes: [&str; 3],
    digest: impl Fn(&Path) -> anyhow::Result<String>,
) -> Value {
    let Some(root) = game.parent().filter(|_| game.is_absolute()) else {
        return json!({"status":"error","files":[],"message":"Confira a pasta Game nas configurações."});
    };
    let before = identity::snapshot(root);
    let known = before.as_ref().is_some_and(|version| version.matches(manifest));
    let dir = game.join("DATA/FINAL");
    let mut paths = BTreeMap::new();
    if regular(game).and_then(|_| regular(&game.join("DATA"))).and_then(|_| inventory(&dir, "", &mut paths)).is_err() {
        return json!({"status":"error","files":[],"message":"Não foi possível listar os arquivos do jogo com segurança."});
    }
    let mut targets: BTreeMap<_, _> =
        NAMES.into_iter().chain(INCIDENT).map(|s| (s.to_ascii_lowercase(), s.to_owned())).collect();
    let events = history::read(state);
    let mut incomplete = events.is_err();
    let labels: BTreeSet<_> = events.unwrap_or_default().into_iter().flat_map(|event| event.files).collect();
    for label in labels {
        let key = label.replace('\\', "/").to_ascii_lowercase();
        if !key.ends_with(".wad.client")
            || key.split('/').any(|s| matches!(s, "" | "." | "..") || s.contains(':') || s.contains(char::is_control))
        {
            incomplete = true;
            continue;
        }
        // Older history stored only basenames. Include every candidate, even when names collide.
        if !key.contains('/') {
            let mut found = false;
            for (rel, name) in &paths {
                if rel.rsplit('/').next() == Some(key.as_str()) {
                    targets.insert(rel.clone(), name.clone());
                    found = true;
                }
            }
            if found {
                continue;
            }
        }
        targets.entry(key).or_insert(label);
    }

    let mut files = Vec::new();
    let stamps: Vec<_> = targets.keys().map(|key| paths.get(key).and_then(|name| stamp(game, name))).collect();
    for ((key, fallback), initial) in targets.iter().zip(&stamps) {
        let name = paths.get(key).unwrap_or(fallback);
        let sha = if initial.is_some() && stamp(game, name) == *initial { digest(&dir.join(name)).ok() } else { None };
        let expected = NAMES.iter().position(|s| s.eq_ignore_ascii_case(key)).filter(|_| known).map(|i| hashes[i]);
        let status = match (sha.as_deref(), expected) {
            (None, _) => "error",
            (_, None) => "unknown",
            (Some(s), Some(hash)) if s == hash => "match",
            _ => "mismatch",
        };
        files.push(json!({"name":name,"status":status,"sha256":sha}));
    }
    if before != identity::snapshot(root) {
        return json!({"status":"error","files":[],"message":"A versão mudou durante a leitura. Verifique novamente."});
    }
    // The first file may change while the others are still being hashed.
    for ((key, initial), file) in targets.keys().zip(stamps).zip(&mut files) {
        if let Some(name) = paths.get(key) {
            if initial != stamp(game, name) {
                *file = json!({"name":name,"status":"error","sha256":null});
            }
        }
    }
    let (status, message) = if incomplete {
        ("error", "Histórico incompleto ou inválido. A lista de arquivos pode estar incompleta.")
    } else if files.iter().any(|f| f["status"] == "error") {
        ("error", "Arquivo ausente, inacessível ou alterado durante a leitura. Verifique novamente ou repare pelo Riot Client.")
    } else if files.iter().any(|f| f["status"] == "mismatch") {
        ("mismatch", "Há diferenças em relação à cópia local após o reparo. Repare o jogo pelo Riot Client.")
    } else if files.iter().any(|f| f["status"] == "unknown") {
        ("unknown", "Falta referência para um ou mais arquivos nesta versão, plataforma e idioma. Confira a instalação pelo Riot Client.")
    } else {
        ("match", "Os arquivos coincidem com a referência local após o reparo de 30/12/2026. A comparação não certifica a instalação pela Riot.")
    };
    json!({"status":status,"message":message,"files":files})
}
#[cfg(test)]
mod tests {
    use super::*;

    fn row<'a>(result: &'a Value, name: &str) -> &'a Value {
        result["files"].as_array().unwrap().iter().find(|f| f["name"] == name).unwrap()
    }

    #[test]
    fn local_reference_requires_same_version_and_stable_file_bytes() {
        let root = std::env::temp_dir().join(format!("skinlabs_reference_{}", std::process::id()));
        let game = root.join("Game");
        let dir = game.join("DATA/FINAL");
        for name in NAMES.into_iter().chain(INCIDENT).chain([
            "A/Old.wad.client",
            "B/Old.wad.client",
            "A/New.wad.client",
            "B/New.wad.client",
        ]) {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"stock").unwrap();
        }
        let marker = root.join("Game.ok");
        let index = root.join("Game.manifest");
        fs::write(&marker, format!("{RELEASE}\r\npt_BR\r\nwindows\r\n")).unwrap();
        fs::write(&index, b"version").unwrap();
        let manifest = sha256_file(&index).unwrap();
        let files = NAMES.map(|name| dir.join(name));
        let hash = sha256_file(&files[0]).unwrap();
        let hashes = [hash.as_str(); 3];
        let run = || compare(&game, &root, &manifest, hashes, sha256_file);
        let result = run();
        assert_eq!(result["status"], "unknown");
        assert_eq!(result["files"].as_array().unwrap().len(), 7);
        for name in NAMES {
            assert_eq!(row(&result, name)["status"], "match");
        }
        for name in INCIDENT {
            assert_eq!(row(&result, name)["status"], "unknown");
            assert_eq!(row(&result, name)["sha256"], hash);
        }
        let history = root.join("wad_history.json");
        let write_history = |labels: &[&str]| {
            fs::write(
                &history,
                json!([{"at_unix":1,"mod_name":"example","action":"applied","files":labels}]).to_string(),
            )
            .unwrap();
        };
        write_history(&["old.wad.client", r"A\New.wad.client", "UI.wad.client", "Map11.wad.client"]);
        let result = run();
        assert_eq!(result["files"].as_array().unwrap().len(), 10);
        for name in ["A/Old.wad.client", "B/Old.wad.client", "A/New.wad.client"] {
            assert_eq!(row(&result, name)["status"], "unknown");
            assert_eq!(row(&result, name)["sha256"], hash);
        }
        write_history(&[
            "../private.wad.client",
            r"C:\private.wad.client",
            "/absolute.wad.client",
            "x:stream.wad.client",
        ]);
        let result = compare(&game, &root, &manifest, hashes, |file| {
            assert!(file.starts_with(&dir));
            assert!(!file.ends_with("private.wad.client"));
            sha256_file(file)
        });
        assert_eq!(result["status"], "error");
        assert_eq!(result["files"].as_array().unwrap().len(), 7);
        fs::write(&history, b"malformed").unwrap();
        assert_eq!(run()["status"], "error");
        fs::remove_file(&history).unwrap();

        fs::write(&files[1], b"other").unwrap();
        assert_eq!(run()["status"], "mismatch");
        let changed = compare(&game, &root, &manifest, hashes, |file| {
            if file == files[1] {
                fs::write(&files[0], b"changed")?;
            }
            sha256_file(file)
        });
        assert_eq!(row(&changed, NAMES[0])["status"], "error");
        assert!(row(&changed, NAMES[0])["sha256"].is_null());
        let changed = compare(&game, &root, &manifest, hashes, |file| {
            if file == files[2] {
                fs::write(&index, b"new version")?;
            }
            sha256_file(file)
        });
        assert_eq!(changed["status"], "error");
        assert!(changed["files"].as_array().unwrap().is_empty());
        let result = run();
        assert_eq!(result["status"], "unknown");
        assert_eq!(row(&result, NAMES[2])["sha256"], hash);
        fs::write(&index, b"version").unwrap();
        fs::write(marker, format!("{RELEASE}\nen_US\nwindows")).unwrap();
        assert_eq!(run()["status"], "unknown");
        fs::remove_file(&files[2]).unwrap();
        assert_eq!(run()["status"], "error");
        fs::remove_dir_all(root).unwrap();
    }
}
