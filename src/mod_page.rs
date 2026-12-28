//! The page of a mod on its site, in a window of ours. The user downloads the mod there, as in any browser, and it
//! goes into the library with the picture of the page. Nothing of the app is within reach of the page.

use crate::window::UserEvent;
use anyhow::Result;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use tao::dpi::LogicalSize;
use tao::event_loop::{EventLoopProxy, EventLoopWindowTarget};
use tao::platform::windows::WindowBuilderExtWindows;
use tao::window::{Theme, Window, WindowBuilder};
use wry::{WebContext, WebView, WebViewBuilder};

pub struct ModPage {
    // Dropped in this order: the page before the window it is in.
    webview: WebView,
    _window: Window,
}

impl ModPage {
    pub fn open(target: &EventLoopWindowTarget<UserEvent>, url: &str, news: EventLoopProxy<UserEvent>) -> Result<Self> {
        let window = WindowBuilder::new()
            .with_title("Clique em Download na página: o mod entra no SkinLabs sozinho")
            .with_inner_size(LogicalSize::new(1180.0, 800.0))
            .with_theme(Some(Theme::Dark))
            .with_window_icon(crate::window::build_app_icon())
            .with_taskbar_icon(crate::window::build_app_icon())
            .build(target)?;
        let dir = magnolia::ui::downloads_dir();
        std::fs::create_dir_all(&dir)?;
        // Apart from the data of the app's own page.
        let mut context = WebContext::new(Some(crate::window::webview_dir().join("sites")));
        let (done, link, count) = (news.clone(), news, Cell::new(0));
        let webview = WebViewBuilder::with_web_context(&mut context)
            .with_url(url)
            .with_navigation_handler(|url| url.starts_with("https://") || url == "about:blank")
            // What wants a tab of its own goes into this window.
            .with_new_window_req_handler(move |url| {
                let _ = link.send_event(UserEvent::Follow(url));
                false
            })
            .with_download_started_handler(move |url, path| {
                let mod_file = is_mod_file(path) || is_mod_file(Path::new(url.split(['?', '#']).next().unwrap_or("")));
                if mod_file {
                    count.set(count.get() + 1);
                    *path = dir.join(format!("{}-{}.part", std::process::id(), count.get()));
                }
                mod_file
            })
            .with_download_completed_handler(move |_, path, ok| {
                let _ = done.send_event(UserEvent::Fetched(path.filter(|_| ok)));
            })
            .build(&window)?;
        window.set_focus();
        Ok(ModPage { webview, _window: window })
    }

    pub fn follow(&self, url: &str) {
        if url.starts_with("https://") {
            let _ = self.webview.load_url(url);
        }
    }

    /// Ask the page for the picture of the mod: what it gives to who shares its link.
    pub fn describe(&self, file: PathBuf, news: EventLoopProxy<UserEvent>) {
        const PICTURE: &str = r#"(() => {
            const meta = (name) => document.querySelector(`meta[property="${name}"], meta[name="${name}"]`)?.content;
            const image = meta('og:image') || meta('twitter:image');
            return image ? new URL(image, location.href).href : '';
        })()"#;
        let _ = self.webview.evaluate_script_with_callback(PICTURE, move |image| {
            let image = serde_json::from_str(&image).unwrap_or_default();
            let _ = news.send_event(UserEvent::ModReady(file.clone(), image));
        });
    }
}

fn is_mod_file(path: &Path) -> bool {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    matches!(extension.as_str(), "fantome" | "modpkg" | "zip")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_mods_are_downloaded() {
        assert!(["a.fantome", "B.MODPKG", "c.zip"].iter().all(|f| is_mod_file(Path::new(f))));
        assert!(["a.exe", "a.zip.exe", "a", "a.html"].iter().all(|f| !is_mod_file(Path::new(f))));
    }
}
