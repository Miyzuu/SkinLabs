//! The few calls to Windows that more than one module makes.

#[link(name = "user32")]
extern "system" {
    fn IsWindowVisible(window: isize) -> i32;
    fn ShowWindow(window: isize, command: i32) -> i32;
    fn MessageBoxW(owner: isize, text: *const u16, title: *const u16, kind: u32) -> i32;
}

pub const SW_HIDE: i32 = 0;
pub const SW_SHOWNOACTIVATE: i32 = 4;
pub const SW_SHOW: i32 = 5;
pub const SW_SHOWMINNOACTIVE: i32 = 7;
pub const SW_SHOWNA: i32 = 8;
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

/// Let DWM composite the corners and shadow. A GDI region would clip both.
pub fn style_frame(window: isize) {
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(hwnd: isize, attribute: u32, value: *const u32, size: u32) -> i32;
    }
    // Acrylic behind the whole window, which the page lets through: a blurred view of what is there. The frame is not
    // extended for it: Windows would draw its own buttons and accent line behind the page.
    const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
    const DWMSBT_TRANSIENTWINDOW: u32 = 3;
    const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
    const DWMWA_BORDER_COLOR: u32 = 34;
    const DWMWCP_ROUND: u32 = 2;
    const DWMWA_COLOR_NONE: u32 = 0xfffffffe;
    // SAFETY: both attributes take a 32-bit value, read synchronously. Older Windows
    // versions ignore unsupported attributes and retain their default frame.
    unsafe {
        DwmSetWindowAttribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_ROUND, 4);
        DwmSetWindowAttribute(window, DWMWA_BORDER_COLOR, &DWMWA_COLOR_NONE, 4);
        DwmSetWindowAttribute(window, DWMWA_SYSTEMBACKDROP_TYPE, &DWMSBT_TRANSIENTWINDOW, 4);
    }
}

/// Tint the glass behind the window for the theme of the page.
pub fn tint_glass(window: isize, dark: bool) {
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(hwnd: isize, attribute: u32, value: *const u32, size: u32) -> i32;
    }
    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    // The line of the frame that is left for the shadow has the colour of a title bar: the user's accent, otherwise.
    const DWMWA_CAPTION_COLOR: u32 = 35;
    let line = if dark { 0x0024_1f22 } else { 0x00f6_f2f8 }; // 0x00BBGGRR
                                                             // SAFETY: both attributes take a 32-bit value, read at once.
    unsafe {
        DwmSetWindowAttribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, &u32::from(dark), 4);
        DwmSetWindowAttribute(window, DWMWA_CAPTION_COLOR, &line, 4);
    }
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
