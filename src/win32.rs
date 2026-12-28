//! The few calls to Windows that more than one module makes.

#[link(name = "user32")]
extern "system" {
    fn IsWindowVisible(window: isize) -> i32;
    fn ShowWindow(window: isize, command: i32) -> i32;
    fn MessageBoxW(owner: isize, text: *const u16, title: *const u16, kind: u32) -> i32;
}

pub const SW_HIDE: i32 = 0;
pub const SW_SHOW: i32 = 5;
pub const SW_SHOWMINNOACTIVE: i32 = 7;
pub const SW_RESTORE: i32 = 9;

/// `text` as Windows takes it.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Whether the window is there for the user, minimized or not. Asks Windows: a second start of Magnolia
/// shows a hidden window without the event loop knowing (single_instance.rs).
pub fn is_shown(window: isize) -> bool {
    // SAFETY: Windows checks the handle.
    unsafe { IsWindowVisible(window) != 0 }
}

/// Show the window in the way of `command`, or hide it.
pub fn show(window: isize, command: i32) {
    // SAFETY: Windows checks the handle.
    unsafe { ShowWindow(window, command) };
}

/// Wait for the end of the process `id`, for a while.
pub fn wait_for(id: u32) {
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, id: u32) -> isize;
        fn WaitForSingleObject(handle: isize, milliseconds: u32) -> u32;
        fn CloseHandle(handle: isize) -> i32;
    }
    const SYNCHRONIZE: u32 = 0x0010_0000;
    // SAFETY: the handle is checked, only waited for, and closed once.
    unsafe {
        let process = OpenProcess(SYNCHRONIZE, 0, id);
        if process != 0 {
            WaitForSingleObject(process, 30_000);
            CloseHandle(process);
        }
    }
}

/// Show `text` in a message of its own and wait until it is closed: for when there is no window.
pub fn message_box(text: &str) {
    const MB_ICONINFORMATION: u32 = 0x40;
    let (text, title) = (wide(text), wide("SkinLabs"));
    // SAFETY: both are zero-terminated strings that outlive the call; there is no owner.
    unsafe { MessageBoxW(0, text.as_ptr(), title.as_ptr(), MB_ICONINFORMATION) };
}
