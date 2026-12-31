//! The mods the user added: importing, editing, replacing and removing them.

use super::messages::LEAGUE_RUNS;
use super::preview::extract_mod_preview;
use super::state::SharedApp;
use crate::apply::state::{is_league_running, sha256_file};
use crate::formats::mod_reader::load_mod;
use crate::game::index::GameIndex;
use crate::planning::classify::{category, parts_to_show, CATEGORIES};
use crate::planning::prepare::rebase_unknown_wads;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct LibraryMod {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) author: String,
    pub(super) version: String,
    /// A key of `classify::CATEGORIES`: guessed on import, then the user's choice.
    pub(super) category: String,
    pub(super) champion: Option<String>,
    /// The skin whose official picture stands for a mod without one: the first the mod is for.
    #[serde(default)]
    pub(super) skin_id: u32,
    pub(super) format: String,
    pub(super) file_size: u64,
    /// Identity of the imported archive. A matching file name or timestamp is never sufficient.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) archive_sha256: Option<String>,
    pub(super) mod_path: String,
    pub(super) thumb_file: Option<String>,
    pub(super) enabled: bool,
    /// Its place in the order the mods were turned on, the last one highest: of two that change the same
    /// thing, that one stays ([`turn_on`]). 0 in older libraries.
    #[serde(default)]
    pub(super) enabled_at: u64,
    pub(super) added_at: u64,
    /// How many files it counted on were missing when it was first looked at (`prepare::Repairs`): more later
    /// means that an update of the game took them away.
    #[serde(default)]
    pub(super) missing_files: Option<usize>,
    /// SkinLabs: a champion's skin is offered in the champion select. `enabled` is the one chosen there.
    #[serde(default = "offered")]
    pub(super) available: bool,
    /// SkinLabs: the official skins it shows on; `None`: not looked at yet.
    #[serde(default)]
    pub(super) skins: Option<super::client::Skins>,
    /// SkinLabs: whether it is a skin or only a chroma was looked at.
    #[serde(default)]
    pub(super) kind_known: bool,
}

fn offered() -> bool {
    true
}

/// Turn the mod `id` on (it becomes the last one turned on) or off.
pub(super) fn turn_on(mods: &mut [LibraryMod], id: &str, on: bool) {
    let next = mods.iter().map(|m| m.enabled_at).max().unwrap_or(0) + 1;
    if let Some(m) = mods.iter_mut().find(|m| m.id == id) {
        if on && !m.enabled {
            m.enabled_at = next;
        }
        m.enabled = on;
    }
}

/// What importing a file did.
pub(super) enum Imported {
    New(LibraryMod),
    /// The library has the very same file already, as this mod.
    Already(LibraryMod),
}

/// Recheck a candidate on disk before reusing its id, cover and preferences. Older libraries
/// acquire a digest lazily, without hashing every archive at startup.
fn existing(app: &SharedApp, mods: &mut [LibraryMod], size: u64, digest: &str) -> Result<Option<LibraryMod>> {
    let Some(i) = mods.iter().position(|m| {
        let path = Path::new(&m.mod_path);
        path.metadata().is_ok_and(|f| f.len() == size) && sha256_file(path).is_ok_and(|actual| actual == digest)
    }) else {
        return Ok(None);
    };
    if mods[i].file_size != size || mods[i].archive_sha256.as_deref().is_some_and(|known| known != digest) {
        // Do not silently inherit an enabled mod's preferences for externally substituted bytes.
        app.forget_conditions(&mods[i]);
        bail!("Este pacote já existe como “{}”, mas foi alterado fora do SkinLabs. Revise a biblioteca.", mods[i].name);
    }
    if mods[i].archive_sha256.is_none() {
        mods[i].archive_sha256 = Some(digest.to_owned());
        app.save_library(mods)?;
    }
    Ok(Some(mods[i].clone()))
}

/// The library id a mod named `raw` gets (before it is made unique).
fn sanitize_id(raw: &str) -> String {
    let mut s: String =
        raw.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    while s.contains("--") {
        s = s.replace("--", "-");
    }
    let trimmed = s.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "mod".to_string()
    } else {
        trimmed.chars().take(48).collect()
    }
}

/// Copy the mod file at `path` into the library, turned off.
pub(super) fn import_mod(app: &SharedApp, path: &Path) -> Result<Imported> {
    add_mod(app, path, true, false)
}

/// Add the mod file at `path` to the library, as a copy (`copy`) or where it is.
pub(super) fn add_mod(app: &SharedApp, path: &Path, copy: bool, enabled: bool) -> Result<Imported> {
    if !path.is_file() {
        bail!("file not found: {}", path.display());
    }
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
    if ext != "fantome" && ext != "modpkg" {
        bail!("only .fantome and .modpkg files are supported");
    }

    let size = path.metadata()?.len();
    let digest = sha256_file(path)?;
    if let Some(m) = existing(app, &mut app.mods.lock().unwrap(), size, &digest)? {
        return Ok(Imported::Already(m));
    }
    let mut loaded = load_mod(path).with_context(|| format!("failed to parse {}", path.display()))?;
    let game_dir = app.settings.lock().unwrap().game_dir.clone();
    let index = GameIndex::build(Path::new(&game_dir)).ok();
    if let Some(ix) = index.as_ref() {
        rebase_unknown_wads(&mut loaded, ix, &[]);
    }
    let parts = parts_to_show(&loaded, index.as_ref());
    let champion = parts.champions().first().map(|c| c.to_string());
    let category =
        super::client::skin_or_chroma(category(&loaded, &parts, index.as_ref()), &loaded.meta.name, &loaded.entries)
            .to_string();

    let mut mods = app.mods.lock().unwrap();
    // Another import may have finished during parsing. New entries always have a digest.
    if mods.iter().any(|m| m.archive_sha256.as_ref() == Some(&digest)) {
        if let Some(m) = existing(app, &mut mods, size, &digest)? {
            return Ok(Imported::Already(m));
        }
    }
    let base = sanitize_id(&loaded.meta.name);
    let taken = |id: &String| mods.iter().any(|m| m.id == *id);
    let id = std::iter::once(base.clone())
        .chain((2..).map(|n: u32| format!("{base}-{n}")))
        .find(|id| !taken(id))
        .expect("one of endless names is free");

    fs::create_dir_all(app.mods_dir())?;
    fs::create_dir_all(app.thumbs_dir())?;
    let mod_path = if copy {
        let dest = app.mods_dir().join(format!("{id}.{ext}"));
        crate::files::replace_via_temp(&dest, |tmp| {
            fs::copy(path, tmp)?;
            anyhow::ensure!(sha256_file(tmp)? == digest, "O pacote mudou durante a importação.");
            Ok(())
        })?;
        dest
    } else {
        anyhow::ensure!(sha256_file(path)? == digest, "O pacote mudou durante a importação.");
        fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    };
    let picture = extract_mod_preview(&loaded, champion.is_some() || category == "skin");
    let thumb_file = picture.and_then(|(ext, bytes)| {
        let name = format!("{id}.{ext}");
        fs::write(app.thumbs_dir().join(&name), bytes).ok().map(|()| name)
    });

    let item = LibraryMod {
        id,
        name: loaded.meta.name.clone(),
        author: loaded.meta.author.clone(),
        version: loaded.meta.version.clone(),
        category,
        champion,
        skin_id: parts.skin_bins.iter().map(|b| b.skin_id).min().unwrap_or(0),
        format: loaded.meta.format.clone(),
        file_size: loaded.archive_size,
        archive_sha256: Some(digest),
        mod_path: mod_path.to_string_lossy().into_owned(),
        thumb_file,
        enabled,
        enabled_at: 0,
        added_at: SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs(),
        missing_files: None,
        available: offered(),
        skins: Some(super::client::skins_of(&parts.skin_bins)),
        kind_known: true,
    };
    mods.push(item.clone());
    app.save_library(&mods)?;
    Ok(Imported::New(item))
}

/// The mod of the library `new` looks like another version of: same name, same author.
pub(super) fn earlier_version<'m>(mods: &'m [LibraryMod], new: &LibraryMod) -> Option<&'m LibraryMod> {
    let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
    mods.iter().rev().find(|m| {
        m.id != new.id && same(&m.name, &new.name) && same(&m.author, &new.author) && m.champion == new.champion
    })
}

/// Take the mod `id` out of the library, with the files of it that are ours. `false`: it is not there.
pub(super) fn delete_mod(app: &SharedApp, mods: &mut Vec<LibraryMod>, id: &str) -> bool {
    let Some(at) = mods.iter().position(|m| m.id == id) else { return false };
    let removed = mods.remove(at);
    // Only remove the mod file if it lives inside our managed library folder.
    let mp = Path::new(&removed.mod_path);
    if mp.starts_with(app.mods_dir()) {
        let _ = fs::remove_file(mp);
    }
    if let Some(tf) = &removed.thumb_file {
        let _ = fs::remove_file(app.thumbs_dir().join(tf));
    }
    true
}

/// Let the mod `new` take the place of the mod `old` ([`earlier_version`]), as the user set that one up.
/// True when the game must follow.
pub(super) fn replace_mod(app: &SharedApp, old: &str, new: &str) -> Result<bool> {
    let active = *app.patcher_active.lock().unwrap();
    let mut mods = app.mods.lock().unwrap();
    let was = mods.iter().find(|m| m.id == old).cloned().context("this mod is no longer in the library")?;
    let at = mods.iter().position(|m| m.id == new && new != old).context("this mod is no longer in the library")?;
    if active && was.enabled && is_league_running() {
        bail!(LEAGUE_RUNS);
    }
    let m = &mut mods[at];
    let actual = sha256_file(Path::new(&m.mod_path))?;
    anyhow::ensure!(
        m.archive_sha256.as_ref().is_none_or(|expected| *expected == actual),
        "O pacote de substituição mudou. Importe-o novamente."
    );
    m.archive_sha256 = Some(actual);
    m.name = was.name;
    m.category = was.category;
    m.enabled = was.enabled;
    m.enabled_at = was.enabled_at;
    m.available = was.available;
    delete_mod(app, &mut mods, old);
    app.save_library(&mods)?;
    Ok(active && was.enabled)
}

/// Change what the user decides about the mod `id`: those of `name` and `category` (one of [`CATEGORIES`])
/// that `edit` has, all or none.
pub(super) fn edit_mod(app: &SharedApp, edit: &Value) -> Result<()> {
    let text = |k: &str| edit.get(k).and_then(|x| x.as_str()).map(str::trim);
    let mut mods = app.mods.lock().unwrap();
    let id = text("id").unwrap_or_default();
    let at = mods.iter().position(|m| m.id == id).context("this mod is no longer in the library")?;
    let mut m = mods[at].clone();
    if let Some(name) = text("name") {
        if name.is_empty() {
            bail!("the name cannot be empty");
        }
        m.name = name.to_string();
    }
    if let Some(category) = text("category") {
        if !CATEGORIES.iter().any(|(k, _)| *k == category) {
            bail!("unknown category '{category}'");
        }
        m.category = category.to_string();
    }
    if let Some(cover) = edit.get("cover") {
        let pixels: Vec<u8> = serde_json::from_value(cover.clone())?;
        if pixels.len() != 240 * 240 * 4 {
            bail!("Capa inválida.");
        }
        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, 240, 240);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(&pixels)?;
        let file = format!("cover-{:016x}.png", xxhash_rust::xxh64::xxh64(id.as_bytes(), 0));
        crate::files::write_atomic(&app.thumbs_dir().join(&file), &png)?;
        m.thumb_file = Some(file);
    }
    let before = std::mem::replace(&mut mods[at], m);
    if let Err(e) = app.save_library(&mods) {
        mods[at] = before;
        return Err(e.context("the library could not be saved"));
    }
    Ok(())
}
