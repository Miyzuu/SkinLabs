//! Plugins inside the League client: the core of Pengu Loader (`assets/pengu`, v1.1.6, MIT), kept in the state
//! folder with a folder of plugins of our own.
//!
//! Windows starts it in place of the interface of the client because of one value in the registry, which only
//! an administrator may change ([`set_active`]). One loader fits there: turning ours on takes over from an
//! installed Pengu Loader, with its plugins and their settings.

use super::client::{pengu_core, plugins_folder};
use super::routes::explore;
use crate::files::{norm_path, write_atomic};
use crate::log;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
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

/// Whether the client starts with our loader.
pub(super) fn is_active(state_dir: &Path) -> bool {
    let ours = norm_path(&home(state_dir).join("core.dll").to_string_lossy());
    pengu_core().is_some_and(|core| norm_path(&core.to_string_lossy()) == ours)
}

/// Turn the plugins of the client on or off. Windows asks the user for the rights of an administrator.
pub(super) fn set_active(state_dir: &Path, on: bool) -> Result<()> {
    if is_active(state_dir) == on {
        return Ok(());
    }
    const KEY: &str =
        r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\LeagueClientUx.exe";
    let arguments = if on {
        let plugins = prepare(state_dir)?;
        // The plugins of the loader ours takes the place of come along.
        if let Some(theirs) = pengu_core() {
            if let Err(e) = plugins_folder(&theirs).and_then(|from| adopt(&theirs, &from, &plugins)) {
                anyhow::bail!("Não foi possível copiar os plugins do Pengu Loader, então nada mudou. {e:#}");
            }
        }
        format!(r#"add "{KEY}" /v Debugger /t REG_SZ /d "{}" /f"#, command(state_dir).replace('"', "\\\""))
    } else {
        format!(r#"delete "{KEY}" /v Debugger /f"#)
    };
    run_as_admin("reg.exe", &arguments)?;
    anyhow::ensure!(is_active(state_dir) == on, "O Windows não aplicou a mudança.");
    log::info(if on { "plugins of the client turned on" } else { "plugins of the client turned off" });
    Ok(())
}

/// What Windows runs, followed by the command line of the client.
pub(super) fn command(state_dir: &Path) -> String {
    format!("rundll32 \"{}\", #6000 ", home(state_dir).join("core.dll").display())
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

/// `@author` in the comment of a script.
fn author(path: &Path) -> String {
    let text = String::from_utf8_lossy(&fs::read(path).unwrap_or_default()).into_owned();
    let said = text.split_once("@author").and_then(|(_, rest)| rest.lines().next()).unwrap_or_default();
    said.trim().trim_end_matches("*/").trim().to_string()
}

pub(super) fn view(state_dir: &Path) -> Value {
    let active = is_active(state_dir);
    let plugins: Vec<Value> = all(&home(state_dir).join("plugins"))
        .iter()
        .map(|p| json!({ "name": p.name, "author": author(&p.path), "enabled": p.enabled() }))
        .collect();
    json!({ "active": active, "other": !active && pengu_core().is_some(), "plugins": plugins })
}

/// Turn a plugin on or off, from the next start of the client.
pub(super) fn toggle(state_dir: &Path, name: &str, on: bool) -> Result<()> {
    let plugins = all(&home(state_dir).join("plugins"));
    let plugin = plugins.iter().find(|p| p.name == name).context("Este plugin não está mais na pasta.")?;
    if plugin.enabled() != on {
        let path = plugin.path.to_string_lossy();
        let to = if on { path.trim_end_matches('_').to_string() } else { format!("{path}_") };
        fs::rename(&plugin.path, to).context("Não foi possível mudar o plugin.")?;
    }
    Ok(())
}

pub(super) fn open_folder(state_dir: &Path) -> Result<()> {
    explore("", &prepare(state_dir)?);
    Ok(())
}
