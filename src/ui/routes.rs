//! What each request of the page does.

use super::checks::check_library;
use super::client;
use super::containers::{check_catalog, spawn_catalog_refresh};
use super::dialogs::{pick_game_folder, pick_mod_files};
use super::http::{Request, Response};
use super::jobs::{spawn_apply_job, spawn_restore_job, trigger_reconcile};
use super::last_match::note_last_match;
use super::library::{delete_mod, earlier_version, edit_mod, import_mod, replace_mod, turn_on, Imported};
use super::messages::{Problem, LEAGUE_RUNS};
use super::pengu;
use super::preview::{portrait, thumbnail};
use super::settings::{change_look, change_settings};
use super::state::SharedApp;
use super::update::{check_now, prepare};
use super::view::page_state;
use crate::apply::state::is_league_running;
use crate::log;
use serde_json::{json, Value};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::thread;

pub(super) const INDEX_HTML: &str = include_str!("page/index.html");
const STYLE_CSS: &str = include_str!("page/style.css");
pub(super) const APP_JS: &str = include_str!("page/app.js");
const LOGO_PNG: &[u8] = include_bytes!("../../assets/mylabs-64.png");
/// Placeholder in `index.html` for the token of this launch.
pub(super) const TOKEN_PLACEHOLDER: &str = "__MAGNOLIA_TOKEN__";
/// The class of the page: `dark` or nothing.
pub(super) const THEME_PLACEHOLDER: &str = "__MAGNOLIA_THEME__";

/// A request that was refused: HTTP status and why.
pub(super) struct Refused(pub(super) &'static str, pub(super) String);

/// It can't be done as asked.
pub(super) fn invalid(e: impl std::fmt::Display) -> Refused {
    Refused("400 Bad Request", format!("{e:#}"))
}

/// It can't be done now.
pub(super) fn not_now(e: impl std::fmt::Display) -> Refused {
    Refused("409 Conflict", format!("{e:#}"))
}

// Bump this value whenever the risk notice changes. Never inherit consent from Magnolia.
const TERMS: &str = "skinlabs-risk-v2";

pub(super) struct Consent {
    started: std::sync::Once,
    url: String,
    recovering: bool,
}

impl Consent {
    pub(super) fn accepted(&self) -> bool {
        self.started.is_completed()
    }

    pub(super) fn new(app: &Arc<SharedApp>, url: &str, recovering: bool) -> Self {
        let gate = Self { started: Default::default(), url: url.into(), recovering };
        if std::fs::read_to_string(app.state_dir.join("consent.txt")).as_deref().ok() == Some(TERMS) {
            gate.activate(app);
        }
        gate
    }

    fn activate(&self, app: &Arc<SharedApp>) {
        self.started.call_once(|| {
            client::start(app, &self.url);
            super::cloud::watch_backups(app);
            if !self.recovering && !client::stopped(app) && !*app.patcher_active.lock().unwrap() {
                if super::last_match::last_match_was_corrupt(app) {
                    log::warn("Automatic start skipped after a corrupt match.");
                } else if let Err(e) = spawn_apply_job(app.clone()) {
                    log::warn(format!("Automatic start skipped: {e}"));
                }
            }
            let watched = app.clone();
            thread::spawn(move || super::repair::watch(&watched));
        });
    }
}

pub(super) fn answer(app: &Arc<SharedApp>, request: &Request, consent: &Consent) -> Response {
    let pending = !consent.accepted();
    if request.method == "POST" && request.path == "/api/consent" {
        if serde_json::from_slice::<Value>(&request.body).ok() != Some(json!({"accepted": true})) {
            return Response::error("400 Bad Request", "Confirme que leu e aceitou o termo.");
        }
        if let Err(e) = crate::files::write_atomic(&app.state_dir.join("consent.txt"), TERMS.as_bytes()) {
            return Response::error("500 Internal Server Error", format!("Não foi possível salvar o aceite. {e}"));
        }
        consent.activate(app);
        return Response::json(&json!({"accepted": true}));
    }
    if pending && (request.method != "GET" || request.path.starts_with(client::PREFIX)) {
        return Response::error("403 Forbidden", "Leia e aceite o termo de uso primeiro.");
    }
    if request.path.starts_with(client::PREFIX) {
        return client::answer(app, request);
    }
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/") => {
            let theme = if app.settings.lock().unwrap().look.dark { "dark" } else { "" };
            let page = INDEX_HTML
                .replace(TOKEN_PLACEHOLDER, &app.token)
                .replace(THEME_PLACEHOLDER, theme)
                .replace("__RISK_PENDING__", if pending { "true" } else { "false" });
            Response::ok("text/html; charset=utf-8", page)
        }
        ("GET", "/style.css") => Response::ok("text/css; charset=utf-8", STYLE_CSS),
        ("GET", "/app.js") => Response::ok("text/javascript; charset=utf-8", APP_JS),
        ("GET", "/logo.png") => Response::ok("image/png", LOGO_PNG),
        ("GET", "/api/state") => Response::json(&page_state(app)),
        ("GET", path) => {
            let picture = match path.strip_prefix("/champion/") {
                Some(champion) => portrait(app, champion).map(|bytes| ("image/jpeg", bytes)),
                None => path.strip_prefix("/api/thumb/").and_then(|id| thumbnail(app, id)),
            };
            picture.map_or_else(Response::not_found, |(content_type, bytes)| Response::ok(content_type, bytes))
        }
        ("POST", path) => match post(app, path, &request.body) {
            Some(Ok(value)) => Response::json(&value),
            Some(Err(Refused(status, why))) => {
                log::warn(format!("{path}: {why}"));
                Response::error(status, why)
            }
            None => Response::not_found(),
        },
        _ => Response::not_found(),
    }
}

/// Do what the page asks for; most answers are its new state. `None`: there is no such request.
fn post(app: &Arc<SharedApp>, path: &str, body: &[u8]) -> Option<Result<Value, Refused>> {
    let with_body = |act: fn(&Arc<SharedApp>, &Value) -> Result<Value, Refused>| {
        serde_json::from_slice(body).map_err(|_| invalid("invalid json")).and_then(|v| act(app, &v))
    };
    Some(match path {
        "/api/diagnostics" => {
            let dir = app.settings.lock().unwrap().game_dir.clone();
            Ok(json!({"warnings":super::view::diagnostics(std::path::Path::new(&dir), &app.state_dir)}))
        }
        "/api/report" => with_body(|app, body| super::reports::handle(app, body).map_err(invalid)),
        "/api/cloud" => with_body(|app, body| super::cloud::handle(app, body).map_err(invalid)),
        "/api/toggle" => with_body(toggle),
        "/api/disable-all" => disable_all(app),
        "/api/mod" => with_body(edit),
        "/api/find-cover" => with_body(|_, body| {
            let domain = match text(body, "source") {
                "runeforge" => "runeforge.dev",
                "divine" => "divineskins.gg",
                _ => return Err(invalid("Fonte inválida.")),
            };
            let name = text(body, "name").trim();
            if name.is_empty() || name.len() > 480 {
                return Err(invalid("Informe o nome do mod."));
            }
            let query = client::percent_encoded(&format!("site:{domain} {name}"));
            explore("", Path::new(&format!("https://www.google.com/search?tbm=isch&q={query}")));
            Ok(json!({}))
        }),
        "/api/replace" => with_body(replace),
        "/api/delete" => with_body(delete),
        "/api/pick-mods" => {
            let paths: Vec<String> = pick_mod_files().iter().map(|p| p.to_string_lossy().into_owned()).collect();
            Ok(json!({ "paths": paths }))
        }
        "/api/import-paths" => with_body(import),
        "/api/import-link" => with_body(|app, body| super::sources::download(app, text(body, "url"))),
        "/api/import-page" => with_body(|app, body| super::sources::from_page(app, text(body, "url"))),
        "/api/page-image" => with_body(|_, body| super::sources::picture(text(body, "url")).map_err(invalid)),
        "/api/import-folder" => super::sources::folder(app),
        "/api/patcher/start" => client::refuse_when_stopped(app)
            .and_then(|()| spawn_apply_job(app.clone()).map_err(not_now))
            .map(|()| page_state(app)),
        "/api/resume" => {
            if !app.allow_game_writes {
                return Some(Err(not_now("Aplicação desativada por segurança.")));
            }
            client::resume(app);
            Ok(page_state(app))
        }
        "/api/offer" => with_body(|app, body| {
            let on = body.get("available").and_then(Value::as_bool).unwrap_or(false);
            client::offer(app, text(body, "id"), on).map(|()| page_state(app))
        }),
        "/api/use" => with_body(|app, body| {
            let id = body.get("id").and_then(Value::as_str);
            client::choose(app, &text(body, "champion").to_ascii_lowercase(), id).map(|()| page_state(app))
        }),
        "/api/mend" => {
            with_body(|app, body| client::mend(app, body.get("id").and_then(Value::as_str)).map(|()| page_state(app)))
        }
        "/api/find-newer" => with_body(|app, body| {
            let page = client::hunt(app, text(body, "id"))?;
            explore("", Path::new(&page));
            Ok(page_state(app))
        }),
        "/api/end-search" => {
            client::end_hunt(app);
            Ok(page_state(app))
        }
        "/api/check-update" => check_now(app).map_err(not_now).map(|()| page_state(app)),
        "/api/patcher/stop" => spawn_restore_job(app.clone()).map(|()| page_state(app)).map_err(not_now),
        "/api/catalog/refresh" => with_body(refresh_catalog),
        "/api/settings" => with_body(settings),
        "/api/look" => with_body(|app, body| {
            change_look(app, body);
            Ok(page_state(app))
        }),
        // Saved with the other settings, not before.
        "/api/browse-game-dir" => pick_game_folder()
            .map(|dir| json!({ "dir": dir }))
            .map_err(|e| Refused("500 Internal Server Error", format!("{e:#}"))),
        "/api/plugins" => with_body(plugins),
        "/api/open-folder" => {
            let dir = app.mods_dir();
            let _ = std::fs::create_dir_all(&dir);
            explore("", &dir);
            Ok(json!({ "ok": true }))
        }
        "/api/open-log" => {
            note_last_match(app);
            explore("/select,", &log::path(&app.state_dir));
            Ok(json!({ "ok": true }))
        }
        "/api/update" => update(app),
        "/api/open-release" => {
            if let Some(release) = &*app.update.lock().unwrap() {
                explore("", Path::new(&release.page()));
            }
            Ok(json!({ "ok": true }))
        }
        // An error of the page itself.
        "/api/page-error" => with_body(|_, body| {
            log::error(format!("page: {}", text(body, "text")));
            Ok(json!({ "ok": true }))
        }),
        _ => return None,
    })
}

/// Show `path` in the Explorer (`how` is `/select,` to mark a file in its folder), which can't open a path
/// that starts with `\\?\`.
pub(super) fn explore(how: &str, path: &Path) {
    let path = path.to_string_lossy();
    let _ = Command::new("explorer").raw_arg(format!("{how}\"{}\"", path.trim_start_matches(r"\\?\"))).spawn();
}

pub(super) fn text<'v>(body: &'v Value, key: &str) -> &'v str {
    body.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Refuse to change the mods in the game while League runs, before the library changes.
pub(super) fn unless_league_runs(app: &SharedApp) -> Result<(), Refused> {
    let running = is_league_running();
    *app.league_cache.lock().unwrap() = (running, std::time::Instant::now());
    if running {
        return Err(not_now(LEAGUE_RUNS));
    }
    Ok(())
}

/// The plugins of the League client, after what was asked for.
fn plugins(app: &Arc<SharedApp>, body: &Value) -> Result<Value, Refused> {
    let on = body.get("on").and_then(Value::as_bool).unwrap_or(false);
    pengu::act(app, text(body, "do"), text(body, "name"), on).map_err(not_now)?;
    Ok(pengu::view(&app.state_dir))
}

fn disable_all(app: &Arc<SharedApp>) -> Result<Value, Refused> {
    let active = *app.patcher_active.lock().unwrap();
    if active {
        unless_league_runs(app)?;
    }
    {
        let mut mods = app.mods.lock().unwrap();
        for m in mods.iter_mut() {
            m.enabled = false;
            m.available &= !client::is_champion_skin(m);
        }
        let _ = app.save_library(&mods);
    }
    if active {
        trigger_reconcile(app.clone());
    }
    Ok(page_state(app))
}

fn toggle(app: &Arc<SharedApp>, body: &Value) -> Result<Value, Refused> {
    let id = text(body, "id");
    let enabled = body.get("enabled").and_then(Value::as_bool).unwrap_or(false);
    let active = *app.patcher_active.lock().unwrap();
    if active {
        unless_league_runs(app)?;
    }
    let turned_on = {
        let mut mods = app.mods.lock().unwrap();
        turn_on(&mut mods, id, enabled);
        let _ = app.save_library(&mods);
        mods.iter().find(|m| m.id == id && enabled).cloned()
    };
    // Asked for again: looked at again.
    if let Some(m) = turned_on {
        app.forget_refusal(&m);
    }
    if active {
        trigger_reconcile(app.clone());
    }
    Ok(page_state(app))
}

fn edit(app: &Arc<SharedApp>, body: &Value) -> Result<Value, Refused> {
    edit_mod(app, body).map_err(invalid)?;
    Ok(page_state(app))
}

fn replace(app: &Arc<SharedApp>, body: &Value) -> Result<Value, Refused> {
    if replace_mod(app, text(body, "old"), text(body, "new")).map_err(invalid)? {
        trigger_reconcile(app.clone());
    }
    Ok(page_state(app))
}

fn delete(app: &Arc<SharedApp>, body: &Value) -> Result<Value, Refused> {
    let id = text(body, "id");
    let resync =
        *app.patcher_active.lock().unwrap() && app.mods.lock().unwrap().iter().any(|m| m.id == id && m.enabled);
    if resync {
        unless_league_runs(app)?;
    }
    {
        let mut mods = app.mods.lock().unwrap();
        if delete_mod(app, &mut mods, id) {
            let _ = app.save_library(&mods);
        }
    }
    if resync {
        trigger_reconcile(app.clone());
    }
    Ok(page_state(app))
}

/// Import mod files the user chose; the answer also says what became of each.
pub(super) fn import(app: &Arc<SharedApp>, body: &Value) -> Result<Value, Refused> {
    let paths = body.get("paths").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    let (mut new, mut already, mut problems) = (Vec::new(), Vec::new(), Vec::new());
    for path in paths.map(PathBuf::from) {
        match import_mod(app, &path) {
            Ok(Imported::New(m)) => {
                log::info(format!(
                    "imported {} {} ({})",
                    m.name,
                    m.version,
                    m.champion.as_deref().unwrap_or(&m.category)
                ));
                let earlier = earlier_version(&app.mods.lock().unwrap(), &m).map(|o| o.id.clone());
                new.push(json!({ "id": m.id, "earlier": earlier }));
            }
            Ok(Imported::Already(m)) => already.push(m.name),
            Err(e) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let text = format!("{name} could not be imported. It isn't a mod file Magnolia can read.");
                let problem = Problem::new(text, &e);
                log::warn(&problem);
                problems.push(problem);
            }
        }
    }
    if !new.is_empty() {
        check_library(app);
    }
    let mut state = page_state(app);
    state["imported"] = json!({ "new": new, "already": already, "problems": problems });
    Ok(state)
}

fn refresh_catalog(app: &Arc<SharedApp>, body: &Value) -> Result<Value, Refused> {
    let deep = body.get("deep").and_then(Value::as_bool).unwrap_or(false);
    spawn_catalog_refresh(app.clone(), deep, "asked for in the settings").map_err(not_now)?;
    Ok(page_state(app))
}

/// The page closes the window next, which runs the setup.
fn update(app: &Arc<SharedApp>) -> Result<Value, Refused> {
    unless_league_runs(app)?;
    prepare(app).map_err(not_now)?;
    Ok(page_state(app))
}

fn settings(app: &Arc<SharedApp>, body: &Value) -> Result<Value, Refused> {
    change_settings(app, body).map_err(invalid)?;
    // Another install or locale may need another container check.
    let checked = app.clone();
    thread::spawn(move || check_catalog(checked));
    Ok(page_state(app))
}
