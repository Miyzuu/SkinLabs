//! SkinLabs: what the champion select of the League client gets, and what goes with it.
//!
//! - the plugin (`plugin/index.js`) is put among those of the client ([`super::pengu`]), with the address and
//!   the token of this launch ([`install_plugin`]);
//! - it asks for the custom skins of a champion and chooses one of them (`/client/…`, [`answer`]);
//! - a newer version of a mod is looked for by the user in the browser, and found among the downloads
//!   ([`Hunt`]);
//! - each match ends with a restore. An integrity error blocks further application ([`watch_matches`]).

use super::http::{Request, Response};
use super::integrity;
use super::jobs::{spawn_apply_job, spawn_restore_job_saying, trigger_reconcile};
use super::library::{import_mod, turn_on, Imported, LibraryMod};
use super::messages::LEAGUE_RUNS;
use super::pengu;
use super::routes::{import, invalid, not_now, text, unless_league_runs, Refused};
use super::state::SharedApp;
use crate::apply::state::is_league_running;
use crate::files::{norm_path, write_atomic};
use crate::formats::mod_reader::{load_mod, ModEntry};
use crate::game::index::GameIndex;
use crate::log;
use crate::planning::asset::DetectedSkinBin;
use crate::planning::classify::parts_to_show;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

/// Version of SkinLabs. The one of the package stays that of the engine: it is part of its caches.
pub const VERSION: &str = "0.3.13";

/// Paths the page of the League client may ask for.
pub(super) const PREFIX: &str = "/client/";
/// Said when [`SharedApp::allow_game_writes`] is off.
pub(super) const DISABLED: &str = "Ativação de mods desativada temporariamente.";
const PLUGIN_JS: &str = include_str!("../../plugin/index.js");
/// How long a download is waited for.
const HUNT_TAKES: Duration = Duration::from_secs(15 * 60);

/// Champion (lowercase, as its WAD is named) -> numbers of its official skins the mod shows on.
pub(super) type Skins = BTreeMap<String, Vec<u32>>;

#[derive(Default)]
pub(super) struct ClientState {
    pub(super) integrity_locked: AtomicBool,
    pub(super) match_observation: Mutex<Option<super::last_match::MatchObservation>>,
    /// Why the plugin is not in Pengu Loader; empty when it is.
    plugin_problem: Mutex<String>,
    /// The file dialog is open for the client.
    adding: AtomicBool,
    hunt: Mutex<Option<Hunt>>,
}

/// The search for a newer version of a mod.
#[derive(Debug, Clone)]
struct Hunt {
    id: String,
    since: SystemTime,
    until: Instant,
    /// The mod that was downloaded, once it is in the library.
    found: Option<String>,
    said: String,
}

// ---------------------------------------------------------------------------------------------------------
// The library, as the client sees it

/// The skins `bins` change: those of the champion itself, or of its companions when there are no others.
pub(super) fn skins_of(bins: &[DetectedSkinBin]) -> Skins {
    let own = |b: &&DetectedSkinBin| b.character.eq_ignore_ascii_case(&b.champion);
    let themselves: HashSet<String> = bins.iter().filter(own).map(|b| b.champion.to_ascii_lowercase()).collect();
    let mut skins = Skins::new();
    for b in bins {
        let champion = b.champion.to_ascii_lowercase();
        if own(&b) || !themselves.contains(&champion) {
            skins.entry(champion).or_default().push(b.skin_id);
        }
    }
    for ids in skins.values_mut() {
        ids.sort_unstable();
        ids.dedup();
    }
    skins
}

/// Whether the mod is a skin the champion select can offer. The others are simply on or off.
pub(super) fn is_champion_skin(m: &LibraryMod) -> bool {
    matches!(m.category.as_str(), "skin" | "chroma") && m.champion.is_some()
}

/// Whether `m` is a skin for `champion`.
fn is_for(m: &LibraryMod, champion: &str) -> bool {
    let named = m.champion.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(champion));
    is_champion_skin(m) && (named || m.skins.as_ref().is_some_and(|s| s.contains_key(champion)))
}

/// `category`, with the skins that only change colours told apart: named a chroma, or without a model of their own.
/// The user has the last word.
pub(super) fn skin_or_chroma<'c>(category: &'c str, name: &str, files: &[ModEntry]) -> &'c str {
    const MODEL: [u8; 4] = [0x33, 0x22, 0x11, 0x00];
    let name = name.to_lowercase();
    let named = ["chroma", "croma", "recolor"].iter().any(|w| name.contains(w));
    if category == "skin" && (named || !files.iter().any(|e| e.data.starts_with(&MODEL))) {
        return "chroma";
    }
    category
}

/// The skin of the library the chroma `m` belongs to: the one its name begins with. None: an official skin.
fn parent_of<'m>(m: &LibraryMod, skins: &[&'m LibraryMod]) -> Option<&'m LibraryMod> {
    let name = m.name.to_lowercase();
    let its =
        |s: &&&LibraryMod| s.category == "skin" && s.id != m.id && name.starts_with(&s.name.trim().to_lowercase());
    skins.iter().filter(its).max_by_key(|s| s.name.len()).copied()
}

/// Find out which official skins the mods imported by an older version show on.
fn fill_skins(app: &SharedApp) {
    let missing: Vec<(String, String)> = {
        let mods = app.mods.lock().unwrap();
        mods.iter().filter(|m| m.skins.is_none() || !m.kind_known).map(|m| (m.id.clone(), m.mod_path.clone())).collect()
    };
    if missing.is_empty() {
        return;
    }
    let game_dir = app.settings.lock().unwrap().game_dir.clone();
    let index = GameIndex::build(Path::new(&game_dir)).ok();
    for (id, path) in missing {
        // One that can't be read is tried again at the next start.
        let Ok(loaded) = load_mod(Path::new(&path)) else { continue };
        let skins = skins_of(&parts_to_show(&loaded, index.as_ref()).skin_bins);
        let mut mods = app.mods.lock().unwrap();
        if let Some(m) = mods.iter_mut().find(|m| m.id == id) {
            m.skins = Some(skins);
            m.category = skin_or_chroma(&m.category, &loaded.meta.name, &loaded.entries).to_string();
            m.kind_known = true;
            if let Err(e) = app.save_library(&mods) {
                log::warn(format!("the library could not be saved: {e:#}"));
            }
        }
    }
}

/// Put the skin `id` on `champion`, or none, and take its other custom skins off. One save and one sync.
pub(super) fn choose(app: &Arc<SharedApp>, champion: &str, id: Option<&str>) -> Result<(), Refused> {
    unless_league_runs(app)?;
    if !app.allow_game_writes || id.is_some() {
        refuse_when_stopped(app)?;
    }
    let chosen = {
        let mut mods = app.mods.lock().unwrap();
        let chosen = match id {
            Some(id) => Some(
                mods.iter()
                    .find(|m| m.id == id && m.available && is_for(m, champion))
                    .cloned()
                    .ok_or_else(|| invalid("this skin is not in the library, or not for this champion"))?,
            ),
            None => None,
        };
        let before = mods.clone();
        for m in mods.iter_mut().filter(|m| is_for(m, champion)) {
            m.enabled = false;
        }
        if let Some(m) = &chosen {
            turn_on(&mut mods, &m.id, true);
        }
        if let Err(e) = app.save_library(&mods) {
            *mods = before;
            return Err(not_now(e.context("the library could not be saved")));
        }
        chosen
    };
    match chosen {
        Some(m) => {
            app.forget_refusal(&m);
            spawn_apply_job(app.clone()).map_err(not_now)?;
        }
        None if *app.patcher_active.lock().unwrap() => trigger_reconcile(app.clone()),
        None => {}
    }
    Ok(())
}

/// Offer the skin `id` in the champion select, or not. One that is not offered leaves the game too.
pub(super) fn offer(app: &Arc<SharedApp>, id: &str, available: bool) -> Result<(), Refused> {
    if available && !app.allow_game_writes {
        return Err(not_now(DISABLED));
    }
    let leaves = {
        let mods = app.mods.lock().unwrap();
        let m = mods.iter().find(|m| m.id == id).ok_or_else(|| invalid("this mod is no longer in the library"))?;
        m.enabled && !available
    };
    let active = *app.patcher_active.lock().unwrap();
    if leaves && active {
        unless_league_runs(app)?;
    }
    {
        let mut mods = app.mods.lock().unwrap();
        let before = mods.clone();
        if let Some(m) = mods.iter_mut().find(|m| m.id == id) {
            m.available = available;
            m.enabled &= available;
        }
        if let Err(e) = app.save_library(&mods) {
            *mods = before;
            return Err(not_now(e.context("the library could not be saved")));
        }
    }
    if leaves && active {
        trigger_reconcile(app.clone());
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------
// Requests of the client

/// The page of the League client, when `origin` is one: `https://127.0.0.1:<port>`.
pub(super) fn client_origin(origin: &str) -> Option<&str> {
    let port = origin.strip_prefix("https://127.0.0.1:")?;
    ((1..=5).contains(&port.len()) && port.bytes().all(|b| b.is_ascii_digit())).then_some(origin)
}

pub(super) fn answer(app: &Arc<SharedApp>, request: &Request) -> Response {
    let body = || serde_json::from_slice::<Value>(&request.body).map_err(|_| invalid("invalid json"));
    let what = request.path.strip_prefix(PREFIX).unwrap_or_default();
    let answer = match (request.method.as_str(), what) {
        ("GET", what) => match what.strip_prefix("mods/") {
            Some(champion) => Ok(skins_for(app, champion)),
            // With leave to read its pixels, which `/api/thumb/` does not give.
            None => {
                let picture = what.strip_prefix("thumb/").and_then(|id| super::preview::thumbnail(app, id));
                return picture.map_or_else(Response::not_found, |(kind, bytes)| Response::ok(kind, bytes));
            }
        },
        ("POST", "begin") => begin_selection(app).map(|()| json!({})),
        ("POST", "select") => body().and_then(|b| {
            let champion = text(&b, "champion").to_ascii_lowercase();
            choose(app, &champion, b.get("id").and_then(Value::as_str))?;
            Ok(skins_for(app, &champion))
        }),
        ("POST", "add") => body().and_then(|b| add(app, &text(&b, "champion").to_ascii_lowercase())),
        _ => return Response::not_found(),
    };
    match answer {
        Ok(value) => Response::json(&value),
        Err(Refused(status, why)) => {
            log::warn(format!("{}: {why}", request.path));
            Response::error(status, why)
        }
    }
}

/// A new champion select can start without a click, even with only global mods enabled.
fn begin_selection(app: &Arc<SharedApp>) -> Result<(), Refused> {
    refuse_when_stopped(app)?;
    let active = *app.patcher_active.lock().unwrap();
    if active || !app.mods.lock().unwrap().iter().any(|m| m.enabled) {
        return Ok(());
    }
    spawn_apply_job(app.clone()).map_err(not_now)
}

/// The skins on offer for `champion`, and how far the last choice is.
pub(super) fn skins_for(app: &SharedApp, champion: &str) -> Value {
    let champion = champion.to_ascii_lowercase();
    let state = super::view::page_state(app);
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let mods = app.mods.lock().unwrap().clone();
    let shown = list(&state["mods"]);
    let ours: Vec<&LibraryMod> = mods.iter().filter(|m| m.available && is_for(m, &champion)).collect();
    let offered: Vec<Value> = ours
        .iter()
        .map(|m| {
            let card = shown.iter().find(|c| c["id"] == m.id.as_str()).cloned().unwrap_or_default();
            let others: Vec<&String> = m.skins.iter().flat_map(|s| s.keys()).filter(|c| **c != champion).collect();
            json!({
                "id": m.id,
                "name": m.name,
                "has_thumb": m.thumb_file.is_some(),
                "skins": m.skins.as_ref().and_then(|s| s.get(&champion)),
                "others": others,
                "chroma": m.category == "chroma",
                "parent": (m.category == "chroma").then(|| parent_of(m, &ours)).flatten().map(|p| &p.id),
                "enabled": m.enabled,
                "applied": card["applied"],
                "refused": card["refused"]["text"],
            })
        })
        .collect();
    let job = &state["job"];
    json!({
        "mods": offered,
        "busy": job["running"],
        "step": job["step"],
        "problem": list(&job["problems"]).first().map(|p| p["text"].clone()),
        "notice": state["patch_notice"],
        "stopped": stopped(app),
        "disabled": !app.allow_game_writes,
        "integrity_locked": integrity::locked(app),
        "playing": state["league_running"],
        "hide_locked": app.settings.lock().unwrap().look.hide_locked,
    })
}

/// Let the user choose mod files from the client, and import them.
fn add(app: &Arc<SharedApp>, champion: &str) -> Result<Value, Refused> {
    if app.client.adding.swap(true, Ordering::SeqCst) {
        return Err(not_now("the file window is already open"));
    }
    let paths: Vec<String> =
        super::dialogs::pick_mod_files().iter().map(|p| p.to_string_lossy().into_owned()).collect();
    app.client.adding.store(false, Ordering::SeqCst);
    let state = if paths.is_empty() { json!({}) } else { import(app, &json!({ "paths": paths }))? };
    let mut answer = skins_for(app, champion);
    answer["imported"] = state["imported"].clone();
    Ok(answer)
}

// ---------------------------------------------------------------------------------------------------------
// The plugin

/// Start what belongs to the client. `url`: where this app answers.
pub(super) fn start(app: &Arc<SharedApp>, url: &str) {
    try_plugin(app, url);
    let filled = app.clone();
    thread::spawn(move || fill_skins(&filled));
    let watched = app.clone();
    let url = url.to_string();
    thread::spawn(move || watch_matches(&watched, &url));
}

/// Put the plugin into Pengu Loader, or remember why that can't be done.
fn try_plugin(app: &SharedApp, url: &str) {
    let problem = install_plugin(&app.state_dir, url, &app.token).err().map_or_else(String::new, |e| format!("{e:#}"));
    let mut known = app.client.plugin_problem.lock().unwrap();
    if !problem.is_empty() && *known != problem {
        log::warn(format!("the plugin of the champion select is not installed: {problem}"));
    }
    *known = problem;
}

/// Put the plugin among those of the client, with where to ask; also into another Pengu Loader in use.
fn install_plugin(state_dir: &Path, url: &str, token: &str) -> Result<()> {
    write_plugin(&pengu::prepare(state_dir)?, url, token)?;
    if pengu::is_active(state_dir) {
        return Ok(());
    }
    write_plugin(&plugins_folder(&pengu_core().context(pengu::OFF)?)?, url, token)
}

/// Turn the plugins of the client on or off.
pub(super) fn set_plugins(app: &SharedApp, on: bool) -> Result<()> {
    pengu::set_active(&app.state_dir, on)?;
    *app.client.plugin_problem.lock().unwrap() = if on { String::new() } else { pengu::OFF.to_string() };
    Ok(())
}

pub(super) fn write_plugin(plugins: &Path, url: &str, token: &str) -> Result<()> {
    let folder = plugins.join(pengu::OURS);
    // Turned off by the user, it stays off.
    let off = folder.join("index.js_");
    let js = if off.is_file() { off } else { folder.join("index.js") };
    if fs::read_to_string(&js).ok().as_deref() != Some(PLUGIN_JS) {
        write_atomic(&js, PLUGIN_JS.as_bytes())?;
        log::info(format!("the plugin of the champion select is in {}", folder.display()));
    }
    write_atomic(&folder.join("bridge.json"), json!({ "url": url, "token": token }).to_string().as_bytes())
}

/// The folder of plugins of the Pengu Loader whose `core.dll` is `core`.
pub(super) fn plugins_folder(core: &Path) -> Result<PathBuf> {
    let home = core.parent().context("O Pengu Loader não foi encontrado.")?;
    // The copy in Rose is Rose's: it comes and goes with it.
    if home.parent().is_some_and(|p| p.ends_with("_internal")) {
        anyhow::bail!("O Pengu Loader ativo é o do Rose. Feche o Rose e ative o Pengu Loader.");
    }
    let config = fs::read_to_string(home.join("config")).unwrap_or_default();
    let chosen = config.lines().filter_map(|l| l.split_once('=')).find_map(|(k, v)| {
        let key = k.trim().replace('_', "");
        (key.eq_ignore_ascii_case("pluginsdir") && !v.trim().is_empty()).then(|| home.join(v.trim()))
    });
    let folder = chosen.unwrap_or_else(|| home.join("plugins"));
    folder.is_dir().then_some(folder).context("A pasta de plugins do Pengu Loader não existe.")
}

/// The `core.dll` Pengu Loader is activated with.
pub(super) fn pengu_core() -> Option<PathBuf> {
    let command = debugger_of_the_client()?;
    let path = command.split('"').nth(1)?;
    Some(PathBuf::from(path)).filter(|p| p.is_file())
}

/// The program Windows starts in place of the interface of the League client.
pub(super) fn debugger_of_the_client() -> Option<String> {
    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            key: isize,
            subkey: *const u16,
            value: *const u16,
            flags: u32,
            kind: *mut u32,
            data: *mut u16,
            bytes: *mut u32,
        ) -> i32;
    }
    const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as i32 as isize;
    const RRF_RT_REG_SZ: u32 = 2;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let subkey = wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\LeagueClientUx.exe");
    let value = wide("Debugger");
    let mut data = [0u16; 1024];
    let mut bytes = std::mem::size_of_val(&data) as u32;
    // SAFETY: the names are zero-terminated, and `bytes` is the size of `data`, which the call respects.
    let error = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            data.as_mut_ptr(),
            &mut bytes,
        )
    };
    let end = data.iter().position(|&c| c == 0)?;
    (error == 0).then(|| String::from_utf16_lossy(&data[..end]))
}

// ---------------------------------------------------------------------------------------------------------
// Restoring after a match

fn stopped_path(app: &SharedApp) -> PathBuf {
    app.state_dir.join("stopped.txt")
}

/// Both the user pause and the integrity lock prevent application.
pub(super) fn stopped(app: &SharedApp) -> bool {
    !app.allow_game_writes
        || integrity::locked(app)
        || integrity::quarantined(&app.state_dir)
        || stopped_path(app).try_exists().unwrap_or(true)
}

pub(super) fn refuse_when_stopped(app: &SharedApp) -> Result<(), Refused> {
    if integrity::locked(app) {
        return Err(not_now(integrity::MESSAGE));
    }
    if !app.allow_game_writes {
        return Err(not_now(DISABLED));
    }
    if stopped(app) {
        return Err(not_now("Mods pausados. Consulte Saúde do jogo no SkinLabs."));
    }
    Ok(())
}

pub(super) fn pause(app: &SharedApp) -> Result<()> {
    if !stopped_path(app).is_file() {
        write_atomic(&stopped_path(app), b"Pausa manual").context("Não foi possível salvar a pausa")?;
    }
    Ok(())
}

pub(super) fn resume(app: &SharedApp) -> Result<()> {
    integrity::ensure_applicable(app)?;
    anyhow::ensure!(
        crate::apply::state::load_state(&app.state_dir)?.is_none(),
        "Restaure os arquivos pendentes antes de continuar."
    );
    match fs::remove_file(stopped_path(app)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result.context("Não foi possível remover a pausa"),
    }
}

/// Take the mods out, and leave them out, when the game said that its files are corrupt. Nothing here tries
/// to get past a check of the game.
fn stop_for_good(app: &Arc<SharedApp>) {
    integrity::lock(app);
    let said = "A última partida indicou arquivos corrompidos. Repare o LoL no Riot Client antes de jogar.";
    log::error(said);
    if let Err(e) = write_atomic(&stopped_path(app), said.as_bytes()) {
        log::error(format!("{e:#}"));
    }
    // A sync under way ends first.
    let restored = format!("{said} O SkinLabs restaurou as alterações registradas.");
    for remaining in (0..60).rev() {
        match spawn_restore_job_saying(app.clone(), vec![restored.clone()]) {
            Ok(()) => return,
            Err(e) if remaining == 0 => {
                log::error(format!("Não foi possível iniciar a restauração. {e:#}"));
                return;
            }
            Err(_) => thread::sleep(Duration::from_secs(1)),
        }
    }
}

pub(super) fn after_match(app: &Arc<SharedApp>) {
    if is_league_running() {
        return;
    }
    integrity::check(app);
    if !super::close::has_to_stop(app) {
        return;
    }
    if integrity::locked(app) {
        stop_for_good(app);
    } else {
        super::close::stop(app, || !is_league_running());
    }
}

pub(super) fn after_confirmed_match(app: &Arc<SharedApp>, since: SystemTime) {
    if is_league_running() {
        return;
    }
    super::last_match::confirm_match(app, since);
    after_match(app);
}

/// Look at how each match with mods ended, for as long as the app runs.
fn watch_matches(app: &Arc<SharedApp>, url: &str) {
    let mut last_idle = SystemTime::UNIX_EPOCH;
    let mut playing = is_league_running();
    super::reports::hold_game();
    loop {
        thread::sleep(Duration::from_secs(2));
        // Pengu Loader may be activated while the app is open.
        if pengu_core().is_some() && !app.client.plugin_problem.lock().unwrap().is_empty() {
            try_plugin(app, url);
        }
        let checked_at = SystemTime::now();
        let now = is_league_running();
        if now && !playing {
            super::last_match::match_started(app);
        }
        if playing && !now {
            super::last_match::game_ended(app);
            // The log is complete a moment after the game is gone.
            thread::sleep(Duration::from_secs(2));
            after_confirmed_match(app, last_idle);
        }
        if !now {
            last_idle = checked_at;
        }
        playing = now;
    }
}

// ---------------------------------------------------------------------------------------------------------
// Newer versions of mods, and mending them

/// `text` for the query of an address.
pub(super) fn percent_encoded(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Look for a newer version of the mod `id`: the page of RuneForge is opened for the user, and what is
/// downloaded meanwhile is imported. Returns the address.
///
/// shortcut: the user presses Download, because RuneForge asks programs not to use its search and downloads.
/// Ask there for permission before doing it alone.
pub(super) fn hunt(app: &Arc<SharedApp>, id: &str) -> Result<String, Refused> {
    let name = {
        let mods = app.mods.lock().unwrap();
        mods.iter().find(|m| m.id == id).map(|m| m.name.clone())
    };
    let name = name.ok_or_else(|| invalid("this mod is no longer in the library"))?;
    let downloads = std::env::var_os("USERPROFILE").map(|u| PathBuf::from(u).join("Downloads"));
    let downloads = downloads.filter(|d| d.is_dir()).ok_or_else(|| not_now("there is no Downloads folder"))?;
    let since = SystemTime::now();
    let until = Instant::now() + HUNT_TAKES;
    *app.client.hunt.lock().unwrap() =
        Some(Hunt { id: id.to_string(), since, until, found: None, said: String::new() });
    let app = app.clone();
    thread::spawn(move || watch_downloads(&app, &downloads, since));
    Ok(format!("https://runeforge.dev/mods?search={}", percent_encoded(&name)))
}

/// The search is over: found, given up, or the user has decided.
pub(super) fn end_hunt(app: &SharedApp) {
    *app.client.hunt.lock().unwrap() = None;
}

/// Wait for the download of the search that began at `since`, until that one is over.
fn watch_downloads(app: &Arc<SharedApp>, downloads: &Path, since: SystemTime) {
    // Size of a file that is still growing.
    let mut sizes: BTreeMap<PathBuf, u64> = BTreeMap::new();
    let mut seen: Vec<PathBuf> = Vec::new();
    loop {
        thread::sleep(Duration::from_secs(1));
        let current = app.client.hunt.lock().unwrap().clone();
        let Some(hunt) = current.filter(|h| h.since == since) else { return };
        if hunt.until < Instant::now() {
            return end_hunt(app);
        }
        if hunt.found.is_some() {
            continue;
        }
        for (path, size) in new_mod_files(downloads, hunt.since) {
            if seen.contains(&path) || size == 0 || sizes.insert(path.clone(), size) != Some(size) {
                continue;
            }
            seen.push(path.clone());
            let (found, said) = match super::sources::scan(&path).and_then(|_guard| import_mod(app, &path)) {
                Ok(Imported::New(m)) => {
                    log::info(format!("downloaded {} {}", m.name, m.version));
                    super::checks::check_library(app);
                    (Some(m.id), String::new())
                }
                Ok(Imported::Already(m)) => (None, format!("O arquivo baixado é igual a {}, que você já tem.", m.name)),
                Err(e) => (None, format!("O arquivo baixado não pôde ser lido: {e:#}")),
            };
            if let Some(h) = app.client.hunt.lock().unwrap().as_mut().filter(|h| h.since == since) {
                (h.found, h.said) = (found, said);
            }
            break;
        }
    }
}

/// The mod files in `folder` that came after `since`, with their sizes.
pub(super) fn new_mod_files(folder: &Path, since: SystemTime) -> Vec<(PathBuf, u64)> {
    let is_mod =
        |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("fantome") || e.eq_ignore_ascii_case("modpkg"));
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|f| f.path())
        .filter(|p| is_mod(p))
        .filter_map(|p| {
            let m = fs::metadata(&p).ok()?;
            // A browser may keep the time the file has on the site: when it was made here counts as well.
            let here = [m.modified(), m.created()].into_iter().flatten().max()?;
            (here >= since).then(|| (p, m.len()))
        })
        .collect()
}

/// Look again at the mod `id`, or at all of them, and at what can be mended in them.
pub(super) fn mend(app: &Arc<SharedApp>, id: Option<&str>) -> Result<(), Refused> {
    if is_league_running() {
        return Err(not_now(LEAGUE_RUNS));
    }
    let mods = app.mods.lock().unwrap().clone();
    for m in mods.iter().filter(|m| id.is_none_or(|id| m.id == id)) {
        app.forget_conditions(m);
    }
    super::checks::check_library(app);
    Ok(())
}

/// What the page shows of all this.
pub(super) fn view(app: &SharedApp) -> Value {
    let hunt = app.client.hunt.lock().unwrap().clone();
    let checking = app.checking.lock().unwrap();
    json!({
        "version": VERSION,
        "plugin_problem": *app.client.plugin_problem.lock().unwrap(),
        "quarantined": integrity::quarantined(&app.state_dir),
        "stopped": stopped(app),
        "disabled": !app.allow_game_writes,
        "integrity_locked": integrity::locked(app),
        "checking": checking.running.then(|| checking.now.clone()),
        "hunt": hunt.map(|h| json!({ "id": h.id, "found": h.found, "said": h.said })),
    })
}

// ---------------------------------------------------------------------------------------------------------
// The library of Magnolia

/// At the first start, take over the library of the Magnolia in `from`, which stays as it is. What says
/// which mods are in the game is not taken: that is Magnolia's to undo.
pub fn adopt_magnolia(from: &Path, state_dir: &Path) -> Result<bool> {
    let list = state_dir.join("library.json");
    let Ok(library) = fs::read_to_string(from.join("library.json")) else { return Ok(false) };
    if list.exists() {
        return Ok(false);
    }
    let mut mods: Vec<Value> = serde_json::from_str(&library).context("the library of Magnolia can't be read")?;
    fs::create_dir_all(state_dir)?;
    // Mods and downloaded containers are never written again: the same file under two names takes no room.
    copy_tree(&from.join("library").join("mods"), &state_dir.join("library").join("mods"), true)?;
    copy_tree(&from.join("library"), &state_dir.join("library"), false)?;
    copy_tree(&from.join("cache").join("wads"), &state_dir.join("cache").join("wads"), true)?;
    copy_tree(&from.join("cache"), &state_dir.join("cache"), false)?;
    let _ = fs::copy(from.join("ui_settings.json"), state_dir.join("ui_settings.json"));
    let plain = |p: &Path| norm_path(p.to_string_lossy().trim_start_matches(r"\\?\"));
    let theirs = plain(&fs::canonicalize(from)?.join("library").join("mods"));
    let ours = fs::canonicalize(state_dir)?.join("library").join("mods");
    for m in &mut mods {
        let path = PathBuf::from(m["mod_path"].as_str().unwrap_or_default());
        if path.parent().is_some_and(|p| plain(p) == theirs) {
            let name = path.file_name().unwrap_or_default();
            m["mod_path"] = json!(ours.join(name).to_string_lossy());
        }
    }
    // Last: a copy that was cut short is begun again.
    write_atomic(&list, serde_json::to_string_pretty(&mods)?.as_bytes())?;
    Ok(true)
}

/// Copy what `to` does not have of the folder `from`, as links when `link` and the drive can.
fn copy_tree(from: &Path, to: &Path, link: bool) -> Result<()> {
    let Ok(entries) = fs::read_dir(from) else { return Ok(()) };
    fs::create_dir_all(to)?;
    for entry in entries.flatten() {
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        if source.is_dir() {
            // The setup of a newer Magnolia.
            if entry.file_name() != "update" {
                copy_tree(&source, &target, link)?;
            }
        } else if !target.exists() && !(link && fs::hard_link(&source, &target).is_ok()) {
            fs::copy(&source, &target).with_context(|| format!("cannot copy {}", source.display()))?;
        }
    }
    Ok(())
}
