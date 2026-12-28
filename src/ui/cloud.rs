//! Optional versioned backups in the user's Drive. Credentials stay in process memory.
use super::{
    library::{import_mod, Imported},
    settings::Look,
    state::SharedApp,
};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::Instant;
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use url::Url;
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

const LIMIT: u64 = 510 * 1024 * 1024;
const DRIVE: &str = "https://www.googleapis.com/drive/v3";
const UPLOAD: &str = "https://www.googleapis.com/upload/drive/v3/files";
const SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
struct Google {
    access: String,
    email: String,
    expires: Instant,
}
struct Device {
    code: String,
    next: Instant,
    expires: Instant,
    interval: Duration,
}
#[derive(Default)]
struct Session {
    google: Option<Google>,
    twitch: Option<String>,
    device: Option<Device>,
}
static SESSION: Mutex<Session> = Mutex::new(Session { google: None, twitch: None, device: None });

#[derive(Serialize, Deserialize)]
struct Snapshot {
    look: Look,
    mods: Vec<Entry>,
}
#[derive(Serialize, Deserialize)]
struct Entry {
    name: String,
    category: String,
    format: String,
    available: bool,
    enabled: bool,
    enabled_at: u64,
    cover: Option<String>,
}

pub(super) fn pack(app: &SharedApp, file: File) -> Result<()> {
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mods = app.mods.lock().unwrap().clone();
    ensure!(!mods.is_empty() && mods.len() <= 500, "Selecione uma biblioteca de 1 a 500 mods.");
    let mut snapshot = Snapshot { look: app.settings.lock().unwrap().look.clone(), mods: Vec::new() };
    let root = fs::canonicalize(app.mods_dir())?;
    let mut size = 0;
    for (i, m) in mods.iter().enumerate() {
        let path = fs::canonicalize(&m.mod_path)?;
        ensure!(
            path.parent() == Some(root.as_path()) && matches!(m.format.as_str(), "fantome" | "modpkg"),
            "Importe os mods externos para a pasta da biblioteca antes de fazer backup."
        );
        crate::formats::mod_reader::load_mod(&path).context("Mod ilegível. Verifique a biblioteca antes de enviar.")?;
        let mut source = File::open(path)?;
        size += source.metadata()?.len();
        ensure!(size <= LIMIT, "Biblioteca maior que 510 MB.");
        zip.start_file(format!("mod{i}"), options)?;
        std::io::copy(&mut source, &mut zip)?;
        let mut cover = None;
        if let Some(name) = &m.thumb_file {
            let folder = app.thumbs_dir();
            let path = fs::canonicalize(folder.join(name))?;
            ensure!(path.parent() == Some(fs::canonicalize(folder)?.as_path()), "Capa externa inválida.");
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
            ensure!(matches!(ext, "png" | "jpg" | "jpeg" | "webp"), "Formato de capa inválido.");
            let mut image = File::open(&path)?;
            ensure!(image.metadata()?.len() <= 16 * 1024 * 1024, "Capa maior que 16 MB.");
            zip.start_file(format!("cover{i}"), options)?;
            size += std::io::copy(&mut image, &mut zip)?;
            cover = Some(ext.to_string());
        }
        snapshot.mods.push(Entry {
            name: m.name.clone(),
            category: m.category.clone(),
            format: m.format.clone(),
            available: m.available,
            enabled: m.enabled,
            enabled_at: m.enabled_at,
            cover,
        });
    }
    zip.start_file("library.json", options)?;
    serde_json::to_writer(&mut zip, &snapshot)?;
    ensure!(zip.finish()?.metadata()?.len() <= LIMIT, "Biblioteca maior que 510 MB.");
    Ok(())
}

pub(super) fn restore(app: &Arc<SharedApp>, file: File, dir: &Path) -> Result<()> {
    ensure!(
        !*app.patcher_active.lock().unwrap() && !crate::apply::state::is_league_running(),
        "Desligue os mods e encerre a partida antes de restaurar."
    );
    let mut zip = ZipArchive::new(file)?;
    let snapshot: Snapshot = serde_json::from_reader(zip.by_name("library.json")?.take(1024 * 1024))?;
    ensure!((1..=500).contains(&snapshot.mods.len()), "Biblioteca inválida.");
    let mut total = 0;
    let mut paths = Vec::new();
    for (i, m) in snapshot.mods.iter().enumerate() {
        ensure!(
            matches!(m.format.as_str(), "fantome" | "modpkg")
                && m.name.chars().count() <= 120
                && crate::planning::classify::CATEGORIES.iter().any(|(k, _)| *k == m.category),
            "Dados do mod inválidos."
        );
        let path = dir.join(format!("{i}.{}", m.format));
        let mut entry = zip.by_name(&format!("mod{i}"))?;
        ensure!(entry.compression() == zip::CompressionMethod::Stored, "Arquivo inválido.");
        total += std::io::copy(&mut entry.by_ref().take(LIMIT - total + 1), &mut File::create_new(&path)?)?;
        ensure!(total <= LIMIT, "Biblioteca muito grande.");
        let guard = super::sources::scan(&path)?;
        crate::formats::mod_reader::load_mod(&path)?;
        drop(entry);
        let mut cover = None;
        if let Some(ext) = &m.cover {
            ensure!(matches!(ext.as_str(), "png" | "jpeg" | "jpg" | "webp"), "Capa inválida.");
            let mut bytes = Vec::new();
            zip.by_name(&format!("cover{i}"))?.take(16 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
            ensure!(
                bytes.len() <= 16 * 1024 * 1024
                    && (bytes.starts_with(b"\x89PNG\r\n\x1a\n")
                        || bytes.starts_with(b"\xff\xd8\xff")
                        || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"))),
                "Imagem de capa inválida."
            );
            total += bytes.len() as u64;
            ensure!(total <= LIMIT, "Biblioteca muito grande.");
            let name = format!("cloud-{:x}.{ext}", Sha256::digest(&bytes));
            fs::write(dir.join(&name), &bytes)?;
            cover = Some(name);
        }
        paths.push((path, guard, cover));
    }
    ensure!(
        !*app.patcher_active.lock().unwrap() && !crate::apply::state::is_league_running(),
        "Desligue os mods antes de restaurar."
    );
    let mut changes = Vec::new();
    for ((path, _guard, cover), saved) in paths.into_iter().zip(&snapshot.mods) {
        let item = match import_mod(app, &path)? {
            Imported::New(m) | Imported::Already(m) => m,
        };
        if let Some(name) = &cover {
            crate::files::write_atomic(&app.thumbs_dir().join(name), &fs::read(dir.join(name))?)?;
        }
        changes.push((item.id, saved, cover));
    }
    {
        let mut mods = app.mods.lock().unwrap();
        let mut updated = mods.clone();
        for (id, m, cover) in changes {
            let item = updated.iter_mut().find(|x| x.id == id).context("A biblioteca foi alterada.")?;
            item.name = m.name.clone();
            item.category = m.category.clone();
            item.available = m.available;
            item.enabled = m.enabled;
            item.enabled_at = m.enabled_at.min(i64::MAX as u64);
            if cover.is_some() {
                item.thumb_file = cover;
            }
        }
        app.save_library(&updated)?;
        *mods = updated;
    }
    super::settings::change_look(app, &serde_json::to_value(snapshot.look)?);
    super::checks::check_library(app);
    Ok(())
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().redirects(0).timeout(Duration::from_secs(180)).build()
}
fn ok(r: Result<ureq::Response, ureq::Error>) -> Result<ureq::Response> {
    match r {
        Ok(r) if (200..300).contains(&r.status()) => Ok(r),
        Err(ureq::Error::Status(401, _)) => bail!("Sessão expirada. Desconecte e entre novamente."),
        Err(ureq::Error::Status(403, _)) => {
            bail!("Acesso negado. Confira a permissão, a API Drive e o espaço disponível.")
        }
        _ => bail!("Serviço indisponível ou solicitação recusada. Tente novamente."),
    }
}
fn read(r: Result<ureq::Response, ureq::Error>) -> Result<Value> {
    Ok(serde_json::from_reader(ok(r)?.into_reader().take(1024 * 1024))?)
}
fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str().filter(|s| !s.is_empty()).context("Resposta incompleta do serviço.")
}
fn nonce() -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::getrandom(&mut bytes).map_err(|_| anyhow::anyhow!("Falha ao iniciar a sessão."))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}
fn callback(line: &str, state: &str) -> Option<String> {
    let path = line.strip_prefix("GET ")?.split_whitespace().next()?;
    if !path.starts_with("/?") {
        return None;
    }
    let url = Url::parse(&format!("http://127.0.0.1{path}")).ok()?;
    let param = |key: &str| url.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned());
    if param("state")? != state {
        return None;
    }
    Some(param("code").unwrap_or_default())
}
fn google(app: &SharedApp) -> Result<Google> {
    use std::io::BufRead;
    let file = File::open(app.state_dir.join("google-desktop.json")).context(
        "Coloque google-desktop.json na pasta de dados do SkinLabs. Use um cliente OAuth Desktop com Drive API ativa.",
    )?;
    let cfg: Value = serde_json::from_reader(file.take(65536))?;
    let id = field(&cfg["installed"], "client_id").context("Use um cliente Google do tipo Desktop.")?;
    let secret = field(&cfg["installed"], "client_secret")?;
    let server = std::net::TcpListener::bind("127.0.0.1:0")?;
    server.set_nonblocking(true)?;
    let redirect = format!("http://{}/", server.local_addr()?);
    let verifier = nonce()?;
    let state = nonce()?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut auth = Url::parse("https://accounts.google.com/o/oauth2/v2/auth")?;
    auth.query_pairs_mut().extend_pairs([
        ("client_id", id),
        ("scope", SCOPE),
        ("response_type", "code"),
        ("redirect_uri", &redirect),
        ("state", &state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("prompt", "select_account"),
    ]);
    super::routes::explore("", Path::new(auth.as_str()));
    let start = Instant::now();
    let code = loop {
        ensure!(start.elapsed().as_secs() < 180, "Login expirado.");
        let (mut socket, _) = match server.accept() {
            Ok(pair) => pair,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        socket.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut line = String::new();
        if std::io::BufReader::new(Read::by_ref(&mut socket).take(8192)).read_line(&mut line).is_err() {
            continue;
        }
        if let Some(code) = callback(&line, &state) {
            let _=socket.write_all(b"HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nVolte ao SkinLabs para conferir o login. Pode fechar esta aba.");
            ensure!(!code.is_empty(), "Login cancelado.");
            break code;
        }
    };
    let token = read(agent().post("https://oauth2.googleapis.com/token").send_form(&[
        ("client_id", id),
        ("client_secret", secret),
        ("grant_type", "authorization_code"),
        ("code", &code),
        ("redirect_uri", &redirect),
        ("code_verifier", &verifier),
    ]))?;
    let access = field(&token, "access_token")?.to_owned();
    let user = read(drive("GET", &format!("{DRIVE}/about"), &access).query("fields", "user(emailAddress)").call())?;
    Ok(Google {
        email: field(&user["user"], "emailAddress")?.to_owned(),
        access,
        expires: Instant::now() + Duration::from_secs(token["expires_in"].as_u64().unwrap_or(3600).min(3600)),
    })
}
fn twitch(app: &SharedApp, session: &mut Session, start: bool) -> Result<Value> {
    let id = fs::read_to_string(app.state_dir.join("twitch-client-id.txt"))
        .context("Guarde o ID público do aplicativo Twitch em twitch-client-id.txt na pasta de dados do SkinLabs.")?;
    let id = id.trim();
    ensure!(!id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()), "ID Twitch inválido.");
    if start {
        let v =
            read(agent().post("https://id.twitch.tv/oauth2/device").send_form(&[("client_id", id), ("scopes", "")]))?;
        let interval = Duration::from_secs(v["interval"].as_u64().unwrap_or(5).clamp(5, 60));
        let code = field(&v, "user_code")?;
        session.device = Some(Device {
            code: field(&v, "device_code")?.to_owned(),
            next: Instant::now() + interval,
            interval,
            expires: Instant::now() + Duration::from_secs(v["expires_in"].as_u64().unwrap_or(600).min(1800)),
        });
        super::routes::explore("", Path::new("https://www.twitch.tv/activate"));
        return Ok(json!({"device":code}));
    }
    let d = session.device.as_mut().context("Inicie o login Twitch.")?;
    ensure!(Instant::now() < d.expires, "Código Twitch expirado.");
    if Instant::now() < d.next {
        return Ok(json!({"pending":true}));
    }
    d.next = Instant::now() + d.interval;
    let r = agent().post("https://id.twitch.tv/oauth2/token").send_form(&[
        ("client_id", id),
        ("scopes", ""),
        ("device_code", &d.code),
        ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
    ]);
    let token = match r {
        Err(ureq::Error::Status(400, r)) => {
            let err: Value = serde_json::from_reader(r.into_reader().take(4096))?;
            ensure!(err["message"] == "authorization_pending", "Login Twitch cancelado ou expirado.");
            return Ok(json!({"pending":true}));
        }
        other => read(other)?,
    };
    let profile = read(
        agent()
            .get("https://id.twitch.tv/oauth2/validate")
            .set("Authorization", &format!("OAuth {}", field(&token, "access_token")?))
            .call(),
    )?;
    ensure!(profile["client_id"] == id, "Conta Twitch inválida.");
    session.twitch = Some(field(&profile, "login")?.to_owned());
    session.device = None;
    Ok(json!({"done":true}))
}

fn drive(method: &str, url: &str, token: &str) -> ureq::Request {
    agent().request(method, url).set("Authorization", &format!("Bearer {token}"))
}
fn list(token: &str) -> Result<Vec<Value>> {
    let result = read(
        drive("GET", &format!("{DRIVE}/files"), token)
            .query("q", "trashed = false and appProperties has { key='skinlabs' and value='v1' }")
            .query("orderBy", "createdTime desc")
            .query("pageSize", "100")
            .query("fields", "files(id,createdTime,size,sha256Checksum,appProperties)")
            .call(),
    )?;
    Ok(result["files"]
        .as_array()
        .context("Lista de backups inválida.")?
        .iter()
        .filter(|v| verified(v))
        .cloned()
        .collect())
}
fn verified(v: &Value) -> bool {
    let hash = v["sha256Checksum"].as_str().unwrap_or("");
    hash.len() == 64
        && hash.bytes().all(|c| c.is_ascii_hexdigit())
        && v["appProperties"]["digest"] == hash
        && v["id"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
}
fn hash(path: &Path) -> Result<String> {
    let mut h = Sha256::new();
    std::io::copy(&mut File::open(path)?, &mut h)?;
    Ok(format!("{:x}", h.finalize()))
}
fn upload_url(location: &str) -> bool {
    Url::parse(location).is_ok_and(|u| {
        u.origin().ascii_serialization() == "https://www.googleapis.com"
            && u.path() == "/upload/drive/v3/files"
            && u.username().is_empty()
            && u.password().is_none()
    })
}
fn upload(token: &str, path: &Path) -> Result<()> {
    let file = File::open(path)?;
    let size = file.metadata()?.len().to_string();
    let digest = hash(path)?;
    let metadata = json!({"name":format!("SkinLabs-{}.zip",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis()),"mimeType":"application/zip","appProperties":{"skinlabs":"v1","digest":digest}});
    let init = ok(drive("POST", UPLOAD, token)
        .query("uploadType", "resumable")
        .query("fields", "id,sha256Checksum,appProperties")
        .set("X-Upload-Content-Type", "application/zip")
        .set("X-Upload-Content-Length", &size)
        .set("Content-Type", "application/json; charset=UTF-8")
        .send_string(&metadata.to_string()))?;
    let url = init.header("Location").context("Drive não iniciou o envio.")?;
    ensure!(upload_url(url), "Destino de envio inválido.");
    let done =
        read(drive("PUT", url, token).set("Content-Type", "application/zip").set("Content-Length", &size).send(file))?;
    ensure!(verified(&done) && done["sha256Checksum"] == digest, "Drive não confirmou a integridade da cópia.");
    Ok(())
}
fn transfer(app: &Arc<SharedApp>, token: &str, restore_id: Option<&str>) -> Result<Value> {
    let dir = std::env::temp_dir().join(format!("SkinLabs-drive-{}", nonce()?));
    fs::create_dir(&dir)?;
    let path = dir.join("snapshot.zip");
    let result = (|| -> Result<Value> {
        if let Some(id) = restore_id {
            let v = list(token)?.into_iter().find(|v| v["id"] == id).context("Selecione um backup válido.")?;
            let stream = ok(drive("GET", &format!("{DRIVE}/files/{id}"), token).query("alt", "media").call())?;
            let size = std::io::copy(&mut stream.into_reader().take(LIMIT + 1), &mut File::create_new(&path)?)?;
            ensure!(
                size <= LIMIT && v["sha256Checksum"] == hash(&path)?,
                "Cópia alterada ou incompleta. Escolha outra versão."
            );
            restore(app, File::open(&path)?, &dir)?;
        } else {
            pack(app, File::create_new(&path)?)?;
            upload(token, &path)?;
        }
        Ok(json!({"done":true}))
    })();
    if let Ok(files) = fs::read_dir(&dir) {
        for file in files.flatten() {
            let _ = fs::remove_file(file.path());
        }
    }
    let _ = fs::remove_dir(dir);
    result
}
pub(super) fn handle(app: &Arc<SharedApp>, body: &Value) -> Result<Value> {
    let mut s = SESSION.try_lock().map_err(|_| anyhow::anyhow!("Aguarde a operação em andamento."))?;
    if s.google.as_ref().is_some_and(|g| Instant::now() >= g.expires) {
        s.google = None;
    }
    let action = super::routes::text(body, "action");
    match action {
        "google" => s.google = Some(google(app)?),
        "twitch" | "poll" => return twitch(app, &mut s, action == "twitch"),
        "unlink" => *s = Session::default(),
        "folder" => super::routes::explore("", &app.state_dir),
        "status" => (),
        "list" | "push" | "pull" => {
            let token = &s.google.as_ref().context("Conecte o Google Drive.")?.access;
            if action == "list" {
                return Ok(json!({"files":list(token)?}));
            }
            return transfer(app, token, (action == "pull").then(|| super::routes::text(body, "id")));
        }
        _ => bail!("Ação desconhecida."),
    }
    Ok(json!({"email":s.google.as_ref().map(|g|&g.email),"twitch":s.twitch,
        "googleReady":app.state_dir.join("google-desktop.json").is_file(),"twitchReady":app.state_dir.join("twitch-client-id.txt").is_file()}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn callback_requires_state() {
        assert_eq!(callback("GET /?code=a%2Fb&state=test HTTP/1.1", "test").as_deref(), Some("a/b"));
        assert!(callback("GET /?code=x&state=other HTTP/1.1", "test").is_none());
        assert!(callback("GET /?code=x HTTP/1.1", "test").is_none());
    }
    #[test]
    fn drive_only_uploads_to_google() {
        assert!(upload_url(&format!("{UPLOAD}?upload_id=a")));
        assert!(!upload_url("https://www.googleapis.com.example.com/upload/drive/v3/files"));
        assert!(!upload_url("http://www.googleapis.com/upload/drive/v3/files"));
    }
    #[test]
    fn corrupt_versions_are_unavailable() {
        let mut v = json!({"id":"file_id-2","sha256Checksum":"a".repeat(64),"appProperties":{"digest":"a".repeat(64)}});
        assert!(verified(&v));
        v["sha256Checksum"] = json!("b".repeat(64));
        assert!(!verified(&v));
        v["id"] = json!("../other");
        v["sha256Checksum"] = json!("a".repeat(64));
        assert!(!verified(&v));
    }
}
