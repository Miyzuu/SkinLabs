use super::routes::{import, invalid, Refused};
use super::state::SharedApp;
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

const MAX_BYTES: u64 = 256 * 1024 * 1024;

fn collect(dir: &Path, depth: usize, paths: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let meta = entry.metadata()?;
        if meta.file_attributes() & 0x400 != 0 {
            continue;
        } // Skip junctions and symlinks.
        let path = entry.path();
        if meta.is_dir() && depth > 0 {
            collect(&path, depth - 1, paths)?;
        } else if meta.is_file()
            && matches!(
                path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase().as_str(),
                "fantome" | "modpkg"
            )
        {
            ensure!(paths.len() < 500, "Selecione uma pasta com até 500 mods.");
            paths.push(path);
        }
    }
    Ok(())
}

pub(super) fn folder(app: &Arc<SharedApp>) -> Result<Value, Refused> {
    let Some(dir) = super::dialogs::pick_folder("Escolha a pasta de mods do outro aplicativo", "").map_err(invalid)?
    else {
        return import(app, &json!({"paths": []}));
    };
    let mut paths = Vec::new();
    collect(Path::new(&dir), 4, &mut paths).map_err(invalid)?;
    if paths.is_empty() {
        return Err(invalid("Nenhum .fantome ou .modpkg encontrado nessa pasta."));
    }
    import(app, &json!({"paths": paths}))
}

fn allowed(url: &str) -> bool {
    let Some((host, _)) = url.strip_prefix("https://").and_then(|s| s.split_once('/')) else { return false };
    matches!(
        host,
        "runeforge.dev"
            | "cdn.runeforge.dev"
            | "divineskins.gg"
            | "cdn.divineskins.gg"
            | "github.com"
            | "release-assets.githubusercontent.com"
            | "raw.githubusercontent.com"
            | "cdn.discordapp.com"
    ) && url.len() <= 8192
        && !url.contains(['\\', '\r', '\n', '\t', ' '])
}

fn fetch(url: &str, file: &mut File) -> Result<&'static str> {
    let agent = ureq::AgentBuilder::new().redirects(0).timeout(Duration::from_secs(120)).build();
    let mut next = url.to_owned();
    for _ in 0..4 {
        ensure!(allowed(&next), "Use um link HTTPS direto do RuneForge, Divine Skins, GitHub ou CDN do Discord.");
        let response = agent
            .get(&next)
            .call()
            .map_err(|_| anyhow::anyhow!("Download indisponível. Confira se o link é público e direto."))?;
        if (300..400).contains(&response.status()) {
            next = response.header("Location").context("Redirecionamento sem destino.")?.to_owned();
            continue;
        }
        ensure!(response.status() == 200, "Download incompleto.");
        let mut reader = response.into_reader();
        let mut magic = [0u8; 8];
        reader.read_exact(&mut magic)?;
        let ext = if magic == *b"_modpkg_" {
            "modpkg"
        } else if magic.starts_with(b"PK\x03\x04") {
            "fantome"
        } else {
            bail!("Esse link não retorna um mod. Copie o endereço do arquivo, não o da página.");
        };
        file.write_all(&magic)?;
        let size = std::io::copy(&mut reader.take(MAX_BYTES - 7), file)?;
        ensure!(size <= MAX_BYTES - 8, "O arquivo excede 256 MB.");
        file.sync_all()?;
        return Ok(ext);
    }
    bail!("Redirecionamentos demais.")
}

pub(super) fn scan(path: &Path) -> Result<File> {
    // Keep the scanned file read-only until import has copied exactly these bytes.
    let guard = OpenOptions::new().read(true).share_mode(1).open(path)?;
    let platform = PathBuf::from(std::env::var_os("ProgramData").context("ProgramData")?)
        .join(r"Microsoft\Windows Defender\Platform\CurrentVersion\MpCmdRun.exe");
    let exe = if platform.is_file() {
        platform
    } else {
        PathBuf::from(std::env::var_os("ProgramFiles").context("ProgramFiles")?).join(r"Windows Defender\MpCmdRun.exe")
    };
    let out = Command::new(exe)
        .args(["-Scan", "-ScanType", "3", "-File"])
        .arg(path)
        .arg("-ReturnHR")
        .creation_flags(0x08000000)
        .output()
        .context("Microsoft Defender indisponível. Importação bloqueada.")?;
    let report = String::from_utf8_lossy(&out.stdout).to_lowercase();
    ensure!(
        out.status.success() && (report.contains("found no threats") || report.contains("nenhuma ameaça encontrada")),
        "O Defender não confirmou um resultado limpo. Importação bloqueada."
    );
    let mut magic = [0; 8];
    (&guard).read_exact(&mut magic)?;
    ensure!(magic.starts_with(b"PK") || magic == *b"_modpkg_", "Formato de mod inválido.");
    if magic.starts_with(b"PK") {
        let zip = zip::ZipArchive::new(File::open(path)?)?;
        for name in zip.file_names() {
            let name = name.replace('\\', "/").to_lowercase();
            if name.starts_with('/')
                || name.contains(':')
                || name.split('/').any(|s| s == "..")
                || matches!(
                    name.trim_end_matches([' ', '.']).rsplit('.').next(),
                    Some("exe" | "dll" | "cmd" | "bat" | "ps1" | "vbs" | "js" | "scr" | "msi" | "lnk" | "hta")
                )
            {
                bail!("Arquivo suspeito dentro do mod. Importação bloqueada.");
            }
        }
    }
    Ok(guard)
}

pub(super) fn download(app: &Arc<SharedApp>, url: &str) -> Result<Value, Refused> {
    let dir = std::env::temp_dir().join(format!("SkinLabs-{}", super::http::launch_token()));
    fs::create_dir(&dir).map_err(invalid)?;
    let part = dir.join("download.part");
    let result = (|| {
        let mut file = File::create_new(&part).map_err(invalid)?;
        let ext = fetch(url.trim(), &mut file).map_err(invalid)?;
        drop(file);
        take_in(app, &part, ext)
    })();
    for ext in ["part", "fantome", "modpkg"] {
        let _ = fs::remove_file(part.with_extension(ext));
    }
    let _ = fs::remove_dir(dir);
    result
}

/// Check the downloaded `part`, a mod of the kind `ext`, and put it into the library.
fn take_in(app: &Arc<SharedApp>, part: &Path, ext: &str) -> Result<Value, Refused> {
    let path = part.with_extension(ext);
    fs::rename(part, &path).map_err(invalid)?;
    let _guard = scan(&path).map_err(invalid)?;
    import(app, &json!({"paths": [path]}))
}

/// Where the window with the page of a mod (`mod_page.rs`) downloads to.
pub fn downloads_dir() -> PathBuf {
    std::env::temp_dir().join("SkinLabs-mods")
}

/// Whether `url` is a page of a site with mods that opens in a window of the app.
pub fn is_mod_page(url: &str) -> bool {
    let host = url.strip_prefix("https://").and_then(|rest| rest.split(['/', '?', '#']).next());
    matches!(host, Some("runeforge.dev" | "www.runeforge.dev" | "divineskins.gg" | "www.divineskins.gg"))
        && url.len() <= 8192
        && !url.contains(['\\', '\r', '\n', '\t', ' '])
}

/// Take in what that window downloaded.
pub(super) fn from_page(app: &Arc<SharedApp>, file: &str) -> Result<Value, Refused> {
    let part = Path::new(file);
    if part.parent() != Some(&downloads_dir()) || part.extension().is_none_or(|e| e != "part") {
        return Err(invalid("Arquivo inválido."));
    }
    let result = (|| {
        if fs::metadata(part).map_err(invalid)?.len() > MAX_BYTES {
            return Err(invalid("O arquivo excede 256 MB."));
        }
        let mut magic = [0u8; 8];
        File::open(part).and_then(|mut f| f.read_exact(&mut magic)).map_err(invalid)?;
        take_in(app, part, if magic == *b"_modpkg_" { "modpkg" } else { "fantome" })
    })();
    for ext in ["part", "fantome", "modpkg"] {
        let _ = fs::remove_file(part.with_extension(ext));
    }
    result
}

/// A public address: a name with a dot that isn't a number, so nothing of this computer or its network.
fn is_public(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    host.rsplit_once('.').is_some_and(|(_, last)| last.len() > 1 && last.chars().all(|c| c.is_ascii_alphabetic()))
        && !["local", "internal", "lan", "home"].iter().any(|end| host.ends_with(&format!(".{end}")))
        && !url.contains(['@', '\\', '\r', '\n', ' '])
}

/// The picture at `url`, which the page of a mod gave, for the page of the app to draw.
pub(super) fn picture(url: &str) -> Result<Value> {
    const MAX_PICTURE: u64 = 10 << 20;
    let agent = ureq::AgentBuilder::new().redirects(0).timeout(Duration::from_secs(20)).build();
    let mut next = url.to_owned();
    for _ in 0..4 {
        ensure!(is_public(&next), "Endereço de imagem inválido.");
        let response = agent.get(&next).call().context("A imagem não pôde ser baixada.")?;
        if (300..400).contains(&response.status()) {
            next = response.header("Location").context("Redirecionamento sem destino.")?.to_owned();
            continue;
        }
        let mut bytes = Vec::new();
        response.into_reader().take(MAX_PICTURE).read_to_end(&mut bytes)?;
        return Ok(json!({ "data": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes) }));
    }
    bail!("Redirecionamentos demais.")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires Microsoft Defender and a local sample"]
    fn defender_scans_local_mod() {
        let path = PathBuf::from(std::env::var_os("SKINLABS_SAMPLE").unwrap());
        let _guard = scan(&path).unwrap();
        crate::formats::mod_reader::load_mod(&path).unwrap();
    }

    #[test]
    fn folder_ignores_unrelated_files() {
        let root = std::env::temp_dir().join(super::super::http::launch_token());
        fs::create_dir_all(root.join("nested")).unwrap();
        for file in ["one.FANTOME", "nested/two.modpkg", "nested/bad.fantome.exe"] {
            fs::write(root.join(file), b"sample").unwrap();
        }
        let mut paths = Vec::new();
        collect(&root, 4, &mut paths).unwrap();
        assert_eq!(paths.len(), 2);
        assert!(paths.contains(&root.join("one.FANTOME")));
        assert!(paths.contains(&root.join("nested/two.modpkg")));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn only_sites_with_mods_open_in_the_app() {
        assert!(is_mod_page("https://runeforge.dev/mods/winterblessed-ashe"));
        assert!(is_mod_page("https://www.divineskins.gg/"));
        for bad in
            ["http://runeforge.dev/", "https://runeforge.dev.evil.test/", "https://a@runeforge.dev/", "file:///c"]
        {
            assert!(!is_mod_page(bad), "{bad}");
        }
        assert!(is_public("https://cdn.runeforge.dev/a.webp?w=1"));
        for bad in
            ["https://127.0.0.1/a", "https://localhost/a", "https://nas.local/a", "https://a.dev:81/a", "http://a.dev/"]
        {
            assert!(!is_public(bad), "{bad}");
        }
    }
    #[test]
    fn trust_only_explicit_sources() {
        assert!(allowed("https://runeforge.dev/mod.fantome"));
        assert!(allowed("https://divineskins.gg/file.modpkg?version=2"));
        for bad in [
            "file:///test",
            "http://github.com/a",
            "https://github.com@localhost/a",
            "https://127.0.0.1/a",
            "https://divineskins.gg.evil.test/a",
            "https://github.com\\@evil.test/a",
        ] {
            assert!(!allowed(bad));
        }
    }
}
