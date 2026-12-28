//! The desktop app: OpenBot's server and a window on it.
//!
//! The window shows the same pages a browser on the network would, from this computer only, so there
//! is a single interface to build and test. Nothing in those pages can reach Tauri itself.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use openbot_server::storage::Folders;
use openbot_server::{serve, web, Options, Running};
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::webview::{DownloadEvent, NewWindowResponse};
use tauri::{async_runtime, AppHandle, Manager, RunEvent, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_opener::OpenerExt;

const HELP: &str = "\
OpenBot Studio

  openbot-studio                 open the studio
  openbot-studio --kiosk [BOT]   show a published bot full screen, and nothing else
  openbot-studio --version, --help

To run bots without a window, use openbot-server.";

/// Problems are shown to a person, so they travel as plain sentences.
type Outcome<T> = Result<T, String>;

trait Plain<T> {
    fn plain(self) -> Outcome<T>;
}

impl<T, E: std::fmt::Display> Plain<T> for Result<T, E> {
    fn plain(self) -> Outcome<T> {
        self.map_err(|e| e.to_string())
    }
}

/// The running server. Empty while starting, or while the storage folders are being repaired.
#[derive(Default)]
struct Server(Mutex<Option<Running>>);

#[derive(Clone, Default)]
struct Start {
    /// Show only this bot. Some("") picks the first published one.
    kiosk: Option<String>,
}

impl Start {
    fn parse(args: impl Iterator<Item = String>) -> Self {
        let args: Vec<String> = args.collect();
        let at = args.iter().position(|a| a == "--kiosk");
        Self { kiosk: at.map(|i| args.get(i + 1).filter(|a| !a.starts_with('-')).cloned().unwrap_or_default()) }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        return println!("{HELP}");
    }
    if args.iter().any(|a| a == "--version") {
        return println!("{}", openbot_server::VERSION);
    }
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "openbot_server=info,openbot_studio=info,warn".into()))
        .with_target(false)
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stderr()))
        .with_writer(std::io::stderr)
        .init();
    // WebKitGTK shows an empty window with NVIDIA's own driver unless this path is off.
    #[cfg(target_os = "linux")]
    if std::path::Path::new("/proc/driver/nvidia/version").exists() && std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }

    let start = Start::parse(args.into_iter());
    let app = tauri::Builder::default()
        // First, so a second start only hands its arguments over.
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            let start = Start::parse(args.into_iter().skip(1));
            let app = app.clone();
            async_runtime::spawn(async move { show(&app, &start) });
        }))
        .plugin(tauri_plugin_dialog::init())
        // Its own click handling needs access that these pages don't have, and would swallow every link.
        .plugin(tauri_plugin_opener::Builder::new().open_js_links_on_click(false).build())
        .manage(Server::default())
        .setup(move |app| {
            let handle = app.handle().clone();
            async_runtime::spawn(async move {
                if let Err(e) = run(&handle, &start).await {
                    handle.dialog().message(e).title("OpenBot Studio can't start").kind(MessageDialogKind::Error).blocking_show();
                    handle.exit(1);
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let others = window.app_handle().webview_windows().len() > 1;
                if window.label() == "main" && !others && busy(window.app_handle()) {
                    api.prevent_close();
                    ask_to_quit(window.app_handle().clone());
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("the window system");
    app.run(|app, event| match event {
        // With the window closed, the tray keeps bots running until someone quits.
        RunEvent::ExitRequested { code: None, api, .. } if busy(app) => api.prevent_exit(),
        RunEvent::Exit => {
            if let Some(server) = app.state::<Server>().0.lock().unwrap().take() {
                async_runtime::block_on(server.stop());
            }
        }
        _ => {}
    });
}

async fn run(app: &AppHandle, start: &Start) -> Outcome<()> {
    let options = Options { desktop: true, ..Options::default() };
    let mut folders = Folders::load();
    let running = loop {
        match serve(options.clone(), folders.clone()).await {
            Ok(running) => break running,
            Err(e) => {
                // Usually an unplugged drive. Explain it in the window, and let the owner choose.
                let port = std::net::TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr()).plain()?.port();
                let key = openbot_server::auth::random_id();
                let fixing = async_runtime::spawn(web::repair(port, key.clone(), folders.clone(), e.text));
                open(app, "main", &format!("http://127.0.0.1:{port}/#key={key}"), false)?;
                folders = fixing.await.plain()?.plain()?;
            }
        }
    };
    tray(app).plain()?;
    *app.state::<Server>().0.lock().unwrap() = Some(running);
    show(app, start);
    Ok(())
}

/// Opens or returns to the studio, or a kiosk window.
fn show(app: &AppHandle, start: &Start) {
    let (studio, base, first) = {
        let state = app.state::<Server>();
        let server = state.0.lock().unwrap();
        let Some(s) = server.as_ref() else {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.set_focus();
            }
            return;
        };
        (s.studio_url().unwrap_or_default(), format!("http://127.0.0.1:{}", s.address.port()), s.app.live_bots().into_iter().next())
    };
    let result = match &start.kiosk {
        Some(bot) => {
            let bot = if bot.is_empty() { first } else { Some(bot.clone()) };
            match bot {
                Some(bot) => open(app, "kiosk", &format!("{base}/k/{bot}"), true),
                None => Err("Publish a bot first, then start the kiosk.".into()),
            }
        }
        None => match app.get_webview_window("main") {
            // The repair page has been waiting at another address.
            Some(w) if w.url().is_ok_and(|u| u.as_str().starts_with(&base)) => {
                let _ = w.show();
                let _ = w.unminimize();
                let _ = w.set_focus();
                Ok(())
            }
            Some(w) => studio.parse::<Url>().plain().and_then(|u| w.navigate(u).plain()),
            None => open(app, "main", &studio, false),
        },
    };
    if let Err(e) = result {
        app.dialog().message(e).title("OpenBot Studio").kind(MessageDialogKind::Error).show(|_| {});
        if start.kiosk.is_some() && app.webview_windows().is_empty() {
            open(app, "main", &studio, false).ok();
        }
    }
}

fn open(app: &AppHandle, label: &str, url: &str, kiosk: bool) -> Outcome<()> {
    let url: Url = url.parse().map_err(|_| format!("{url} isn't an address"))?;
    if let Some(w) = app.get_webview_window(label) {
        w.navigate(url).plain()?;
        return w.set_focus().plain();
    }
    let origin = url.origin();
    let (app2, app3) = (app.clone(), app.clone());
    let mut window = WebviewWindowBuilder::new(app, label, WebviewUrl::External(url))
        .title("OpenBot Studio")
        .inner_size(1360.0, 860.0)
        .min_inner_size(420.0, 560.0)
        .background_color(tauri::window::Color(13, 17, 23, 255))
        .zoom_hotkeys_enabled(!kiosk)
        // Files are dropped onto the page itself.
        .disable_drag_drop_handler()
        .on_document_title_changed(|window, title| {
            let _ = window.set_title(&title);
        })
        .on_navigation({
            let origin = origin.clone();
            // The window stays on OpenBot's own pages. The repair page and the studio differ in port only.
            move |to| to.origin() == origin || to.host_str() == Some("127.0.0.1") || to.scheme() == "blob"
        })
        .on_new_window(move |to, _| {
            if to.origin() == origin {
                // Our own pages open in another window here, where the sign-in is known.
                let label = format!("page-{}", openbot_server::auth::random_id());
                let app = app2.clone();
                async_runtime::spawn(async move {
                    if let Err(e) = open(&app, &label, to.as_str(), false) {
                        app.dialog().message(e).show(|_| {});
                    }
                });
            } else if matches!(to.scheme(), "http" | "https" | "mailto") {
                let _ = app2.opener().open_url(to.as_str(), None::<&str>);
            }
            NewWindowResponse::Deny
        })
        .on_download(move |_, event| {
            if let DownloadEvent::Requested { destination, .. } = event {
                let name = destination.file_name().map_or_else(|| "download".into(), |n| n.to_owned());
                *destination = free_name(downloads(&app3).join(name));
            }
            true
        });
    if kiosk {
        window = window.fullscreen(true).decorations(false).always_on_top(true);
    }
    let window = window.build().plain()?;
    allow_microphone(&window);
    Ok(())
}

fn downloads(app: &AppHandle) -> PathBuf {
    let dir = app.path().download_dir().or_else(|_| app.path().home_dir().map(|h| h.join("Downloads"))).unwrap_or_else(|_| std::env::temp_dir());
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// `guide.zip`, then `guide (2).zip`, and so on: nothing in the Downloads folder is overwritten.
fn free_name(path: PathBuf) -> PathBuf {
    if !path.exists() {
        return path;
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..).map(|n| path.with_file_name(format!("{stem} ({n}){ext}"))).find(|p| !p.exists()).expect("some name is free")
}

/// WebKitGTK has no microphone until it is switched on, and then asks for every page. These windows
/// only ever show OpenBot's own pages.
#[cfg(target_os = "linux")]
fn allow_microphone(window: &WebviewWindow) {
    use webkit2gtk::glib::prelude::ObjectExt;
    use webkit2gtk::{DeviceInfoPermissionRequest, PermissionRequestExt, SettingsExt, UserMediaPermissionRequest, WebViewExt};
    let _ = window.with_webview(|view| {
        let view = view.inner();
        if let Some(s) = WebViewExt::settings(&view) {
            s.set_enable_media_stream(true);
            s.set_enable_webaudio(true);
            s.set_media_playback_requires_user_gesture(false);
        }
        view.connect_permission_request(|_, request| {
            let ours = request.is::<UserMediaPermissionRequest>() || request.is::<DeviceInfoPermissionRequest>();
            if ours {
                request.allow();
            }
            ours
        });
    });
}

#[cfg(not(target_os = "linux"))]
fn allow_microphone(_: &WebviewWindow) {}

/// Someone outside this window depends on the server: colleagues, visitors or a channel.
fn busy(app: &AppHandle) -> bool {
    app.state::<Server>().0.lock().unwrap().as_ref().is_some_and(|s| s.app.is_shared())
}

fn ask_to_quit(app: AppHandle) {
    let dialog = app
        .dialog()
        .message("Network sharing or a channel is on, so others may be talking to your bots. Keep them running in the background? You can open the studio again from the tray icon or the app menu.")
        .title("Keep the bots running?")
        .buttons(MessageDialogButtons::OkCancelCustom("Keep running".into(), "Quit".into()));
    dialog.show(move |keep| {
        if keep {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.destroy();
            }
        } else {
            app.exit(0);
        }
    });
}

fn tray(app: &AppHandle) -> tauri::Result<()> {
    let studio = MenuItem::with_id(app, "open", "Open the studio", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let mut tray =
        TrayIconBuilder::new().tooltip("OpenBot Studio").menu(&Menu::with_items(app, &[&studio, &quit])?).on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show(app, &Start::default()),
            "quit" => app.exit(0),
            _ => {}
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments() {
        let parse = |s: &str| Start::parse(s.split_whitespace().map(String::from)).kiosk;
        assert_eq!(parse(""), None);
        assert_eq!(parse("--kiosk"), Some(String::new()));
        assert_eq!(parse("--kiosk museum-guide"), Some("museum-guide".into()));
        assert_eq!(parse("--kiosk --verbose"), Some(String::new()));
    }

    #[test]
    fn downloads_never_overwrite() {
        let dir = std::env::temp_dir().join(format!("openbot-dl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = free_name(dir.join("guide.zip"));
        assert_eq!(first, dir.join("guide.zip"));
        std::fs::write(&first, "").unwrap();
        assert_eq!(free_name(dir.join("guide.zip")), dir.join("guide (2).zip"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
