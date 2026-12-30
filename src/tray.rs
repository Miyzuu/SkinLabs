use std::cell::Cell;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const CALLBACK: u32 = WM_APP + 71;
const RETRY: usize = 0x534B4C42;
pub struct Tray {
    icon: NOTIFYICONDATAW,
    created: u32,
    active: Cell<bool>,
    retries: Cell<u8>,
    quit: Box<dyn Fn()>,
}

impl Tray {
    pub fn available(&self) -> bool {
        self.active.get()
    }

    fn add(&self) {
        // SAFETY: the data and icon belong to the live main window.
        let hwnd = self.icon.hWnd;
        unsafe {
            let _ = KillTimer(hwnd, RETRY);
            self.active.set(
                Shell_NotifyIconW(NIM_ADD, &self.icon).as_bool() || Shell_NotifyIconW(NIM_MODIFY, &self.icon).as_bool(),
            );
            if self.available() {
                self.retries.set(0);
            } else if self.retries.get() < 5 && SetTimer(hwnd, RETRY, 2000, None) != 0 {
                self.retries.set(self.retries.get() + 1);
            } else {
                magnolia::log::warn("Tray unavailable. Closing minimizes to the taskbar.");
                if !IsWindowVisible(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
                }
            }
        }
    }

    pub fn remove(&self) {
        self.active.set(false);
        // SAFETY: removing an already removed icon is a no-op.
        unsafe {
            let _ = KillTimer(self.icon.hWnd, RETRY);
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.icon);
        }
    }

    fn open(&self) {
        let hwnd = self.icon.hWnd;
        // SAFETY: runs on the owner thread of the main window.
        unsafe {
            let _ = ShowWindow(hwnd, if IsIconic(hwnd).as_bool() { SW_RESTORE } else { SW_SHOW });
            let _ = SetForegroundWindow(hwnd);
        }
    }

    fn menu(&self) {
        let hwnd = self.icon.hWnd;
        let mut point = POINT::default();
        // SAFETY: the popup menu belongs to this callback and is destroyed before returning.
        unsafe {
            if GetCursorPos(&mut point).is_err() {
                return;
            }
            let Ok(menu) = CreatePopupMenu() else { return };
            let _ = AppendMenuW(menu, MF_STRING, 1, w!("Abrir SkinLabs"));
            let _ = AppendMenuW(menu, MF_STRING, 2, w!("Sair"));
            let _ = SetForegroundWindow(hwnd);
            let action = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, point.x, point.y, 0, hwnd, None);
            let _ = DestroyMenu(menu);
            let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
            match action.0 {
                1 => self.open(),
                2 => (self.quit)(),
                _ => {}
            }
        }
    }
}

#[test]
#[ignore = "requires an interactive Windows desktop with Explorer"]
fn tray_recovers_after_taskbar_created() {
    // Use a hidden system window, without a custom icon or a running SkinLabs instance.
    unsafe {
        let hwnd = CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            w!("Tray test"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let tray = install(hwnd.0 as isize, || {});
        let initial = tray.available();
        tray.remove();
        let _ = SendMessageW(hwnd, tray.created, WPARAM(0), LPARAM(0));
        let recovered = tray.available();
        let _ = SendMessageW(hwnd, tray.created, WPARAM(0), LPARAM(0));
        let duplicate = tray.available();
        tray.remove();
        DestroyWindow(hwnd).unwrap();
        assert!(initial && recovered && duplicate);
    }
}

unsafe extern "system" fn on_message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, data: usize) -> LRESULT {
    // SAFETY: install keeps this instance alive for the window's entire lifetime.
    let tray = unsafe { &*(data as *const Tray) };
    if msg == CALLBACK && wp.0 == 1 {
        match lp.0 as u32 {
            WM_LBUTTONUP => tray.open(),
            WM_RBUTTONUP => tray.menu(),
            _ => {}
        }
        return LRESULT(0);
    }
    if msg == tray.created && msg != 0 {
        tray.retries.set(0);
        tray.add();
    }
    if msg == WM_TIMER && wp.0 == RETRY {
        if !tray.available() {
            tray.add();
        }
        return LRESULT(0);
    }
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

pub fn install(handle: isize, quit: impl Fn() + 'static) -> &'static Tray {
    let hwnd = HWND(handle as _);
    // SAFETY: the app has one main window. The subclass and its data live until process exit.
    unsafe {
        let icon = [ICON_SMALL, ICON_BIG]
            .into_iter()
            .map(|size| HICON(SendMessageW(hwnd, WM_GETICON, WPARAM(size as usize), LPARAM(0)).0 as _))
            .find(|icon| !icon.is_invalid())
            .unwrap_or_else(|| LoadIconW(None, IDI_APPLICATION).unwrap_or_default());
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: CALLBACK,
            hIcon: icon,
            ..Default::default()
        };
        let mut tip = [0u16; 128];
        for (dst, src) in tip.iter_mut().zip("SkinLabs • Clique para abrir".encode_utf16()) {
            *dst = src;
        }
        data.szTip = tip;
        let tray = Box::leak(Box::new(Tray {
            icon: data,
            created: RegisterWindowMessageW(w!("TaskbarCreated")),
            active: Cell::new(false),
            retries: Cell::new(0),
            quit: Box::new(quit),
        }));
        if !icon.is_invalid() && SetWindowSubclass(hwnd, Some(on_message), 2, tray as *const Tray as usize).as_bool() {
            tray.add();
        }
        tray
    }
}
