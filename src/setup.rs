//! The installer and the uninstaller: a small window in the style of the app (`setup.html`). They are the app
//! itself, under another name (`SkinLabs-Instalador.exe`) or with `--uninstall`, so there is always one of the
//! same version. `--silent` does it without the window.

use crate::win32::{style_frame, tint_glass, wide};
use anyhow::{bail, ensure, Context, Result};
use magnolia::log;
use std::env::current_exe;
use std::fs::{self, File};
use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::windows::{WindowBuilderExtWindows, WindowExtWindows};
use tao::window::{Theme, WindowBuilder};
use windows::core::{Interface, GUID, PCWSTR};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Downloads, FOLDERID_ProgramFiles, FOLDERID_Programs, FOLDERID_PublicDesktop,
    IShellLinkW, SHGetKnownFolderPath, ShellLink, KF_FLAG_DEFAULT,
};
use wry::{WebContext, WebViewBuilder};

const APP: &str = "SkinLabs.exe";
/// What Windows lists in its installed apps.
const KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\SkinLabs";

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
        Task::Uninstall => uninstall(false, |_| {}).and_then(|()| delete_files()),
    };
    if let Err(e) = &done {
        eprintln!("{e:#}");
    }
    std::process::exit(i32::from(done.is_err()))
}

/// The version of an installed app changes with every update.
pub fn note_version() {
    if installed_dir().is_some_and(|dir| current_exe().is_ok_and(|exe| exe.parent() == Some(&dir))) {
        if let Err(e) = write("DisplayVersion", magnolia::ui::VERSION) {
            log::warn(format!("the version in the installed apps of Windows is not up to date: {e:#}"));
        }
    }
}

fn install(dir: &Path, at_hand: bool, step: impl Fn(&str)) -> Result<PathBuf> {
    ensure!(dir.is_absolute() && dir.parent().is_some(), "Escolha uma pasta, não um disco inteiro.");
    // Both would change the command that deletes the files (`delete_files`).
    ensure!(!dir.to_string_lossy().contains(['%', '"']), "O caminho da pasta não pode ter % nem aspas.");
    not_running()?;
    step("Copiando o aplicativo…");
    fs::create_dir_all(dir).with_context(|| format!("Não foi possível criar a pasta {}", dir.display()))?;
    let (exe, new) = (dir.join(APP), dir.join("SkinLabs.new"));
    // Not `fs::copy`: it takes along the mark of a downloaded file, and Windows would warn at every start.
    let copied = io::copy(&mut File::open(current_exe()?)?, &mut File::create(&new)?);
    copied.context("Não foi possível copiar o aplicativo")?;
    fs::rename(&new, &exe).context("Não foi possível trocar o aplicativo antigo")?;
    step("Criando os atalhos…");
    shortcut(&exe, &start_menu()?)?;
    let _ = fs::remove_file(old_link()?);
    if at_hand {
        for link in links_at_hand()? {
            shortcut(&exe, &link)?;
        }
    }
    step("Registrando no Windows…");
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
    Ok(exe)
}

/// Undo what the app did to the game and its client, then [`install`]. The files go at the very end
/// ([`delete_files`]): this is one of them.
fn uninstall(library: bool, step: impl Fn(&str)) -> Result<()> {
    not_running()?;
    let dir = installed_dir().context("O SkinLabs não está instalado neste computador.")?;
    ensure!(current_exe()?.parent() == Some(&dir), "Remova pelos aplicativos instalados do Windows.");
    let state = magnolia::state_dir();
    step("Devolvendo os arquivos do jogo…");
    magnolia::apply::state::restore_all(&state)
        .context("Os arquivos originais do jogo não puderam ser devolvidos. Nada foi removido")?;
    step("Desligando os plugins do cliente…");
    magnolia::ui::leave_client(&state)?;
    step("Removendo os atalhos…");
    for link in links_at_hand()?.into_iter().chain([start_menu()?, old_link()?]) {
        let _ = fs::remove_file(link);
    }
    let _ = fs::remove_dir_all(crate::window::webview_dir());
    if library && state.is_dir() {
        step("Apagando a biblioteca…");
        fs::remove_dir_all(&state).context("Parte da biblioteca não pôde ser apagada")?;
    }
    let key = wide(KEY);
    // SAFETY: the name ends with 0 and outlives the call.
    unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, PCWSTR(key.as_ptr())) }.ok()?;
    Ok(())
}

/// Delete the installed files once this process, which runs one of them, has ended. Only what is ours: the folder
/// stays if there is anything else in it.
fn delete_files() -> Result<()> {
    let exe = current_exe()?;
    let dir = exe.parent().context("no folder")?.display();
    let line = format!(
        r#"/S /C "ping -n 4 127.0.0.1 >nul & del /q "{dir}\{APP}" "{dir}\SkinLabs.old" & rd /s /q "{dir}\{APP}.WebView2" & rd "{dir}"""#
    );
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    Command::new("cmd").raw_arg(line).current_dir(std::env::temp_dir()).creation_flags(CREATE_NO_WINDOW).spawn()?;
    Ok(())
}

fn not_running() -> Result<()> {
    if crate::single_instance::is_running() {
        bail!("O SkinLabs está aberto. Clique em Sair, no menu do perfil ou na bandeja, e tente de novo.");
    }
    Ok(())
}

fn folder(id: &GUID) -> Result<PathBuf> {
    // SAFETY: Windows allocates the string, which is copied before it is freed.
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, HANDLE::default())?;
        let copy = path.to_string();
        CoTaskMemFree(Some(path.0 as *const _));
        Ok(copy?.into())
    }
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

fn installed_dir() -> Option<PathBuf> {
    let (key, name) = (wide(KEY), wide("InstallLocation"));
    let mut text = [0u16; 1024];
    let mut bytes = std::mem::size_of_val(&text) as u32;
    // SAFETY: the names end with 0, and `bytes` is the room in `text`.
    let found = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    found.is_ok().then(|| String::from_utf16_lossy(&text[..(bytes as usize / 2).saturating_sub(1)]).into())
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
            Event::LoopDestroyed if task == Task::Uninstall && result.is_some() => {
                let _ = delete_files();
            }
            _ => {}
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_gets_a_folder_of_its_own() {
        assert_eq!(own_folder(r"D:\Jogos"), PathBuf::from(r"D:\Jogos\SkinLabs"));
        assert_eq!(own_folder(r" D:\skinlabs "), PathBuf::from(r"D:\skinlabs"));
        assert!(install(Path::new(r"C:\"), false, |_| {}).is_err());
        assert!(install(Path::new("relative"), false, |_| {}).is_err());
        assert!(install(Path::new(r"C:\a%b"), false, |_| {}).is_err());
    }
}
