use super::{cloud, state::SharedApp};
use crate::{
    apply::state::{process_id, read_mods_in_game, AppliedModEntry},
    files::write_atomic,
    log,
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
use windows::Win32::{
    Foundation::HANDLE,
    System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
};
use zip::{write::SimpleFileOptions, ZipWriter};
static EXIT: Mutex<Option<u32>> = Mutex::new(None);
static LOCK: Mutex<()> = Mutex::new(());
/// The game being played, held to learn how it ends.
static GAME: Mutex<Option<OwnedHandle>> = Mutex::new(None);
/// Hold the game that runs, unless it is held already.
pub(super) fn hold_game() {
    let mut game = GAME.lock().unwrap();
    settle(&mut game);
    if game.is_none() {
        // Only query the exit status, never read game memory.
        *game = process_id("League of Legends.exe").and_then(|pid| unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            Some(OwnedHandle::from_raw_handle(handle.0))
        });
    }
}
/// Note the exit code of the game held, and let go of it, once it has ended.
fn settle(game: &mut Option<OwnedHandle>) {
    let Some(handle) = game.as_ref() else { return };
    let mut code = 0;
    // SAFETY: the handle is ours and open.
    let known = unsafe { GetExitCodeProcess(HANDLE(handle.as_raw_handle()), &mut code) }.is_ok();
    if !known || code != 259 {
        *EXIT.lock().unwrap() = known.then_some(code);
        *game = None;
    }
}
/// Forget the exit code of the match before.
pub(super) fn forget_exit() {
    settle(&mut GAME.lock().unwrap());
    *EXIT.lock().unwrap() = None;
}
/// Exit code of the last match, until its report takes it.
pub(super) fn last_exit() -> Option<u32> {
    settle(&mut GAME.lock().unwrap());
    *EXIT.lock().unwrap()
}
fn tail(path: &Path) -> String {
    let Ok(mut f) = File::open(path) else { return String::new() };
    let mut buf = Vec::new();
    let len = f.metadata().map(|m| m.len()).unwrap_or_default();
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(512 * 1024)));
    let _ = f.take(512 * 1024).read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}
fn patch(dir: &Path) -> String {
    tail(&log::path(dir))
        .lines()
        .rev()
        .filter_map(|s| s.split_once("info  League ")?.1.split_whitespace().next())
        .find(|s| s.contains('.') && s.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
        .unwrap_or("indisponível")
        .to_owned()
}
fn clean(s: &str) -> String {
    s.lines()
        .filter(|l| {
            let low = l.to_lowercase();
            ![
                "token",
                "authorization",
                "bearer",
                "password",
                "senha",
                "secret",
                "puuid",
                "account",
                "summonerid",
                "session",
                "api_key",
                "api-key",
                "apikey",
                "access key",
                "ghp_",
                "github_pat_",
                "ya29.",
                "gocsp-",
                "client_id",
                "code=",
                "/users/",
                "/home/",
                "command line",
                "linha de comando",
                "cookie",
                "@",
                "http",
                "\\",
                "-riot",
                "id:",
                "id=",
            ]
            .iter()
            .any(|k| low.contains(k))
                && !l.split_whitespace().any(|w| {
                    w.len() > 48
                        || w.matches(':').count() > 2
                        || (w.matches('.').count() >= 3 && w.bytes().any(|b| b.is_ascii_digit()))
                        || w.split(|c: char| !c.is_ascii_digit()).any(|n| n.len() >= 6)
                })
        })
        .map(|l| l.chars().filter(|c| !c.is_control() && !matches!(c, '<' | '>')).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}
fn evidence(raw: &str) -> &'static str {
    if raw.trim().is_empty() {
        return "Log da partida indisponível ou vazio.";
    }
    let text = raw.to_ascii_lowercase();
    if ["installation is corrupt", "integrity violation", "your game files are corrupted"]
        .iter()
        .any(|s| text.contains(s))
    {
        "O log menciona falha de integridade. Feche o jogo e repare o LoL no Riot Client antes de jogar."
    } else if text.contains("fatal error") {
        "O log registra um erro fatal sem mensagem explícita de integridade no trecho analisado."
    } else {
        "O trecho analisado não confirma falha de integridade. Alertas externos podem não aparecer no log."
    }
}
// Do not copy arbitrary log messages, arguments or identifiers.
fn events(raw: &str) -> String {
    let mut out = Vec::new();
    for line in raw.lines().rev() {
        let Some(tag) = [
            "mods turned on",
            "mods are in the game",
            "restored to 100% stock",
            "Patcher stopped",
            "did not end normally",
            "FATAL ERROR",
            "Installation is corrupt",
            "resolverLink is null",
            "BuffHashMap",
            "r3dRenderLayer::Close",
            "ERROR",
            "WARN",
            "disconnect",
            "reconnect",
            "packet loss",
            "timeout",
            "crash",
            "added ",
            "removed ",
        ]
        .into_iter()
        .find(|t| line.contains(t)) else {
            continue;
        };
        let time = line
            .get(..19)
            .filter(|t| t.bytes().all(|c| c.is_ascii_digit() || b" :-".contains(&c)) && t.as_bytes()[10] == b' ')
            .unwrap_or("");
        let elapsed =
            line.split_once('|').and_then(|(s, _)| s.trim().parse::<f64>().ok()).filter(|n| (0.0..86400.0).contains(n));
        out.push(format!("{} {tag}", elapsed.map(|s| format!("{s:.2}s")).unwrap_or_else(|| time.to_owned())));
        if out.len() == 150 {
            break;
        }
    }
    out.reverse();
    if out.is_empty() {
        "Sem eventos reconhecidos ou log indisponível.".into()
    } else {
        out.join("\n")
    }
}
fn latest(dir: &Path, ending: &str) -> Option<PathBuf> {
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().unwrap_or_default().to_string_lossy().ends_with(ending))
        .max_by_key(|p| fs::metadata(p).and_then(|m| m.modified()).ok())
}
fn read(path: &Path) -> Value {
    fs::read(path).ok().and_then(|s| serde_json::from_slice(&s).ok()).unwrap_or_default()
}
fn safe_id(s: &str) -> bool {
    (15..=48).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit() || b"-_T".contains(&b))
}
fn windows_error() -> bool {
    use std::os::windows::process::CommandExt;
    let Ok(root) = std::env::var("SystemRoot") else { return false };
    std::process::Command::new(Path::new(&root).join("System32/wevtutil.exe"))
        .args([
            "qe",
            "Application",
            "/q:*[System[(EventID=1000) and TimeCreated[timediff(@SystemTime) <= 180000]]]",
            "/rd:true",
            "/c:10",
            "/f:xml",
        ])
        .creation_flags(0x08000000)
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains(">league of legends.exe<"))
}
fn archive(root: &Path, id: &str, info: &Value, photo: &[u8]) -> Result<()> {
    ensure!(safe_id(id), "Relatório inválido");
    let mut zip = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for key in ["resumo.md", "SkinLabs.log", "r3dlog.txt", "netlog.txt", "cliente.log", "relato.txt"] {
        zip.start_file(key, opt)?;
        zip.write_all(info[key].as_str().unwrap_or("Log indisponível").as_bytes())?;
    }
    if !photo.is_empty() {
        zip.start_file("imagem.jpg", opt)?;
        zip.write_all(photo)?;
    }
    write_atomic(&root.join(format!("{id}.zip")), &zip.finish()?.into_inner())?;
    Ok(())
}
// Snapshot before the restore job removes the ownership records.
fn ownership(dir: &Path, mods: &[AppliedModEntry]) -> String {
    use std::collections::{BTreeMap, BTreeSet};
    let Ok(Some(state)) = crate::apply::state::load_state(dir) else {
        return "Sem registro de alterações disponível.".into();
    };
    let mut files = BTreeMap::<String, BTreeSet<String>>::new();
    let mut add = |target: &str, owner: &str| {
        let file = target.rsplit(['/', '\\']).next().unwrap_or_default();
        let key = crate::files::norm_path(owner);
        let name = mods
            .iter()
            .find(|m| !key.is_empty() && crate::files::norm_path(&m.mod_path) == key)
            .map(|m| clean(&m.mod_name))
            .unwrap_or_else(|| "Mod não identificado".into());
        files.entry(clean(file)).or_default().insert(name);
    };
    for slot in &state.patched_slots {
        add(&slot.target_rel, &slot.owner_mod);
    }
    for wad in &state.replaced_wads {
        add(&wad.target_rel, &wad.owner_mod);
        for slot in &wad.piggyback {
            add(&wad.target_rel, &slot.owner_mod);
        }
    }
    files
        .into_iter()
        .map(|(file, names)| format!("{file} — {}", names.into_iter().collect::<Vec<_>>().join(", ")))
        .collect::<Vec<_>>()
        .join("\n")
}

fn collect(
    app: &SharedApp,
    game: Option<&Path>,
    crash: bool,
    mods: Vec<AppliedModEntry>,
    owners: String,
    exit: Option<u32>,
) -> Result<Value> {
    let root = app.state_dir.join("crashes");
    fs::create_dir_all(&root)?;
    let now = log::now();
    let start = game.and_then(Path::parent).and_then(Path::file_name).and_then(|s| s.to_str()).filter(|s| safe_id(s));
    let id = if crash {
        start.context("Data da partida inválida")?.to_owned()
    } else {
        format!(
            "{}_{}",
            now.replace(' ', "_").replace(':', "-"),
            SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.subsec_nanos()
        )
    };
    let version = patch(&app.state_dir);
    let library = app.mods.lock().unwrap().clone();
    let mut names = Vec::new();
    let mut champions = Vec::new();
    let mut details = String::new();
    let mut keys = Vec::new();
    for m in &mods {
        let entry = library.iter().find(|v| super::view::active_entry_matches(m, v));
        let name = clean(&m.mod_name).chars().take(90).collect::<String>();
        let ver = entry.map(|v| clean(&v.version)).unwrap_or_default();
        if let Some(c) = entry.and_then(|v| v.champion.as_ref()) {
            champions.push(clean(c));
        }
        let hash = entry.and_then(|v| cloud::hash(Path::new(&v.mod_path)).ok()).unwrap_or_default();
        if let Some(v) = entry.filter(|_| !hash.is_empty()) {
            keys.push((v.id.clone(), hash.clone()));
        }
        details.push_str(&format!("- {name} {ver} SHA-256: {hash}\n"));
        names.push(name);
    }
    let raw = game.map(tail).unwrap_or_default();
    let duration = raw
        .lines()
        .rev()
        .find_map(|l| l.split_once('|')?.0.trim().parse::<f64>().ok().filter(|v| (0.0..86400.0).contains(v)))
        .map(|v| format!("{v:.0}s"))
        .unwrap_or("n/d".into());
    let dir = PathBuf::from(app.settings.lock().unwrap().game_dir.clone());
    let client = dir.parent().and_then(|p| latest(&p.join("Logs/LeagueClient Logs"), "LeagueClient.log"));
    let net = game.and_then(Path::parent).and_then(|d| latest(d, "_netlog.txt"));
    let kind = if crash { "Partida interrompida" } else { "Bug" };
    let title = format!(
        "[{kind}] {} — {} — SkinLabs {} / patch {version}",
        champions.join(", "),
        names.join(", ").chars().take(70).collect::<String>(),
        super::client::VERSION
    );
    let event =
        if crash && !cfg!(test) && windows_error() { "Application Error 1000 (LoL, últimos 3 min)" } else { "n/d" };
    let context = if crash {
        "O encerramento pode ter sido forçado. A presença de mods não confirma a causa."
    } else {
        "O log mais recente pode pertencer a outra partida. Os mods refletem o estado atual."
    };
    let public_title = format!("[{kind}] SkinLabs {} / patch {version}", super::client::VERSION);
    let findings = format!("{}\n{context}", evidence(&raw));
    let checks = super::view::diagnostics(&dir, &app.state_dir);
    let local = if checks.is_empty() {
        "Índices legíveis. Originalidade não verificada.".to_string()
    } else {
        checks.join("\n")
    };
    let summary = format!(
        "{title}\nArquivos alterados e mods registrados (não confirma a causa)\n{owners}\n{findings}\nDiagnóstico local na coleta (Global, UI, Audio)\n{local}\nInício do log: {} · Observado: {now} · Último registro: {duration}\nSaída: {} · Windows: {event}\nMods registrados ({})\n{details}",
        start.unwrap_or("n/d"),
        exit.map(|x| format!("0x{x:08X}")).unwrap_or("n/d".into()),
        mods.len()
    );
    let skinlog = tail(&log::path(&app.state_dir));
    let session = skinlog.rsplit_once(" started, engine Magnolia").map(|(_, s)| s).unwrap_or(&skinlog);
    let info = json!({"id":id,"title":public_title,"findings":findings,"resumo.md":summary,"SkinLabs.log":events(session),"r3dlog.txt":events(&raw),"netlog.txt":net.map(|p|events(&tail(&p))),"cliente.log":client.map(|p|events(&tail(&p))),"patch":version,"mods":keys});
    let _guard = LOCK.lock().unwrap();
    if crash {
        archive(&root, &id, &info, &[])?;
        write_atomic(&root.join(format!("{id}.json")), &serde_json::to_vec(&info)?)?;
        let history = root.join("history.json");
        let mut seen = read(&history);
        if seen["patch"] != version {
            seen = json!({"patch":version,"matches":{}});
        }
        seen["matches"][&id] = info["mods"].clone();
        write_atomic(&history, &serde_json::to_vec(&seen)?)?;
        // Announce the report only once its history is visible to the UI.
        write_atomic(&root.join("pending.json"), &serde_json::to_vec(&info)?)?;
    }
    Ok(info)
}
pub(super) fn capture(app: &Arc<SharedApp>, file: PathBuf) {
    let mods = read_mods_in_game(&app.state_dir);
    let owners = ownership(&app.state_dir, &mods);
    let exit = EXIT.lock().unwrap().take();
    let app = app.clone();
    std::thread::spawn(move || {
        for _ in 0..100 {
            if !app.job.lock().unwrap().running {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if collect(&app, Some(&file), true, mods, owners, exit).is_err() {
            log::warn("Falha ao gravar diagnóstico da partida.");
        }
    });
}
pub(super) fn suspects(app: &SharedApp) -> Vec<String> {
    let root = app.state_dir.join("crashes");
    let history = read(&root.join("history.json"));
    let Some(matches) = history["matches"].as_object() else { return vec![] };
    if matches.len() < 2 || history["patch"] == "indisponível" || history["patch"] != patch(&app.state_dir) {
        return vec![];
    }
    let mut counts = std::collections::HashMap::new();
    for r in matches.values() {
        if let Some(list) = r.as_array() {
            for m in list {
                *counts
                    .entry((m[0].as_str().unwrap_or_default().to_owned(), m[1].as_str().unwrap_or_default().to_owned()))
                    .or_insert(0) += 1;
            }
        }
    }
    app.mods
        .lock()
        .unwrap()
        .iter()
        .filter(|m| m.enabled && counts.iter().any(|((id, _), n)| *n >= 2 && id == &m.id))
        .map(|m| m.name.clone())
        .collect()
}
fn issue(info: &Value) -> Result<url::Url> {
    let mut url = url::Url::parse("https://github.com/Miyzuu/SkinLabs/issues/new")?;
    // Older reports embedded mod names in both the title and summary. Keep those local.
    let (title, summary) = match (info["title"].as_str(), info["findings"].as_str()) {
        (Some(title), Some(findings)) => (title, findings),
        _ => ("[Bug] SkinLabs", "Relatório de versão anterior."),
    };
    let notes = clean(info["relato.txt"].as_str().unwrap_or_default());
    let body = format!(
        "{}\n\n{}\n\nRevise e anexe o ZIP manualmente.",
        summary.chars().take(720).collect::<String>(),
        notes.chars().take(360).collect::<String>()
    );
    for limit in [1080, 700, 400, 180, 0] {
        url.set_query(None);
        url.query_pairs_mut()
            .append_pair("template", "bug.md")
            .append_pair("title", &title.chars().take(140).collect::<String>())
            .append_pair("body", &body.chars().take(limit).collect::<String>());
        if url.as_str().len() < 1950 {
            return Ok(url);
        }
    }
    anyhow::bail!("Título longo demais.")
}
pub(super) fn handle(app: &Arc<SharedApp>, body: &Value) -> Result<Value> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let root = app.state_dir.join("crashes");
    let pending = root.join("pending.json");
    let get = |key: &str| super::routes::text(body, key);
    let action = get("action");
    if action == "folder" {
        super::routes::explore("", &root);
        return Ok(json!({}));
    }
    let mut info = read(&pending);
    if action == "pending" {
        return Ok(json!({"id":info["id"],"summary":info["resumo.md"],"folder":root}));
    }
    if get("id").is_empty() {
        ensure!(matches!(action, "save" | "github"), "Ação inválida");
        let game = PathBuf::from(app.settings.lock().unwrap().game_dir.clone());
        let file = game.parent().and_then(super::last_match::newest_game_log);
        let mods = read_mods_in_game(&app.state_dir);
        let owners = ownership(&app.state_dir, &mods);
        info = collect(app, file.as_deref(), false, mods, owners, None)?;
    } else {
        ensure!(safe_id(get("id")), "Relatório inválido");
        if info["id"] != get("id") {
            info = read(&root.join(format!("{}.json", get("id"))));
            ensure!(info["id"] == get("id"), "O relatório mudou. Abra novamente.");
        }
    }
    let id = info["id"].as_str().context("Sem relatório")?.to_owned();
    let _guard = LOCK.lock().unwrap();
    if action != "dismiss" {
        ensure!(matches!(action, "save" | "github"), "Ação inválida");
        info["relato.txt"] = json!(format!(
            "Ação: {}\nMinuto: {}\nErro: {}",
            clean(get("activity")),
            clean(get("minute")),
            clean(get("error"))
        ));
        let bytes = STANDARD.decode(get("photo"))?;
        ensure!(bytes.is_empty() || bytes.starts_with(&[255, 216, 255]), "Imagem inválida");
        archive(&root, &id, &info, &bytes)?;
        if !get("id").is_empty() || action == "save" {
            write_atomic(&root.join(format!("{id}.json")), &serde_json::to_vec(&info)?)?;
        }
        if action == "github" {
            cloud::open_url(&issue(&info)?)?;
        }
    }
    if read(&pending)["id"] == id {
        fs::remove_file(pending)?;
    }
    Ok(json!({"id":id,"path":root.join(format!("{id}.zip"))}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn report_distinguishes_integrity_signals_from_an_unexplained_exit() {
        assert!(evidence("FATAL ERROR - Installation is corrupt").contains("Riot Client"));
        assert!(evidence("INTEGRITY VIOLATION").contains("Riot Client"));
        assert!(evidence("FATAL ERROR").contains("erro fatal"));
        assert!(evidence("ERROR BuffHashMap").contains("não confirma"));
        assert!(evidence("").contains("indisponível"));
    }
    #[test]
    fn public_draft_excludes_local_mod_details_and_credentials() {
        let mut info = json!({"title":"[Bug] SkinLabs", "findings":"Indício", "resumo.md":"private",
            "relato.txt":"Loja\nC:/Users/private\nghp_private\ncode=private"});
        let link = issue(&info).unwrap();
        assert!(link.as_str().contains("Loja") && !link.as_str().contains("private"));
        info["title"] = json!("private");
        info["findings"] = Value::Null;
        assert!(!issue(&info).unwrap().as_str().contains("private"));
    }
    #[test]
    fn logs_do_not_copy_credentials() {
        let log = "12.40 | ERROR | IP 10.1.2.3 token=abc account 123456\n13 | INFO | hello";
        assert_eq!(events(log), "12.40s ERROR");
        assert_eq!(clean("Q\n10.1.2.3\ntoken=secret\n123456789"), "Q");
        assert!(!safe_id("../../secret.json"));
        let link = issue(&json!({"title":"[Crash] Briar","resumo.md":"x".repeat(4000)})).unwrap();
        assert!(link.as_str().len() < 1950 && link.host_str() == Some("github.com"));
    }
}
