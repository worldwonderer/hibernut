//! hibernut desktop app: a native window around the local UI, a menu bar /
//! tray icon, and the background service (scheduled backups) built in.
//! Closing the window keeps hibernut running in the menu bar; "Quit" stops it.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[global_allocator]
static ALLOC: hibernut::util::Allocator = hibernut::util::Allocator;

use hibernut::config::{Config, Paths};
use hibernut::i18n::s;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tao::dpi::LogicalSize;
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopWindowTarget};
use tao::window::{Window, WindowBuilder};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{TrayIconBuilder, TrayIconEvent};

const APP_ICON_PNG: &[u8] = include_bytes!("../../../packaging/icon-256.png");

/// Messages from the page (window.ipc.postMessage) to the event loop.
enum UserEvent {
    /// Start a native window drag from the page's title-bar area.
    Drag,
    /// Double-click on the title-bar area: zoom / unzoom like a native title bar.
    Zoom,
    /// The menu's status line, fetched off the main thread.
    Status(String),
    /// A newer version is out ("" = none).
    Update(String),
    /// The window has lost its page.
    #[cfg(target_os = "macos")]
    PageGone,
}

/// Runs before the page loads, so the right platform CSS applies on the first frame.
const INIT_JS: &str = r#"(function(){var p=navigator.platform||"";var c=/Mac/.test(p)?"mac":/Win/.test(p)?"win":"linux";window.__HIBERNUT_DESKTOP__=c;function a(){document.documentElement.classList.add("native",c);}if(document.documentElement)a();else new MutationObserver(function(m,o){if(document.documentElement){a();o.disconnect();}}).observe(document,{childList:true});})();"#;

/// Tiny HTTP client for our own loopback API (no extra dependencies).
fn call(port: u16, token: &str, method: &str, path: &str) -> Option<serde_json::Value> {
    let mut s = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(500)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let body = if method == "POST" { "{}" } else { "" };
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nx-hibernut-token: {token}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
    .ok()?;
    let mut resp = String::new();
    s.read_to_string(&mut resp).ok()?;
    let (_, b) = resp.split_once("\r\n\r\n")?;
    serde_json::from_str(b).ok()
}

fn alive(port: u16) -> bool {
    TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)).is_ok()
}

fn decode_png(bytes: &[u8]) -> (Vec<u8>, u32, u32) {
    let mut dec = png::Decoder::new(bytes);
    dec.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = dec.read_info().expect("icon png");
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).expect("icon png");
    buf.truncate(info.buffer_size());
    (buf, info.width, info.height)
}

/// macOS: a black template icon (a sleeping nut) that follows the menu bar's light/dark look.
#[cfg(target_os = "macos")]
fn tray_icon() -> tray_icon::Icon {
    let n = 44u32;
    let mut rgba = vec![0u8; (n * n * 4) as usize];
    for y in 0..n {
        for x in 0..n {
            let fx = x as f32 + 0.5 - n as f32 / 2.0;
            let fy = y as f32 + 0.5;
            let body = (fx / 14.0).powi(2) + ((fy - 26.0) / 15.0).powi(2) <= 1.0;
            let cap = (fx / 17.0).powi(2) + ((fy - 14.0) / 7.0).powi(2) <= 1.0;
            let gap = (fy - 20.5).abs() < 1.2;
            let stem = fx.abs() < 2.0 && (3.0..8.0).contains(&fy);
            if (body || cap || stem) && (!gap || stem) {
                rgba[((y * n + x) * 4 + 3) as usize] = 255;
            }
        }
    }
    tray_icon::Icon::from_rgba(rgba, n, n).expect("icon")
}

/// Windows / Linux: the full-colour app icon (a black template icon disappears on dark taskbars).
#[cfg(not(target_os = "macos"))]
fn tray_icon() -> tray_icon::Icon {
    let (rgba, w, h) = decode_png(APP_ICON_PNG);
    tray_icon::Icon::from_rgba(rgba, w, h).expect("icon")
}

fn open_external(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(url).spawn();
}

fn reveal(path: &Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg("-R").arg(path).spawn();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(format!("/select,{}", path.display())).spawn();
    #[cfg(target_os = "linux")]
    let _ = path.parent().map(|p| std::process::Command::new("xdg-open").arg(p).spawn());
}

/// A free file name in the Downloads folder.
fn download_target(suggested: &Path) -> PathBuf {
    let dir = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_else(std::env::temp_dir);
    let name = suggested.file_name().map(|n| n.to_string_lossy().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| "hibernut-export.md".into());
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) => (s.to_string(), format!(".{e}")),
        None => (name.clone(), String::new()),
    };
    let mut p = dir.join(&name);
    let mut i = 2;
    while p.exists() {
        p = dir.join(format!("{stem} ({i}){ext}"));
        i += 1;
    }
    p
}

fn autolauncher() -> Option<auto_launch::AutoLaunch> {
    let exe = std::env::current_exe().ok()?;
    let mut b = auto_launch::AutoLaunchBuilder::new();
    b.set_app_name("hibernut").set_app_path(&exe.to_string_lossy()).set_args(&["--hidden"]);
    #[cfg(target_os = "macos")]
    b.set_use_launch_agent(true);
    b.build().ok()
}

/// Whether macOS runs this copy from a disk image or from a temporary place, as
/// it does with a download that wasn't moved. Neither is there at the next login.
fn is_passing(exe: &str) -> bool {
    cfg!(target_os = "macos") && !exe.contains("/Applications/") && (exe.starts_with("/Volumes/") || exe.contains("/AppTranslocation/"))
}

/// Whether this copy is where it will stay.
fn is_installed(exe: &str) -> bool {
    if cfg!(target_os = "macos") { exe.contains("/Applications/") && !exe.contains("/AppTranslocation/") } else { !exe.contains("target") }
}

fn this_exe() -> String {
    std::env::current_exe().unwrap_or_default().to_string_lossy().to_string()
}

/// Turn on "start at login" the first time an installed copy runs. One that
/// isn't installed, such as in the disk image, leaves that to the one that is.
fn first_run_autostart(paths: &Paths) {
    let marker = paths.data_dir.join("desktop-first-run");
    if marker.exists() || std::env::var_os("HIBERNUT_HOME").is_some() {
        return;
    }
    if !is_installed(&this_exe()) {
        return;
    }
    if let Some(a) = autolauncher() {
        let _ = a.enable();
    }
    let _ = hibernut::util::write_atomic(&marker, b"1");
}

#[cfg(target_os = "macos")]
fn set_dock_visible<T>(target: &EventLoopWindowTarget<T>, visible: bool) {
    use tao::platform::macos::{ActivationPolicy, EventLoopWindowTargetExtMacOS};
    target.set_activation_policy_at_runtime(if visible { ActivationPolicy::Regular } else { ActivationPolicy::Accessory });
}
#[cfg(not(target_os = "macos"))]
fn set_dock_visible<T>(_: &EventLoopWindowTarget<T>, _: bool) {}

/// Height of the page's title-bar band (CSS --bar-h) and where the first traffic light sits.
#[cfg(target_os = "macos")]
const TITLE_BAR_H: f64 = 52.0;
#[cfg(target_os = "macos")]
const TRAFFIC_LIGHT_X: f64 = 18.0;

/// Centre the close / minimise / zoom buttons vertically in the page's 52px band.
/// AppKit lays them out again on resize, focus and fullscreen changes, so this is re-applied then.
#[cfg(target_os = "macos")]
fn place_traffic_lights(window: &Window) {
    use objc2_app_kit::{NSWindow, NSWindowButton};
    use objc2_foundation::NSPoint;
    use tao::platform::macos::WindowExtMacOS;
    if window.fullscreen().is_some() {
        return;
    }
    // SAFETY: tao hands out its live NSWindow pointer; we only touch it on the main thread.
    unsafe {
        let ns_window = &*(window.ns_window() as *const NSWindow);
        let buttons = [NSWindowButton::NSWindowCloseButton, NSWindowButton::NSWindowMiniaturizeButton, NSWindowButton::NSWindowZoomButton]
            .map(|b| ns_window.standardWindowButton(b));
        let [Some(close), Some(mini), Some(zoom)] = buttons else { return };
        let Some(container) = close.superview().and_then(|v| v.superview()) else { return };
        let mut bar = container.frame();
        bar.size.height = TITLE_BAR_H;
        bar.origin.y = ns_window.frame().size.height - TITLE_BAR_H;
        container.setFrame(bar);
        let first = close.frame();
        let gap = mini.frame().origin.x - first.origin.x;
        let y = ((TITLE_BAR_H - first.size.height) / 2.0).round();
        for (i, b) in [close, mini, zoom].iter().enumerate() {
            b.setFrameOrigin(NSPoint::new(TRAFFIC_LIGHT_X + gap * i as f64, y));
        }
    }
}
#[cfg(not(target_os = "macos"))]
fn place_traffic_lights(_: &Window) {}

fn show<T>(window: &Window, target: &EventLoopWindowTarget<T>) {
    set_dock_visible(target, true);
    window.set_visible(true);
    window.set_minimized(false);
    window.set_focus();
    place_traffic_lights(window);
}

fn hide<T>(window: &Window, target: &EventLoopWindowTarget<T>) {
    window.set_visible(false);
    set_dock_visible(target, false);
}

/// The macOS menu bar menus (needed for ⌘C / ⌘V / ⌘A to work in the window).
#[cfg(target_os = "macos")]
fn app_menu(quit: &MenuItem, find: &MenuItem, settings: &MenuItem) -> anyhow::Result<Menu> {
    use tray_icon::menu::{AboutMetadata, Submenu};
    let about = AboutMetadata {
        name: Some("hibernut".into()),
        version: Some(env!("CARGO_PKG_VERSION").into()),
        website: Some("https://hibernut.com".into()),
        ..Default::default()
    };
    let m = Menu::new();
    m.append_items(&[
        &Submenu::with_items(
            "hibernut",
            true,
            &[
                &PredefinedMenuItem::about(None, Some(about)),
                &PredefinedMenuItem::separator(),
                settings,
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::hide(None),
                &PredefinedMenuItem::hide_others(None),
                &PredefinedMenuItem::separator(),
                quit,
            ],
        )?,
        &Submenu::with_items(
            s("编辑", "Edit"),
            true,
            &[
                &PredefinedMenuItem::undo(None),
                &PredefinedMenuItem::redo(None),
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::cut(None),
                &PredefinedMenuItem::copy(None),
                &PredefinedMenuItem::paste(None),
                &PredefinedMenuItem::select_all(None),
                &PredefinedMenuItem::separator(),
                find,
            ],
        )?,
        &Submenu::with_items(s("窗口", "Window"), true, &[&PredefinedMenuItem::minimize(None), &PredefinedMenuItem::close_window(Some(s("关闭窗口", "Close Window")))])?,
    ])?;
    m.init_for_nsapp();
    Ok(m)
}

fn main() -> anyhow::Result<()> {
    // The app bundle ships one binary: Contents/MacOS/hibernut is a link to this
    // one. Only as `hibernut-desktop` is it the app; under any other name (that
    // link, or the user's own link to it on PATH) it is the command line.
    // On Windows read the real exe path: argv[0] is whatever the launcher wrote,
    // and the login item auto-launch registers is unquoted, so a path with a
    // space would parse to a wrong name. Elsewhere argv[0] keeps the link's name
    // (Linux's current_exe would resolve the link).
    #[cfg(windows)]
    let invoked = std::env::current_exe().ok();
    #[cfg(not(windows))]
    let invoked = std::env::args_os().next().map(std::path::PathBuf::from);
    if invoked.as_deref().and_then(|p| p.file_stem()).is_some_and(|n| !n.eq_ignore_ascii_case("hibernut-desktop")) {
        hibernut::cli::main();
        return Ok(());
    }
    let start_hidden = std::env::args().any(|a| a == "--hidden");
    let paths = Paths::resolve()?;
    let cfg = Config::load_or_init(&paths)?;
    hibernut::i18n::set(&cfg.language);
    let port = cfg.web.port;
    let token = hibernut::web::load_token(&paths)?;

    // One app per data folder: a second launch asks the first one to show its window.
    let show_flag = paths.data_dir.join("desktop-show");
    // macOS: a lock file (must be an absolute path we can write); Windows: a named mutex; Linux: a socket name.
    let lock_name = if cfg!(target_os = "macos") {
        let lock = paths.data_dir.join("desktop.lock");
        // Made here, so that only this user can read it.
        let _ = hibernut::util::private_file().write(true).create(true).truncate(false).open(&lock);
        lock.to_string_lossy().to_string()
    } else {
        format!("hibernut-desktop-{}", hibernut_hash(&paths.data_dir.to_string_lossy()))
    };
    let instance = single_instance::SingleInstance::new(&lock_name)?;
    if !instance.is_single() {
        let _ = hibernut::util::write_atomic(&show_flag, b"1");
        return Ok(());
    }
    let _ = std::fs::remove_file(&show_flag);
    hibernut::update::clean_leftovers(&paths);
    first_run_autostart(&paths);

    // Run the service inside the app unless one is already running (e.g. `hibernut service`).
    if !alive(port) {
        std::thread::spawn(|| {
            if let Err(e) = hibernut::web::run_daemon() {
                eprintln!("hibernut service stopped: {e:#}");
            }
        });
        let t = Instant::now();
        while !alive(port) && t.elapsed() < Duration::from_secs(15) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let url = hibernut::web::ui_url(port, &token);
    let origin = format!("http://127.0.0.1:{port}");

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let (rgba, w, h) = decode_png(APP_ICON_PNG);
    #[allow(unused_mut)]
    let mut wb = WindowBuilder::new()
        .with_title("hibernut") // still used by Mission Control / the window switcher
        .with_inner_size(LogicalSize::new(1120.0, 760.0))
        // Up to 720 wide the page has its sidebar on top (app.css), down to a phone's width.
        .with_min_inner_size(LogicalSize::new(390.0, 560.0))
        .with_visible(false)
        .with_window_icon(tao::window::Icon::from_rgba(rgba, w, h).ok());
    // macOS: the page draws its own 52px title bar; the traffic lights sit inside it.
    // (No with_background_color here: tao on macOS doesn't scale the components, so colours come out white.)
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::WindowBuilderExtMacOS;
        wb = wb
            .with_titlebar_transparent(true)
            .with_title_hidden(true)
            .with_fullsize_content_view(true)
            .with_automatic_window_tabbing(false);
        // Not with_traffic_light_inset: tao only applies it from its own view's drawRect, which
        // never runs under the webview, so the lights stay put. place_traffic_lights() does it.
    }
    let window = wb.build(&event_loop)?;

    // Windows keeps WebView2 data next to the exe by default; give it our own folder.
    let mut web_context = wry::WebContext::new(if cfg!(windows) { Some(paths.data_dir.join("webview")) } else { None });
    let nav_origin = origin.clone();
    let builder = wry::WebViewBuilder::with_web_context(&mut web_context)
        .with_url(&url)
        .with_accept_first_mouse(true)
        .with_initialization_script(INIT_JS)
        .with_ipc_handler(move |req: wry::http::Request<String>| match req.body().as_str() {
            "drag" => {
                let _ = proxy.send_event(UserEvent::Drag);
            }
            "zoom" => {
                let _ = proxy.send_event(UserEvent::Zoom);
            }
            _ => {}
        })
        .with_navigation_handler(move |u: String| {
            if u.starts_with(&nav_origin) || u.starts_with("about:") || u.starts_with("data:") {
                true
            } else {
                open_external(&u);
                false
            }
        })
        .with_new_window_req_handler(|u: String| {
            open_external(&u);
            false
        })
        .with_download_started_handler(|_u: String, path: &mut PathBuf| {
            *path = download_target(path);
            true
        })
        .with_download_completed_handler(|_u: String, path: Option<PathBuf>, ok: bool| {
            if let (true, Some(p)) = (ok, path) {
                reveal(&p);
            }
        });
    #[cfg(not(target_os = "linux"))]
    let webview = builder.build(&window)?;
    #[cfg(target_os = "linux")]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().expect("gtk vbox"))?
    };

    // Menus.
    let status = MenuItem::new(s("hibernut 正在启动…", "hibernut is starting…"), false, None);
    let open_item = MenuItem::new(s("打开 hibernut", "Open hibernut"), true, None);
    let backup = MenuItem::new(s("立即备份", "Back Up Now"), true, None);
    let pause = MenuItem::new(pause_text(cfg.paused), true, None);
    let update_item = MenuItem::new(s("检查更新…", "Check for Updates…"), true, None);
    let mut update_latest = String::new();
    let login = CheckMenuItem::new(s("开机时启动", "Start at Login"), !is_passing(&this_exe()), autolauncher().and_then(|a| a.is_enabled().ok()).unwrap_or(false), None);
    let quit = MenuItem::new(s("退出 hibernut", "Quit hibernut"), true, None);
    let menu = Menu::new();
    menu.append_items(&[&status, &PredefinedMenuItem::separator(), &open_item, &backup, &pause, &login, &update_item, &PredefinedMenuItem::separator(), &quit])?;
    #[cfg(target_os = "macos")]
    let app_quit = MenuItem::new(s("退出 hibernut", "Quit hibernut"), true, Some(tray_icon::menu::accelerator::Accelerator::new(Some(tray_icon::menu::accelerator::Modifiers::SUPER), tray_icon::menu::accelerator::Code::KeyQ)));
    #[cfg(target_os = "macos")]
    let app_find = MenuItem::new(s("查找…", "Find…"), true, Some(tray_icon::menu::accelerator::Accelerator::new(Some(tray_icon::menu::accelerator::Modifiers::SUPER), tray_icon::menu::accelerator::Code::KeyF)));
    #[cfg(target_os = "macos")]
    let app_settings = MenuItem::new(s("设置…", "Settings…"), true, Some(tray_icon::menu::accelerator::Accelerator::new(Some(tray_icon::menu::accelerator::Modifiers::SUPER), tray_icon::menu::accelerator::Code::Comma)));
    #[cfg(target_os = "macos")]
    let _app_menu = app_menu(&app_quit, &app_find, &app_settings)?;
    #[cfg(target_os = "macos")]
    let quit_ids = [quit.id().clone(), app_quit.id().clone()];
    #[cfg(not(target_os = "macos"))]
    let quit_ids = [quit.id().clone()];

    let mut tray = None;
    // Ask the service for the status line off the main thread: a slow answer
    // (the service busy with a long request) must not freeze the window.
    let (poll_now, poll_rx) = std::sync::mpsc::channel::<()>();
    {
        let proxy = event_loop.create_proxy();
        let token = token.clone();
        std::thread::spawn(move || loop {
            if proxy.send_event(UserEvent::Status(status_text(port, &token))).is_err() {
                break;
            }
            let latest = call(port, &token, "GET", "/api/update")
                .filter(|u| u["available"].as_bool() == Some(true))
                .and_then(|u| u["latest"].as_str().map(String::from))
                .unwrap_or_default();
            let _ = proxy.send_event(UserEvent::Update(latest));
            let _ = poll_rx.recv_timeout(Duration::from_secs(15));
        });
    }
    let mut zh = hibernut::i18n::zh();
    let mut webview = Some(webview);
    #[cfg(target_os = "macos")]
    let (page_proxy, mut page_loaded) = (event_loop.create_proxy(), Instant::now());

    event_loop.run(move |event, target, control_flow| {
        *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(500));
        let mut new_status = None;
        // macOS may end the page's process to get memory back. WebKit then loads
        // the page again without its cookie, and the service turns it away.
        #[cfg(target_os = "macos")]
        if let (Event::UserEvent(UserEvent::Status(_)) | Event::WindowEvent { event: WindowEvent::Focused(true), .. }, Some(w)) = (&event, webview.as_ref()) {
            let proxy = page_proxy.clone();
            let _ = w.evaluate_script_with_callback("typeof findCommand", move |is| {
                if is != "\"function\"" {
                    let _ = proxy.send_event(UserEvent::PageGone);
                }
            });
        }
        match event {
            Event::NewEvents(StartCause::Init) => {
                let mut b = TrayIconBuilder::new().with_menu(Box::new(menu.clone())).with_icon(tray_icon()).with_tooltip("hibernut");
                #[cfg(target_os = "macos")]
                {
                    b = b.with_icon_as_template(true);
                }
                #[cfg(target_os = "windows")]
                {
                    b = b.with_menu_on_left_click(false);
                }
                tray = b.build().ok();
                if start_hidden {
                    hide(&window, target);
                } else {
                    show(&window, target);
                }
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => hide(&window, target),
            Event::UserEvent(UserEvent::Drag) => {
                let _ = window.drag_window();
            }
            Event::UserEvent(UserEvent::Zoom) => window.set_maximized(!window.is_maximized()),
            Event::UserEvent(UserEvent::Status(text)) => new_status = Some(text),
            // Not while it's still loading.
            #[cfg(target_os = "macos")]
            Event::UserEvent(UserEvent::PageGone) if page_loaded.elapsed() > Duration::from_secs(10) => {
                page_loaded = Instant::now();
                if let Some(w) = webview.as_ref() {
                    let _ = w.load_url(&url);
                }
            }
            Event::UserEvent(UserEvent::Update(latest)) if latest != update_latest => {
                update_item.set_text(if latest.is_empty() { s("检查更新…", "Check for Updates…").to_string() } else { hibernut::t!("更新到 {latest}…", "Update to {latest}…") });
                update_latest = latest;
            }
            Event::WindowEvent { event: WindowEvent::Resized(_) | WindowEvent::Focused(_) | WindowEvent::ScaleFactorChanged { .. }, .. } => place_traffic_lights(&window),
            #[cfg(target_os = "macos")]
            Event::Reopen { .. } => show(&window, target),
            _ => {}
        }
        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::DoubleClick { .. } | TrayIconEvent::Click { button: tray_icon::MouseButton::Left, button_state: tray_icon::MouseButtonState::Up, .. } = ev {
                if cfg!(not(target_os = "macos")) {
                    show(&window, target);
                }
            }
        }
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            #[cfg(target_os = "macos")]
            if ev.id == *app_find.id() {
                show(&window, target);
                if let Some(w) = webview.as_ref() {
                    let _ = w.evaluate_script("findCommand();");
                }
                continue;
            }
            #[cfg(target_os = "macos")]
            if ev.id == *app_settings.id() {
                show(&window, target);
                if let Some(w) = webview.as_ref() {
                    let _ = w.evaluate_script("settingsCommand();");
                }
                continue;
            }
            if ev.id == *open_item.id() {
                show(&window, target);
            } else if ev.id == *backup.id() {
                call(port, &token, "POST", "/api/backup");
                let _ = poll_now.send(());
            } else if ev.id == *pause.id() {
                let mut c = Config::load_or_init(&paths).unwrap_or_default();
                c.paused = !c.paused;
                let _ = c.save(&paths);
                pause.set_text(pause_text(c.paused));
                let _ = poll_now.send(());
            } else if ev.id == *update_item.id() {
                show(&window, target);
                if let Some(w) = webview.as_ref() {
                    let js = if update_latest.is_empty() { "go('settings'); checkUpdate();" } else { "openUpdate();" };
                    let _ = w.evaluate_script(js);
                }
            } else if ev.id == *login.id() {
                if let Some(a) = autolauncher() {
                    let _ = if login.is_checked() { a.enable() } else { a.disable() };
                    login.set_checked(a.is_enabled().unwrap_or(false));
                }
            } else if quit_ids.contains(&ev.id) {
                webview.take();
                tray.take();
                *control_flow = ControlFlow::Exit;
                return;
            }
        }
        if show_flag.exists() {
            let _ = std::fs::remove_file(&show_flag);
            show(&window, target);
        }
        if let Some(text) = new_status {
            status.set_text(text);
            // The language can be changed in the window; follow it in the menus.
            if hibernut::i18n::zh() != zh {
                zh = hibernut::i18n::zh();
                open_item.set_text(s("打开 hibernut", "Open hibernut"));
                backup.set_text(s("立即备份", "Back Up Now"));
                pause.set_text(pause_text(Config::load_or_init(&paths).map(|c| c.paused).unwrap_or(false)));
                login.set_text(s("开机时启动", "Start at Login"));
                update_item.set_text(if update_latest.is_empty() { s("检查更新…", "Check for Updates…").to_string() } else { hibernut::t!("更新到 {update_latest}…", "Update to {update_latest}…") });
                quit.set_text(s("退出 hibernut", "Quit hibernut"));
                #[cfg(target_os = "macos")]
                {
                    app_quit.set_text(s("退出 hibernut", "Quit hibernut"));
                    app_find.set_text(s("查找…", "Find…"));
                    app_settings.set_text(s("设置…", "Settings…"));
                }
            }
        }
    });
}

fn pause_text(paused: bool) -> &'static str {
    if paused {
        s("继续自动备份和归档", "Resume Backup and Archiving")
    } else {
        s("暂停自动备份和归档", "Pause Backup and Archiving")
    }
}

fn status_text(port: u16, token: &str) -> String {
    match call(port, token, "GET", "/api/job") {
        Some(j) if j["running"].as_bool() == Some(true) => {
            let stage = j["stage"].as_str().unwrap_or("");
            let done = j["done"].as_u64().unwrap_or(0);
            let total = j["total"].as_u64().unwrap_or(0);
            if stage == "download" && total > 10_000 {
                hibernut::t!(
                    "正在下载语义模型 {} / {}",
                    "Downloading model {} / {}",
                    hibernut::util::human_bytes(done),
                    hibernut::util::human_bytes(total)
                )
            } else if total > 0 {
                hibernut::t!("正在处理 {} / {}", "Processing {} / {}", done, total)
            } else {
                s("正在处理…", "Working…").to_string()
            }
        }
        Some(_) => match call(port, token, "GET", "/api/overview?scan=0") {
            Some(o) => {
                // Follow the language chosen in the window.
                if let Some(lang) = o["lang"].as_str() {
                    hibernut::i18n::set(lang);
                }
                if o["paused"].as_bool() == Some(true) {
                    return s("已暂停", "Paused").into();
                }
                let here = o["here"].as_u64().unwrap_or(0);
                let put_away = o["put_away_sessions"].as_u64().unwrap_or(0);
                let freed = o["freed_bytes"].as_u64().unwrap_or(0);
                let searchable = o["semantic"]["indexed_sessions"].as_u64().unwrap_or(0);
                let tokens = o["month_usage"]["tokens"].as_u64().unwrap_or(0);
                let sum: hibernut::usage::Sum = serde_json::from_value(o["month_usage"].clone()).unwrap_or_default();

                let mut text = hibernut::t!("活跃 {here} · 已归档 {put_away}", "{here} active · {put_away} archived");
                if freed > 0 {
                    text.push_str(&hibernut::t!(" · 已释放 {}", " · {} freed", hibernut::util::human_bytes(freed)));
                }
                if searchable > 0 {
                    text.push_str(&hibernut::t!(" · 可搜索 {searchable}", " · {searchable} searchable"));
                }
                if tokens > 0 {
                    text.push_str(&hibernut::t!(
                        " · 近 30 天用量 {}（{}）",
                        " · 30d usage {} ({})",
                        hibernut::usage::human_count(tokens),
                        sum.cost_text()
                    ));
                }
                text
            }
            None => "hibernut".into(),
        },
        None => s("后台服务没有运行", "The background service isn't running").into(),
    }
}

/// Short stable hash for naming the single-instance lock.
fn hibernut_hash(s: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn only_an_installed_copy_starts_at_login() {
        let bin = "hibernut.app/Contents/MacOS/hibernut-desktop";
        for (at, installed, passing) in [
            ("/Applications/", true, false),
            ("/Users/me/Applications/", true, false),
            ("/Volumes/Work/Applications/", true, false),
            ("/Volumes/hibernut/", false, true),
            ("/private/var/folders/ab/T/AppTranslocation/0A1B/d/", false, true),
            ("/Users/me/Downloads/", false, false),
        ] {
            let exe = format!("{at}{bin}");
            assert_eq!((is_installed(&exe), is_passing(&exe)), (installed, passing), "{exe}");
        }
    }
}
