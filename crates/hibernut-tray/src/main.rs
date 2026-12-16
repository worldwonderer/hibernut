//! hibernut menu bar app: keeps the background service running and gives
//! one-click access to the window, "back up now" and pause.

#![cfg_attr(windows, windows_subsystem = "windows")]

use hibernut::config::{Config, Paths};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIconBuilder};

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

/// Draw the template icon: a sleeping nut (rounded body + cap), black on transparent.
fn icon() -> Icon {
    let n = 44u32;
    let mut rgba = vec![0u8; (n * n * 4) as usize];
    for y in 0..n {
        for x in 0..n {
            let fx = x as f32 + 0.5 - n as f32 / 2.0;
            let fy = y as f32 + 0.5;
            // body: ellipse
            let body = (fx / 14.0).powi(2) + ((fy - 26.0) / 15.0).powi(2) <= 1.0;
            // cap: flatter ellipse on top, with a little gap line
            let cap = (fx / 17.0).powi(2) + ((fy - 14.0) / 7.0).powi(2) <= 1.0;
            let gap = (fy - 20.5).abs() < 1.2;
            let stem = fx.abs() < 2.0 && (3.0..8.0).contains(&fy);
            if (body || cap || stem) && !(gap && !stem) {
                let i = ((y * n + x) * 4) as usize;
                rgba[i + 3] = 255;
            }
        }
    }
    Icon::from_rgba(rgba, n, n).expect("icon")
}

fn open(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn();
}

fn main() -> anyhow::Result<()> {
    let paths = Paths::resolve()?;
    let cfg = Config::load_or_init(&paths)?;
    let port = cfg.web.port;
    let token = hibernut::web::load_token(&paths)?;

    // Run the service inside this app unless one is already running (e.g. launchd).
    if !alive(port) {
        std::thread::spawn(|| {
            if let Err(e) = hibernut::web::run_daemon() {
                eprintln!("hibernut service stopped: {e:#}");
            }
        });
    }

    #[allow(unused_mut)]
    let mut event_loop = EventLoopBuilder::new().build();
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Accessory);
    }

    let status = MenuItem::new("hibernut 正在启动…", false, None);
    let open_item = MenuItem::new("打开 hibernut", true, None);
    let backup = MenuItem::new("立即备份", true, None);
    let pause = MenuItem::new("暂停自动备份", true, None);
    let quit = MenuItem::new("退出", true, None);
    let menu = Menu::new();
    menu.append_items(&[&status, &PredefinedMenuItem::separator(), &open_item, &backup, &pause, &PredefinedMenuItem::separator(), &quit])?;

    let mut tray = None;
    let mut next_poll = Instant::now();
    let url = hibernut::web::ui_url(port, &token);
    let ids = (open_item.id().clone(), backup.id().clone(), pause.id().clone(), quit.id().clone());

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(500));
        if let Event::NewEvents(StartCause::Init) = event {
            tray = TrayIconBuilder::new()
                .with_menu(Box::new(menu.clone()))
                .with_icon(icon())
                .with_icon_as_template(true)
                .with_tooltip("hibernut")
                .build()
                .ok();
        }
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            if ev.id == ids.0 {
                open(&url);
            } else if ev.id == ids.1 {
                call(port, &token, "POST", "/api/backup");
                next_poll = Instant::now();
            } else if ev.id == ids.2 {
                let paused = Config::load_or_init(&paths).map(|c| c.paused).unwrap_or(false);
                let mut c = Config::load_or_init(&paths).unwrap_or_default();
                c.paused = !paused;
                let _ = c.save(&paths);
                pause.set_text(if c.paused { "继续自动备份" } else { "暂停自动备份" });
                next_poll = Instant::now();
            } else if ev.id == ids.3 {
                drop(tray.take());
                *control_flow = ControlFlow::Exit;
                return;
            }
        }
        if Instant::now() >= next_poll {
            next_poll = Instant::now() + Duration::from_secs(15);
            let text = match call(port, &token, "GET", "/api/job") {
                Some(j) if j["running"].as_bool() == Some(true) => {
                    let total = j["total"].as_u64().unwrap_or(0);
                    if total > 0 {
                        format!("正在处理 {} / {}", j["done"], total)
                    } else {
                        "正在处理…".to_string()
                    }
                }
                Some(_) => match call(port, &token, "GET", "/api/overview") {
                    Some(o) if o["paused"].as_bool() == Some(true) => "已暂停".into(),
                    Some(o) => {
                        let last = o["last_backup"].as_i64().unwrap_or(0);
                        let free = o["archivable_bytes"].as_u64().unwrap_or(0);
                        let mut s = if last > 0 { format!("已备份 · {}", hibernut::util::ago(last)) } else { "还没有备份".into() };
                        if free > 0 {
                            s.push_str(&format!(" · 可释放 {}", hibernut::util::human_bytes(free)));
                        }
                        s
                    }
                    None => "hibernut".into(),
                },
                None => "后台服务没有运行".into(),
            };
            status.set_text(text);
        }
    });
}
