//! The app's window. The page fills all of it: its header is the title bar, with its own minimize,
//! maximize and close buttons (`app.js`, "Window"). The page asks for what only the window can do with
//! `window.ipc` messages ([`Control`]).

use crate::mod_page::ModPage;
use crate::session_end;
use crate::win32::{is_shown, show, SW_HIDE, SW_SHOW, SW_SHOWNA, SW_SHOWNOACTIVATE};
use magnolia::log;
use magnolia::ui::{App, Stopped};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::windows::{WindowBuilderExtWindows, WindowExtWindows};
use tao::window::{Icon, ResizeDirection, Theme, WindowBuilder};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER};
use wry::{DragDropEvent, WebContext, WebViewBuilder};

/// Class of the app's window, by which a second start finds it.
pub const WINDOW_CLASS: &str = "SkinLabsWindow";

/// What the page asks of the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Control {
    /// The page has loaded and wants to know whether the window is maximized.
    Ready,
    Minimize,
    /// Maximize, or restore a maximized window.
    Maximize,
    Close,
    Quit,
    /// The page changed its theme (`true`: dark).
    Theme(bool),
    /// The mouse went down on the title bar: move until it goes up.
    Move,
    /// The mouse went down on an edge: resize until it goes up.
    Resize(ResizeDirection),
}

impl Control {
    fn parse(message: &str) -> Option<Control> {
        use ResizeDirection::*;
        Some(match message {
            "ready" => Control::Ready,
            "minimize" => Control::Minimize,
            "maximize" => Control::Maximize,
            "close" => Control::Close,
            "quit" => Control::Quit,
            "theme:dark" => Control::Theme(true),
            "theme:light" => Control::Theme(false),
            "move" => Control::Move,
            _ => Control::Resize(match message.strip_prefix("resize:")? {
                "n" => North,
                "ne" => NorthEast,
                "e" => East,
                "se" => SouthEast,
                "s" => South,
                "sw" => SouthWest,
                "w" => West,
                "nw" => NorthWest,
                _ => return None,
            }),
        })
    }
}

pub enum UserEvent {
    /// Open the page of a mod on its site.
    Browse(String),
    /// That page opens another one.
    Follow(String),
    /// It downloaded a mod, or could not.
    Fetched(Option<std::path::PathBuf>),
    /// The mod, and the address of its picture.
    ModReady(std::path::PathBuf, String),
    Quit,
    DragState(bool),
    DropPaths(Vec<String>),
    Control(Control),
    /// A new version is out: the page tells of it, once it can be seen.
    NewVersion,
    /// The patcher was to stop before the app closes.
    Stopped(Stopped),
}

/// Where the browser that shows the page keeps its data.
pub fn webview_dir() -> std::path::PathBuf {
    magnolia::state_dir().join("webview")
}

/// Decode the embedded MyLabs PNG into a native Windows window/taskbar icon.
pub fn build_app_icon() -> Option<Icon> {
    const LOGO_64: &[u8] = include_bytes!("../assets/mylabs-64.png");
    let mut decoder = png::Decoder::new(std::io::Cursor::new(LOGO_64));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let bytes = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => bytes.to_vec(),
        png::ColorType::Rgb => bytes.chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        _ => return None,
    };
    Icon::from_rgba(rgba, info.width, info.height).ok()
}

fn initial_size(screen: LogicalSize<f64>) -> LogicalSize<f64> {
    LogicalSize::new((screen.width * 0.9).min(1500.0), (screen.height * 0.9).min(850.0))
}

/// Show the page of `app` until the window is closed. That ends the process, once the patcher is stopped:
/// the window is gone at once, but comes back when it can't be, or when Magnolia is started again meanwhile.
pub fn run(app: App) -> ! {
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let mut wb = WindowBuilder::new()
        .with_title("SkinLabs")
        .with_visible(false)
        .with_min_inner_size(LogicalSize::new(720.0, 520.0))
        .with_theme(Some(Theme::Dark))
        .with_decorations(false)
        .with_transparent(true)
        .with_undecorated_shadow(true)
        .with_window_classname(WINDOW_CLASS);
    if let Some(icon) = build_app_icon() {
        wb = wb.with_window_icon(Some(icon));
    }
    let window = wb.build(&event_loop).expect("failed to create app window");
    let handle = window.hwnd();
    crate::win32::style_frame(handle);
    // Tao adds a caption and borders to the requested size even for this frameless window.
    if let Some(monitor) = window.current_monitor() {
        let scale = monitor.scale_factor();
        let screen = monitor.size();
        let size = initial_size(screen.to_logical(scale)).to_physical::<i32>(scale);
        let origin = monitor.position();
        let x = origin.x + (screen.width as i32 - size.width) / 2;
        let y = origin.y + (screen.height as i32 - size.height) / 2;
        // SAFETY: the live window owns the handle and SWP_NOZORDER ignores the second handle.
        let result = unsafe {
            SetWindowPos(HWND(handle as _), None, x, y, size.width, size.height, SWP_NOZORDER | SWP_NOACTIVATE)
        };
        if let Err(e) = result {
            log::warn(format!("could not size the window: {e}"));
        }
    }
    window.set_visible(true);
    session_end::watch(handle, app.clone());

    let proxy_ipc = proxy.clone();
    let proxy_close = proxy.clone();
    let tray_proxy = proxy.clone();
    let tray = crate::tray::install(handle, move || {
        let _ = tray_proxy.send_event(UserEvent::Quit);
    });
    // By default it is beside the exe. The browser runs without the rights of an administrator, even when the app has
    // them, and can't write in Program Files.
    let mut context = WebContext::new(Some(webview_dir()));
    let webview = WebViewBuilder::with_web_context(&mut context)
        .with_url(&app.url)
        .with_transparent(true)
        .with_ipc_handler(move |message| {
            if let Some(url) = message.body().strip_prefix("browse:") {
                if magnolia::ui::is_mod_page(url) {
                    let _ = proxy_ipc.send_event(UserEvent::Browse(url.to_string()));
                }
            } else if let Some(control) = Control::parse(message.body()) {
                let _ = proxy_ipc.send_event(UserEvent::Control(control));
            }
        })
        .with_drag_drop_handler(move |ev| {
            match ev {
                DragDropEvent::Enter { .. } => {
                    let _ = proxy.send_event(UserEvent::DragState(true));
                }
                DragDropEvent::Leave => {
                    let _ = proxy.send_event(UserEvent::DragState(false));
                }
                DragDropEvent::Drop { paths, .. } => {
                    let list: Vec<String> = paths.into_iter().map(|p| p.to_string_lossy().into_owned()).collect();
                    let _ = proxy.send_event(UserEvent::DropPaths(list));
                }
                _ => {}
            }
            true
        })
        .build(&window)
        .expect("failed to initialize Windows WebView2");

    let (told, news) = (app.clone(), proxy_close.clone());
    std::thread::spawn(move || {
        let mut last = None;
        loop {
            std::thread::sleep(std::time::Duration::from_secs(5));
            let version = told.new_version();
            if version.is_some() && version != last {
                last = version;
                let _ = news.send_event(UserEvent::NewVersion);
            }
        }
    });

    // The window was closed and the patcher is being stopped.
    let mut closing = false;
    // It could not be: the next time, the app closes all the same.
    let mut failed = false;
    let mut mod_page: Option<ModPage> = None;
    event_loop.run(move |event, target, control_flow| {
        *control_flow = ControlFlow::Wait;
        // The rest is about the window of the app.
        if let Event::WindowEvent { window_id, event, .. } = &event {
            if *window_id != window.id() {
                if *event == WindowEvent::CloseRequested {
                    mod_page = None;
                }
                return;
            }
        }
        let tell_maximized = |maximized: bool| {
            let _ = webview.evaluate_script(&format!("window.magnolia?.maximized({maximized});"));
        };
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. }
            | Event::UserEvent(UserEvent::Control(Control::Close))
                if !failed && !closing && app.accepted() =>
            {
                if tray.available() {
                    show(handle, SW_HIDE);
                } else {
                    window.set_minimized(true);
                }
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. }
            | Event::UserEvent(UserEvent::Control(Control::Close | Control::Quit) | UserEvent::Quit) => {
                if closing {
                    return;
                }
                if failed || !app.has_to_stop() {
                    *control_flow = ControlFlow::Exit;
                    return;
                }
                show(handle, SW_HIDE);
                closing = true;
                log::info("closing: stopping the patcher first");
                let (app, proxy) = (app.clone(), proxy_close.clone());
                std::thread::spawn(move || {
                    let stopped = app.stop(|| !is_shown(handle));
                    let _ = proxy.send_event(UserEvent::Stopped(stopped));
                });
            }
            Event::UserEvent(UserEvent::Stopped(stopped)) => {
                closing = false;
                match stopped {
                    Stopped::Failed => {
                        failed = true;
                        show(handle, SW_SHOW);
                        window.set_focus();
                    }
                    // Started again meanwhile: the window stays.
                    Stopped::Yes | Stopped::Cancelled if is_shown(handle) => log::info("opened again"),
                    Stopped::Yes => *control_flow = ControlFlow::Exit,
                    // Started again and closed again.
                    Stopped::Cancelled => {
                        let _ = proxy_close.send_event(UserEvent::Quit);
                    }
                }
            }
            Event::WindowEvent { event: WindowEvent::Resized(_), .. } => {
                tell_maximized(window.is_maximized());
            }
            Event::UserEvent(UserEvent::Control(control)) => match control {
                Control::Ready => {
                    tell_maximized(window.is_maximized());
                }
                Control::Theme(dark) => crate::win32::tint_glass(handle, dark),
                Control::Minimize => window.set_minimized(true),
                Control::Maximize => window.set_maximized(!window.is_maximized()),
                Control::Close | Control::Quit => {} // above
                Control::Move => {
                    let _ = window.drag_window();
                }
                Control::Resize(direction) => {
                    let _ = window.drag_resize_window(direction);
                }
            },
            Event::UserEvent(UserEvent::Browse(url)) => {
                mod_page = None;
                match ModPage::open(target, &url, proxy_close.clone()) {
                    Ok(page) => mod_page = Some(page),
                    Err(e) => log::error(format!("the page of the mod could not be opened: {e:#}")),
                }
            }
            Event::UserEvent(UserEvent::Follow(url)) => {
                if let Some(page) = &mod_page {
                    page.follow(&url);
                }
            }
            Event::UserEvent(UserEvent::Fetched(file)) => match (file, &mod_page) {
                (Some(file), Some(page)) => page.describe(file, proxy_close.clone()),
                _ => {
                    let _ = webview.evaluate_script("window.magnolia?.notFetched();");
                }
            },
            Event::UserEvent(UserEvent::ModReady(file, image)) => {
                mod_page = None;
                window.set_focus();
                let told = serde_json::json!({ "path": file, "image": image });
                let _ = webview.evaluate_script(&format!("window.magnolia?.fetched({told});"));
            }
            // Without taking the keyboard from what the user is doing.
            Event::UserEvent(UserEvent::NewVersion) if !closing => {
                show(handle, if window.is_minimized() { SW_SHOWNOACTIVATE } else { SW_SHOWNA });
            }
            Event::UserEvent(UserEvent::DragState(active)) => {
                let js = format!("window.magnolia?.dragging({active});");
                let _ = webview.evaluate_script(&js);
            }
            Event::UserEvent(UserEvent::DropPaths(paths)) => {
                if let Ok(json_paths) = serde_json::to_string(&paths) {
                    let js = format!("window.magnolia?.dropped({json_paths});");
                    let _ = webview.evaluate_script(&js);
                }
            }
            Event::LoopDestroyed => {
                tray.remove();
                log::info("closed");
                app.run_setup();
            }
            _ => {}
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_opens_at_the_requested_size_and_fits_smaller_screens() {
        assert_eq!(initial_size(LogicalSize::new(1920.0, 1080.0)), LogicalSize::new(1500.0, 850.0));
        assert_eq!(initial_size(LogicalSize::new(1280.0, 720.0)), LogicalSize::new(1152.0, 648.0));
    }

    /// Every message the page sends is understood.
    #[test]
    fn the_page_and_the_window_agree() {
        let page = include_str!("ui/page/index.html");
        let sent = |element: &str| -> Vec<&str> {
            page.split(&format!(" {element}=\"")).skip(1).filter_map(|s| s.split('"').next()).collect()
        };
        let buttons: Vec<_> = sent("data-window").into_iter().map(Control::parse).collect();
        assert_eq!(
            buttons,
            [Control::Quit, Control::Minimize, Control::Maximize, Control::Close, Control::Quit].map(Some)
        );
        let edges = sent("data-edge");
        assert_eq!(edges.len(), 8);
        for edge in edges {
            assert!(matches!(Control::parse(&format!("resize:{edge}")), Some(Control::Resize(_))), "{edge}");
        }
        assert_eq!(["ready", "move"].map(Control::parse), [Some(Control::Ready), Some(Control::Move)]);
        assert_eq!(["", "resize:", "resize:x", "unknown"].map(Control::parse), [None; 4]);
    }
}
