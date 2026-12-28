//! Plugins inside the League client: the core of Pengu Loader (`assets/pengu`, v1.1.6, MIT), kept in the state
//! folder with a folder of plugins of our own.
//!
//! Windows starts it in place of the interface of the client because of one value in the registry, which only
//! an administrator may change ([`set_active`]). One loader fits there: turning ours on takes over from an
//! installed Pengu Loader, with its plugins and their settings.

use super::client::{debugger_of_the_client, pengu_core, plugins_folder, set_plugins};
use super::routes::explore;
use super::state::SharedApp;
use crate::apply::state::{is_league_running, league_client};
use crate::files::write_atomic;
use crate::log;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use windows::core::PCWSTR;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};

const CORE_DLL: &[u8] = include_bytes!("../../assets/pengu/core.dll");
const LICENSE: &[u8] = include_bytes!("../../assets/pengu/LICENSE");
pub(super) const OFF: &str = "Os plugins do cliente do LoL estão desligados. Ligue-os em Plugins.";
/// The folder of our own plugin.
pub(super) const OURS: &str = "SkinLabs";

pub(super) fn home(state_dir: &Path) -> PathBuf {
    state_dir.join("pengu")
}

/// Put the loader into its folder; the one the client runs right now can't be replaced, and is kept.
pub(super) fn prepare(state_dir: &Path) -> Result<PathBuf> {
    let home = home(state_dir);
    let plugins = home.join("plugins");
    fs::create_dir_all(&plugins)?;
    for (name, bytes) in [("core.dll", CORE_DLL), ("LICENSE", LICENSE)] {
        let path = home.join(name);
        if fs::read(&path).ok().as_deref() != Some(bytes) {
            match write_atomic(&path, bytes) {
                Err(e) if path.is_file() => log::warn(format!("{name} of the plugin loader is replaced later: {e:#}")),
                done => done?,
            }
        }
    }
    Ok(plugins)
}

#[derive(Debug, PartialEq)]
pub(super) enum Loader {
    Current,
    Legacy,
    Other,
}

// Match the whole command, so another program mentioning our DLL is left alone.
pub(super) fn loader(state_dir: &Path, value: &str) -> Loader {
    let ours = command(state_dir);
    let value = value.trim_end();
    if value.eq_ignore_ascii_case(ours.trim_end()) {
        Loader::Current
    } else if value.eq_ignore_ascii_case(command_with_prefix(state_dir, r"\\?\").trim_end()) {
        Loader::Legacy
    } else {
        Loader::Other
    }
}

fn registered(state_dir: &Path) -> Loader {
    loader(state_dir, &debugger_of_the_client().unwrap_or_default())
}

pub(super) fn is_active(state_dir: &Path) -> bool {
    registered(state_dir) != Loader::Other
}

pub(super) fn repair_legacy_path(state_dir: &Path) -> Result<()> {
    if registered(state_dir) == Loader::Legacy {
        write_debugger(state_dir, true)?;
        anyhow::ensure!(registered(state_dir) == Loader::Current, "O Windows não corrigiu o caminho do Pengu.");
    }
    Ok(())
}

/// Turn the plugins of the client on or off. Windows asks the user for the rights of an administrator.
pub(super) fn set_active(state_dir: &Path, on: bool) -> Result<()> {
    if is_active(state_dir) == on {
        return Ok(());
    }
    if on {
        let plugins = prepare(state_dir)?;
        // The plugins of the loader ours takes the place of come along.
        if let Some(theirs) = pengu_core() {
            if let Err(e) = plugins_folder(&theirs).and_then(|from| adopt(&theirs, &from, &plugins)) {
                anyhow::bail!("Não foi possível copiar os plugins do Pengu Loader, então nada mudou. {e:#}");
            }
        }
    }
    write_debugger(state_dir, on)?;
    anyhow::ensure!(is_active(state_dir) == on, "O Windows não aplicou a mudança.");
    log::info(if on { "plugins of the client turned on" } else { "plugins of the client turned off" });
    Ok(())
}

fn write_debugger(state_dir: &Path, on: bool) -> Result<()> {
    const KEY: &str =
        r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\LeagueClientUx.exe";
    let arguments = if on {
        format!(r#"add "{KEY}" /v Debugger /t REG_SZ /d "{}" /f"#, command(state_dir).replace('"', "\\\""))
    } else {
        format!(r#"delete "{KEY}" /v Debugger /f"#)
    };
    run_as_admin("reg.exe", &arguments)
}

/// Take SkinLabs out of the client, before it is uninstalled: without the files, the client would not even start.
pub fn leave_client(state_dir: &Path) -> Result<()> {
    set_active(state_dir, false)?;
    // Our plugin in an installed Pengu Loader.
    if let Some(plugins) = pengu_core().and_then(|core| plugins_folder(&core).ok()) {
        let _ = fs::remove_dir_all(plugins.join(OURS));
    }
    Ok(())
}

/// What Windows runs, followed by the command line of the client.
pub(super) fn command(state_dir: &Path) -> String {
    command_with_prefix(state_dir, "")
}

fn command_with_prefix(state_dir: &Path, prefix: &str) -> String {
    let core = home(state_dir).join("core.dll");
    let path = core.to_string_lossy();
    // Pengu uses forward slashes for plugin files, which Windows rejects in verbatim paths.
    let path = path.trim_start_matches(r"\\?\");
    format!("rundll32 \"{prefix}{path}\", #6000 ")
}

fn run_as_admin(program: &str, arguments: &str) -> Result<()> {
    let wide = |s: &str| OsString::from(s).encode_wide().chain([0]).collect::<Vec<u16>>();
    let (verb, file, parameters) = (wide("runas"), wide(program), wide(arguments));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        ..Default::default() // nShow 0: no window
    };
    // SAFETY: the strings end with 0 and outlive the call; the handle is ours to close.
    unsafe {
        ShellExecuteExW(&mut info).map_err(|_| anyhow::anyhow!("A permissão de administrador não foi dada."))?;
        WaitForSingleObject(info.hProcess, INFINITE);
        let _ = CloseHandle(info.hProcess);
    }
    Ok(())
}

/// Copy the plugins in `from`, and what they saved beside the loader `core`, without replacing anything.
pub(super) fn adopt(core: &Path, from: &Path, plugins: &Path) -> Result<()> {
    let home = plugins.parent().context("no folder")?;
    let theirs = core.parent().context("no folder")?;
    for entry in fs::read_dir(from)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let bare = name.trim_end_matches('_');
        if name != OURS && !plugins.join(bare).exists() && !plugins.join(format!("{bare}_")).exists() {
            copy_all(&entry.path(), &plugins.join(&name))?;
        }
    }
    let (store, config) = (home.join("datastore"), home.join("config"));
    if !store.exists() && theirs.join("datastore").is_file() {
        fs::copy(theirs.join("datastore"), store)?;
    }
    if let Ok(text) = fs::read_to_string(theirs.join("config"))
        .map_err(|_| ())
        .and_then(|t| (!config.exists()).then_some(t).ok_or(()))
    {
        // Our plugins are in our folder, wherever theirs were.
        let kept =
            text.lines().filter(|l| !l.replace('_', "").trim_start().to_ascii_lowercase().starts_with("pluginsdir"));
        write_atomic(&config, kept.map(|l| format!("{l}\n")).collect::<String>().as_bytes())?;
    }
    Ok(())
}

fn copy_all(from: &Path, to: &Path) -> Result<()> {
    if !from.is_dir() {
        fs::copy(from, to)?;
        return Ok(());
    }
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        copy_all(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(())
}

struct Plugin {
    name: String,
    /// Its script: `….js`, or `….js_` when it is turned off, as Pengu Loader does.
    path: PathBuf,
}

impl Plugin {
    fn enabled(&self) -> bool {
        !self.path.to_string_lossy().ends_with('_')
    }
}

/// The plugins Pengu Loader would load: scripts, folders with an `index.js`, and such folders in an `@author`.
fn all(folder: &Path) -> Vec<Plugin> {
    let mut found = Vec::new();
    look(folder, "", &mut found);
    found.sort_by_key(|p| (p.name != OURS, p.name.to_lowercase()));
    found
}

fn look(folder: &Path, author: &str, found: &mut Vec<Plugin>) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let (file, path) = (entry.file_name().to_string_lossy().into_owned(), entry.path());
        if file.starts_with(['.', '_']) {
            continue;
        }
        if !path.is_dir() {
            if author.is_empty() && (file.ends_with(".js") || file.ends_with(".js_")) {
                found.push(Plugin { name: file.trim_end_matches('_').to_string(), path });
            }
        } else if author.is_empty() && file.starts_with('@') {
            look(&path, &format!("{file}/"), found);
        } else if let Some(path) = ["index.js", "index.js_"].map(|f| path.join(f)).into_iter().find(|p| p.is_file()) {
            found.push(Plugin { name: format!("{author}{file}"), path });
        }
    }
}

/// What `tag` (`@author`, `@link`) says in the comment of a script.
fn said(script: &str, tag: &str) -> String {
    let rest = script.split_once(tag).and_then(|(_, rest)| rest.lines().next()).unwrap_or_default();
    rest.trim().trim_end_matches("*/").trim().to_string()
}

/// The page of a plugin: a web address, or nothing.
fn link(script: &str) -> Option<String> {
    let url = url::Url::parse(&said(script, "@link")).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.has_host()).then(|| url.to_string())
}

fn read(path: &Path) -> String {
    String::from_utf8_lossy(&fs::read(path).unwrap_or_default()).into_owned()
}

/// The folder of the loader in use, with its settings, and that of its plugins: those of an installed Pengu
/// Loader while the client starts with it, else ours.
fn in_use(state_dir: &Path) -> (PathBuf, PathBuf) {
    let theirs = pengu_core().and_then(|core| Some((core.parent()?.to_path_buf(), plugins_folder(&core).ok()?)));
    theirs.unwrap_or_else(|| (home(state_dir), home(state_dir).join("plugins")))
}

/// The settings of Pengu Loader, and what they are when never chosen.
const OPTIONS: [(&str, bool); 2] = [("OptimizeClient", true), ("SuperLowSpecMode", false)];

pub(super) fn option(home: &Path, key: &str, unless_chosen: bool) -> bool {
    let config = fs::read_to_string(home.join("config")).unwrap_or_default();
    let chosen = config.lines().filter_map(|l| l.split_once('=')).filter(|(k, _)| k.trim() == key).last();
    match chosen.map(|(_, v)| v.trim().to_ascii_lowercase()).as_deref() {
        Some("true" | "1") => true,
        Some("false" | "0") => false,
        _ => unless_chosen,
    }
}

pub(super) fn set_option(home: &Path, key: &str, on: bool) -> Result<()> {
    anyhow::ensure!(OPTIONS.iter().any(|(k, _)| *k == key), "Opção desconhecida.");
    let path = home.join("config");
    let config = if path.exists() { fs::read_to_string(&path)? } else { String::new() };
    let others = config.lines().filter(|l| l.split_once('=').is_none_or(|(k, _)| k.trim() != key));
    let text: String = others.map(|l| format!("{l}\n")).collect();
    write_atomic(&path, format!("{text}{key}={on}\n").as_bytes())
}

pub(super) fn plugins_in(folder: &Path) -> Value {
    all(folder)
        .iter()
        .map(|p| {
            let script = read(&p.path);
            json!({ "name": p.name, "author": said(&script, "@author"), "link": link(&script).is_some(), "enabled": p.enabled() })
        })
        .collect()
}

pub(super) fn view(state_dir: &Path) -> Value {
    let (home, folder) = in_use(state_dir);
    let active = is_active(state_dir);
    json!({
        "active": active,
        "other": !active && pengu_core().is_some(),
        "running": league_client().is_some(),
        "options": OPTIONS.iter().map(|(k, d)| (k.to_string(), json!(option(&home, k, *d)))).collect::<serde_json::Map<_, _>>(),
        "plugins": plugins_in(&folder),
    })
}

/// Do what the tab of the plugins asks for.
pub(super) fn act(app: &SharedApp, what: &str, name: &str, on: bool) -> Result<()> {
    let state_dir = &app.state_dir;
    let (home, folder) = in_use(state_dir);
    match what {
        "power" => set_plugins(app, on),
        "toggle" => toggle(&folder, name, on),
        "option" => set_option(&home, name, on),
        "restart" => {
            let game_dir = app.settings.lock().unwrap().game_dir.clone();
            restart_client(Path::new(&game_dir))
        }
        "folder" => {
            fs::create_dir_all(&folder)?;
            explore("", &folder);
            Ok(())
        }
        "link" => {
            let plugin = all(&folder).into_iter().find(|p| p.name == name);
            let page = plugin.and_then(|p| link(&read(&p.path))).context("Este plugin não informa um site.")?;
            explore("", Path::new(&page));
            Ok(())
        }
        "about" => {
            explore("", Path::new("https://github.com/PenguLoader/PenguLoader"));
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Turn a plugin on or off, from the next start of the client.
pub(super) fn toggle(folder: &Path, name: &str, on: bool) -> Result<()> {
    let plugins = all(folder);
    let plugin = plugins.iter().find(|p| p.name == name).context("Este plugin não está mais na pasta.")?;
    if plugin.enabled() != on {
        let path = plugin.path.to_string_lossy();
        let to = if on { path.trim_end_matches('_').to_string() } else { format!("{path}_") };
        fs::rename(&plugin.path, to).context("Não foi possível mudar o plugin.")?;
    }
    Ok(())
}

/// Port and password of the client, from `LeagueClient:<process>:<port>:<password>:https`.
pub(super) fn credentials(lockfile: &str) -> Option<(u16, &str)> {
    let mut parts = lockfile.trim().split(':').skip(2);
    let (port, password) = (parts.next()?.parse().ok()?, parts.next()?);
    let plain = password.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b));
    (plain && !password.is_empty()).then_some((port, password))
}

/// Start the interface of the client again, which loads the plugins anew; the client stays signed in.
fn restart_client(game_dir: &Path) -> Result<()> {
    anyhow::ensure!(!is_league_running(), "Uma partida está aberta. Reinicie o cliente depois dela.");
    const CLOSED: &str = "O cliente do LoL não está aberto.";
    league_client().context(CLOSED)?;
    let lockfile = fs::read_to_string(game_dir.parent().context(CLOSED)?.join("lockfile")).context(CLOSED)?;
    let (port, password) = credentials(&lockfile).context("Não foi possível falar com o cliente do LoL.")?;
    // The curl of Windows: the client signs its own certificate. The password is not put on its command line.
    let curl = Path::new(&std::env::var_os("SystemRoot").context("no SystemRoot")?).join(r"System32\curl.exe");
    let mut run = Command::new(curl)
        .args(["-q", "-K", "-"])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let config = format!(
        "url = \"https://127.0.0.1:{port}/riotclient/kill-and-restart-ux\"\nrequest = \"POST\"\nheader = \"Content-Length: 0\"\n\
         user = \"riot:{password}\"\nnoproxy = \"*\"\ninsecure\nfail\nsilent\nmax-time = 10\n"
    );
    run.stdin.take().context("no input")?.write_all(config.as_bytes())?;
    anyhow::ensure!(run.wait()?.success(), "O cliente do LoL não aceitou reiniciar.");
    log::info("the interface of the client was started again");
    Ok(())
}
