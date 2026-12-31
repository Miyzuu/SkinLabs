//! System-wide installation. No registry writes or UAC prompts on ordinary startup.

pub use super::update::download_installed_update;
use anyhow::{ensure, Context, Result};
use std::path::{Path, PathBuf};
use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::{
    FOLDERID_System, SHGetKnownFolderPath, ShellExecuteExW, KF_FLAG_DEFAULT, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS,
    SHELLEXECUTEINFOW,
};

pub const APP: &str = "SkinLabs.exe";
/// What Windows lists in its installed apps.
pub const KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\SkinLabs";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn installed_dir() -> Option<PathBuf> {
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

pub fn installed_exe(exe: &Path) -> bool {
    installed_dir().is_some_and(|dir| exe == dir.join(APP))
}

pub fn folder(id: &GUID) -> Result<PathBuf> {
    // SAFETY: Windows allocates the string, which is copied before it is freed.
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, HANDLE::default())?;
        let copy = path.to_string();
        CoTaskMemFree(Some(path.0 as *const _));
        Ok(copy?.into())
    }
}

pub fn system_dir() -> Result<PathBuf> {
    folder(&FOLDERID_System)
}

pub fn run_as_admin(program: &Path, arguments: &str) -> Result<()> {
    let (verb, file, parameters) =
        (wide("runas"), wide(program.to_str().context("Caminho do programa inválido.")?), wide(arguments));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        ..Default::default() // nShow 0: no window
    };
    // SAFETY: the strings end with 0 and outlive the call; the handle is ours to close.
    unsafe {
        ShellExecuteExW(&mut info).map_err(|_| anyhow::anyhow!("A permissão de administrador não foi dada."))?;
        ensure!(!info.hProcess.is_invalid(), "O Windows não iniciou a operação.");
        let mut code = 1;
        let waited = WaitForSingleObject(info.hProcess, INFINITE);
        let status = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        status?;
        ensure!(
            waited == WAIT_OBJECT_0 && code == 0,
            "A operação administrativa falhou. Confira as permissões e tente novamente."
        );
    }
    Ok(())
}
