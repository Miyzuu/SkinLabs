use super::checks::*;
use super::client::*;
use super::close::*;
use super::containers::*;
use super::http::*;
use super::jobs::*;
use super::last_match::says_corrupt;
use super::library::*;
use super::messages::*;
use super::notes::*;
use super::repair::*;
use super::routes::*;
use super::settings::*;
use super::startup::*;
use super::state::*;
use super::update::{check_sum, newer, swap};
use super::view::*;
use crate::apply::state::tests::shared::Applied;
use crate::catalog::Catalog;
use crate::game::livecheck::GameMode;
use crate::planning::prepare::Repairs;
use crate::planning::stack_solver::pool::SizeRefusal;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;

mod identity;
mod incident_flow;
mod recovery;

#[path = "integrity_tests.rs"]
mod integrity_tests;

/// The local server only answers its own page: right Host, same Origin, launch token on API
/// calls (thumbnails and the page itself excepted).
#[test]
fn requests_need_host_origin_and_token() {
    let h = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    };
    let ok = h(&[("host", "127.0.0.1:4242"), ("origin", "http://127.0.0.1:4242"), (TOKEN_HEADER, "tok")]);
    assert!(request_refusal("POST", "/api/toggle", &ok, 4242, "tok").is_none());
    assert!(request_refusal(
        "GET",
        "/api/state",
        &h(&[("host", "localhost:4242"), (TOKEN_HEADER, "tok")]),
        4242,
        "tok"
    )
    .is_none());
    // Page, logo, portraits and thumbnails need no token (an <img> cannot send it).
    for p in ["/", "/style.css", "/app.js", "/logo.png", "/champion/x", "/api/thumb/x"] {
        assert!(request_refusal("GET", p, &h(&[("host", "127.0.0.1:4242")]), 4242, "tok").is_none(), "{p}");
    }
    // DNS rebinding (foreign Host), cross-site Origin, missing or wrong token: refused.
    assert!(request_refusal("GET", "/", &h(&[("host", "evil.example:4242")]), 4242, "tok").is_some());
    assert!(request_refusal("GET", "/", &h(&[]), 4242, "tok").is_some());
    let cross = h(&[("host", "127.0.0.1:4242"), ("origin", "https://evil.example"), (TOKEN_HEADER, "tok")]);
    assert!(request_refusal("POST", "/api/toggle", &cross, 4242, "tok").is_some());
    assert!(request_refusal("POST", "/api/restore", &h(&[("host", "127.0.0.1:4242")]), 4242, "tok").is_some());
    assert!(request_refusal(
        "GET",
        "/api/state",
        &h(&[("host", "127.0.0.1:4242"), (TOKEN_HEADER, "nope")]),
        4242,
        "tok"
    )
    .is_some());
    assert!(request_refusal("POST", "/api/thumb/x", &h(&[("host", "127.0.0.1:4242")]), 4242, "tok").is_some());
    // The served page carries the token, and tokens differ per launch.
    assert_eq!(INDEX_HTML.matches(TOKEN_PLACEHOLDER).count(), 1);
    assert_eq!(INDEX_HTML.matches(THEME_PLACEHOLDER).count(), 1);
    let (a, b) = (launch_token(), launch_token());
    assert_eq!(a.len(), 64);
    assert_ne!(a, b);
}

#[test]
fn game_mode_setting() {
    // Settings saved before the setting existed: default (every mode played).
    let old: UiSettings = serde_json::from_str(r#"{"game_dir":"C:/x","locale":"fr_FR"}"#).unwrap();
    assert_eq!(old.disabled_modes, None);
    assert!(old.disabled().is_empty());
    // Unknown keys are ignored, "tft" and "map22" (saved before TFT was removed) included.
    let s = UiSettings {
        disabled_modes: Some(vec!["map453".into(), "bogus".into(), "tft".into(), "map22".into()]),
        ..old.clone()
    };
    assert_eq!(s.disabled(), vec![GameMode::OtherMap(453)]);
    let all = UiSettings { disabled_modes: Some(Vec::new()), ..old };
    assert!(all.disabled().is_empty());

    let universe = [GameMode::SummonersRift, GameMode::Aram, GameMode::Arena, GameMode::OtherMap(453)];
    // Unticking ARAM on an install without Map453 keeps an earlier Map453 choice.
    let no_453 = [GameMode::SummonersRift, GameMode::Aram, GameMode::Arena];
    let d = disabled_after_choice(&no_453, &[GameMode::SummonersRift, GameMode::Arena], &[GameMode::OtherMap(453)]);
    assert_eq!(d, vec![GameMode::Aram, GameMode::OtherMap(453)]);
    // Ticking everything the install has: only choices outside it stay.
    assert_eq!(disabled_after_choice(&no_453, &no_453, &[GameMode::OtherMap(453)]), vec![GameMode::OtherMap(453)]);
    assert!(disabled_after_choice(&universe, &universe, &[GameMode::OtherMap(453)]).is_empty());
}

/// An app over an empty state folder `magnolia_ui_<name>_<pid>`, which it returns too.
fn test_app(name: &str) -> (SharedApp, PathBuf) {
    let dir = std::env::temp_dir().join(format!("magnolia_ui_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let app = SharedApp {
        allow_game_writes: true,
        catalog: RwLock::new(Arc::new(Catalog::default())),
        catalog_note: Mutex::default(),
        state_dir: dir.clone(),
        home: None,
        mods: Mutex::new(Vec::new()),
        settings: Mutex::new(UiSettings {
            game_dir: "C:/nowhere".into(),
            locale: "fr_FR".into(),
            disabled_modes: Some(vec!["map453".into()]),
            allow_reduced_textures: false,
            tutorial_seen: false,
            look: Look::default(),
        }),
        job: Mutex::new(JobStatus::default()),
        patcher_active: Mutex::new(false),
        sync_pending: Mutex::new(false),
        league_cache: Mutex::new((false, std::time::Instant::now())),
        conditions_cache: Mutex::new(HashMap::new()),
        files: Mutex::default(),
        checking: Mutex::default(),
        refused: Mutex::default(),
        outdated: Mutex::default(),
        patch_notice: Mutex::new(None),
        missing: Mutex::default(),
        modes: Mutex::new(vec![GameMode::SummonersRift, GameMode::Aram, GameMode::OtherMap(453)]),
        mode_warnings: Mutex::new(BTreeMap::new()),
        mod_notes: Mutex::new(BTreeMap::new()),
        update: Mutex::default(),
        setup: Mutex::default(),
        token: "t".into(),
        client: Default::default(),
    };
    (app, dir)
}

#[test]
fn consent_blocks_actions_before_acceptance() {
    let (app, dir) = test_app("consent");
    let app = Arc::new(app);
    let marker = dir.join("consent.txt");
    fs::write(&marker, "skinlabs-risk-v2").unwrap();
    let consent = Consent::new(&app, "");
    assert!(!consent.accepted());
    for (path, payload) in [
        ("/api/look", serde_json::json!({"dark": false})),
        ("/api/patcher/start", serde_json::json!({})),
        ("/api/consent", serde_json::json!({"accepted": false})),
        ("/api/consent", serde_json::json!({"accepted": "yes"})),
    ] {
        let req = Request { method: "POST".into(), path: path.into(), body: payload.to_string().into_bytes() };
        super::routes::answer(&app, &req, &consent);
    }
    assert!(app.settings.lock().unwrap().look.dark);
    assert!(!app.job.lock().unwrap().running);
    assert_eq!(fs::read_to_string(marker).unwrap(), "skinlabs-risk-v2");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn custom_cover_is_validated_and_saved() {
    let (app, dir) = test_app("cover");
    app.mods.lock().unwrap().push(library_mod("briar", Path::new("briar.fantome"), false));
    assert!(edit_mod(&app, &serde_json::json!({"id": "briar", "cover": [0]})).is_err());
    let edit = serde_json::json!({"id": "briar", "cover": vec![128u8; 240 * 240 * 4]});
    assert!(edit.to_string().len() < 1024 * 1024);
    edit_mod(&app, &edit).unwrap();
    let (mime, image) = super::preview::thumbnail(&app, "briar").unwrap();
    assert_eq!(mime, "image/png");
    assert!(image.starts_with(b"\x89PNG"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "interactive Google login and real Drive upload of a test fixture"]
fn drive_live_fixture() -> anyhow::Result<()> {
    use super::cloud::handle;
    use serde_json::json;
    let email = std::env::var("SKINLABS_TEST_ACCOUNT")?;
    let (src, dir) = test_app("drive_send");
    let (dst, target) = test_app("drive_receive");
    let src = Arc::new(src);
    let dst = Arc::new(dst);
    let sample = PathBuf::from(std::env::var_os("SKINLABS_SAMPLE").unwrap());
    let Imported::New(item) = import_mod(&src, &sample)? else { panic!() };
    edit_mod(&src, &json!({"id":item.id,"name":"Teste SkinLabs","cover":vec![128u8;240*240*4]}))?;
    change_look(&src, &json!({"skin_list":true}));
    let config = dir.join("google-desktop.json");
    fs::copy(PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("SkinLabs/google-desktop.json"), &config)?;
    let user = handle(&src, &json!({"action":"google"}));
    fs::remove_file(config)?;
    anyhow::ensure!(user?["email"] == email, "Wrong account");
    println!("Account verified");
    let before = handle(&src, &json!({"action":"list"}))?;
    handle(&src, &json!({"action":"push","email":email}))?;
    println!("Upload verified");
    let after = handle(&src, &json!({"action":"list"}))?;
    let added: Vec<_> = after["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| !before["files"].as_array().unwrap().iter().any(|b| a["id"] == b["id"]))
        .collect();
    assert_eq!(added.len(), 1);
    handle(&dst, &json!({"action":"pull","email":email,"id":added[0]["id"]}))?;
    let saved = dst.mods.lock().unwrap()[0].clone();
    assert_eq!(fs::read(&saved.mod_path)?, fs::read(sample)?);
    assert!(dst.settings.lock().unwrap().look.skin_list);
    assert_eq!(super::preview::thumbnail(&dst, &saved.id), super::preview::thumbnail(&src, &item.id));
    fs::remove_dir_all(dir)?;
    fs::remove_dir_all(target)?;
    Ok(())
}

#[test]
#[ignore = "uses a local sample and Microsoft Defender"]
fn cloud_roundtrip_keeps_covers_and_preferences_private() {
    let (source, dir) = test_app("cloud-source");
    let (dest, target) = test_app("cloud-target");
    let sample = PathBuf::from(std::env::var_os("SKINLABS_SAMPLE").unwrap());
    let Imported::New(item) = import_mod(&source, &sample).unwrap() else { panic!() };
    change_look(&source, &serde_json::json!({"skin_list": true}));
    edit_mod(&source, &serde_json::json!({"id":item.id,"name":"Teste","cover":vec![128u8;240*240*4]})).unwrap();
    let path = dir.join("backup.zip");
    super::cloud::pack(&source, fs::File::create(&path).unwrap()).unwrap();
    let bytes = fs::read(&path).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("mod_path"));
    let dest = Arc::new(dest);
    super::cloud::restore(&dest, fs::File::open(&path).unwrap(), &target).unwrap();
    let id = dest.mods.lock().unwrap()[0].id.clone();
    assert_eq!(dest.mods.lock().unwrap()[0].name, "Teste");
    assert!(dest.settings.lock().unwrap().look.skin_list);
    assert_eq!(super::preview::thumbnail(&dest, &id), super::preview::thumbnail(&source, &item.id));
    fs::remove_dir_all(dir).unwrap();
    fs::remove_dir_all(target).unwrap();
}

/// The look of the page is saved, one choice at a time, and changes nothing else.
#[test]
fn look_is_saved() {
    let (app, dir) = test_app("look");
    let read = |json: &str| serde_json::from_str::<UiSettings>(json).unwrap().look;
    let old = read(r#"{"game_dir":"C:/x","locale":"fr_FR"}"#);
    assert!(old.dark && !old.skin_list, "settings of older versions");
    assert!(read(r#"{"game_dir":"C:/x","locale":"fr_FR","look":{"dark":true}}"#).dark);

    *app.patcher_active.lock().unwrap() = true;
    assert_eq!(page_state(&app)["settings"]["tutorial_seen"], false);
    change_look(&app, &serde_json::json!({"tutorial_seen": true}));
    change_look(&app, &serde_json::json!({"skin_list": true}));
    change_look(&app, &serde_json::json!({"dark": false}));
    change_look(&app, &serde_json::json!({"dark": "no"}));
    assert_eq!(
        page_state(&app)["settings"]["look"],
        serde_json::json!({"dark": false, "skin_list": true, "hide_locked": true})
    );
    let saved = read(&fs::read_to_string(dir.join("ui_settings.json")).unwrap());
    assert!(!saved.dark && saved.skin_list && saved.hide_locked);
    let settings: UiSettings = serde_json::from_slice(&fs::read(dir.join("ui_settings.json")).unwrap()).unwrap();
    assert!(settings.tutorial_seen);
    assert!(!*app.sync_pending.lock().unwrap());
    let _ = fs::remove_dir_all(&dir);
}

/// The reduced-texture setting: on by default, saved and read back, and changing it (only then)
/// asks for the same re-sync as the game-mode setting.
#[test]
fn reduced_texture_setting_is_saved_and_resyncs() {
    let (app, dir) = test_app("reduce");
    let pending = || std::mem::take(&mut *app.sync_pending.lock().unwrap());
    assert_eq!(page_state(&app)["settings"]["allow_reduced_textures"], false);
    // Never chosen: on. Turned off: stays off.
    let read = |json: &str| serde_json::from_str::<UiSettings>(json).unwrap().allow_reduced_textures;
    assert!(read(r#"{"game_dir":"C:/x","locale":"fr_FR"}"#));
    assert!(!read(r#"{"game_dir":"C:/x","locale":"fr_FR","allow_reduced_textures":false}"#));

    // Patcher off: saved, nothing to sync.
    change_settings(&app, &serde_json::json!({"allow_reduced_textures": true})).unwrap();
    assert!(!pending());
    assert_eq!(page_state(&app)["settings"]["allow_reduced_textures"], true);
    let saved: UiSettings = serde_json::from_slice(&fs::read(dir.join("ui_settings.json")).unwrap()).unwrap();
    assert!(saved.allow_reduced_textures);
    assert_eq!(
        (saved.game_dir.as_str(), saved.locale.as_str()),
        ("C:/nowhere", "fr_FR"),
        "absent fields keep their value"
    );
    assert_eq!(saved.disabled_modes, Some(vec!["map453".to_string()]));

    // Older settings cannot opt out of restoration.
    let old: UiSettings =
        serde_json::from_str(r#"{"game_dir":"C:/x","locale":"fr_FR","stop_on_close":false}"#).unwrap();
    assert!(serde_json::to_value(old).unwrap().get("stop_on_close").is_none());

    // Patcher on: only a change re-syncs, either way.
    *app.patcher_active.lock().unwrap() = true;
    for (value, sync) in [(true, false), (false, true), (false, false), (true, true)] {
        change_settings(&app, &serde_json::json!({"allow_reduced_textures": value})).unwrap();
        assert_eq!(pending(), sync, "set to {value}");
    }
    change_settings(&app, &serde_json::json!({"locale": "fr_FR"})).unwrap();
    assert!(!pending() && app.settings.lock().unwrap().allow_reduced_textures);
    let _ = fs::remove_dir_all(&dir);
}

/// The settings dialog has the toggle, fills it and sends it.
#[test]
fn page_has_the_reduced_texture_toggle() {
    assert_eq!(INDEX_HTML.matches(r#"id="reduceTextures""#).count(), 1);
    assert!(INDEX_HTML.contains("Diminuir a qualidade das texturas quando um mod não couber"));
    assert!(APP_JS.contains("getElementById('reduceTextures').checked = !!state.settings.allow_reduced_textures"));
    assert!(APP_JS.contains("allow_reduced_textures: document.getElementById('reduceTextures').checked"));
}

/// The dialog of a new version has all the page fills in.
#[test]
fn page_offers_a_new_version() {
    for id in ["updateOverlay", "updateVersion", "updateCurrent", "updateError", "updateNews", "updateNow"] {
        assert_eq!(INDEX_HTML.matches(&format!(r#"id="{id}""#)).count(), 1, "{id}");
        assert!(APP_JS.contains(id), "{id}");
    }
}

/// A refusal in plain words: the setting that may lift it only for size and while it is off, the
/// technical message apart.
#[test]
fn refusals_are_explained_in_plain_words() {
    let size: anyhow::Error = SizeRefusal("3 file(s) do not fit: a.tex (needs 97 MB)".into()).into();
    let p = cannot_install("Yone", &size.context("'Yone': cannot plan the yone skin"), false);
    assert!(
        p.text.starts_with("Yone can't be installed: some of its files are too big") && p.text.contains(REDUCE_SETTING),
        "{}",
        p.text
    );
    assert_eq!(p.details, "'Yone': cannot plan the yone skin: 3 file(s) do not fit: a.tex (needs 97 MB)");
    let size: anyhow::Error = SizeRefusal("x".into()).into();
    assert!(!cannot_install("Yone", &size, true).text.contains("Settings"), "the setting is on already");
    // The file two mods share has the name either of them knows it by.
    let (a, b) = (library_mod("a", Path::new("a"), true), library_mod("b", Path::new("b"), true));
    let same = "a was turned off, because b was turned on after it and both change the same game file";
    assert_eq!(
        replaced(&a, &b, ["map11 (0123456789abcdef)", "map11.wad.client:data/maps/map11.bin"]),
        format!("{same}, map11.bin.")
    );
    assert_eq!(replaced(&a, &b, ["0123456789abcdef", ""]), format!("{same}."));
    assert!(does_not_fit("Yone", &size, false).text.contains("isn't enough room"));
    for (technical, plain) in [
        ("UNHANDLED: no unused shader slot of the game is large enough for its custom shader 'a/toon' (4 files; the game has 33 unused shaders)", "too big for the space"),
        ("UNHANDLED: custom shader 'a/toon' is missing its PS index file (x)", "is incomplete"),
        ("the game files could not be searched for unused shader slots", "could not read all of the game's files"),
        ("the mod file cannot be read: cannot open x", "import it again"),
        ("this game has no zed skin 99 (it has: 0, 1)", "doesn't have the skin it is for"),
        ("UNHANDLED: 4 file(s) cannot be placed: a.wad.client:0123456789abcdef: no BIN names it", "left them all out"),
    ] {
        let p = cannot_install("Zed", &anyhow::anyhow!(technical), false);
        assert!(p.text.contains(plain) && !p.text.contains("UNHANDLED") && !p.text.contains("Settings may"), "{}", p.text);
        assert_eq!(p.details, technical);
    }
    // Messages meant to be read stay as they are; others get a sentence.
    assert_eq!(Problem::stopped(&Plain(LEAGUE_RUNS.into()).into()), Problem::plain(LEAGUE_RUNS));
    let p = Problem::stopped(&anyhow::anyhow!("os error 5"));
    assert!(p.text.contains("could not be changed") && p.details == "os error 5");
}

#[test]
fn state_lists_modes_and_hides_mode_warnings_without_applied_mods() {
    let (app, dir) = test_app("state");
    app.update_mode_warnings(|m| {
        m.insert("c:/mods/a.fantome".into(), vec!["a: x: not safe in Brawl/event maps (Map453) (disabled game mode(s)): y — turn the patcher off before playing Brawl/event maps (Map453)".into()]);
    });
    assert!(dir.join("mode_warnings.json").is_file());
    let st = page_state(&app);
    let modes = st["settings"]["modes"].as_array().unwrap();
    let played: Vec<(String, bool)> =
        modes.iter().map(|m| (m["key"].as_str().unwrap().to_string(), m["played"].as_bool().unwrap())).collect();
    assert_eq!(played, vec![("sr".into(), true), ("aram".into(), true), ("map453".into(), false)]);
    // No mod applied: nothing to warn about.
    assert!(st["mode_warnings"].as_array().unwrap().is_empty());
    assert!(st["unsafe_modes"].as_array().unwrap().is_empty());

    // An applied mod installed without some files: its card says so (the list for the tooltip).
    let lib = |id: &str, path: &str| library_mod(id, Path::new(path), true);
    *app.mods.lock().unwrap() = vec![lib("a", "C:/mods/A.fantome"), lib("b", "C:/mods/b.fantome")];
    let state = serde_json::json!({
        "applied_at_unix": 0, "mod_name": "a", "mod_path": "C:/mods/A.fantome", "champion": "", "skin_id": 0,
        "game_dir": "C:/nowhere", "replaced_wads": [], "patched_slots": [],
        "applied_mods": [{"mod_name": "a", "mod_path": "C:/mods/A.fantome", "champion": "", "skin_id": 0}],
        "skipped_files": {"c:/mods/a.fantome": ["kassadin.wad.client:14876241d362902d: not referenced by any BIN and too big"]}
    });
    fs::write(dir.join("active_state.json"), state.to_string()).unwrap();
    let st = page_state(&app);
    let mods = st["mods"].as_array().unwrap();
    assert_eq!(mods[0]["skipped"].as_array().unwrap().len(), 1);
    assert!(mods[1]["skipped"].as_array().unwrap().is_empty(), "not applied: nothing shown");
    // Card notes: only for applied mods, always present as an array.
    assert!(mods[0]["warnings"].as_array().unwrap().is_empty());
    app.update_mod_notes(|m| {
        let notes = |s: &str| Notes { important: vec![s.into()], minor: vec![format!("minor {s}")] };
        m.insert("c:/mods/a.fantome".into(), notes("1 note."));
        m.insert("c:/mods/b.fantome".into(), notes("not shown"));
    });
    assert!(dir.join("mod_notes.json").is_file());
    let st = page_state(&app);
    let mods = st["mods"].as_array().unwrap();
    assert_eq!(
        (&mods[0]["warnings"], &mods[0]["notes"]),
        (&serde_json::json!(["1 note."]), &serde_json::json!(["minor 1 note."]))
    );
    assert!(mods[1]["warnings"].as_array().unwrap().is_empty(), "not applied: nothing shown");
    // The mod's settings are the user's choice, kept in the library file.
    assert_eq!(st["categories"].as_array().unwrap().len(), 12);
    let edit = |v: serde_json::Value| edit_mod(&app, &v);
    edit(serde_json::json!({"id": "a", "name": " My mod ", "category": "loading_screen"})).unwrap();
    // All or none: a bad value changes nothing.
    for bad in [
        serde_json::json!({"id": "a", "name": "x", "category": "invalid_category"}),
        serde_json::json!({"id": "a", "name": "  "}),
        serde_json::json!({"id": "gone", "name": "x"}),
    ] {
        assert!(edit(bad).is_err());
    }
    let shown = |app: &SharedApp| page_state(app)["mods"][0].clone();
    let m = shown(&app);
    assert_eq!((&m["name"], &m["category"]), (&"My mod".into(), &"loading_screen".into()));
    edit(serde_json::json!({"id": "a", "category": "ui"})).unwrap();
    assert_eq!((&shown(&app)["name"], &shown(&app)["category"]), (&"My mod".into(), &"ui".into()));
    let saved = fs::read_to_string(dir.join("library.json")).unwrap();
    assert!(saved.contains("\"My mod\"") && saved.contains("\"ui\""));
    // Card notes never reach the global banner.
    assert!(st["job"]["warnings"].as_array().unwrap().is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mod_warnings_are_condensed_and_deduplicated() {
    let reloc = "3 relocated file(s) are also named by files that do not follow the move (not BINs, or BINs also loaded in games without this file): \
            kayn.wad.client:assets/characters/kayn/hud/icons2d/kayn_passive_ass.dds is named by ui.wad.client:0123456789abcdef (luaobj), which keeps showing the original; \
            kayn.wad.client:assets/characters/kayn/hud/icons2d/kayn_r1_primary.dds is named by ui.wad.client:0123456789abcdef (luaobj), which keeps showing the original; \
            kayn.wad.client:assets/characters/kayn/hud/icons2d/kayn_passive_slay.dds is named by ui.wad.client:fedcba9876543210 (luaobj), which keeps showing the original";
    let raw: Vec<String> = vec![
        // The same note with and without its part labels.
        format!("kayn skin: kayn skin0: {reloc}"),
        format!("kayn skin0: {reloc}"),
        "file overrides: 203 file(s) target paths that don't exist in this patch and nothing references them; they would have no effect and are not installed: scripts.wad.client:0123456789abcdef, scripts.wad.client:fedcba9876543210".into(),
        "kassadin skin: kassadin skin0: 2 file(s) written in place share their stored data with other paths of the same WAD (Riot stores identical files once), which change too: a.tex (1 other path(s)), b.tex (1 other path(s))".into(),
        "file overrides: 4 archive member(s) are not mod content and are not installed: readme.txt; preview.png; x; y".into(),
        "kayn skin: 15 of its skins are not in this game version".into(),
        "file overrides: 1 file(s) skipped: not referenced by any BIN and too big for (or not in) their stock slot, so the game would keep the original: kassadin.wad.client:14876241d362902d".into(),
        "1 file(s) skipped: not referenced by any BIN and too big for (or not in) their stock slot, so the game would keep the original: kassadin.wad.client:14876241d362902d".into(),
        "kayn skin: x: not safe in ARAM (disabled game mode(s)): y — turn the patcher off before playing ARAM".into(),
    ];
    let out = summarize_mod_warnings(&raw);
    assert_eq!(
        out.important,
        vec![
            "3 icon/asset(s) (kayn_passive_ass.dds, kayn_r1_primary.dds, kayn_passive_slay.dds) may keep the default look in some places (HUD scripts, the game's startup screens, or games without them).".to_string(),
        ]
    );
    assert_eq!(
        out.minor,
        vec![
            "203 unused file(s) from an older patch were skipped (no effect in-game).".to_string(),
            "2 replaced file(s) share data with another stock path (both update together).".to_string(),
            "4 extra non-mod file(s) in the archive were ignored.".to_string(),
            "15 of its skins don't exist in the game.".to_string(),
            "1 file(s) the game never uses were left out.".to_string(),
        ]
    );
    // What a skin mod or an interface mod always says, added up over its parts; only what shows matters.
    let out = summarize_mod_warnings(&[
        "file overrides: 2000 oversized texture(s) were resized to match their stock slot size so they fit in place".into(),
        "UI game_data: 108 oversized texture(s) were resized to match their stock slot size so they fit in place".into(),
        "file overrides: 1 shared stock texture slot(s) had conflicting mod variants (kept one variant in place)".into(),
        "file overrides: 3 texture(s) live in subchunked stock slots and kept their default look".into(),
        "katarina skin0: 1079 file(s) not installed: only files of other WADs (other champions, other maps) name them, and those keep using the original: katarina.wad.client:0011255286603853 (not present in stock katarina.wad.client)".into(),
        "88 file(s) are in the mod twice (as .dds and .tex, or in two WADs); the one the mod's files load is used.".into(),
        "ezreal skin0: 1 file(s) not installed: only stock files this mod replaces use them, and they are too big for their stock slot: x.wad.client:0123456789abcdef".into(),
    ]);
    assert_eq!(out.important, ["3 texture(s) can't be replaced and keep their default look."]);
    assert_eq!(
        out.minor,
        [
            "2108 texture(s) were resized to the size the game has room for.",
            "1 texture(s) the game stores only once came in several versions: one was used.",
            "1079 file(s) meant for other champions or maps were left out.",
            "88 file(s) are in the mod twice: the one its other files load is used.",
            "1 file(s) nothing in the game needs any more were left out.",
        ]
    );
    let out = summarize_mod_warnings(&raw);
    // No hash walls, no part labels, nothing listed twice.
    for line in out.important.iter().chain(&out.minor) {
        assert!(
            !line.contains("wad.client:") && !line.contains("skin0:") && !line.contains("file overrides:"),
            "{line}"
        );
    }
    assert_eq!(summarize_mod_warnings(&[]), Notes::default());
    // Labels only come off the front; other notes keep their text.
    assert_eq!(strip_part_prefixes("kayn skin: kayn skin12: also piggybacked on x"), "also piggybacked on x");
    assert_eq!(strip_part_prefixes("UI game_data: 2 slots"), "2 slots");
    assert_eq!(strip_part_prefixes("note: kayn skin: y"), "note: kayn skin: y");
}

/// A mod is outdated when something of it had to be repaired, or when it counts on more files that are missing
/// than when it was first looked at.
#[test]
fn outdated_mods_are_marked() {
    let found = |done, left, missing| Repairs { done, left, missing, never_there: 0 };
    let says = |r: Repairs, at_first| outdated(&r, at_first).map(|o| (o.repaired, o.text.contains("newer version")));
    assert_eq!(says(found(0, 0, 0), 0), None);
    assert_eq!(says(found(0, 0, 3), 3), None, "its author left them out");
    assert_eq!(says(found(9, 0, 0), 0), Some((true, false)));
    assert_eq!(says(found(9, 0, 1), 1), Some((false, true)));
    assert_eq!(says(found(0, 2, 0), 0), Some((false, true)));
    assert_eq!(says(found(0, 0, 4), 3), Some((false, true)), "an update of the game took one away");
    assert!(outdated(&found(1, 1, 0), 0).unwrap().text.contains("1 part of it no longer works:"));
    // What its author left out is said, but is no reason to look for a newer version.
    let without = |never_there, r: Repairs| Repairs { never_there, ..r };
    assert_eq!(says(without(4, found(0, 0, 0)), 0), None);
    assert_eq!(says(without(4, found(9, 0, 0)), 0), Some((true, false)));
    assert!(outdated(&without(4, found(9, 0, 0)), 0).unwrap().text.contains("names 4 files that were never in it"));
    assert!(outdated(&without(1, found(9, 1, 0)), 0).unwrap().text.contains("names a file that was never in it"));

    let (app, dir) = test_app("outdated");
    app.mods.lock().unwrap().push(library_mod("m", Path::new("m.fantome"), false));
    assert_eq!([3, 5].map(|now| app.missing_at_first("m", now)), [3, 3]);
    assert!(fs::read_to_string(dir.join("library.json")).unwrap().contains("\"missing_files\": 3"));
    let _ = fs::remove_dir_all(&dir);
}

/// The status line of the containers is short; the numbers are in its details.
#[test]
fn the_container_status_is_one_short_line() {
    let (app, dir) = test_app("catalog_note");
    let mut cat = Catalog::clone(&app.catalog());
    let n = cat.wads.len();
    cat.verified_fingerprint = String::new();
    let note = catalog_note(&cat, &dir);
    assert_eq!((note.text, note.details), (format!("{n} containers, not checked yet."), String::new()));
    cat.verified_fingerprint = "16.24.8469498+branch.releases-16-24.content.release#606f".into();
    let note = catalog_note(&cat, &dir);
    assert_eq!((note.text, note.details), (format!("{n} containers ready for League 16.24."), String::new()));
    let _ = fs::remove_dir_all(&dir);
}

/// Reduced textures: one line per amount, with a few names, whatever part they came from.
#[test]
fn reduced_textures_are_condensed() {
    let note = |how: &str, f: &str| format!("Texture reduced to {how} to fit: {f} (2048x2048 -> 1024x1024)");
    let raw = vec![
        note("half size", "assets/characters/x/a_tx_cm.tex"),
        note("half size", "0123456789abcdef"),
        note("half size", "assets/characters/x/b.dds"),
        note("a quarter of its size", "assets/characters/x/c.tex"),
        note("half size", "assets/characters/x/d.dds"),
        note("half size", "assets/characters/x/e.dds"),
        note("half size", "assets/characters/x/e.dds"),
        "Texture compressed at full size to fit: assets/characters/x/f.tex (22.4 MB -> 5.6 MB)".to_string(),
        "2 slots".to_string(),
    ];
    assert_eq!(
        summarize_mod_warnings(&raw).important,
        vec![
            "5 textures reduced to half size to fit (a_tx_cm.tex, b.dds, d.dds +2 more).",
            "1 texture reduced to a quarter of its size to fit (c.tex).",
            "1 texture compressed at full size to fit (f.tex).",
            "2 slots.",
        ]
    );
    assert_eq!(summarize_mod_warnings(&raw[1..2]).important, vec!["1 texture reduced to half size to fit."]);
    let two = ["a.tex", "b.tex"].map(|f| note("a quarter of its size", f));
    let two = summarize_mod_warnings(&two).important;
    assert_eq!(two, vec!["2 textures reduced to a quarter of their size to fit (a.tex, b.tex)."]);
}

/// An app over the install of `s`, with its mod in the library, enabled, and the patcher on.
fn app_with(name: &str, s: &Applied) -> (Arc<SharedApp>, PathBuf) {
    let (mut app, dir) = test_app(name);
    app.catalog = RwLock::new(Arc::new(s.catalog.clone()));
    app.state_dir = s.state_dir.clone();
    app.mods = Mutex::new(vec![library_mod("a", &s.archive, true)]);
    app.settings = Mutex::new(UiSettings {
        game_dir: s.game.to_string_lossy().into_owned(),
        locale: "fr_FR".into(),
        disabled_modes: None,
        allow_reduced_textures: false,
        tutorial_seen: false,
        look: Look::default(),
    });
    app.patcher_active = Mutex::new(true);
    (Arc::new(app), dir)
}

fn library_mod(id: &str, path: &Path, enabled: bool) -> LibraryMod {
    LibraryMod {
        id: id.into(),
        name: id.into(),
        author: String::new(),
        version: String::new(),
        category: "ui".into(),
        champion: None,
        skin_id: 0,
        format: "fantome".into(),
        file_size: 1,
        archive_sha256: None,
        mod_path: path.to_string_lossy().into_owned(),
        thumb_file: None,
        enabled,
        enabled_at: 0,
        added_at: 0,
        missing_files: None,
        available: true,
        skins: None,
        kind_known: true,
    }
}

/// Flip switches of `app` (adding the mods it does not have) and wait for the sync: which mods are on.
fn flip(app: &Arc<SharedApp>, s: &Applied, mods: &[(&str, bool)]) -> (JobStatus, Vec<String>) {
    {
        let mut lib = app.mods.lock().unwrap();
        for (id, on) in mods {
            if !lib.iter().any(|m| m.id == *id) {
                lib.push(library_mod(id, &s.mod_path(id), false));
            }
            turn_on(&mut lib, id, *on);
        }
    }
    trigger_reconcile(app.clone());
    let job = finished(app);
    let on = app.mods.lock().unwrap().iter().filter(|m| m.enabled).map(|m| m.id.clone()).collect();
    (job, on)
}

/// Of two mods that change the same thing, the one turned on last is in the game; the other is off, and
/// the page says so. Turned on again, it takes its place back.
#[test]
fn the_mod_turned_on_last_wins_a_clash() {
    let s = Applied::new("for_app_clash");
    let (app, dir) = app_with("clash", &s);
    s.rival("r", true);
    let (job, on) = flip(&app, &s, &[("r", true)]);
    assert_eq!(on, ["r"], "{job:?}");
    assert!(
        job.problems.is_empty()
            && job.notices.len() == 1
            && job.notices[0].starts_with("a was turned off, because r was turned on after it"),
        "{job:?}"
    );
    assert!(s.rival_shown() && !s.large_shown());
    // Next to a mod that has nothing to do with it.
    let (job, on) = flip(&app, &s, &[("b", true), ("a", true)]);
    assert_eq!(on, ["a", "b"], "{job:?}");
    assert!(s.shown() && s.shows("b") && job.notices.len() == 1, "{job:?}");
    // All of them off.
    let (job, on) = flip(&app, &s, &[("a", false), ("b", false)]);
    assert!(on.is_empty() && job.problems.is_empty() && job.notices.is_empty(), "{job:?}");
    s.assert_stock();
    let _ = fs::remove_dir_all(&dir);
}

/// A picture two mods share is the newer one's; the older one keeps everything else, and gets the picture
/// back when it is alone again.
#[test]
fn a_shared_picture_is_left_to_the_newer_mod() {
    let s = Applied::new("for_app_share");
    let (app, dir) = app_with("share", &s);
    s.rival("r", false);
    let (job, on) = flip(&app, &s, &[("r", true)]);
    assert_eq!(on, ["a", "r"], "{job:?}");
    assert!(job.problems.is_empty() && job.notices.is_empty(), "{job:?}");
    assert!(s.rival_shown() && s.large_shown());
    let a = page_state(&app)["mods"][0].clone();
    assert!(
        a["notes"].to_string().contains("1 picture comes from a newer mod")
            && a["warnings"].as_array().unwrap().is_empty(),
        "{a}"
    );
    let (job, on) = flip(&app, &s, &[("r", false)]);
    assert!(on == ["a"] && s.shown(), "{job:?}");
    // The other way round there is nothing left of the small one.
    let (job, on) = flip(&app, &s, &[("a", false), ("r", true)]);
    assert!(on == ["r"] && s.rival_shown(), "{job:?}");
    let (job, on) = flip(&app, &s, &[("a", true)]);
    assert!(on == ["a"] && s.shown() && job.notices.len() == 1, "{job:?}");
    let _ = fs::remove_dir_all(&dir);
}

/// Mods that change different things about one file are both in the game, as one, whichever is turned on
/// first; the page says so, and each can be turned off alone. Of two that change the same thing the last one
/// stays.
#[test]
fn mods_that_change_a_file_differently_are_combined() {
    let s = Applied::new("for_app_combine");
    let (app, dir) = app_with("combine", &s);
    s.edit("nine", 9);
    s.edit("eight", 8);
    let card = |id: &str| {
        let state = page_state(&app);
        let mods = state["mods"].as_array().unwrap();
        mods.iter().find(|m| m["id"] == id).unwrap()["notes"].to_string()
    };
    let quiet = |job: &JobStatus| job.problems.is_empty() && job.notices.is_empty();
    for (first, second) in [("m", "nine"), ("nine", "m")] {
        flip(&app, &s, &[(first, true)]);
        assert!(!card(first).contains("Combined"));
        let (job, on) = flip(&app, &s, &[(second, true)]);
        assert!(on == ["a", "m", "nine"] && quiet(&job), "{second} after {first}: {on:?} {job:?}");
        assert!(s.shown() && s.shows("m") && s.number() == 9, "{second} after {first}");
        assert!(card("m").contains("Combined with nine") && card("nine").contains("Combined with m"));
        // Another mod comes and goes: they stay as they are.
        for b in [true, false] {
            let (job, on) = flip(&app, &s, &[("b", b)]);
            assert!(on.len() == if b { 4 } else { 3 } && quiet(&job), "{job:?}");
            assert!(s.shows("m") && s.number() == 9 && s.shows("b") == b);
            assert!(card("m").contains("Combined with nine"));
        }
        // Without the one or the other.
        let (job, on) = flip(&app, &s, &[(second, false)]);
        assert!(on == ["a", first] && quiet(&job), "{on:?} {job:?}");
        assert_eq!((s.shows("m"), s.number()), if first == "m" { (true, 5) } else { (false, 9) });
        assert!(!card(first).contains("Combined"));
        flip(&app, &s, &[(second, true), (first, false)]);
        assert_eq!((s.shows("m"), s.number()), if first == "m" { (false, 9) } else { (true, 5) });
        flip(&app, &s, &[(second, false)]);
        assert!(!s.shows("m") && s.number() == 5);
    }
    let (job, on) = flip(&app, &s, &[("m", true), ("nine", true), ("eight", true)]);
    assert_eq!(on, ["a", "m", "eight"], "{job:?}");
    assert!(
        job.problems.is_empty()
            && job.notices.len() == 1
            && job.notices[0].starts_with("nine was turned off, because eight was turned on after it"),
        "{job:?}"
    );
    assert!(s.shown() && s.shows("m") && s.number() == 8);
    // The library is lost: all that is in the game is in the new one.
    fs::remove_file(app.lib_json_path()).unwrap();
    app.mods.lock().unwrap().clear();
    adopt_applied_mods(&app);
    let names = |app: &SharedApp| {
        let mut v: Vec<String> = app.mods.lock().unwrap().iter().map(|m| m.name.clone()).collect();
        v.sort();
        v
    };
    assert_eq!(names(&app), ["mod a", "mod eight", "mod m"]);
    let _ = fs::remove_dir_all(&dir);
}

/// A mod that can't be installed is turned off with a reason; those that can are in the game, and the one
/// that was there never left.
#[test]
fn a_refused_mod_does_not_stop_the_others() {
    let s = Applied::new("for_app_refused");
    let (app, dir) = app_with("refused", &s);
    s.giant("g");
    let (job, on) = flip(&app, &s, &[("g", true), ("b", true)]);
    assert_eq!(on, ["a", "b"], "{job:?}");
    assert!(s.shown() && s.shows("b"));
    assert!(
        job.problems.len() == 1
            && job.problems[0].text.starts_with("g can't be installed")
            && !job.problems[0].details.is_empty(),
        "{job:?}"
    );
    // Its card says so, also after a restart: it is remembered.
    let card = |app: &SharedApp| {
        page_state(app)["mods"].as_array().unwrap().iter().find(|m| m["id"] == "g").unwrap()["refused"]["text"]
            .to_string()
    };
    assert!(card(&app).contains("g can't be installed"));
    app.refused.lock().unwrap().clear();
    check_mods(&app);
    assert!(card(&app).contains("g can't be installed"));
    // Without any other mod the patcher stays on, with nothing in the game.
    let (_, on) = flip(&app, &s, &[("a", false), ("b", false), ("g", true)]);
    assert!(on.is_empty() && *app.patcher_active.lock().unwrap());
    s.assert_stock();
    let _ = fs::remove_dir_all(&dir);
}

/// A mod of lowered quality gets it back when others leave, if that is easy to see; a step or two are not
/// worth planning everything again.
#[test]
fn quality_comes_back_when_it_shows() {
    let s = Applied::with_textures("for_app_quality");
    let (app, dir) = app_with("quality", &s);
    app.settings.lock().unwrap().allow_reduced_textures = true;
    let flip = |mods: &[(&str, bool)]| {
        let (job, on) = flip(&app, &s, mods);
        assert!(job.problems.is_empty(), "{job:?}");
        on.concat()
    };
    assert_eq!((flip(&[("b", true)]), s.step("a"), s.step("b")), ("ab".to_string(), 0, 6));
    assert_eq!((flip(&[("a", false)]), s.step("b")), ("b".to_string(), 0));
    assert_eq!((flip(&[("u", true)]), s.step("b"), s.step("u")), ("bu".to_string(), 0, 1));
    assert_eq!((flip(&[("b", false)]), s.step("u")), ("u".to_string(), 1));
    // It stayed where it was, so there is room for the other one again.
    assert_eq!((flip(&[("a", true)]), s.step("a"), s.step("u")), ("au".to_string(), 0, 1));
    flip(&[("a", false)]);
    // Without permission it does not stay at that step.
    app.settings.lock().unwrap().allow_reduced_textures = false;
    assert_eq!((flip(&[]), s.step("u")), ("u".to_string(), 0));
    flip(&[("u", false)]);
    s.assert_stock();
    let _ = fs::remove_dir_all(&dir);
}

/// An icon that only fits its place at a lower quality comes and goes with the setting, while its mod stays.
#[test]
fn a_texture_that_must_lose_quality_follows_the_setting() {
    let s = Applied::with_script_icon("for_app_icon");
    let (app, dir) = app_with("icon", &s);
    assert!(s.icon_changed());
    for allowed in [false, true, true, false] {
        app.settings.lock().unwrap().allow_reduced_textures = allowed;
        let (job, on) = flip(&app, &s, &[]);
        assert!(on == ["a"] && job.problems.is_empty(), "{job:?}");
        assert_eq!(s.icon_changed(), allowed);
        let card = page_state(&app)["mods"][0].to_string();
        assert_eq!(card.contains("keep their default look"), !allowed, "{card}");
    }
    flip(&app, &s, &[("a", false)]);
    s.assert_stock();
    let _ = fs::remove_dir_all(&dir);
}

/// Without room for all, what is in the game stays, then the mods turned on first come first.
#[test]
fn without_room_the_newest_mods_stay_out() {
    let s = Applied::with_room("for_app_room", 2);
    let (app, dir) = app_with("room", &s);
    let (job, on) = flip(&app, &s, &[("c", true), ("b", true), ("d", true)]);
    assert_eq!(on, ["a", "c"], "{job:?}");
    assert!(s.shown() && s.shows("c") && !s.shows("b"));
    assert_eq!(job.problems.len(), 2, "{job:?}");
    assert!(job.problems.iter().all(|p| p.text.contains("isn't enough room")), "{job:?}");
    let _ = fs::remove_dir_all(&dir);
}

/// A folder that is not the game's is not saved; the one above it is taken for it.
#[test]
fn a_wrong_league_folder_is_refused() {
    let s = Applied::new("for_app_folder");
    let (app, dir) = app_with("folder", &s);
    let set = |d: &Path| {
        change_settings(&app, &serde_json::json!({"game_dir": d.to_string_lossy(), "allow_reduced_textures": true}))
            .map_err(|e| e.to_string())
    };
    let e = set(&dir).unwrap_err();
    assert!(e.contains("is not the League of Legends Game folder"), "{e}");
    let kept = app.settings.lock().unwrap().clone();
    assert!(kept.game_dir == s.game.to_string_lossy() && !kept.allow_reduced_textures, "nothing of it is saved");
    fs::create_dir_all(dir.join("Game/DATA/FINAL")).unwrap();
    set(&dir).unwrap();
    assert_eq!(app.settings.lock().unwrap().game_dir, dir.join("Game").to_string_lossy());
    let _ = fs::remove_dir_all(&dir);
}

/// Started on a folder that is gone, the patcher is off again and says why.
#[test]
fn a_patcher_that_cannot_start_is_not_on() {
    let (app, dir) = test_app("nostart");
    let app = Arc::new(app);
    *app.patcher_active.lock().unwrap() = true;
    trigger_reconcile(app.clone());
    let job = finished(&app);
    assert!(job.problems.len() == 1 && job.problems[0].text.contains("Choose the right one in Settings"), "{job:?}");
    assert_eq!(page_state(&app)["patcher_active"], false);
    let _ = fs::remove_dir_all(&dir);
}

/// The same file is not added twice; another version of a mod can take the place of the one in the
/// library, with what the user chose for it.
#[test]
fn a_mod_is_not_imported_twice() {
    let s = Applied::new("for_app_twice");
    let (mut app, dir) = test_app("twice");
    app.state_dir = dir.clone();
    let import = |path: &Path| import_mod(&app, path).unwrap();
    let Imported::New(first) = import(&s.archive) else { panic!("new") };
    assert!(matches!(import(&s.archive), Imported::Already(m) if m.id == first.id));
    assert_eq!(app.mods.lock().unwrap().len(), 1);
    edit_mod(&app, &serde_json::json!({"id": first.id, "category": "vfx"})).unwrap();
    turn_on(&mut app.mods.lock().unwrap(), &first.id, true);
    // Same name and author, other content.
    let copy = dir.join("other.fantome");
    fs::copy(s.rival("a", false), &copy).unwrap();
    let Imported::New(second) = import(&copy) else { panic!("new") };
    assert_eq!(earlier_version(&app.mods.lock().unwrap(), &second).map(|m| m.id.clone()), Some(first.id.clone()));
    replace_mod(&app, &first.id, &second.id).unwrap();
    let left = app.mods.lock().unwrap().clone();
    assert!(left.len() == 1 && left[0].id == second.id && left[0].category == "vfx" && left[0].enabled, "{left:?}");
    assert!(!Path::new(&first.mod_path).exists() && Path::new(&second.mod_path).exists());
    assert!(replace_mod(&app, &second.id, &second.id).is_err());
    let _ = fs::remove_dir_all(&dir);
}

fn finished(app: &SharedApp) -> JobStatus {
    for _ in 0..4800 {
        let job = app.job.lock().unwrap().clone();
        if !job.running {
            return job;
        }
        thread::sleep(std::time::Duration::from_millis(25));
    }
    panic!("the job never ended");
}

#[test]
fn a_repair_never_reapplies_mods() {
    let s = Applied::new("for_app_taken_out");
    let (app, dir) = app_with("taken_out", &s);
    let mut watcher = Watcher::default();
    watcher.look(&app);
    assert_eq!(page_state(&app)["active_count"], 1);
    s.repair();
    for _ in 0..5 {
        watcher.look(&app);
        assert!(!app.job.lock().unwrap().running && !s.shown());
        assert_eq!(page_state(&app)["active_count"], 0);
        assert_eq!(*app.missing.lock().unwrap(), Some(Missing::TakenOut));
    }
    after_match(&app);
    s.assert_stock();
    assert!(!has_to_stop(&app));
    let _ = fs::remove_dir_all(dir);
}

/// Stop refused because another job runs: the patcher stays on, like its mods.
#[test]
fn a_refused_stop_leaves_the_patcher_on() {
    let s = Applied::new("for_app_stop");
    let (app, dir) = app_with("stop", &s);
    app.job.lock().unwrap().running = true;
    assert!(spawn_restore_job(app.clone()).unwrap_err().to_string().contains("still busy"));
    app.job.lock().unwrap().running = false;
    assert_eq!(page_state(&app)["patcher_active"], true);
    spawn_restore_job(app.clone()).unwrap();
    let job = finished(&app);
    assert!(job.problems.is_empty() && job.warnings.is_empty(), "{job:?}");
    assert_eq!(page_state(&app)["patcher_active"], false);
    assert!(!s.shown());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn manual_pause_survives_selection_and_restart_until_explicit_start() {
    let s = Applied::new("manual_pause");
    let (app, dir) = app_with("manual_pause", &s);
    restore_mods(app.clone(), Vec::new(), true).unwrap();
    assert!(finished(&app).problems.is_empty());
    assert!(stopped(&app));
    s.assert_stock();
    drop(app);
    let (app, _) = app_with("manual_pause", &s);
    *app.patcher_active.lock().unwrap() = false;
    assert!(spawn_apply_job(app.clone()).is_err());
    for _ in 0..2 {
        super::client::answer(&app, &Request { method: "POST".into(), path: "/client/begin".into(), body: vec![] });
        assert!(stopped(&app) && !app.job.lock().unwrap().running);
        s.assert_stock();
    }
    start_mods(app.clone(), true).unwrap();
    assert!(!app.job.lock().unwrap().running && !stopped(&app));
    assert!(!*app.patcher_active.lock().unwrap());
    s.assert_stock();
    super::client::answer(&app, &Request { method: "POST".into(), path: "/client/begin".into(), body: vec![] });
    assert!(finished(&app).problems.is_empty() && s.shown());
    after_match(&app);
    s.assert_stock();
    assert!(!stopped(&app));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_new_champion_select_reapplies_saved_mods_without_a_skin_change() {
    let s = Applied::new("for_app_reapply");
    let (app, dir) = app_with("reapply", &s);
    {
        let mut mods = app.mods.lock().unwrap();
        (mods[0].category, mods[0].champion) = ("skin".into(), Some("briar".into()));
        mods.push(library_mod("m", &s.mod_path("m"), true));
        mods.push(library_mod("b", &s.mod_path("b"), false));
    }
    let begin = || {
        let req = Request { method: "POST".into(), path: "/client/begin".into(), body: vec![] };
        super::client::answer(&app, &req);
    };
    after_match(&app);
    s.assert_stock();
    for _ in 0..2 {
        begin();
        begin();
        let job = finished(&app);
        assert!(job.problems.is_empty() && s.shown() && s.shows("m") && !s.shows("b"), "{job:?}");
        begin();
        assert!(!app.job.lock().unwrap().running);
        after_match(&app);
        s.assert_stock();
    }
    fs::write(app.state_dir.join("stopped.txt"), "").unwrap();
    begin();
    assert!(!*app.patcher_active.lock().unwrap() && stopped(&app));
    s.assert_stock();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn after_match_restores_files_and_keeps_the_next_skin_choice_available() {
    let s = Applied::new("for_app_after_match");
    let (app, dir) = app_with("after_match", &s);
    assert!(s.shown());
    after_match(&app);
    s.assert_stock();
    assert!(!*app.patcher_active.lock().unwrap() && !stopped(&app));
    {
        let mut mods = app.mods.lock().unwrap();
        assert!(mods[0].enabled);
        (mods[0].category, mods[0].champion) = ("skin".into(), Some("briar".into()));
    }
    assert!(choose(&app, "briar", Some("a")).is_ok());
    assert!(finished(&app).problems.is_empty() && s.shown());
    after_match(&app);
    s.assert_stock();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn confirmed_match_with_missing_or_unreadable_log_restores_and_keeps_pause() {
    for (name, contents) in [
        ("missing_game_log", None),
        ("unreadable_game_log", Some(&b"\xff"[..])),
        ("empty_game_log", Some(&b""[..])),
        ("normal_game_log", Some(&b"120.0 | INFO | r3dRenderLayer::Close() exit\n"[..])),
    ] {
        let s = Applied::new(name);
        let (app, dir) = app_with(name, &s);
        if let Some(contents) = contents {
            let folder = s.game.parent().unwrap().join("Logs/GameLogs/synthetic");
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("synthetic_r3dlog.txt"), contents).unwrap();
        }
        super::client::after_confirmed_match(&app, std::time::UNIX_EPOCH);
        s.assert_stock();
        assert!(!has_to_stop(&app), "{name}");
        assert_eq!(stopped(&app), name != "normal_game_log", "{name}");
        let _ = fs::remove_dir_all(dir);
    }
}

#[test]
fn cancelled_selection_without_a_game_log_can_restore_without_pausing() {
    let s = Applied::new("cancelled_selection");
    let (app, dir) = app_with("cancelled_selection", &s);
    let begin = Request { method: "POST".into(), path: "/client/begin".into(), body: vec![] };
    super::client::answer(&app, &begin);
    after_match(&app);
    s.assert_stock();
    assert!(!has_to_stop(&app) && !stopped(&app));
    let _ = fs::remove_dir_all(dir);
}

/// Closing puts the stock files back, after the job under way, and leaves the switches as they are. Not
/// when nobody waits for it any more.
#[test]
fn closing_stops_the_patcher() {
    let s = Applied::new("for_app_close");
    let (app, dir) = app_with("close", &s);
    assert!(has_to_stop(&app));
    // Also when only the record says that mods are in the game.
    *app.patcher_active.lock().unwrap() = false;
    assert!(has_to_stop(&app));

    app.job.lock().unwrap().running = true;
    let asked = std::cell::Cell::new(0);
    let twice = || asked.replace(asked.get() + 1) < 2;
    assert_eq!(stop(&app, twice), Stopped::Cancelled);
    assert!(s.shown());
    let busy = app.clone();
    let job = thread::spawn(move || {
        thread::sleep(std::time::Duration::from_millis(200));
        busy.job.lock().unwrap().running = false;
    });
    assert_eq!(stop(&app, || true), Stopped::Yes);
    assert!(job.is_finished());
    s.assert_stock();
    assert!(!has_to_stop(&app) && app.mods.lock().unwrap()[0].enabled);
    let _ = fs::remove_dir_all(&dir);
}

/// A game file another program holds: the mods stay, with the reason on the page, until it lets go.
#[test]
fn closing_says_when_the_patcher_could_not_stop() {
    use std::os::windows::fs::OpenOptionsExt;
    let s = Applied::new("for_app_close_locked");
    let (app, dir) = app_with("close_locked", &s);
    let mut wads = Vec::new();
    let mut folders = vec![s.game.clone()];
    while let Some(folder) = folders.pop() {
        for path in fs::read_dir(folder).unwrap().flatten().map(|e| e.path()) {
            if path.is_dir() {
                folders.push(path);
            } else {
                wads.push(fs::OpenOptions::new().read(true).share_mode(1).open(path).unwrap());
            }
        }
    }
    assert_eq!(stop(&app, || true), Stopped::Failed);
    assert!(!app.job.lock().unwrap().problems.is_empty() && has_to_stop(&app));
    // At the next launch the same lock goes away while recovery is in progress.
    assert!(stop_what_was_left(&app));
    thread::sleep(std::time::Duration::from_millis(250));
    drop(wads);
    let recovered = finished(&app);
    assert!(recovered.problems.is_empty() && recovered.notices.len() == 1, "{recovered:?}");
    s.assert_stock();
    let _ = fs::remove_dir_all(&dir);
}

/// Mods that the last session left in the game are taken out at the start, and the page says so.
#[test]
fn the_next_start_stops_what_was_left() {
    let s = Applied::new("for_app_left");
    let (app, dir) = app_with("left", &s);
    assert!(stop_what_was_left(&app));
    let job = finished(&app);
    assert!(job.problems.is_empty() && job.notices.len() == 1, "{job:?}");
    assert_eq!(page_state(&app)["patcher_active"], false);
    s.assert_stock();
    assert!(!stop_what_was_left(&app));
    let _ = fs::remove_dir_all(&dir);
}

/// While something takes long the button tells how far it is, not only that a job runs.
#[test]
fn a_long_job_shows_how_far_it_is() {
    let (app, root) = test_app("progress");
    let step = || page_state(&app)["job"]["step"].as_str().unwrap().to_string();
    app.job.lock().unwrap().begin("Syncing…");
    let reading = crate::progress::Progress::start("Reading", 4);
    reading.add(1);
    // Another test may have something under way as well.
    assert!(step().ends_with('%'), "{}", step());
    app.job.lock().unwrap().end();
    assert_eq!(step(), "");
    drop(reading);
    let _ = std::fs::remove_dir_all(&root);
}

/// A switch flipped while a sync runs that then fails gets its own pass, and the error stays.
#[test]
fn a_request_during_a_failing_sync_is_not_lost() {
    let (app, dir) = test_app("pending");
    *app.patcher_active.lock().unwrap() = true;
    let app = Arc::new(app);
    trigger_reconcile(app.clone());
    let until = std::time::Instant::now() + std::time::Duration::from_millis(400);
    while std::time::Instant::now() < until {
        let job = app.job.lock().unwrap();
        // Over between two requests: the last one was made before its pass.
        if !job.running {
            break;
        }
        *app.sync_pending.lock().unwrap() = true; // what a request does while a job runs
        drop(job);
        thread::sleep(std::time::Duration::from_millis(1));
    }
    let job = finished(&app);
    assert!(!*app.sync_pending.lock().unwrap(), "{job:?}");
    assert_eq!(job.problems.len(), 1, "{job:?}");
    let _ = fs::remove_dir_all(&dir);
}

/// A panic ends the job, and the next one runs.
#[test]
fn a_panic_ends_the_job() {
    let (app, dir) = test_app("panic");
    let app = Arc::new(app);
    app.job.lock().unwrap().running = true;
    run_job(app.clone(), |_| panic!("on purpose"));
    assert!(finished(&app).problems[0].text.contains("Stop the patcher"));
    let _ = fs::remove_dir_all(&dir);
}

/// Two copies of the app with their own folders: the second refuses to apply over the first.
#[test]
fn another_copy_of_the_app_is_not_applied_over() {
    let s = Applied::new("for_app_two");
    let (mut app, dir) = test_app("two");
    app.state_dir = fs::canonicalize(&dir).unwrap();
    // This copy keeps its state beside itself; the other one, with the mod, uses the user's folder.
    app.home = Some(s.state_dir.clone());
    assert!(app.another_copy_applied(&s.game).unwrap().contains("Another copy"));
    assert!(app.another_copy_applied(&dir).is_none(), "another install");
    // The other way round: this copy is in the user's folder, and the other one made itself known.
    let home = dir.join("home");
    fs::create_dir_all(&home).unwrap();
    let (blank, other_dir) = test_app("two_other");
    let other = SharedApp { state_dir: fs::canonicalize(&s.state_dir).unwrap(), home: Some(home.clone()), ..blank };
    assert!(other.another_copy_applied(&s.game).is_none());
    app.state_dir = fs::canonicalize(&home).unwrap();
    app.home = Some(home.clone());
    assert!(app.another_copy_applied(&s.game).is_some());
    assert_eq!(fs::read_to_string(home.join("other_copies.txt")).unwrap().lines().count(), 1);
    let _ = (fs::remove_dir_all(&dir), fs::remove_dir_all(&other_dir));
}

/// A damaged file of the app is set aside and named, never read as an empty library and overwritten.
#[test]
fn damaged_files_are_set_aside() {
    let (app, dir) = test_app("damaged");
    let path = dir.join("library.json");
    let mut notes = Vec::new();
    let read = |notes: &mut Vec<String>| -> Vec<LibraryMod> { read_or_set_aside(&path, "Import them again.", notes) };
    assert!(read(&mut notes).is_empty() && notes.is_empty(), "no file yet");
    app.save_library(&[]).unwrap();
    assert!(read(&mut notes).is_empty() && notes.is_empty());
    fs::write(&path, "[{\"id\": \"a\", ").unwrap();
    assert!(read(&mut notes).is_empty());
    assert!(notes.len() == 1 && notes[0].contains("Import them again."), "{notes:?}");
    assert!(!path.exists() && dir.join("library.damaged.json").is_file());
    let _ = fs::remove_dir_all(&dir);
}

/// What League's log says about a match: how it ended, and its errors with all their lines.
#[test]
fn a_league_log_tells_how_the_match_ended() {
    use super::last_match::read_game_log;
    let usual = "000000.000| ALWAYS| Logging started at 2026-12-23T13:28:27.741\n\
                 000007.169|  ERROR| >>> BuffHashMap::HashToName - Match not found for hash 0c458c81\n";
    let normal = format!("{usual}000024.817| ALWAYS| r3dRenderLayer::Close() exit\n");
    assert_eq!(read_game_log(&normal), (true, Vec::new()));
    let missing = "000009.000|  ERROR| Can't load emission skeleton: x.skl\n";
    let corrupt = "000010.000| ALWAYS| ALE-9D171D1D FATAL ERROR - Installation is corrupt.\n\
                   WadFile chunk verification failed\nChunk: 0f6f\n\n";
    let (ended, errors) = read_game_log(&format!("{usual}{missing}{missing}{corrupt}"));
    assert!(!ended);
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert_eq!(errors[0], "Can't load emission skeleton: x.skl");
    assert!(errors[1].starts_with("ALE-9D171D1D") && errors[1].ends_with("Chunk: 0f6f"), "{}", errors[1]);
    assert_eq!(read_game_log(""), (false, Vec::new()));
}

// SkinLabs

/// Only the page of the League client gets answers under `/client/`, with the token, and it may read them.
#[test]
fn the_client_needs_its_origin_and_the_token() {
    use std::io::{Read, Write};
    for bad in [
        "https://127.0.0.1",
        "https://127.0.0.1:",
        "https://127.0.0.1:12x",
        "http://127.0.0.1:1",
        "https://127.0.0.1:1.evil.example",
        "https://evil.example",
    ] {
        assert!(client_origin(bad).is_none(), "{bad}");
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let ask = |method: &str, path: &str, more: &str| {
        let mut page = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(page, "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{more}\r\n").unwrap();
        let (stream, _) = listener.accept().unwrap();
        serve(&stream, "tok", |_| Response::ok("text/plain", "answered"));
        drop(stream);
        let mut said = String::new();
        page.read_to_string(&mut said).unwrap();
        said
    };
    let client = "Origin: https://127.0.0.1:52011\r\n";
    let token = "X-Magnolia-Token: tok\r\n";
    let good = ask("GET", "/client/mods/briar", &format!("{client}{token}"));
    assert!(good.starts_with("HTTP/1.1 200") && good.ends_with("answered"), "{good}");
    assert!(good.contains("Access-Control-Allow-Origin: https://127.0.0.1:52011\r\n"), "{good}");
    let before = ask("OPTIONS", "/client/select", client);
    assert!(before.starts_with("HTTP/1.1 204") && before.contains("x-magnolia-token"), "{before}");
    // A refusal can be read too, or the plugin would not know why.
    let no_token = ask("GET", "/client/mods/briar", client);
    assert!(no_token.starts_with("HTTP/1.1 403") && no_token.contains("Allow-Origin"), "{no_token}");
    for more in [token.to_string(), format!("Origin: https://evil.example\r\n{token}")] {
        let said = ask("GET", "/client/mods/briar", &more);
        assert!(said.starts_with("HTTP/1.1 403") && !said.contains("Allow-Origin"), "{said}");
    }
    // The rest of the app stays closed to the client.
    let api = ask("GET", "/api/state", &format!("{client}{token}"));
    assert!(api.starts_with("HTTP/1.1 403") && !api.contains("Allow-Origin"), "{api}");
}

/// Choosing a skin takes the champion's other one off, whatever else is on stays; so does choosing none.
#[test]
fn one_custom_skin_for_each_champion() {
    let s = Applied::new("for_app_choose");
    let (app, dir) = app_with("choose", &s);
    *app.patcher_active.lock().unwrap() = false;
    {
        let mut mods = app.mods.lock().unwrap();
        mods[0].enabled = false;
        for id in ["b", "m"] {
            mods.push(library_mod(id, &s.mod_path(id), false));
        }
        for m in mods.iter_mut().filter(|m| m.id != "m") {
            (m.category, m.champion) = ("skin".into(), Some("briar".into()));
        }
        mods[2].enabled = true;
    }
    let on =
        || -> Vec<String> { app.mods.lock().unwrap().iter().filter(|m| m.enabled).map(|m| m.id.clone()).collect() };
    let choose = |id: Option<&str>| {
        let done = super::client::choose(&app, "briar", id).map_err(|e| e.1);
        (done, finished(&app))
    };
    // The first choice starts the patcher.
    let (done, job) = choose(Some("a"));
    assert!(done.is_ok() && on() == ["a", "m"] && s.shown() && s.shows("m"), "{done:?} {job:?}");
    let (done, job) = choose(Some("b"));
    assert!(done.is_ok() && on() == ["b", "m"] && s.shows("b") && !s.shown(), "{done:?} {job:?}");
    // One that is not there, not for this champion or not offered changes nothing.
    app.mods.lock().unwrap()[0].available = false;
    for id in ["nothing", "m", "a"] {
        assert!(choose(Some(id)).0.is_err() && on() == ["b", "m"], "{id}");
    }
    // No longer offered: out of the game.
    assert!(offer(&app, "b", false).is_ok());
    finished(&app);
    assert!(on() == ["m"] && !s.shows("b") && s.shows("m"));
    assert!(offer(&app, "b", true).is_ok() && on() == ["m"]);
    choose(Some("b")).0.unwrap();
    let (done, job) = choose(None);
    assert!(done.is_ok() && on() == ["m"] && !s.shows("b") && s.shows("m"), "{done:?} {job:?}");
    // A manual pause can be lifted once the remaining mod has been restored.
    fs::write(app.state_dir.join("stopped.txt"), "").unwrap();
    assert!(choose(Some("b")).0.is_err() && on() == ["m"]);
    assert!(resume(&app).is_err());
    spawn_restore_job(app.clone()).unwrap();
    assert!(finished(&app).problems.is_empty());
    s.assert_stock();
    resume(&app).unwrap();
    assert!(choose(Some("b")).0.is_ok() && on() == ["b", "m"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_match_with_corrupt_files_is_recognized() {
    assert!(says_corrupt("1.0|ERROR| FATAL ERROR - Installation is corrupt\nx.wad"));
    assert!(!says_corrupt("1.0|ERROR| BuffHashMap::HashToName\n2.0|ALWAYS| r3dRenderLayer::Close() exit"));
}

/// The skins of the champion itself count; those of its companions only when there are no others.
#[test]
fn a_mod_knows_the_skins_it_shows_on() {
    let bin = |champion: &str, character: &str, skin_id| crate::planning::asset::DetectedSkinBin {
        champion: champion.into(),
        character: character.into(),
        skin_id,
        entry_index: 0,
    };
    let bins = [
        bin("Annie", "annie", 3),
        bin("Annie", "annie", 0),
        bin("Annie", "annietibbers", 7),
        bin("jinx", "jinxmine", 2),
        bin("jinx", "jinxmine", 4),
    ];
    let skins = skins_of(&bins);
    assert_eq!((skins["annie"].as_slice(), skins["jinx"].as_slice()), ([0, 3].as_slice(), [2, 4].as_slice()));
}

/// The library of Magnolia is taken over once, with its files under our name, and what Magnolia has in the game
/// stays its own.
#[test]
fn the_library_of_magnolia_is_copied() {
    let (_, dir) = test_app("adopt");
    let (theirs, ours) = (dir.join("Magnolia"), dir.join("SkinLabs"));
    for folder in ["library/mods", "library/thumbs", "cache/wads", "cache/refs", "cache/update", "backups"] {
        fs::create_dir_all(theirs.join(folder)).unwrap();
        fs::write(theirs.join(folder).join("x"), folder).unwrap();
    }
    assert!(!adopt_magnolia(&theirs, &ours).unwrap() && !ours.exists());
    let there = fs::canonicalize(&theirs).unwrap().join("library").join("mods").join("x");
    let mut inside = library_mod("x", &there, true);
    inside.missing_files = Some(2);
    let outside = library_mod("y", Path::new("D:/mods/y.fantome"), false);
    fs::write(theirs.join("library.json"), serde_json::to_string(&[inside, outside]).unwrap()).unwrap();
    fs::write(theirs.join("active_state.json"), "{}").unwrap();
    assert!(adopt_magnolia(&theirs, &ours).unwrap());
    let mods: Vec<LibraryMod> = serde_json::from_str(&fs::read_to_string(ours.join("library.json")).unwrap()).unwrap();
    assert!(Path::new(&mods[0].mod_path).starts_with(fs::canonicalize(&ours).unwrap()) && mods[0].enabled);
    assert_eq!(fs::read_to_string(&mods[0].mod_path).unwrap(), "library/mods");
    assert_eq!((mods[0].missing_files, mods[1].mod_path.as_str()), (Some(2), "D:/mods/y.fantome"));
    assert!(
        ours.join("library/thumbs/x").is_file()
            && ours.join("cache/wads/x").is_file()
            && ours.join("cache/refs/x").is_file()
    );
    assert!(
        !ours.join("active_state.json").exists()
            && !ours.join("backups").exists()
            && !ours.join("cache/update").exists()
    );
    // Removed here, a mod stays there. Never copied twice.
    fs::remove_file(&mods[0].mod_path).unwrap();
    assert!(there.is_file() && !adopt_magnolia(&theirs, &ours).unwrap());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_plugin_goes_into_pengu_loader() {
    let (_, dir) = test_app("plugin");
    let core = dir.join("core.dll");
    assert!(plugins_folder(&core).is_err());
    fs::create_dir_all(dir.join("plugins")).unwrap();
    assert_eq!(plugins_folder(&core).unwrap(), dir.join("plugins"));
    fs::create_dir_all(dir.join("mine")).unwrap();
    fs::write(dir.join("config"), "Language=x\nplugins_dir = mine\n").unwrap();
    assert_eq!(plugins_folder(&core).unwrap(), dir.join("mine"));
    assert!(plugins_folder(&dir.join("_internal").join("Pengu Loader").join("core.dll")).is_err());
    write_plugin(&dir.join("mine"), "http://127.0.0.1:1", "tok").unwrap();
    let bridge = fs::read_to_string(dir.join("mine/SkinLabs/bridge.json")).unwrap();
    assert_eq!(serde_json::from_str::<serde_json::Value>(&bridge).unwrap()["token"], "tok");
    assert!(dir.join("mine/SkinLabs/index.js").is_file());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn plugin_command_uses_plain_paths() {
    use super::pengu::{command, loader, Loader};
    let dir = Path::new(r"\\?\C:\Users\Test User\SkinLabs");
    let expected = r#"rundll32 "C:\Users\Test User\SkinLabs\pengu\core.dll", #6000 "#;
    let legacy = r#"rundll32 "\\?\C:\Users\Test User\SkinLabs\pengu\core.dll", #6000 "#;
    for state in [dir, Path::new(r"C:\Users\Test User\SkinLabs")] {
        assert_eq!(command(state), expected);
        assert_eq!(loader(state, expected), Loader::Current);
        assert_eq!(loader(state, legacy), Loader::Legacy);
        assert_eq!(loader(state, &legacy.replace("SkinLabs", "Other")), Loader::Other);
        assert_eq!(loader(state, &legacy.replace("rundll32", "other.exe")), Loader::Other);
        assert_eq!(loader(state, ""), Loader::Other);
    }
}

#[test]
fn plugins_of_the_client() {
    use super::pengu::*;
    let (_, dir) = test_app("pengu");
    let theirs = dir.join("Pengu Loader");
    for (path, text) in [
        ("core.dll", ""),
        ("config", "OptimizeClient=true\nplugins_dir=D:\\x\n"),
        ("datastore", "saved"),
        ("plugins/a.js_", "/** @author Ana */\n// @link https://a.example/\"x"),
        ("plugins/theme/index.js", ""),
        ("plugins/theme/assets/x.css", "x"),
        ("plugins/@bob/tool/index.js", ""),
        ("plugins/_off/index.js", ""),
        ("plugins/SkinLabs/index.js", "old"),
    ] {
        let path = theirs.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let plugins = prepare(&dir).unwrap();
    assert!(home(&dir).join("core.dll").is_file() && home(&dir).join("LICENSE").is_file());
    write_plugin(&plugins, "http://127.0.0.1:1", "tok").unwrap();
    let adopt = || adopt(&theirs.join("core.dll"), &theirs.join("plugins"), &plugins).unwrap();
    adopt();
    // An installed Pengu Loader may be in use on this PC: only folders of the test are looked at.
    let seen = || plugins_in(&plugins);
    let listed = || -> Vec<(String, bool)> {
        let list = seen().as_array().unwrap().clone();
        list.iter().map(|p| (p["name"].as_str().unwrap().to_string(), p["enabled"].as_bool().unwrap())).collect()
    };
    let named = |want: [(&str, bool); 4]| want.map(|(n, on)| (n.to_string(), on)).to_vec();
    assert_eq!(listed(), named([("SkinLabs", true), ("@bob/tool", true), ("a.js", false), ("theme", true)]));
    assert_eq!(seen()[2]["author"], "Ana");
    assert_ne!(fs::read_to_string(plugins.join("SkinLabs/index.js")).unwrap(), "old");
    assert!(plugins.join("theme/assets/x.css").is_file());
    assert_eq!(fs::read_to_string(home(&dir).join("config")).unwrap(), "OptimizeClient=true\n");
    assert_eq!(fs::read_to_string(home(&dir).join("datastore")).unwrap(), "saved");
    assert_eq!((&seen()[2]["link"], &seen()[3]["link"]), (&true.into(), &false.into()));
    let (low, fast) = ("SuperLowSpecMode", "OptimizeClient");
    assert!(option(&home(&dir), fast, true) && !option(&home(&dir), low, false));
    set_option(&home(&dir), low, true).unwrap();
    set_option(&home(&dir), fast, false).unwrap();
    assert!(!option(&home(&dir), fast, true) && option(&home(&dir), low, false));
    assert!(set_option(&home(&dir), "plugins_dir", true).is_err());
    assert_eq!(credentials("LeagueClient:39024:49995:aB-_9:https"), Some((49995, "aB-_9")));
    assert!(credentials("LeagueClient:1:2:a\"b:https").is_none() && credentials("").is_none());
    // What is turned off stays off: at the next start, and when the plugins are copied again.
    toggle(&plugins, "SkinLabs", false).unwrap();
    toggle(&plugins, "a.js", true).unwrap();
    write_plugin(&plugins, "http://127.0.0.1:2", "tok").unwrap();
    adopt();
    assert_eq!(listed(), named([("SkinLabs", false), ("@bob/tool", true), ("a.js", true), ("theme", true)]));
    assert!(toggle(&plugins, "../config", true).is_err());
    assert!(command(&dir).starts_with("rundll32 \"") && command(&dir).ends_with("core.dll\", #6000 "));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn downloaded_mods_are_found() {
    let (_, dir) = test_app("downloads");
    let since = std::time::SystemTime::now() - std::time::Duration::from_secs(5);
    for f in ["new.fantome", "NEW.MODPKG", "new.zip", "half.fantome.crdownload"] {
        fs::write(dir.join(f), "12").unwrap();
    }
    let mut found: Vec<String> =
        new_mod_files(&dir, since).iter().map(|f| f.0.file_name().unwrap().to_string_lossy().into_owned()).collect();
    found.sort();
    assert_eq!(found, ["NEW.MODPKG", "new.fantome"]);
    assert!(new_mod_files(&dir, since + std::time::Duration::from_secs(60)).is_empty());
    assert_eq!(percent_encoded("Kai'Sa & \"é\""), "Kai%27Sa%20%26%20%22%C3%A9%22");
    let _ = fs::remove_dir_all(&dir);
}

/// A new version takes the place of the app only when it is the published file.
#[test]
fn a_new_version_replaces_the_app() {
    let (_, dir) = test_app("update");
    let says = |tag: &str, digest: &str| serde_json::json!({ "tag_name": tag, "assets": [{ "name": "SkinLabs.exe", "browser_download_url": "https://x/y", "digest": digest }] });
    let sum = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"; // of "abc"
    assert!(newer(&says("v0.1.0", &format!("sha256:{sum}")), "0.1.0").is_none());
    assert!(newer(&says("nightly", ""), "0.1.0").is_none());
    let release = newer(&says("v0.2.0", &format!("sha256:{sum}")), "0.1.0").unwrap();
    assert!(release.can_install && release.version == "0.2.0" && release.page().ends_with("/v0.2.0"));
    // Without its checksum, it is only shown.
    assert!(!newer(&says("0.10.0", ""), "0.9.0").unwrap().can_install);
    let (exe, new) = (dir.join("app.exe"), dir.join("new.exe"));
    fs::write(&exe, "old").unwrap();
    fs::write(&new, "abc").unwrap();
    check_sum(&new, sum).unwrap();
    swap(&exe, &new).unwrap();
    assert_eq!(
        (fs::read_to_string(&exe).unwrap(), fs::read_to_string(dir.join("app.old")).unwrap()),
        ("abc".into(), "old".into())
    );
    assert!(swap(&exe, &dir.join("missing.exe")).is_err() && fs::read_to_string(&exe).unwrap() == "abc");
    fs::write(&new, "abd").unwrap();
    assert!(check_sum(&new, sum).is_err() && !new.exists());
    let _ = fs::remove_dir_all(&dir);
}

/// A skin without a model of its own, or named so, is offered as a chroma: of the custom skin its name begins
/// with, or of the official one.
#[test]
fn recolours_are_chromas() {
    use crate::formats::mod_reader::ModEntry;
    let guess = |name: &str, data: &[u8]| {
        let files = [ModEntry { wad: "briar.wad.client".into(), path_hash: 1, path_hint: None, data: data.into() }];
        (skin_or_chroma("skin", name, &files).to_string(), skin_or_chroma("vfx", name, &files).to_string())
    };
    let model = [0x33, 0x22, 0x11, 0, 4, 0];
    assert_eq!(guess("Pumpkin", &model), ("skin".into(), "vfx".into()));
    assert_eq!(guess("Pumpkin Purple Chroma", &model).0, "chroma");
    assert_eq!(guess("Red", b"TEX\0").0, "chroma");
    let (app, dir) = test_app("chroma");
    {
        let mut mods = app.mods.lock().unwrap();
        for (id, category) in [("Pumpkin", "skin"), ("Pumpkin Purple", "chroma"), ("Red", "chroma")] {
            let mut m = library_mod(id, Path::new("x"), false);
            (m.category, m.champion) = (category.into(), Some("briar".into()));
            mods.push(m);
        }
    }
    let shown = skins_for(&app, "Briar")["mods"].clone();
    let of = |i: usize| (shown[i]["chroma"].as_bool().unwrap(), shown[i]["parent"].as_str().map(str::to_string));
    assert_eq!([of(0), of(1), of(2)], [(false, None), (true, Some("Pumpkin".into())), (true, None)]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn crash_reports_are_local_and_dismissible() -> anyhow::Result<()> {
    use serde_json::json;
    use std::io::Read;
    let s = Applied::new("crash_report");
    let (app, dir) = app_with("report", &s);
    let base = dir.join("Logs/GameLogs");
    app.settings.lock().unwrap().game_dir = dir.join("Game").to_string_lossy().into_owned();
    fs::write(crate::log::path(&app.state_dir), "2026-12-29 10:00:00 info  League 16.24 (pt_BR) in private\n")?;
    for n in 1..=2 {
        let id = format!("2026-12-29T10-00-0{n}");
        let folder = base.join(&id);
        fs::create_dir_all(&folder)?;
        fs::write(folder.join(format!("{id}_r3dlog.txt")), "120.0 | ERROR | token=private 10.2.3.4\n")?;
        fs::write(folder.join(format!("{id}_netlog.txt")), "timeout private")?;
        super::last_match::note_last_match(&app);
        assert!(super::client::stopped(&app));
        let root = app.state_dir.join("crashes");
        for _ in 0..250 {
            if root.join("pending.json").exists() {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(20));
        }
        let pending = super::reports::handle(&app, &json!({"action":"pending"}))?;
        assert_eq!(pending["id"], id);
        assert_eq!(super::reports::suspects(&app).len(), n - 1);
        let action = if n == 1 { "save" } else { "dismiss" };
        super::reports::handle(&app, &json!({"action":action,"id":id,"activity":"Q","error":"token=private"}))?;
        assert!(!root.join("pending.json").exists());
        let mut zip = zip::ZipArchive::new(fs::File::open(root.join(format!("{id}.zip")))?)?;
        assert_eq!(zip.len(), 6);
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i)?;
            let mut data = String::new();
            entry.read_to_string(&mut data)?;
            assert!(!data.contains("private") && !data.contains("10.2.3.4"));
            if entry.name() == "resumo.md" {
                assert!(data.contains("Arquivos alterados") && data.contains(".wad.client — "));
                assert!(data.contains("120s") && data.contains("SHA-256"));
            }
        }
    }
    let manual = super::reports::handle(&app, &json!({"action":"save","activity":"Loja"}))?;
    assert!(Path::new(manual["path"].as_str().unwrap()).exists());
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn integrity_lock_restores_and_refuses_manual_and_automatic_application() {
    let s = Applied::new("for_integrity_lock");
    let (mut app, dir) = app_with("integrity_lock", &s);
    Arc::get_mut(&mut app).unwrap().allow_game_writes = false;
    after_match(&app);
    s.assert_stock();
    assert!(stopped(&app));
    assert!(spawn_apply_job(app.clone()).is_err());
    assert!(choose(&app, "briar", Some("a")).is_err());
    trigger_reconcile(app.clone());
    super::client::answer(&app, &Request { method: "POST".into(), path: "/client/begin".into(), body: vec![] });
    assert!(!app.job.lock().unwrap().running && !*app.sync_pending.lock().unwrap());
    s.assert_stock();
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn production_starts_with_game_writes_off() {
    let (_, dir) = test_app("writes_off");
    fs::write(dir.join("ui_settings.json"), r#"{"game_dir":"C:/nowhere","locale":"fr_FR"}"#).unwrap();
    assert!(!super::startup::open(&dir).unwrap().allow_game_writes);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn with_game_writes_off_mods_only_turn_off_and_files_are_restored() {
    let s = Applied::new("writes_off_restore");
    let (mut app, dir) = app_with("writes_off_restore", &s);
    Arc::get_mut(&mut app).unwrap().allow_game_writes = false;
    assert!(post(&app, "/api/patcher/stop", b"{}").unwrap().is_ok());
    assert!(finished(&app).problems.is_empty());
    s.assert_stock();
    let state = page_state(&app);
    assert!(state["client"]["disabled"] == true && state["mods"][0]["enabled"] == true);
    assert!(post(&app, "/api/patcher/start", b"{}").unwrap().is_err());
    let set = |path: &str, key: &str, on: bool| {
        post(&app, path, serde_json::json!({"id": "a", key: on}).to_string().as_bytes()).unwrap().is_ok()
    };
    assert!(set("/api/toggle", "enabled", false) && !set("/api/toggle", "enabled", true));
    assert!(set("/api/offer", "available", false) && !set("/api/offer", "available", true));
    let m = app.mods.lock().unwrap()[0].clone();
    assert!(!m.enabled && !m.available);
    s.assert_stock();
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn desktop_cannot_apply_a_skin_or_bypass_selection() {
    assert!(!APP_JS.contains("confirm('Retomar os mods"));
    let s = Applied::new("desktop_only");
    let (app, dir) = app_with("desktop_only", &s);
    after_match(&app);
    {
        let mut mods = app.mods.lock().unwrap();
        mods[0].category = "skin".into();
        mods[0].champion = Some("briar".into());
        mods[0].enabled = false;
    }
    let request = br#"{"id":"a","champion":"briar","enabled":true}"#;
    assert!(post(&app, "/api/use", request).is_none());
    assert!(post(&app, "/api/toggle", request).unwrap().is_err());
    assert!(post(&app, "/api/patcher/start", b"{}").unwrap().is_ok());
    assert!(!app.mods.lock().unwrap()[0].enabled);
    assert!(!has_to_stop(&app));
    s.assert_stock();
    assert!(!APP_JS.contains("/api/use") && !APP_JS.contains("Aplicar agora"));
    assert!(!INDEX_HTML.contains("stopOnClose") && !INDEX_HTML.contains("Aplicar agora"));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn failed_match_end_keeps_recovery_and_blocks_resuming_until_restored() {
    let s = Applied::new("match_end_blocked");
    let (app, dir) = app_with("match_end_blocked", &s);
    let state = crate::apply::state::load_state(&app.state_dir).unwrap().unwrap();
    let backup = &state.replaced_wads[0].backup_path;
    let good = fs::read(backup).unwrap();
    fs::write(backup, b"broken").unwrap();
    after_match(&app);
    assert!(stopped(&app) && has_to_stop(&app));
    assert!(start_mods(app.clone(), true).is_err());
    assert!(!app.job.lock().unwrap().problems.is_empty());
    fs::write(backup, good).unwrap();
    after_match(&app);
    s.assert_stock();
    assert!(!has_to_stop(&app) && stopped(&app));
    let _ = fs::remove_dir_all(dir);
}
