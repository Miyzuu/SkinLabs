//! The installer and the uninstaller: a small window in the style of the app (`setup.html`). They are the app
//! itself, under another name (`SkinLabs-Instalador.exe`) or with `--uninstall`, so there is always one of the
//! same version. `--silent` does it without the window.

use crate::win32::{style_frame, tint_glass, wide};
use anyhow::{bail, ensure, Context, Result};
use magnolia::ui::installation::{
    download_installed_update, folder, installed_dir, installed_exe, run_as_admin, system_dir, APP, KEY,
};
use std::env::current_exe;
use std::fs::{self, File};
use std::io;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::windows::{WindowBuilderExtWindows, WindowExtWindows};
use tao::window::{Theme, WindowBuilder};
use windows::core::{Interface, PCWSTR};
use windows::Win32::Storage::FileSystem::{MoveFileExW, FILE_ATTRIBUTE_REPARSE_POINT, MOVEFILE_DELAY_UNTIL_REBOOT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Downloads, FOLDERID_ProgramFiles, FOLDERID_Programs, FOLDERID_PublicDesktop,
    IShellLinkW, IsUserAnAdmin, ShellLink,
};
use wry::{WebContext, WebViewBuilder};

/// The way out when the files of the game are not those the backups are for.
const REPAIR: &str = "Repare o LoL no Riot Client, abra o SkinLabs e use Saúde do jogo › Já reparei o LoL.";

#[derive(Clone, Copy, PartialEq)]
enum Task {
    Install,
    Uninstall,
}

enum Message {
    /// From the page: what it asks for.
    Page(serde_json::Value),
    /// For the page: a function of its `setup`, and what it is told.
    Tell(&'static str, String),
}

/// Install or uninstall when this start is for that. Whether it was.
pub fn run() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg.starts_with("--machine-")) {
        // Never fall through to the app, even on malformed helper arguments.
        if let Err(error) = machine(&args) {
            eprintln!("{error:#}");
            std::process::exit(1);
        }
        std::process::exit(0);
    }
    let named =
        current_exe().ok().and_then(|exe| Some(exe.file_stem()?.to_str()?.to_lowercase().contains("instalador")));
    let task = match args.first().map(String::as_str) {
        Some("--uninstall") => Task::Uninstall,
        _ if named == Some(true) => Task::Install,
        _ => return false,
    };
    if !args.iter().any(|a| a == "--silent") {
        window(task);
    }
    let done = match task {
        Task::Install => default_dir().and_then(|dir| install(&dir, true, |_| {})).map(drop),
        Task::Uninstall => uninstall(false, |_| {}),
    };
    if let Err(e) = &done {
        eprintln!("{e:#}");
    }
    std::process::exit(i32::from(done.is_err()))
}

fn validate_dir(dir: &Path) -> Result<()> {
    use std::path::{Component, Prefix};
    let mut parts = dir.components();
    ensure!(
        matches!(parts.next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
            && parts.next() == Some(Component::RootDir)
            && parts.all(|part| matches!(part, Component::Normal(_)))
            && dir.file_name().is_some_and(|name| name.eq_ignore_ascii_case("SkinLabs")),
        "Escolha uma pasta local para o SkinLabs."
    );
    ensure!(!dir.to_string_lossy().contains(['%', '"', '\r', '\n']), "O caminho da pasta não pode ter % nem aspas.");
    for part in dir.ancestors() {
        match part.symlink_metadata() {
            Ok(info) => ensure!(
                info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0,
                "Escolha uma pasta sem links ou junções."
            ),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

fn install(dir: &Path, at_hand: bool, step: impl Fn(&str)) -> Result<PathBuf> {
    validate_dir(dir)?;
    not_running()?;
    step("Copiando o aplicativo e registrando no Windows…");
    run_as_admin(&current_exe()?, &format!(r#"--machine-install "{}""#, dir.display()))?;
    let exe = dir.join(APP);
    step("Criando os atalhos…");
    shortcut(&exe, &start_menu()?)?;
    if at_hand {
        for link in links_at_hand()? {
            shortcut(&exe, &link)?;
        }
    }
    Ok(exe)
}

// Only the machine-wide files and HKLM belong here. No WebView, user library, game files or relaunch.
fn machine(args: &[String]) -> Result<()> {
    // SAFETY: queries the current token without arguments.
    ensure!(unsafe { IsUserAnAdmin() }.as_bool(), "O Windows não autorizou a operação.");
    let exe = current_exe()?;
    match args {
        [task, dir] if task == "--machine-install" => {
            ensure!(
                exe.file_stem().is_some_and(|name| name.to_string_lossy().to_lowercase().contains("instalador")),
                "Use o instalador."
            );
            not_running()?;
            let dir = Path::new(dir);
            validate_dir(dir)?;
            install_files(dir)
        }
        [task, version] if task == "--machine-update" && installed_exe(&exe) => {
            validate_dir(exe.parent().context("Pasta inválida.")?)?;
            let old = exe.with_extension("old");
            let _ = fs::remove_file(&old);
            stage(
                &exe,
                |file| download_installed_update(version, file),
                |new| {
                    fs::rename(&exe, &old)?;
                    if let Err(error) = fs::rename(new, &exe) {
                        fs::rename(&old, &exe).context("Não foi possível restaurar a versão anterior.")?;
                        return Err(error.into());
                    }
                    Ok(())
                },
            )?;
            write("DisplayVersion", version)
        }
        [task] if task == "--machine-uninstall" && installed_exe(&exe) => {
            not_running()?;
            validate_dir(exe.parent().context("Pasta inválida.")?)?;
            // A running exe can't be deleted, but it can be renamed: a new installation finds no exe in its way.
            let gone = exe.with_extension(format!("{}.old", std::process::id()));
            fs::rename(&exe, &gone).context("Não foi possível remover o aplicativo.")?;
            let key = wide(KEY);
            // SAFETY: the name ends with 0 and outlives the call.
            if let Err(error) = unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, PCWSTR(key.as_ptr())) }.ok() {
                fs::rename(&gone, &exe).context("Não foi possível desfazer a remoção.")?;
                return Err(error.into());
            }
            let _ = old_link().map(fs::remove_file);
            // It is uninstalled by now: what is left is only a file nobody uses.
            if let Err(error) = delete_files(&gone) {
                eprintln!("{error:#}");
            }
            Ok(())
        }
        _ => bail!("Operação de instalação inválida."),
    }
}

fn stage(
    exe: &Path,
    fill: impl FnOnce(&mut File) -> Result<()>,
    replace: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    let new = exe.with_extension(format!("{}.new", std::process::id()));
    let mut file = File::options().read(true).write(true).create_new(true).share_mode(0).open(&new)?;
    let result = fill(&mut file);
    drop(file);
    let done = result.and_then(|()| replace(&new));
    if done.is_err() {
        let _ = fs::remove_file(&new);
    }
    done
}

fn install_files(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir).with_context(|| format!("Não foi possível criar a pasta {}", dir.display()))?;
    let exe = dir.join(APP);
    ensure!(!exe.try_exists()? || installed_exe(&exe), "Já existe um executável nesta pasta.");
    stage(
        &exe,
        |file| {
            io::copy(&mut File::open(current_exe()?)?, file)?;
            Ok(())
        },
        |new| fs::rename(new, &exe).context("Não foi possível trocar o aplicativo antigo"),
    )?;
    let _ = fs::remove_file(old_link()?);
    let path = exe.display().to_string();
    for (name, value) in [
        ("DisplayName", "SkinLabs"),
        ("DisplayVersion", magnolia::ui::VERSION),
        ("Publisher", "Miyzuu"),
        ("URLInfoAbout", "https://miyzuu.github.io/SkinLabs/"),
        ("DisplayIcon", &path),
        ("InstallLocation", &dir.display().to_string()),
        ("UninstallString", &format!("\"{path}\" --uninstall")),
        ("QuietUninstallString", &format!("\"{path}\" --uninstall --silent")),
    ] {
        write(name, value)?;
    }
    Ok(())
}

/// Undo what the app did to the game and its client, then [`install`]. The files go at the very end
/// ([`delete_files`]): this is one of them.
fn uninstall(library: bool, step: impl Fn(&str)) -> Result<()> {
    not_running()?;
    ensure!(installed_exe(&current_exe()?), "Remova pelos aplicativos instalados do Windows.");
    let state = magnolia::state_dir();
    step("Devolvendo os arquivos do jogo…");
    magnolia::apply::state::restore_all(&state).with_context(|| {
        format!("Os arquivos originais do jogo não puderam ser devolvidos. Nada foi removido. {REPAIR}")
    })?;
    ensure_no_quarantine(&state)?;
    step("Desligando os plugins do cliente…");
    magnolia::ui::leave_client(&state)?;
    step("Removendo o aplicativo e os atalhos…");
    run_as_admin(&current_exe()?, "--machine-uninstall")?;
    for link in links_at_hand()?.into_iter().chain([start_menu()?, old_link()?]) {
        let _ = fs::remove_file(link);
    }
    let _ = fs::remove_dir_all(crate::window::webview_dir());
    if library && state.is_dir() {
        step("Apagando a biblioteca…");
        ensure_no_quarantine(&state)?;
        fs::remove_dir_all(&state).context("Parte da biblioteca não pôde ser apagada")?;
    }
    Ok(())
}

fn ensure_no_quarantine(state: &Path) -> Result<()> {
    ensure!(
        !state.join("quarantine.json").try_exists().context("Não foi possível verificar a quarentena.")?,
        "Há backups em quarentena. A biblioteca e os backups foram preservados. {REPAIR}"
    );
    Ok(())
}

/// Delete `gone`, the exe as it was renamed, once the processes that run it have ended, or when Windows starts
/// again if the window stays open for longer. Only what is ours: the folder stays if there is anything else in it.
fn delete_files(gone: &Path) -> Result<()> {
    let dir = gone.parent().context("no folder")?;
    // In this order: the folder has to be empty by then.
    for path in [gone, &dir.join("SkinLabs.old"), dir] {
        let path = wide(&path.to_string_lossy());
        // SAFETY: the name ends with 0 and outlives the call. A folder with files in it is left alone.
        let _ = unsafe { MoveFileExW(PCWSTR(path.as_ptr()), PCWSTR::null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
    }
    clean(gone)?;
    Ok(())
}

fn clean(gone: &Path) -> Result<std::process::Child> {
    let dir = gone.parent().context("no folder")?.display();
    let gone = gone.display();
    let system = system_dir()?;
    let line = format!(
        r#"/D /S /C "for /L %i in (1,1,120) do @if exist "{gone}" (ping.exe -n 2 127.0.0.1 >nul & del /q "{gone}" 2>nul) & if not exist "{gone}" (del /q "{dir}\SkinLabs.old" 2>nul & rd "{dir}" & exit)""#
    );
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let cmd = system.join("cmd.exe");
    Ok(Command::new(cmd).raw_arg(line).current_dir(system).creation_flags(CREATE_NO_WINDOW).spawn()?)
}

fn not_running() -> Result<()> {
    if crate::single_instance::is_running() {
        bail!("O SkinLabs está aberto. Clique em Sair, no menu do perfil ou na bandeja, e tente de novo.");
    }
    Ok(())
}

fn default_dir() -> Result<PathBuf> {
    Ok(match installed_dir() {
        Some(dir) => dir,
        None => folder(&FOLDERID_ProgramFiles)?.join("SkinLabs"),
    })
}

fn start_menu() -> Result<PathBuf> {
    Ok(folder(&FOLDERID_Programs)?.join("SkinLabs.lnk"))
}

/// Where the user looks for the app: their desktop, and their downloads, beside the installer.
fn links_at_hand() -> Result<[PathBuf; 2]> {
    Ok([folder(&FOLDERID_Desktop)?.join("SkinLabs.lnk"), folder(&FOLDERID_Downloads)?.join("SkinLabs.lnk")])
}

/// Where versions before 0.2.3 put it: the desktop of all users, which the folder of the user's own does not show.
fn old_link() -> Result<PathBuf> {
    Ok(folder(&FOLDERID_PublicDesktop)?.join("SkinLabs.lnk"))
}

fn shortcut(exe: &Path, link: &Path) -> Result<()> {
    let (exe, link) = (wide(&exe.to_string_lossy()), wide(&link.to_string_lossy()));
    // SAFETY: the strings end with 0 and outlive the calls.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shell.SetPath(PCWSTR(exe.as_ptr()))?;
        shell.cast::<IPersistFile>()?.Save(PCWSTR(link.as_ptr()), true).context("O atalho não pôde ser criado")
    }
}

fn write(name: &str, value: &str) -> Result<()> {
    let (key, name, value) = (wide(KEY), wide(name), wide(value));
    let bytes = (value.len() * 2) as u32;
    // SAFETY: the strings end with 0 and outlive the call, `bytes` is the length of the value.
    let done = unsafe {
        RegSetKeyValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            REG_SZ.0,
            Some(value.as_ptr().cast()),
            bytes,
        )
    };
    done.ok().context("O Windows não deixou registrar o aplicativo")
}

/// The folder chosen, with one of our own in it.
fn own_folder(chosen: &str) -> PathBuf {
    let chosen = PathBuf::from(chosen.trim());
    let named = chosen.file_name().is_some_and(|name| name.eq_ignore_ascii_case("SkinLabs"));
    if named {
        chosen
    } else {
        chosen.join("SkinLabs")
    }
}

/// Do what the page asked for, and tell it how it goes. Runs beside the window.
fn work(ask: &serde_json::Value, news: &EventLoopProxy<Message>) {
    let tell = |what, text: &str| {
        let _ = news.send_event(Message::Tell(what, text.to_string()));
    };
    let on = |name: &str| ask[name].as_bool().unwrap_or(false);
    let dir = ask["dir"].as_str().unwrap_or_default();
    let step = |text: &str| {
        tell("step", text);
        std::thread::sleep(std::time::Duration::from_millis(350)); // long enough to be read
    };
    let done = match ask["do"].as_str() {
        Some("pick") => {
            match magnolia::ui::pick_folder("Escolha onde instalar o SkinLabs", dir) {
                Ok(Some(dir)) => tell("folder", &own_folder(&dir).display().to_string()),
                Ok(None) => {}
                Err(e) => tell("failed", &format!("{e:#}")),
            }
            return;
        }
        Some("install") => install(&own_folder(dir), on("shortcuts"), step).map(|exe| exe.display().to_string()),
        Some("uninstall") => uninstall(on("library"), step).map(|()| String::new()),
        _ => return,
    };
    match done {
        Ok(text) => tell("done", &text),
        Err(e) => tell("failed", &format!("{e:#}")),
    }
}

fn window(task: Task) -> ! {
    let event_loop = EventLoopBuilder::<Message>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = WindowBuilder::new()
        .with_title(if task == Task::Install { "Instalar o SkinLabs" } else { "Remover o SkinLabs" })
        .with_inner_size(LogicalSize::new(560.0, 600.0))
        .with_resizable(false)
        .with_theme(Some(Theme::Dark))
        .with_decorations(false)
        .with_transparent(true)
        .with_undecorated_shadow(true)
        .with_window_icon(crate::window::build_app_icon())
        .build(&event_loop)
        .expect("failed to create the window");
    style_frame(window.hwnd());
    tint_glass(window.hwnd(), true);
    let screen = window.current_monitor().map(|m| (m.position(), m.size()));
    if let Some((at, size)) = screen {
        let ours = window.outer_size();
        window.set_outer_position(tao::dpi::PhysicalPosition::new(
            at.x + (size.width.saturating_sub(ours.width) / 2) as i32,
            at.y + (size.height.saturating_sub(ours.height) / 2) as i32,
        ));
    }

    let start = serde_json::json!({
        "task": if task == Task::Install { "install" } else { "uninstall" },
        "version": magnolia::ui::VERSION,
        "dir": default_dir().unwrap_or_default(),
        "installed": installed_dir().is_some(),
    });
    // Not beside the exe, as for the app: this one is in the user's downloads, or about to be deleted.
    let mut context = WebContext::new(Some(std::env::temp_dir().join("SkinLabs-Instalador")));
    let ipc = proxy.clone();
    let webview = WebViewBuilder::with_web_context(&mut context)
        .with_html(include_str!("setup.html").replace("/*style*/", include_str!("ui/page/style.css")))
        .with_initialization_script(&format!("window.start = {start};"))
        .with_transparent(true)
        .with_ipc_handler(move |message| {
            if let Ok(ask) = serde_json::from_str(message.body()) {
                let _ = ipc.send_event(Message::Page(ask));
            }
        })
        .build(&window)
        .expect("failed to initialize Windows WebView2");

    let mut busy = false;
    let mut result = None;
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } if !busy => *control_flow = ControlFlow::Exit,
            Event::UserEvent(Message::Page(ask)) => match ask["do"].as_str() {
                Some("close") if !busy => *control_flow = ControlFlow::Exit,
                Some("open") => {
                    if let Some(exe) = &result {
                        let _ = Command::new::<&String>(exe).spawn();
                    }
                    *control_flow = ControlFlow::Exit;
                }
                Some("minimize") => window.set_minimized(true),
                Some("move") => {
                    let _ = window.drag_window();
                }
                _ if !busy => {
                    busy = true;
                    let news = proxy.clone();
                    std::thread::spawn(move || {
                        work(&ask, &news);
                        let _ = news.send_event(Message::Tell("idle", String::new()));
                    });
                }
                _ => {}
            },
            Event::UserEvent(Message::Tell(what, text)) => {
                match what {
                    "idle" => busy = false,
                    "done" => result = Some(text.clone()),
                    _ => {}
                }
                let _ = webview.evaluate_script(&format!("setup.{what}({});", serde_json::json!(text)));
            }
            _ => {}
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_stage_and_orphan_quarantine_preserve_files() {
        let dir = std::env::temp_dir().join(format!("skinlabs-setup-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let exe = dir.join(APP);
        fs::write(&exe, "previous").unwrap();
        assert!(stage(&exe, |_| bail!("failed verification"), |_| panic!("must not replace")).is_err());
        assert_eq!(fs::read_to_string(&exe).unwrap(), "previous");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        ensure_no_quarantine(&dir).unwrap();
        fs::write(dir.join("quarantine.json"), "unreadable manifest").unwrap();
        assert!(ensure_no_quarantine(&dir).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_running_exe_is_renamed_and_deleted_once_it_ends() {
        let dir = std::env::temp_dir().join(format!("skinlabs clean {}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let (exe, gone) = (dir.join(APP), dir.join("SkinLabs.1.old"));
        fs::copy(system_dir().unwrap().join("ping.exe"), &exe).unwrap();
        let mut running =
            Command::new(&exe).args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        fs::rename(&exe, &gone).unwrap();
        let mut cleaner = clean(&gone).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(2));
        assert!(gone.exists() && !exe.exists());
        running.kill().unwrap();
        running.wait().unwrap();
        cleaner.wait().unwrap();
        assert!(!dir.exists());
    }

    #[test]
    fn the_app_gets_a_folder_of_its_own() {
        assert_eq!(own_folder(r"D:\Jogos"), PathBuf::from(r"D:\Jogos\SkinLabs"));
        assert_eq!(own_folder(r" D:\skinlabs "), PathBuf::from(r"D:\skinlabs"));
        assert!(validate_dir(Path::new(r"\\host\share\SkinLabs")).is_err());
        assert!(validate_dir(Path::new(r"C:\other\..\SkinLabs")).is_err());
        assert!(validate_dir(Path::new(r"C:\a%b\SkinLabs")).is_err());
        assert!(install(Path::new(r"C:\"), false, |_| {}).is_err());
        assert!(install(Path::new("relative"), false, |_| {}).is_err());
        assert!(install(Path::new(r"C:\a%b"), false, |_| {}).is_err());
    }
}
