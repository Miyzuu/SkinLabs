//! New versions of SkinLabs: found in its releases on GitHub, put in the place of this one when it closes.

use super::client::VERSION;
use super::installation::{installed_exe, run_as_admin};
use super::state::SharedApp;
use crate::log;
use anyhow::{bail, ensure, Context, Result};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

const REPO: &str = "Miyzuu/SkinLabs";
/// The file of a release that is the app.
const ASSET: &str = "SkinLabs.exe";
const LOOK_EVERY: Duration = Duration::from_secs(30 * 60);
/// Without the network.
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(15 * 60);
const MAX_BYTES: u64 = 200 << 20;

/// A newer version than this one.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct Release {
    pub(super) version: String,
    /// Whether it can be installed from here.
    pub(super) can_install: bool,
    #[serde(skip)]
    tag: String,
    /// The address of the app and its SHA-256.
    #[serde(skip)]
    exe: Option<(String, String)>,
}

impl Release {
    /// Its page on GitHub.
    pub(super) fn page(&self) -> String {
        format!("https://github.com/{REPO}/releases/tag/{}", self.tag)
    }
}

/// The new app, downloaded and checked.
pub(super) struct Setup {
    portable: Option<(PathBuf, String)>,
}

/// `1.2.3` or `v1.2.3` as numbers.
fn version(tag: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> =
        tag.strip_prefix('v').unwrap_or(tag).split('.').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

/// The release in GitHub's `answer`, when it is newer than the version `current`.
pub(super) fn newer(answer: &Value, current: &str) -> Option<Release> {
    let tag = answer.get("tag_name")?.as_str()?;
    let found = version(tag)?;
    if found <= version(current)? {
        return None;
    }
    let exe = answer.get("assets").and_then(Value::as_array).into_iter().flatten().find_map(|asset| {
        let url = asset.get("browser_download_url")?.as_str()?;
        let sum = asset.get("digest")?.as_str()?.strip_prefix("sha256:")?;
        (asset.get("name")?.as_str()? == ASSET).then(|| (url.to_string(), sum.to_ascii_lowercase()))
    });
    let version = found.map(|n| n.to_string()).join(".");
    Some(Release { version, can_install: exe.is_some(), tag: tag.to_string(), exe })
}

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            .timeout_read(Duration::from_secs(30))
            .user_agent(&format!("SkinLabs/{VERSION}"))
            .build()
    })
}

fn folder(app: &SharedApp) -> PathBuf {
    app.state_dir.join("cache").join("update")
}

/// Ask GitHub for the newest version, and remember it when it is newer.
pub(super) fn check_now(app: &SharedApp) -> Result<()> {
    if let Some(release) = latest()? {
        let mut known = app.update.lock().unwrap();
        if known.as_ref() != Some(&release) {
            log::info(format!("SkinLabs {} is out", release.version));
            *known = Some(release);
        }
    }
    Ok(())
}

fn latest() -> Result<Option<Release>> {
    let answer = match agent().get(&format!("https://api.github.com/repos/{REPO}/releases/latest")).call() {
        Ok(answer) => answer.into_string()?,
        Err(ureq::Error::Status(404, _)) => {
            bail!("Nenhuma versão publicada ainda, ou o repositório {REPO} é privado.")
        }
        Err(e) => return Err(anyhow::Error::from(e).context("Não foi possível procurar uma versão nova do SkinLabs")),
    };
    Ok(newer(&serde_json::from_str(&answer)?, VERSION))
}

// The elevated worker trusts neither a path nor a digest from the caller. It obtains its own release metadata.
pub fn download_installed_update(requested: &str, file: &mut File) -> Result<()> {
    let release = latest()?.context("Não há versão nova.")?;
    let (url, sum) = release.exe.context("A versão não tem um arquivo verificável.")?;
    ensure!(
        release.version == requested
            && url == format!("https://github.com/{REPO}/releases/download/{}/{ASSET}", release.tag),
        "A versão publicada mudou. Verifique novamente."
    );
    let answer = agent().get(&url).call()?;
    io::copy(&mut answer.into_reader().take(MAX_BYTES + 1), file)?;
    ensure!(file.metadata()?.len() <= MAX_BYTES, "A atualização excede o limite de tamanho.");
    file.rewind()?;
    verify(file, &sum)
}

/// Look for a new version now and then, for as long as the app runs.
pub(super) fn watch(app: &SharedApp) {
    // What brought this version. If it is not quite done, it goes at the next start.
    let _ = fs::remove_dir_all(folder(app));
    if let Ok(exe) = std::env::current_exe() {
        if !installed_exe(&exe) {
            let _ = fs::remove_file(old_name(&exe));
        }
    }
    let mut failed = false;
    loop {
        match check_now(app) {
            Ok(()) => failed = false,
            Err(e) => {
                if !std::mem::replace(&mut failed, true) {
                    log::warn(format!("{e:#}"));
                }
            }
        }
        thread::sleep(if failed { TRY_AGAIN_AFTER } else { LOOK_EVERY });
    }
}

/// Installed copies update with a dedicated UAC prompt. Portable copies swap on close.
pub(super) fn prepare(app: &SharedApp) -> Result<()> {
    let release = app.update.lock().unwrap().clone().context("Não há versão nova.")?;
    let (url, sum) = release.exe.as_ref().context("Esta versão só pode ser baixada pela página dela.")?;
    let exe = std::env::current_exe()?;
    if installed_exe(&exe) {
        run_as_admin(&exe, &format!("--machine-update {}", release.version))?;
        *app.setup.lock().unwrap() = Some(Setup { portable: None });
        return Ok(());
    }
    let path = folder(app).join(ASSET);
    fs::create_dir_all(folder(app))?;
    let answer = agent().get(url).call()?;
    io::copy(&mut answer.into_reader().take(MAX_BYTES), &mut File::create(&path)?)?;
    check_sum(&path, sum)?;
    log::info(format!("SkinLabs {} is downloaded", release.version));
    *app.setup.lock().unwrap() = Some(Setup { portable: Some((path, sum.clone())) });
    Ok(())
}

/// shortcut: GitHub vouches for the file (its SHA-256 comes with the release). Sign the releases, and check the
/// signature, before other people install them.
pub(super) fn check_sum(path: &Path, sum: &str) -> Result<()> {
    if let Err(error) = verify(&mut File::open(path)?, sum) {
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}

fn verify(file: &mut File, sum: &str) -> Result<()> {
    let mut hash = Sha256::new();
    io::copy(file, &mut hash)?;
    let found: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if found != sum {
        bail!("O arquivo baixado não confere com o publicado. Nada foi trocado.");
    }
    Ok(())
}

fn old_name(exe: &Path) -> PathBuf {
    exe.with_extension("old")
}

/// Put `new` in the place of the running `exe`, which Windows lets rename but not write.
pub(super) fn swap(exe: &Path, new: &Path) -> Result<()> {
    let old = old_name(exe);
    let _ = fs::remove_file(&old);
    fs::rename(exe, &old).context("this app can't be renamed")?;
    if let Err(e) = fs::copy(new, exe) {
        let _ = fs::remove_file(exe);
        fs::rename(&old, exe).context("the app could not be put back")?;
        return Err(anyhow::Error::from(e).context("the new version can't be written"));
    }
    Ok(())
}

/// Start the new version, if there is one: it waits for the end of this process (`main.rs`).
pub(super) fn run_setup(app: &SharedApp) {
    let Some(setup) = app.setup.lock().unwrap().take() else { return };
    let started = std::env::current_exe().map_err(anyhow::Error::from).and_then(|exe| {
        if let Some((path, sum)) = &setup.portable {
            check_sum(path, sum)?;
            swap(&exe, path)?;
        }
        Command::new(&exe).args(["--after", &std::process::id().to_string()]).spawn()?;
        Ok(())
    });
    match started {
        Ok(()) => log::info("starting the new version"),
        Err(e) => log::error(format!("the new version could not be installed: {e:#}")),
    }
}
